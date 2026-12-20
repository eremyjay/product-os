//! Trainable implementation and CNN training logic.

use std::collections::HashMap;

use crate::core::traits::*;
use crate::core::types::*;
use crate::dl::core::backend::CpuBackend;
use crate::dl::core::training as dl_training;
use crate::dl::core::training::DlTrainConfig;

use super::super::augmentation::ImageAugmentation;
use super::super::image_batcher::{ImageBatcher, ImageDataConfig, ImageDataset};
use super::super::models::resnet::{ResNetStyleCnn, ResNetStyleConfig, ResidualBlock};
use super::super::models::simple_cnn::{SimpleCnn, SimpleCnnConfig};
use super::super::models::vgg::{VggBlock, VggStyleCnn, VggStyleConfig};

use super::artifacts::{chrono_lite_timestamp, load_cnn_artifact, save_cnn_artifact};
use super::{CnnKind, CnnTrainedState, CnnVariant};

use burn::tensor::activation as act;
use burn::tensor::backend::Backend;
use burn::tensor::Tensor;

impl CnnKind {
    /// Synchronous training implementation.
    pub(super) fn train_sync(
        &self,
        config: TrainConfig,
        logger: &dyn MetricLogger,
    ) -> Result<TrainResult, ModelError> {
        let start = std::time::Instant::now();

        logger.log_message(&format!(
            "Starting {} training on dataset '{}'",
            self.name(),
            config.dataset_id
        ));

        // Load dataset
        #[cfg(feature = "data")]
        let dataset = crate::data::samples::load_sample(&config.dataset_id).ok_or_else(|| {
            ModelError::InvalidInput(format!(
                "Dataset '{}' not found. Available: {:?}",
                config.dataset_id,
                crate::data::samples::available_samples()
            ))
        })?;

        #[cfg(not(feature = "data"))]
        return Err(ModelError::NotSupported(
            "Training requires the 'data' feature".into(),
        ));

        #[cfg(feature = "data")]
        {
            // Convert to image dataset
            let img_dataset = ImageDataset::from_mnist_tabular(&dataset)
                .map_err(|e| ModelError::InvalidInput(e))?;

            logger.log_message(&format!(
                "Loaded {} images, {} classes, image size {:?}",
                img_dataset.len(),
                img_dataset.n_classes(),
                img_dataset.config.image_size
            ));

            let n_classes = img_dataset.n_classes();
            let dl_config = self.parse_hyperparams(&config.hyperparameters)?;

            // Determine augmentation from hyperparams
            let use_augmentation = config
                .hyperparameters
                .get("augmentation")
                .and_then(|v| v.as_bool())
                .unwrap_or(true);
            let augmentation = if use_augmentation {
                Some(ImageAugmentation::mnist_default())
            } else {
                None
            };

            // Split into train/val
            let n_total = img_dataset.len();
            let n_val = (n_total as f64 * config.validation_split).round() as usize;
            let n_train = n_total - n_val;

            let train_images = &img_dataset.images[..n_train];
            let train_labels = &img_dataset.labels[..n_train];
            let val_images = &img_dataset.images[n_train..];
            let val_labels = &img_dataset.labels[n_train..];

            logger.log_message(&format!(
                "Train: {} samples, Val: {} samples",
                n_train, n_val,
            ));

            // Run the training loop
            let (epochs_completed, final_metrics) = run_cnn_training(
                &self.variant,
                train_images,
                train_labels,
                val_images,
                val_labels,
                &img_dataset.config,
                augmentation.as_ref(),
                n_classes,
                &dl_config,
                logger,
            )?;

            // Cache trained state
            {
                let mut guard = self
                    .trained_config
                    .lock()
                    .map_err(|e| ModelError::Other(e.to_string()))?;
                *guard = Some(CnnTrainedState {
                    variant: self.variant.clone(),
                    image_config: img_dataset.config.clone(),
                    class_labels: img_dataset.classes.clone(),
                    n_classes,
                });
            }

            // Save artifact
            let artifact_path = format!(
                "./data/artifacts/dl-cnn-{}/{}.json",
                self.variant.id_suffix(),
                chrono_lite_timestamp()
            );
            save_cnn_artifact(&artifact_path, &self.variant, &img_dataset)?;

            let elapsed = start.elapsed().as_secs_f64();

            Ok(TrainResult {
                artifact_path,
                final_metrics,
                epochs_completed,
                training_time_secs: elapsed,
            })
        }
    }
}

impl Trainable for CnnKind {
    fn hyperparameter_schema(&self) -> HyperparameterSchema {
        HyperparameterSchema {
            parameters: vec![
                HyperparameterDef {
                    name: "learning_rate".into(),
                    description: "Initial learning rate".into(),
                    param_type: ParamType::Float,
                    default: serde_json::json!(0.001),
                    constraints: Some(ParamConstraints {
                        min: Some(0.00001),
                        max: Some(1.0),
                        step: Some(0.0001),
                    }),
                },
                HyperparameterDef {
                    name: "optimizer".into(),
                    description: "Optimizer algorithm".into(),
                    param_type: ParamType::Categorical(vec![
                        "sgd".into(),
                        "adam".into(),
                        "adamw".into(),
                    ]),
                    default: serde_json::json!("adam"),
                    constraints: None,
                },
                HyperparameterDef {
                    name: "batch_size".into(),
                    description: "Number of images per mini-batch".into(),
                    param_type: ParamType::Int,
                    default: serde_json::json!(32),
                    constraints: Some(ParamConstraints {
                        min: Some(1.0),
                        max: Some(256.0),
                        step: Some(1.0),
                    }),
                },
                HyperparameterDef {
                    name: "epochs".into(),
                    description: "Number of training epochs".into(),
                    param_type: ParamType::Int,
                    default: serde_json::json!(10),
                    constraints: Some(ParamConstraints {
                        min: Some(1.0),
                        max: Some(500.0),
                        step: Some(1.0),
                    }),
                },
                HyperparameterDef {
                    name: "augmentation".into(),
                    description: "Enable data augmentation (random crop, rotation)".into(),
                    param_type: ParamType::Bool,
                    default: serde_json::json!(true),
                    constraints: None,
                },
                HyperparameterDef {
                    name: "early_stopping_patience".into(),
                    description: "Stop after N epochs without improvement (0 = disabled)".into(),
                    param_type: ParamType::Int,
                    default: serde_json::json!(0),
                    constraints: Some(ParamConstraints {
                        min: Some(0.0),
                        max: Some(100.0),
                        step: Some(1.0),
                    }),
                },
            ],
        }
    }

    fn data_requirements(&self) -> DataRequirements {
        DataRequirements {
            min_samples: 100,
            input_types: vec!["image".into()],
            target_type: Some("categorical".into()),
            supports_missing: false,
        }
    }

    fn train(
        &self,
        config: TrainConfig,
        logger: &dyn MetricLogger,
    ) -> std::pin::Pin<
        Box<dyn std::future::Future<Output = Result<TrainResult, ModelError>> + Send + '_>,
    > {
        let result = self.train_sync(config, logger);
        Box::pin(async move { result })
    }

    fn evaluate(
        &self,
        config: EvalConfig,
    ) -> std::pin::Pin<
        Box<dyn std::future::Future<Output = Result<EvalResult, ModelError>> + Send + '_>,
    > {
        Box::pin(async move {
            // Load artifact
            let (variant, _artifact_meta) = load_cnn_artifact(&config.artifact_path)?;

            // Load eval dataset
            #[cfg(feature = "data")]
            let dataset =
                crate::data::samples::load_sample(&config.dataset_id).ok_or_else(|| {
                    ModelError::InvalidInput(format!("Dataset '{}' not found", config.dataset_id))
                })?;

            #[cfg(not(feature = "data"))]
            return Err(ModelError::NotSupported(
                "Evaluation requires the 'data' feature".into(),
            ));

            #[cfg(feature = "data")]
            {
                let img_dataset = ImageDataset::from_mnist_tabular(&dataset)
                    .map_err(|e| ModelError::InvalidInput(e))?;

                let n_classes = img_dataset.n_classes();
                let device = <<CpuBackend as Backend>::Device>::default();
                let batcher = ImageBatcher::new(img_dataset.config.clone(), None, n_classes);
                let batch = batcher.batch::<CpuBackend>(
                    &img_dataset.images,
                    &img_dataset.labels,
                    &device,
                    false,
                );

                // Forward pass (inference: no dropout)
                let logits = match &variant {
                    CnnVariant::SimpleCnn => {
                        let config = SimpleCnnConfig {
                            input_channels: img_dataset.config.channels,
                            n_classes,
                            image_height: img_dataset.config.image_size.0,
                            image_width: img_dataset.config.image_size.1,
                            ..SimpleCnnConfig::mnist_default()
                        };
                        let mut model = SimpleCnn::<CpuBackend>::new(&device, &config);
                        model.set_training(false);
                        model.forward(batch.images)
                    }
                    CnnVariant::VggStyle { .. } => {
                        let config = VggStyleConfig {
                            input_channels: img_dataset.config.channels,
                            n_classes,
                            image_height: img_dataset.config.image_size.0,
                            image_width: img_dataset.config.image_size.1,
                            ..VggStyleConfig::mnist_small()
                        };
                        let mut model = VggStyleCnn::<CpuBackend>::new(&device, &config);
                        model.set_training(false);
                        model.forward(batch.images)
                    }
                    CnnVariant::ResNetStyle { .. } => {
                        let config = ResNetStyleConfig {
                            input_channels: img_dataset.config.channels,
                            n_classes,
                            image_height: img_dataset.config.image_size.0,
                            image_width: img_dataset.config.image_size.1,
                            ..ResNetStyleConfig::mnist_small()
                        };
                        let model = ResNetStyleCnn::<CpuBackend>::new(&device, &config);
                        model.forward(batch.images)
                    }
                };

                let pred_data = logits.into_data().to_vec::<f32>().unwrap();
                let tgt_flat: Vec<f32> = batch.targets_onehot.into_data().to_vec::<f32>().unwrap();
                let n_samples = img_dataset.len();

                let eval_metrics = crate::dl::core::metrics::classification_metrics(
                    &pred_data, &tgt_flat, n_samples, n_classes,
                );

                Ok(EvalResult {
                    metrics: eval_metrics,
                    confusion_matrix: None,
                    per_class_metrics: None,
                })
            }
        })
    }
}

// ---------------------------------------------------------------------------
// CNN training loop
// ---------------------------------------------------------------------------

/// Run the CNN training loop with manual SGD on the appropriate architecture.
fn run_cnn_training(
    variant: &CnnVariant,
    train_images: &[Vec<f32>],
    train_labels: &[usize],
    val_images: &[Vec<f32>],
    val_labels: &[usize],
    image_config: &ImageDataConfig,
    augmentation: Option<&ImageAugmentation>,
    n_classes: usize,
    dl_config: &DlTrainConfig,
    logger: &dyn MetricLogger,
) -> Result<(usize, HashMap<String, f64>), ModelError> {
    let n_train = train_images.len();
    if n_train == 0 {
        return Err(ModelError::InvalidInput("Empty training set".into()));
    }

    tracing::info!(
        optimizer = dl_training::optimizer_name(dl_config),
        "Using optimizer"
    );

    let device = <<CpuBackend as Backend>::Device>::default();

    let train_batcher = ImageBatcher::new(image_config.clone(), augmentation.cloned(), n_classes);
    let val_batcher = ImageBatcher::new(image_config.clone(), None, n_classes);

    // Create model
    match variant {
        CnnVariant::SimpleCnn => {
            let model_config = SimpleCnnConfig {
                input_channels: image_config.channels,
                n_classes,
                image_height: image_config.image_size.0,
                image_width: image_config.image_size.1,
                ..SimpleCnnConfig::mnist_default()
            };
            run_training_loop_simple(
                &model_config,
                train_images,
                train_labels,
                val_images,
                val_labels,
                &train_batcher,
                &val_batcher,
                n_classes,
                dl_config,
                logger,
                &device,
            )
        }
        CnnVariant::VggStyle { .. } => {
            let model_config = VggStyleConfig {
                input_channels: image_config.channels,
                n_classes,
                image_height: image_config.image_size.0,
                image_width: image_config.image_size.1,
                ..VggStyleConfig::mnist_small()
            };
            run_training_loop_vgg(
                &model_config,
                train_images,
                train_labels,
                val_images,
                val_labels,
                &train_batcher,
                &val_batcher,
                n_classes,
                dl_config,
                logger,
                &device,
            )
        }
        CnnVariant::ResNetStyle { .. } => {
            let model_config = ResNetStyleConfig {
                input_channels: image_config.channels,
                n_classes,
                image_height: image_config.image_size.0,
                image_width: image_config.image_size.1,
                ..ResNetStyleConfig::mnist_small()
            };
            run_training_loop_resnet(
                &model_config,
                train_images,
                train_labels,
                val_images,
                val_labels,
                &train_batcher,
                &val_batcher,
                n_classes,
                dl_config,
                logger,
                &device,
            )
        }
    }
}

/// Cross-entropy loss for CNN classification.
fn cnn_cross_entropy<B: Backend>(logits: Tensor<B, 2>, targets: Tensor<B, 2>) -> Tensor<B, 1> {
    let batch_size = logits.dims()[0];
    let log_probs = act::log_softmax(logits, 1);
    let nll = (targets * log_probs).sum().neg();
    nll / (batch_size as f32)
}

/// Manual SGD update for a batch norm layer.
fn sgd_update_batch_norm<B: burn::tensor::backend::AutodiffBackend>(
    layer: burn::nn::BatchNorm<B>,
    grads: &B::Gradients,
    lr: f32,
) -> burn::nn::BatchNorm<B> {
    use burn::tensor::Tensor;

    // Update gamma
    let g_inner = layer.gamma.val().inner();
    let g_grad = layer.gamma.val().grad(grads);
    let new_g_inner = match g_grad {
        Some(g) => g_inner - g * lr,
        None => g_inner,
    };
    let new_gamma = Tensor::<B, 1>::from_inner(new_g_inner);

    // Update beta
    let b_inner = layer.beta.val().inner();
    let b_grad = layer.beta.val().grad(grads);
    let new_b_inner = match b_grad {
        Some(g) => b_inner - g * lr,
        None => b_inner,
    };
    let new_beta = Tensor::<B, 1>::from_inner(new_b_inner);

    let device = <B::Device as Default>::default();
    let channels = new_gamma.dims()[0];
    let mut new_layer = burn::nn::BatchNormConfig::new(channels).init(&device);

    new_layer.gamma = burn::module::Param::from_tensor(new_gamma);
    new_layer.beta = burn::module::Param::from_tensor(new_beta);
    // Running mean/var are not trained by gradient descent; copy from original
    new_layer.running_mean = layer.running_mean;
    new_layer.running_var = layer.running_var;
    new_layer
}

/// Manual SGD update for a conv2d layer.
fn sgd_update_conv2d<B: burn::tensor::backend::AutodiffBackend>(
    layer: burn::nn::conv::Conv2d<B>,
    grads: &B::Gradients,
    lr: f32,
) -> burn::nn::conv::Conv2d<B> {
    use burn::tensor::Tensor;

    let w_inner = layer.weight.val().inner();
    let w_grad = layer.weight.val().grad(grads);
    let new_w_inner = match w_grad {
        Some(g) => w_inner - g * lr,
        None => w_inner,
    };
    let new_w = Tensor::<B, 4>::from_inner(new_w_inner);

    let new_b = layer.bias.as_ref().map(|b| {
        let b_inner = b.val().inner();
        let b_grad = b.val().grad(grads);
        let new_b_inner = match b_grad {
            Some(g) => b_inner - g * lr,
            None => b_inner,
        };
        Tensor::<B, 1>::from_inner(new_b_inner)
    });

    let device = <B::Device as Default>::default();
    let dims = new_w.dims();
    let mut new_layer =
        burn::nn::conv::Conv2dConfig::new([dims[1], dims[0]], [dims[2], dims[3]]).init(&device);

    new_layer.weight = burn::module::Param::from_tensor(new_w);
    if let (Some(nb), Some(_)) = (new_b, &new_layer.bias) {
        new_layer.bias = Some(burn::module::Param::from_tensor(nb));
    }
    new_layer
}

/// Manual SGD update for a linear layer.
fn sgd_update_linear<B: burn::tensor::backend::AutodiffBackend>(
    layer: burn::nn::Linear<B>,
    grads: &B::Gradients,
    lr: f32,
) -> burn::nn::Linear<B> {
    use burn::tensor::Tensor;

    let w_inner = layer.weight.val().inner();
    let w_grad = layer.weight.val().grad(grads);
    let new_w_inner = match w_grad {
        Some(g) => w_inner - g * lr,
        None => w_inner,
    };
    let new_w = Tensor::<B, 2>::from_inner(new_w_inner);

    let new_b = layer.bias.as_ref().map(|b| {
        let b_inner = b.val().inner();
        let b_grad = b.val().grad(grads);
        let new_b_inner = match b_grad {
            Some(g) => b_inner - g * lr,
            None => b_inner,
        };
        Tensor::<B, 1>::from_inner(new_b_inner)
    });

    let device = <B::Device as Default>::default();
    let dims = new_w.dims();
    let mut new_layer = burn::nn::LinearConfig::new(dims[1], dims[0]).init(&device);

    new_layer.weight = burn::module::Param::from_tensor(new_w);
    if let (Some(nb), Some(_)) = (new_b, &new_layer.bias) {
        new_layer.bias = Some(burn::module::Param::from_tensor(nb));
    }
    new_layer
}

// ---------------------------------------------------------------------------
// Training loops for each architecture (SimpleCnn)
// ---------------------------------------------------------------------------

/// Training loop for Simple CNN architecture.
fn run_training_loop_simple(
    model_config: &SimpleCnnConfig,
    train_images: &[Vec<f32>],
    train_labels: &[usize],
    val_images: &[Vec<f32>],
    val_labels: &[usize],
    train_batcher: &ImageBatcher,
    val_batcher: &ImageBatcher,
    n_classes: usize,
    dl_config: &DlTrainConfig,
    logger: &dyn MetricLogger,
    device: &<CpuBackend as Backend>::Device,
) -> Result<(usize, HashMap<String, f64>), ModelError> {
    use crate::dl::core::metrics;
    use crate::dl::core::schedulers::LrScheduler;

    let n_train = train_images.len();
    let mut model = SimpleCnn::<CpuBackend>::new(device, model_config);

    logger.log_message(&format!("Simple CNN: {} parameters", model.num_params()));

    let mut scheduler: Option<Box<dyn LrScheduler>> = dl_config
        .lr_scheduler
        .as_ref()
        .map(|sc| sc.build(dl_config.learning_rate));

    let mut current_lr = dl_config.learning_rate;
    let mut final_metrics = HashMap::new();
    let mut epochs_completed = 0;
    let mut best_val_loss = f64::MAX;
    let mut epochs_no_improve = 0usize;

    for epoch in 0..dl_config.epochs {
        let mut epoch_loss = 0.0;
        let mut epoch_correct = 0usize;
        let mut epoch_total = 0usize;
        let mut n_batches = 0;

        // Mini-batch training
        let mut offset = 0;
        while offset < n_train {
            let end = (offset + dl_config.batch_size).min(n_train);
            let batch_imgs = &train_images[offset..end];
            let batch_lbls = &train_labels[offset..end];

            let batch = train_batcher.batch::<CpuBackend>(batch_imgs, batch_lbls, device, true);

            model.set_training(true);
            let logits = model.forward(batch.images);
            let loss = cnn_cross_entropy(logits.clone(), batch.targets_onehot.clone());
            let loss_val: f64 = loss.clone().into_data().to_vec::<f32>().unwrap()[0] as f64;

            // Accuracy
            let pred_data = logits.clone().into_data().to_vec::<f32>().unwrap();
            let tgt_data = batch.targets_onehot.into_data().to_vec::<f32>().unwrap();
            let bs = batch_imgs.len();
            let acc = metrics::accuracy(&pred_data, &tgt_data, bs, n_classes);
            epoch_correct += (acc * bs as f64).round() as usize;
            epoch_total += bs;

            // Backward + SGD
            let grads = loss.backward();
            let lr_f32 = current_lr as f32;

            // Update conv layers
            let mut new_convs = Vec::new();
            for conv in std::mem::take(&mut model.conv_layers) {
                new_convs.push(sgd_update_conv2d(conv, &grads, lr_f32));
            }
            model.conv_layers = new_convs;

            // Update batch norms
            let mut new_bns = Vec::new();
            for bn in std::mem::take(&mut model.batch_norms) {
                new_bns.push(sgd_update_batch_norm(bn, &grads, lr_f32));
            }
            model.batch_norms = new_bns;

            // Update fc layers
            let old_fc1 = std::mem::replace(
                &mut model.fc1,
                burn::nn::LinearConfig::new(1, 1).init(device),
            );
            model.fc1 = sgd_update_linear(old_fc1, &grads, lr_f32);

            let old_fc2 = std::mem::replace(
                &mut model.fc2,
                burn::nn::LinearConfig::new(1, 1).init(device),
            );
            model.fc2 = sgd_update_linear(old_fc2, &grads, lr_f32);

            epoch_loss += loss_val;
            n_batches += 1;
            offset = end;
        }

        epoch_loss /= n_batches as f64;
        let train_acc = epoch_correct as f64 / epoch_total as f64;

        let mut epoch_metrics = HashMap::new();
        epoch_metrics.insert("train_loss".into(), epoch_loss);
        epoch_metrics.insert("accuracy".into(), train_acc);

        // Validation (eval mode: no dropout)
        if !val_images.is_empty() {
            model.set_training(false);
            let val_batch = val_batcher.batch::<CpuBackend>(val_images, val_labels, device, false);
            let val_logits = model.forward(val_batch.images);
            let val_loss = cnn_cross_entropy(val_logits.clone(), val_batch.targets_onehot.clone());
            let vl: f64 = val_loss.into_data().to_vec::<f32>().unwrap()[0] as f64;

            let val_pred = val_logits.into_data().to_vec::<f32>().unwrap();
            let val_tgt = val_batch
                .targets_onehot
                .into_data()
                .to_vec::<f32>()
                .unwrap();
            let val_acc = metrics::accuracy(&val_pred, &val_tgt, val_images.len(), n_classes);

            epoch_metrics.insert("val_loss".into(), vl);
            epoch_metrics.insert("val_accuracy".into(), val_acc);
        }

        logger.log_epoch(epoch, &epoch_metrics);
        logger.log_metric("learning_rate", current_lr, epoch);

        // LR scheduling
        let val_loss = epoch_metrics.get("val_loss").copied();
        if let Some(ref mut sched) = scheduler {
            current_lr = sched.step(epoch, val_loss);
        }

        // Early stopping
        if let Some(ref es_config) = dl_config.early_stopping {
            let monitor_val = epoch_metrics
                .get(&es_config.monitor_metric)
                .copied()
                .unwrap_or(epoch_loss);

            if monitor_val < best_val_loss - es_config.min_delta {
                best_val_loss = monitor_val;
                epochs_no_improve = 0;
            } else {
                epochs_no_improve += 1;
                if epochs_no_improve >= es_config.patience {
                    logger.log_message(&format!(
                        "Early stopping at epoch {} (no improvement for {} epochs)",
                        epoch, es_config.patience,
                    ));
                    epochs_completed = epoch + 1;
                    final_metrics = epoch_metrics;
                    break;
                }
            }
        }

        epochs_completed = epoch + 1;
        final_metrics = epoch_metrics;
    }

    Ok((epochs_completed, final_metrics))
}

/// Training loop for VGG architecture -- updates all layers including
/// conv blocks, batch norm, FC layers, and the output layer.
fn run_training_loop_vgg(
    model_config: &VggStyleConfig,
    train_images: &[Vec<f32>],
    train_labels: &[usize],
    val_images: &[Vec<f32>],
    val_labels: &[usize],
    train_batcher: &ImageBatcher,
    val_batcher: &ImageBatcher,
    n_classes: usize,
    dl_config: &DlTrainConfig,
    logger: &dyn MetricLogger,
    device: &<CpuBackend as Backend>::Device,
) -> Result<(usize, HashMap<String, f64>), ModelError> {
    use crate::dl::core::metrics;

    let n_train = train_images.len();
    let mut model = VggStyleCnn::<CpuBackend>::new(device, model_config);

    logger.log_message(&format!("VGG-Style CNN: {} parameters", model.num_params()));

    let current_lr = dl_config.learning_rate;
    let mut final_metrics = HashMap::new();
    let mut epochs_completed = 0;
    let mut best_val_loss = f64::MAX;
    let mut epochs_no_improve = 0usize;

    for epoch in 0..dl_config.epochs {
        let mut epoch_loss = 0.0;
        let mut epoch_correct = 0usize;
        let mut epoch_total = 0usize;
        let mut n_batches = 0;

        let mut offset = 0;
        while offset < n_train {
            let end = (offset + dl_config.batch_size).min(n_train);
            let batch_imgs = &train_images[offset..end];
            let batch_lbls = &train_labels[offset..end];

            let batch = train_batcher.batch::<CpuBackend>(batch_imgs, batch_lbls, device, true);
            model.set_training(true);
            let logits = model.forward(batch.images);
            let loss = cnn_cross_entropy(logits.clone(), batch.targets_onehot.clone());
            let loss_val: f64 = loss.clone().into_data().to_vec::<f32>().unwrap()[0] as f64;

            let pred_data = logits.clone().into_data().to_vec::<f32>().unwrap();
            let tgt_data = batch.targets_onehot.into_data().to_vec::<f32>().unwrap();
            let bs = batch_imgs.len();
            let acc = crate::dl::core::metrics::accuracy(&pred_data, &tgt_data, bs, n_classes);
            epoch_correct += (acc * bs as f64).round() as usize;
            epoch_total += bs;

            // Backward + SGD on all layers
            let grads = loss.backward();
            let lr_f32 = current_lr as f32;

            // Update VGG conv blocks (conv + batch norm)
            let mut new_blocks = Vec::new();
            for block in std::mem::take(&mut model.blocks) {
                let mut new_convs = Vec::new();
                let mut new_bns = Vec::new();
                for conv in block.convs {
                    new_convs.push(sgd_update_conv2d(conv, &grads, lr_f32));
                }
                for bn in block.bns {
                    new_bns.push(sgd_update_batch_norm(bn, &grads, lr_f32));
                }
                new_blocks.push(VggBlock {
                    convs: new_convs,
                    bns: new_bns,
                });
            }
            model.blocks = new_blocks;

            // Update FC layers
            let mut new_fcs = Vec::new();
            for fc in std::mem::take(&mut model.fc_layers) {
                new_fcs.push(sgd_update_linear(fc, &grads, lr_f32));
            }
            model.fc_layers = new_fcs;

            let old_out = std::mem::replace(
                &mut model.output_layer,
                burn::nn::LinearConfig::new(1, 1).init(device),
            );
            model.output_layer = sgd_update_linear(old_out, &grads, lr_f32);

            epoch_loss += loss_val;
            n_batches += 1;
            offset = end;
        }

        epoch_loss /= n_batches as f64;
        let train_acc = epoch_correct as f64 / epoch_total as f64;

        let mut epoch_metrics = HashMap::new();
        epoch_metrics.insert("train_loss".into(), epoch_loss);
        epoch_metrics.insert("accuracy".into(), train_acc);

        if !val_images.is_empty() {
            let val_batch = val_batcher.batch::<CpuBackend>(val_images, val_labels, device, false);
            let val_logits = model.forward(val_batch.images);
            let val_loss = cnn_cross_entropy(val_logits.clone(), val_batch.targets_onehot.clone());
            let vl: f64 = val_loss.into_data().to_vec::<f32>().unwrap()[0] as f64;
            let val_pred = val_logits.into_data().to_vec::<f32>().unwrap();
            let val_tgt = val_batch
                .targets_onehot
                .into_data()
                .to_vec::<f32>()
                .unwrap();
            let val_acc = metrics::accuracy(&val_pred, &val_tgt, val_images.len(), n_classes);
            epoch_metrics.insert("val_loss".into(), vl);
            epoch_metrics.insert("val_accuracy".into(), val_acc);
        }

        logger.log_epoch(epoch, &epoch_metrics);

        if let Some(ref es_config) = dl_config.early_stopping {
            let monitor_val = epoch_metrics
                .get(&es_config.monitor_metric)
                .copied()
                .unwrap_or(epoch_loss);
            if monitor_val < best_val_loss - es_config.min_delta {
                best_val_loss = monitor_val;
                epochs_no_improve = 0;
            } else {
                epochs_no_improve += 1;
                if epochs_no_improve >= es_config.patience {
                    epochs_completed = epoch + 1;
                    final_metrics = epoch_metrics;
                    break;
                }
            }
        }

        epochs_completed = epoch + 1;
        final_metrics = epoch_metrics;
    }

    Ok((epochs_completed, final_metrics))
}

/// Training loop for ResNet architecture -- updates all layers including
/// initial conv, batch norm, all residual blocks, and the output layer.
fn run_training_loop_resnet(
    model_config: &ResNetStyleConfig,
    train_images: &[Vec<f32>],
    train_labels: &[usize],
    val_images: &[Vec<f32>],
    val_labels: &[usize],
    train_batcher: &ImageBatcher,
    val_batcher: &ImageBatcher,
    n_classes: usize,
    dl_config: &DlTrainConfig,
    logger: &dyn MetricLogger,
    device: &<CpuBackend as Backend>::Device,
) -> Result<(usize, HashMap<String, f64>), ModelError> {
    use crate::dl::core::metrics;

    let n_train = train_images.len();
    let mut model = ResNetStyleCnn::<CpuBackend>::new(device, model_config);

    logger.log_message(&format!(
        "ResNet-Style CNN: {} parameters",
        model.num_params()
    ));

    let current_lr = dl_config.learning_rate;
    let mut final_metrics = HashMap::new();
    let mut epochs_completed = 0;
    let mut best_val_loss = f64::MAX;
    let mut epochs_no_improve = 0usize;

    for epoch in 0..dl_config.epochs {
        let mut epoch_loss = 0.0;
        let mut epoch_correct = 0usize;
        let mut epoch_total = 0usize;
        let mut n_batches = 0;

        let mut offset = 0;
        while offset < n_train {
            let end = (offset + dl_config.batch_size).min(n_train);
            let batch_imgs = &train_images[offset..end];
            let batch_lbls = &train_labels[offset..end];

            let batch = train_batcher.batch::<CpuBackend>(batch_imgs, batch_lbls, device, true);
            let logits = model.forward(batch.images);
            let loss = cnn_cross_entropy(logits.clone(), batch.targets_onehot.clone());
            let loss_val: f64 = loss.clone().into_data().to_vec::<f32>().unwrap()[0] as f64;

            let pred_data = logits.clone().into_data().to_vec::<f32>().unwrap();
            let tgt_data = batch.targets_onehot.into_data().to_vec::<f32>().unwrap();
            let bs = batch_imgs.len();
            let acc = crate::dl::core::metrics::accuracy(&pred_data, &tgt_data, bs, n_classes);
            epoch_correct += (acc * bs as f64).round() as usize;
            epoch_total += bs;

            // Backward + SGD on all layers
            let grads = loss.backward();
            let lr_f32 = current_lr as f32;

            // Update initial conv + batch norm
            let old_init_conv = std::mem::replace(
                &mut model.initial_conv,
                burn::nn::conv::Conv2dConfig::new([1, 1], [3, 3]).init(device),
            );
            model.initial_conv = sgd_update_conv2d(old_init_conv, &grads, lr_f32);

            let old_init_bn = std::mem::replace(
                &mut model.initial_bn,
                burn::nn::BatchNormConfig::new(1).init(device),
            );
            model.initial_bn = sgd_update_batch_norm(old_init_bn, &grads, lr_f32);

            // Update all residual blocks
            let mut new_stages = Vec::new();
            for stage in std::mem::take(&mut model.stages) {
                let mut new_blocks = Vec::new();
                for block in stage {
                    let new_conv1 = sgd_update_conv2d(block.conv1, &grads, lr_f32);
                    let new_bn1 = sgd_update_batch_norm(block.bn1, &grads, lr_f32);
                    let new_conv2 = sgd_update_conv2d(block.conv2, &grads, lr_f32);
                    let new_bn2 = sgd_update_batch_norm(block.bn2, &grads, lr_f32);

                    let new_projection = block.projection.map(|(proj_conv, proj_bn)| {
                        let new_proj_conv = sgd_update_conv2d(proj_conv, &grads, lr_f32);
                        let new_proj_bn = sgd_update_batch_norm(proj_bn, &grads, lr_f32);
                        (new_proj_conv, new_proj_bn)
                    });

                    new_blocks.push(ResidualBlock {
                        conv1: new_conv1,
                        bn1: new_bn1,
                        conv2: new_conv2,
                        bn2: new_bn2,
                        projection: new_projection,
                        stride: block.stride,
                    });
                }
                new_stages.push(new_blocks);
            }
            model.stages = new_stages;

            // Update output layer
            let old_out = std::mem::replace(
                &mut model.output_layer,
                burn::nn::LinearConfig::new(1, 1).init(device),
            );
            model.output_layer = sgd_update_linear(old_out, &grads, lr_f32);

            epoch_loss += loss_val;
            n_batches += 1;
            offset = end;
        }

        epoch_loss /= n_batches as f64;
        let train_acc = epoch_correct as f64 / epoch_total as f64;

        let mut epoch_metrics = HashMap::new();
        epoch_metrics.insert("train_loss".into(), epoch_loss);
        epoch_metrics.insert("accuracy".into(), train_acc);

        if !val_images.is_empty() {
            let val_batch = val_batcher.batch::<CpuBackend>(val_images, val_labels, device, false);
            let val_logits = model.forward(val_batch.images);
            let val_loss = cnn_cross_entropy(val_logits.clone(), val_batch.targets_onehot.clone());
            let vl: f64 = val_loss.into_data().to_vec::<f32>().unwrap()[0] as f64;
            let val_pred = val_logits.into_data().to_vec::<f32>().unwrap();
            let val_tgt = val_batch
                .targets_onehot
                .into_data()
                .to_vec::<f32>()
                .unwrap();
            let val_acc = metrics::accuracy(&val_pred, &val_tgt, val_images.len(), n_classes);
            epoch_metrics.insert("val_loss".into(), vl);
            epoch_metrics.insert("val_accuracy".into(), val_acc);
        }

        logger.log_epoch(epoch, &epoch_metrics);

        if let Some(ref es_config) = dl_config.early_stopping {
            let monitor_val = epoch_metrics
                .get(&es_config.monitor_metric)
                .copied()
                .unwrap_or(epoch_loss);
            if monitor_val < best_val_loss - es_config.min_delta {
                best_val_loss = monitor_val;
                epochs_no_improve = 0;
            } else {
                epochs_no_improve += 1;
                if epochs_no_improve >= es_config.patience {
                    epochs_completed = epoch + 1;
                    final_metrics = epoch_metrics;
                    break;
                }
            }
        }

        epochs_completed = epoch + 1;
        final_metrics = epoch_metrics;
    }

    Ok((epochs_completed, final_metrics))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::traits::Trainable;

    #[test]
    fn test_cnn_kind_hyperparameter_schema() {
        let kind = CnnKind::simple();
        let schema = kind.hyperparameter_schema();
        assert!(schema.parameters.len() >= 5);

        let names: Vec<&str> = schema.parameters.iter().map(|p| p.name.as_str()).collect();
        assert!(names.contains(&"learning_rate"));
        assert!(names.contains(&"optimizer"));
        assert!(names.contains(&"batch_size"));
        assert!(names.contains(&"epochs"));
        assert!(names.contains(&"augmentation"));
    }

    #[test]
    fn test_cnn_kind_data_requirements() {
        let kind = CnnKind::simple();
        let reqs = kind.data_requirements();
        assert_eq!(reqs.min_samples, 100);
        assert!(reqs.input_types.contains(&"image".to_string()));
        assert_eq!(reqs.target_type, Some("categorical".into()));
        assert!(!reqs.supports_missing);
    }
}
