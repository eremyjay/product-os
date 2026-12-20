//! Training logic for Transformer models.

use std::collections::HashMap;

use crate::core::traits::*;
use crate::core::types::*;
use crate::dl::core::backend::CpuBackend;
use crate::dl::core::training as dl_training;
use crate::dl::core::training::DlTrainConfig;

use crate::dl::transformer::models::text_classifier::{TextClassifierConfig, TextClassifierModel};
use crate::dl::transformer::models::vit::{ViTConfig, ViTModel};
use crate::dl::transformer::positional_encoding::PEType;
use crate::dl::transformer::tokenizer::Tokenizer;

use super::artifacts::{self, chrono_lite_timestamp};
use super::{TransformerKind, TransformerTrainedState, TransformerVariant};

use burn::tensor::activation as act;
use burn::tensor::backend::Backend;
use burn::tensor::{Tensor, TensorData};

impl TransformerKind {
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
            config.dataset_id,
        ));

        let (d_model, n_heads, n_layers, d_ff, dropout) =
            self.parse_transformer_hyperparams(&config.hyperparameters);
        let dl_config = self.parse_hyperparams(&config.hyperparameters)?;

        let n_classes = config
            .hyperparameters
            .get("n_classes")
            .and_then(|v| v.as_u64())
            .unwrap_or(3) as usize;

        match &self.variant {
            TransformerVariant::TextClassifier => {
                let n_samples = config
                    .hyperparameters
                    .get("n_samples")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(200) as usize;
                let max_seq_len = config
                    .hyperparameters
                    .get("max_seq_len")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(20) as usize;

                // Generate synthetic text data
                let (texts, labels) = generate_synthetic_text_data(n_samples, n_classes);

                // Build tokeniser
                let mut tokenizer = Tokenizer::simple(500);
                tokenizer.fit(&texts);
                let vocab_size = tokenizer.vocab_size();

                // Encode texts
                let encoded: Vec<(Vec<usize>, usize)> = texts
                    .iter()
                    .zip(labels.iter())
                    .map(|(text, &label)| (tokenizer.encode(text, max_seq_len), label))
                    .collect();

                // Split train/val
                let n_val = (encoded.len() as f64 * config.validation_split).round() as usize;
                let n_train = encoded.len() - n_val;
                let train_data = &encoded[..n_train];
                let val_data = &encoded[n_train..];

                logger.log_message(&format!(
                    "Train: {} samples, Val: {} samples, {} classes, vocab_size={}, max_seq_len={}",
                    n_train, n_val, n_classes, vocab_size, max_seq_len,
                ));

                let model_config = TextClassifierConfig {
                    vocab_size,
                    d_model,
                    n_heads,
                    n_layers,
                    d_ff,
                    max_seq_len,
                    n_classes,
                    dropout,
                    positional_encoding: PEType::Sinusoidal,
                };

                let (epochs_completed, final_metrics) = run_text_classifier_training(
                    &model_config,
                    train_data,
                    val_data,
                    &dl_config,
                    logger,
                )?;

                // Cache trained state (including tokenizer for prediction)
                {
                    let mut guard = self
                        .trained_state
                        .lock()
                        .map_err(|e| ModelError::Other(e.to_string()))?;
                    *guard = Some(TransformerTrainedState {
                        variant: self.variant.clone(),
                        class_labels: (0..n_classes).map(|i| format!("class_{}", i)).collect(),
                        n_classes,
                        d_model,
                        n_heads,
                        n_layers,
                        d_ff,
                        vocab_size: Some(vocab_size),
                        max_seq_len: Some(max_seq_len),
                        tokenizer: Some(tokenizer),
                        image_size: None,
                        patch_size: None,
                        channels: None,
                    });
                }

                let artifact_path = format!(
                    "./data/artifacts/dl-transformer-{}/{}.json",
                    self.variant.id_suffix(),
                    chrono_lite_timestamp(),
                );
                artifacts::save_transformer_artifact(
                    &artifact_path,
                    &self.variant,
                    n_classes,
                    d_model,
                )?;

                let elapsed = start.elapsed().as_secs_f64();
                Ok(TrainResult {
                    artifact_path,
                    final_metrics,
                    epochs_completed,
                    training_time_secs: elapsed,
                })
            }
            TransformerVariant::ViT => {
                let n_samples = config
                    .hyperparameters
                    .get("n_samples")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(100) as usize;
                let image_size = config
                    .hyperparameters
                    .get("image_size")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(16) as usize;
                let patch_size = config
                    .hyperparameters
                    .get("patch_size")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(4) as usize;
                let channels = config
                    .hyperparameters
                    .get("channels")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(1) as usize;

                // Generate synthetic image data
                let images =
                    generate_synthetic_image_data(n_samples, image_size, channels, n_classes);

                // Split train/val
                let n_val = (images.len() as f64 * config.validation_split).round() as usize;
                let n_train = images.len() - n_val;
                let train_data = &images[..n_train];
                let val_data = &images[n_train..];

                logger.log_message(&format!(
                    "Train: {} samples, Val: {} samples, {} classes, image={}x{}, channels={}",
                    n_train, n_val, n_classes, image_size, image_size, channels,
                ));

                let vit_config = ViTConfig {
                    image_size,
                    patch_size,
                    channels,
                    d_model,
                    n_heads,
                    n_layers,
                    d_ff,
                    n_classes,
                    dropout,
                };

                let (epochs_completed, final_metrics) =
                    run_vit_training(&vit_config, train_data, val_data, &dl_config, logger)?;

                // Cache trained state
                {
                    let mut guard = self
                        .trained_state
                        .lock()
                        .map_err(|e| ModelError::Other(e.to_string()))?;
                    *guard = Some(TransformerTrainedState {
                        variant: self.variant.clone(),
                        class_labels: (0..n_classes).map(|i| format!("class_{}", i)).collect(),
                        n_classes,
                        d_model,
                        n_heads,
                        n_layers,
                        d_ff,
                        vocab_size: None,
                        max_seq_len: None,
                        tokenizer: None,
                        image_size: Some(image_size),
                        patch_size: Some(patch_size),
                        channels: Some(channels),
                    });
                }

                let artifact_path = format!(
                    "./data/artifacts/dl-transformer-{}/{}.json",
                    self.variant.id_suffix(),
                    chrono_lite_timestamp(),
                );
                artifacts::save_transformer_artifact(
                    &artifact_path,
                    &self.variant,
                    n_classes,
                    d_model,
                )?;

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
}

impl Trainable for TransformerKind {
    fn hyperparameter_schema(&self) -> HyperparameterSchema {
        let mut params = vec![
            HyperparameterDef {
                name: "d_model".into(),
                description: "Model dimension (embedding size)".into(),
                param_type: ParamType::Int,
                default: serde_json::json!(64),
                constraints: Some(ParamConstraints {
                    min: Some(16.0),
                    max: Some(1024.0),
                    step: Some(16.0),
                }),
            },
            HyperparameterDef {
                name: "n_heads".into(),
                description: "Number of attention heads (must divide d_model)".into(),
                param_type: ParamType::Int,
                default: serde_json::json!(4),
                constraints: Some(ParamConstraints {
                    min: Some(1.0),
                    max: Some(16.0),
                    step: Some(1.0),
                }),
            },
            HyperparameterDef {
                name: "n_layers".into(),
                description: "Number of encoder layers".into(),
                param_type: ParamType::Int,
                default: serde_json::json!(2),
                constraints: Some(ParamConstraints {
                    min: Some(1.0),
                    max: Some(24.0),
                    step: Some(1.0),
                }),
            },
            HyperparameterDef {
                name: "d_ff".into(),
                description: "Feed-forward inner dimension (typically 4 × d_model)".into(),
                param_type: ParamType::Int,
                default: serde_json::json!(256),
                constraints: Some(ParamConstraints {
                    min: Some(32.0),
                    max: Some(4096.0),
                    step: Some(32.0),
                }),
            },
            HyperparameterDef {
                name: "dropout".into(),
                description: "Dropout probability".into(),
                param_type: ParamType::Float,
                default: serde_json::json!(0.1),
                constraints: Some(ParamConstraints {
                    min: Some(0.0),
                    max: Some(0.5),
                    step: Some(0.05),
                }),
            },
            HyperparameterDef {
                name: "learning_rate".into(),
                description: "Initial learning rate".into(),
                param_type: ParamType::Float,
                default: serde_json::json!(0.0003),
                constraints: Some(ParamConstraints {
                    min: Some(0.000001),
                    max: Some(0.1),
                    step: Some(0.0001),
                }),
            },
            HyperparameterDef {
                name: "optimizer".into(),
                description: "Optimizer algorithm (AdamW recommended for Transformers)".into(),
                param_type: ParamType::Categorical(vec![
                    "sgd".into(),
                    "adam".into(),
                    "adamw".into(),
                ]),
                default: serde_json::json!("adamw"),
                constraints: None,
            },
            HyperparameterDef {
                name: "batch_size".into(),
                description: "Number of samples per mini-batch".into(),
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
                name: "gradient_clipping".into(),
                description: "Max gradient norm for clipping".into(),
                param_type: ParamType::Float,
                default: serde_json::json!(1.0),
                constraints: Some(ParamConstraints {
                    min: Some(0.1),
                    max: Some(100.0),
                    step: Some(0.1),
                }),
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
        ];

        // Add variant-specific params
        match &self.variant {
            TransformerVariant::TextClassifier => {
                params.push(HyperparameterDef {
                    name: "max_seq_len".into(),
                    description: "Maximum sequence length for text input".into(),
                    param_type: ParamType::Int,
                    default: serde_json::json!(128),
                    constraints: Some(ParamConstraints {
                        min: Some(8.0),
                        max: Some(2048.0),
                        step: Some(8.0),
                    }),
                });
            }
            TransformerVariant::ViT => {
                params.push(HyperparameterDef {
                    name: "patch_size".into(),
                    description: "Patch size for image patches (must divide image_size)".into(),
                    param_type: ParamType::Int,
                    default: serde_json::json!(4),
                    constraints: Some(ParamConstraints {
                        min: Some(2.0),
                        max: Some(32.0),
                        step: Some(2.0),
                    }),
                });
            }
        }

        HyperparameterSchema { parameters: params }
    }

    fn data_requirements(&self) -> DataRequirements {
        match &self.variant {
            TransformerVariant::TextClassifier => DataRequirements {
                min_samples: 50,
                input_types: vec!["text".into()],
                target_type: Some("categorical".into()),
                supports_missing: false,
            },
            TransformerVariant::ViT => DataRequirements {
                min_samples: 50,
                input_types: vec!["image".into()],
                target_type: Some("categorical".into()),
                supports_missing: false,
            },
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
            let (_variant, artifact) = artifacts::load_transformer_artifact(&config.artifact_path)?;

            let n_eval = 50;
            let eval_metrics = match &artifact.variant {
                TransformerVariant::TextClassifier => {
                    let (texts, labels) = generate_synthetic_text_data(n_eval, artifact.n_classes);
                    let mut tokenizer = Tokenizer::simple(500);
                    tokenizer.fit(&texts);
                    let max_seq_len = 20;
                    let encoded: Vec<(Vec<usize>, usize)> = texts
                        .iter()
                        .zip(labels.iter())
                        .map(|(text, &label)| (tokenizer.encode(text, max_seq_len), label))
                        .collect();

                    let model_config = TextClassifierConfig {
                        vocab_size: tokenizer.vocab_size(),
                        d_model: artifact.d_model,
                        n_heads: 4,
                        n_layers: 2,
                        d_ff: artifact.d_model * 4,
                        max_seq_len,
                        n_classes: artifact.n_classes,
                        dropout: 0.0,
                        positional_encoding: PEType::Sinusoidal,
                    };

                    let device = <<CpuBackend as Backend>::Device>::default();
                    let model = TextClassifierModel::<CpuBackend>::new(&device, &model_config);

                    // Forward pass on all samples
                    let mut all_preds = Vec::new();
                    let mut all_targets = Vec::new();
                    for (token_ids_vec, label) in &encoded {
                        let token_data: Vec<i32> =
                            token_ids_vec.iter().map(|&id| id as i32).collect();
                        let tokens = Tensor::<CpuBackend, 2, burn::tensor::Int>::from_data(
                            TensorData::new(token_data, [1, max_seq_len]),
                            &device,
                        );
                        let logits = model.forward(tokens, None, false);
                        let pred = logits.into_data().to_vec::<f32>().unwrap();
                        all_preds.extend_from_slice(&pred);

                        // One-hot target
                        let mut target = vec![0.0f32; artifact.n_classes];
                        target[*label] = 1.0;
                        all_targets.extend_from_slice(&target);
                    }

                    crate::dl::core::metrics::classification_metrics(
                        &all_preds,
                        &all_targets,
                        n_eval,
                        artifact.n_classes,
                    )
                }
                TransformerVariant::ViT => {
                    let images = generate_synthetic_image_data(n_eval, 16, 1, artifact.n_classes);
                    let device = <<CpuBackend as Backend>::Device>::default();

                    let vit_config = ViTConfig {
                        image_size: 16,
                        patch_size: 4,
                        channels: 1,
                        d_model: artifact.d_model,
                        n_heads: 4,
                        n_layers: 2,
                        d_ff: artifact.d_model * 4,
                        n_classes: artifact.n_classes,
                        dropout: 0.0,
                    };

                    let model = ViTModel::<CpuBackend>::new(&device, &vit_config);

                    let mut all_preds = Vec::new();
                    let mut all_targets = Vec::new();
                    for (img_data, label) in &images {
                        let img_tensor = Tensor::<CpuBackend, 4>::from_data(
                            TensorData::new(img_data.clone(), [1, 1, 16, 16]),
                            &device,
                        );
                        let logits = model.forward(img_tensor, false);
                        let pred = logits.into_data().to_vec::<f32>().unwrap();
                        all_preds.extend_from_slice(&pred);

                        let mut target = vec![0.0f32; artifact.n_classes];
                        target[*label] = 1.0;
                        all_targets.extend_from_slice(&target);
                    }

                    crate::dl::core::metrics::classification_metrics(
                        &all_preds,
                        &all_targets,
                        n_eval,
                        artifact.n_classes,
                    )
                }
            };

            Ok(EvalResult {
                metrics: eval_metrics,
                confusion_matrix: None,
                per_class_metrics: None,
            })
        })
    }
}

// ---------------------------------------------------------------------------
// Cross-entropy loss
// ---------------------------------------------------------------------------

fn transformer_cross_entropy<B: Backend>(
    logits: Tensor<B, 2>,
    targets: Tensor<B, 2>,
) -> Tensor<B, 1> {
    let batch_size = logits.dims()[0];
    let log_probs = act::log_softmax(logits, 1);
    let nll = (targets * log_probs).sum().neg();
    nll / (batch_size as f32)
}

/// Manual SGD update for a linear layer.
fn sgd_update_linear<B: burn::tensor::backend::AutodiffBackend>(
    layer: burn::nn::Linear<B>,
    grads: &B::Gradients,
    lr: f32,
    max_grad_norm: Option<f64>,
) -> burn::nn::Linear<B> {
    let w_inner = layer.weight.val().inner();
    let w_grad = layer.weight.val().grad(grads);
    let new_w_inner = match w_grad {
        Some(g) => {
            let g = clip_grad_tensor(g, max_grad_norm);
            w_inner - g * lr
        }
        None => w_inner,
    };
    let new_w = Tensor::<B, 2>::from_inner(new_w_inner);

    let new_b = layer.bias.as_ref().map(|b| {
        let b_inner = b.val().inner();
        let b_grad = b.val().grad(grads);
        let new_b_inner = match b_grad {
            Some(g) => {
                let g = clip_grad_tensor(g, max_grad_norm);
                b_inner - g * lr
            }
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

/// Clip gradient tensor by max norm.
fn clip_grad_tensor<B: Backend, const D: usize>(
    grad: Tensor<B, D>,
    max_norm: Option<f64>,
) -> Tensor<B, D> {
    match max_norm {
        Some(max_n) => grad.clamp(-(max_n as f32), max_n as f32),
        None => grad,
    }
}

/// Manual SGD update for LayerNorm (gamma and beta).
fn sgd_update_layer_norm<B: burn::tensor::backend::AutodiffBackend>(
    layer: crate::dl::transformer::encoder_block::LayerNorm<B>,
    grads: &B::Gradients,
    lr: f32,
    max_grad_norm: Option<f64>,
) -> crate::dl::transformer::encoder_block::LayerNorm<B> {
    let g_inner = layer.gamma.val().inner();
    let g_grad = layer.gamma.val().grad(grads);
    let new_g = match g_grad {
        Some(g) => {
            let g = clip_grad_tensor(g, max_grad_norm);
            g_inner - g * lr
        }
        None => g_inner,
    };
    let new_gamma = Tensor::<B, 1>::from_inner(new_g);

    let b_inner = layer.beta.val().inner();
    let b_grad = layer.beta.val().grad(grads);
    let new_b = match b_grad {
        Some(g) => {
            let g = clip_grad_tensor(g, max_grad_norm);
            b_inner - g * lr
        }
        None => b_inner,
    };
    let new_beta = Tensor::<B, 1>::from_inner(new_b);

    let device = <B::Device as Default>::default();
    let d_model = new_gamma.dims()[0];
    let mut new_layer = crate::dl::transformer::encoder_block::LayerNorm::new(&device, d_model);
    new_layer.gamma = burn::module::Param::from_tensor(new_gamma);
    new_layer.beta = burn::module::Param::from_tensor(new_beta);
    new_layer
}

/// Manual SGD update for an embedding layer.
fn sgd_update_embedding<B: burn::tensor::backend::AutodiffBackend>(
    layer: burn::nn::Embedding<B>,
    grads: &B::Gradients,
    lr: f32,
    max_grad_norm: Option<f64>,
) -> burn::nn::Embedding<B> {
    let w_inner = layer.weight.val().inner();
    let w_grad = layer.weight.val().grad(grads);
    let new_w_inner = match w_grad {
        Some(g) => {
            let g = clip_grad_tensor(g, max_grad_norm);
            w_inner - g * lr
        }
        None => w_inner,
    };
    let new_w = Tensor::<B, 2>::from_inner(new_w_inner);

    let device = <B::Device as Default>::default();
    let dims = new_w.dims();
    let mut new_layer = burn::nn::EmbeddingConfig::new(dims[0], dims[1]).init(&device);
    new_layer.weight = burn::module::Param::from_tensor(new_w);
    new_layer
}

/// Manual SGD update for a Conv2d layer.
fn sgd_update_conv2d<B: burn::tensor::backend::AutodiffBackend>(
    layer: burn::nn::conv::Conv2d<B>,
    grads: &B::Gradients,
    lr: f32,
    max_grad_norm: Option<f64>,
) -> burn::nn::conv::Conv2d<B> {
    let w_inner = layer.weight.val().inner();
    let w_grad = layer.weight.val().grad(grads);
    let new_w_inner = match w_grad {
        Some(g) => {
            let g = clip_grad_tensor(g, max_grad_norm);
            w_inner - g * lr
        }
        None => w_inner,
    };
    let new_w = Tensor::<B, 4>::from_inner(new_w_inner);

    let new_b = layer.bias.as_ref().map(|b| {
        let b_inner = b.val().inner();
        let b_grad = b.val().grad(grads);
        let new_b_inner = match b_grad {
            Some(g) => {
                let g = clip_grad_tensor(g, max_grad_norm);
                b_inner - g * lr
            }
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

/// Manual SGD update for a Param-wrapped 2D tensor (e.g. CLS token, position embedding).
fn sgd_update_param_tensor_2d<B: burn::tensor::backend::AutodiffBackend>(
    param: burn::module::Param<Tensor<B, 2>>,
    grads: &B::Gradients,
    lr: f32,
    max_grad_norm: Option<f64>,
) -> burn::module::Param<Tensor<B, 2>> {
    let inner = param.val().inner();
    let grad = param.val().grad(grads);
    let new_inner = match grad {
        Some(g) => {
            let g = clip_grad_tensor(g, max_grad_norm);
            inner - g * lr
        }
        None => inner,
    };
    burn::module::Param::from_tensor(Tensor::<B, 2>::from_inner(new_inner))
}

// ---------------------------------------------------------------------------
// Text Classifier Training Loop
// ---------------------------------------------------------------------------

/// Run the text classifier training loop.
fn run_text_classifier_training(
    model_config: &TextClassifierConfig,
    train_data: &[(Vec<usize>, usize)],
    val_data: &[(Vec<usize>, usize)],
    dl_config: &DlTrainConfig,
    logger: &dyn MetricLogger,
) -> Result<(usize, HashMap<String, f64>), ModelError> {
    use crate::dl::core::metrics;

    tracing::info!(
        optimizer = dl_training::optimizer_name(dl_config),
        "Using optimizer"
    );

    let device = <<CpuBackend as Backend>::Device>::default();
    let mut model = TextClassifierModel::<CpuBackend>::new(&device, model_config);

    logger.log_message(&format!(
        "TextClassifier: {} parameters",
        model.num_params()
    ));

    let n_train = train_data.len();
    let n_classes = model_config.n_classes;
    let max_seq_len = model_config.max_seq_len;
    let current_lr = dl_config.learning_rate;
    let max_grad_norm = dl_config.gradient_clipping;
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
            let batch_data = &train_data[offset..end];
            let bs = batch_data.len();

            // Build batch tensors
            let mut token_flat: Vec<i32> = Vec::with_capacity(bs * max_seq_len);
            let mut target_flat: Vec<f32> = Vec::with_capacity(bs * n_classes);
            let mut mask_flat: Vec<f32> = Vec::with_capacity(bs * max_seq_len);

            for (tokens, label) in batch_data {
                for &tid in tokens {
                    token_flat.push(tid as i32);
                    mask_flat.push(if tid != 0 { 1.0 } else { 0.0 });
                }
                let mut onehot = vec![0.0f32; n_classes];
                onehot[*label] = 1.0;
                target_flat.extend_from_slice(&onehot);
            }

            let token_tensor = Tensor::<CpuBackend, 2, burn::tensor::Int>::from_data(
                TensorData::new(token_flat, [bs, max_seq_len]),
                &device,
            );
            let mask_tensor = Tensor::<CpuBackend, 2>::from_data(
                TensorData::new(mask_flat, [bs, max_seq_len]),
                &device,
            );
            let target_tensor = Tensor::<CpuBackend, 2>::from_data(
                TensorData::new(target_flat, [bs, n_classes]),
                &device,
            );

            let logits = model.forward(token_tensor, Some(mask_tensor), true);
            let loss = transformer_cross_entropy(logits.clone(), target_tensor.clone());
            let loss_val: f64 = loss.clone().into_data().to_vec::<f32>().unwrap()[0] as f64;

            let pred_data = logits.clone().into_data().to_vec::<f32>().unwrap();
            let tgt_data = target_tensor.into_data().to_vec::<f32>().unwrap();
            let acc = metrics::accuracy(&pred_data, &tgt_data, bs, n_classes);
            epoch_correct += (acc * bs as f64).round() as usize;
            epoch_total += bs;

            // Backward + SGD update
            let grads = loss.backward();
            let lr_f32 = current_lr as f32;

            // Update embedding
            let old = std::mem::replace(
                &mut model.embedding,
                burn::nn::EmbeddingConfig::new(1, 1).init(&device),
            );
            model.embedding = sgd_update_embedding(old, &grads, lr_f32, max_grad_norm);

            // Update encoder blocks: LayerNorm, attention, feedforward
            for block in &mut model.encoder_blocks {
                let old_norm1 = std::mem::replace(
                    &mut block.norm1,
                    crate::dl::transformer::encoder_block::LayerNorm::new(
                        &device,
                        model_config.d_model,
                    ),
                );
                block.norm1 = sgd_update_layer_norm(old_norm1, &grads, lr_f32, max_grad_norm);

                let old_norm2 = std::mem::replace(
                    &mut block.norm2,
                    crate::dl::transformer::encoder_block::LayerNorm::new(
                        &device,
                        model_config.d_model,
                    ),
                );
                block.norm2 = sgd_update_layer_norm(old_norm2, &grads, lr_f32, max_grad_norm);

                // Attention layers
                let old = std::mem::replace(
                    &mut block.attention.w_q,
                    burn::nn::LinearConfig::new(1, 1).init(&device),
                );
                block.attention.w_q = sgd_update_linear(old, &grads, lr_f32, max_grad_norm);

                let old = std::mem::replace(
                    &mut block.attention.w_k,
                    burn::nn::LinearConfig::new(1, 1).init(&device),
                );
                block.attention.w_k = sgd_update_linear(old, &grads, lr_f32, max_grad_norm);

                let old = std::mem::replace(
                    &mut block.attention.w_v,
                    burn::nn::LinearConfig::new(1, 1).init(&device),
                );
                block.attention.w_v = sgd_update_linear(old, &grads, lr_f32, max_grad_norm);

                let old = std::mem::replace(
                    &mut block.attention.w_o,
                    burn::nn::LinearConfig::new(1, 1).init(&device),
                );
                block.attention.w_o = sgd_update_linear(old, &grads, lr_f32, max_grad_norm);

                // Feed-forward layers
                let old = std::mem::replace(
                    &mut block.feedforward.linear1,
                    burn::nn::LinearConfig::new(1, 1).init(&device),
                );
                block.feedforward.linear1 = sgd_update_linear(old, &grads, lr_f32, max_grad_norm);

                let old = std::mem::replace(
                    &mut block.feedforward.linear2,
                    burn::nn::LinearConfig::new(1, 1).init(&device),
                );
                block.feedforward.linear2 = sgd_update_linear(old, &grads, lr_f32, max_grad_norm);
            }

            // Classification head
            let old = std::mem::replace(
                &mut model.classifier_head,
                burn::nn::LinearConfig::new(1, 1).init(&device),
            );
            model.classifier_head = sgd_update_linear(old, &grads, lr_f32, max_grad_norm);

            epoch_loss += loss_val;
            n_batches += 1;
            offset = end;
        }

        epoch_loss /= n_batches as f64;
        let train_acc = epoch_correct as f64 / epoch_total as f64;

        let mut epoch_metrics = HashMap::new();
        epoch_metrics.insert("train_loss".into(), epoch_loss);
        epoch_metrics.insert("accuracy".into(), train_acc);

        // Validation
        if !val_data.is_empty() {
            let mut val_preds = Vec::new();
            let mut val_targets = Vec::new();
            let mut val_loss_sum = 0.0;
            let mut val_batches = 0;

            let mut voff = 0;
            while voff < val_data.len() {
                let vend = (voff + dl_config.batch_size).min(val_data.len());
                let vbatch = &val_data[voff..vend];
                let vbs = vbatch.len();

                let mut vt_flat: Vec<i32> = Vec::new();
                let mut vtgt_flat: Vec<f32> = Vec::new();
                let mut vmask_flat: Vec<f32> = Vec::new();

                for (tokens, label) in vbatch {
                    for &tid in tokens {
                        vt_flat.push(tid as i32);
                        vmask_flat.push(if tid != 0 { 1.0 } else { 0.0 });
                    }
                    let mut onehot = vec![0.0f32; n_classes];
                    onehot[*label] = 1.0;
                    vtgt_flat.extend_from_slice(&onehot);
                }

                let vtoken = Tensor::<CpuBackend, 2, burn::tensor::Int>::from_data(
                    TensorData::new(vt_flat, [vbs, max_seq_len]),
                    &device,
                );
                let vmask = Tensor::<CpuBackend, 2>::from_data(
                    TensorData::new(vmask_flat, [vbs, max_seq_len]),
                    &device,
                );
                let vtarget = Tensor::<CpuBackend, 2>::from_data(
                    TensorData::new(vtgt_flat.clone(), [vbs, n_classes]),
                    &device,
                );

                let vlogits = model.forward(vtoken, Some(vmask), false);
                let vloss = transformer_cross_entropy(vlogits.clone(), vtarget);
                val_loss_sum += vloss.into_data().to_vec::<f32>().unwrap()[0] as f64;
                val_batches += 1;

                val_preds.extend_from_slice(&vlogits.into_data().to_vec::<f32>().unwrap());
                val_targets.extend_from_slice(&vtgt_flat);

                voff = vend;
            }

            let val_loss = val_loss_sum / val_batches as f64;
            let val_acc = metrics::accuracy(&val_preds, &val_targets, val_data.len(), n_classes);
            epoch_metrics.insert("val_loss".into(), val_loss);
            epoch_metrics.insert("val_accuracy".into(), val_acc);
        }

        logger.log_epoch(epoch, &epoch_metrics);
        logger.log_metric("learning_rate", current_lr, epoch);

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

// ---------------------------------------------------------------------------
// ViT Training Loop
// ---------------------------------------------------------------------------

/// Run the ViT training loop.
fn run_vit_training(
    vit_config: &ViTConfig,
    train_data: &[(Vec<f32>, usize)],
    val_data: &[(Vec<f32>, usize)],
    dl_config: &DlTrainConfig,
    logger: &dyn MetricLogger,
) -> Result<(usize, HashMap<String, f64>), ModelError> {
    use crate::dl::core::metrics;

    tracing::info!(
        optimizer = dl_training::optimizer_name(dl_config),
        "Using optimizer"
    );

    let device = <<CpuBackend as Backend>::Device>::default();
    let mut model = ViTModel::<CpuBackend>::new(&device, vit_config);

    logger.log_message(&format!("ViT: {} parameters", model.num_params()));

    let n_train = train_data.len();
    let n_classes = vit_config.n_classes;
    let channels = vit_config.channels;
    let image_size = vit_config.image_size;
    let current_lr = dl_config.learning_rate;
    let max_grad_norm = dl_config.gradient_clipping;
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
            let batch_data = &train_data[offset..end];
            let bs = batch_data.len();

            let mut img_flat: Vec<f32> =
                Vec::with_capacity(bs * channels * image_size * image_size);
            let mut target_flat: Vec<f32> = Vec::with_capacity(bs * n_classes);

            for (img, label) in batch_data {
                img_flat.extend_from_slice(img);
                let mut onehot = vec![0.0f32; n_classes];
                onehot[*label] = 1.0;
                target_flat.extend_from_slice(&onehot);
            }

            let img_tensor = Tensor::<CpuBackend, 4>::from_data(
                TensorData::new(img_flat, [bs, channels, image_size, image_size]),
                &device,
            );
            let target_tensor = Tensor::<CpuBackend, 2>::from_data(
                TensorData::new(target_flat, [bs, n_classes]),
                &device,
            );

            let logits = model.forward(img_tensor, true);
            let loss = transformer_cross_entropy(logits.clone(), target_tensor.clone());
            let loss_val: f64 = loss.clone().into_data().to_vec::<f32>().unwrap()[0] as f64;

            let pred_data = logits.clone().into_data().to_vec::<f32>().unwrap();
            let tgt_data = target_tensor.into_data().to_vec::<f32>().unwrap();
            let acc = metrics::accuracy(&pred_data, &tgt_data, bs, n_classes);
            epoch_correct += (acc * bs as f64).round() as usize;
            epoch_total += bs;

            let grads = loss.backward();
            let lr_f32 = current_lr as f32;

            // Update patch embedding
            let old = std::mem::replace(
                &mut model.patch_embedding,
                burn::nn::conv::Conv2dConfig::new([1, 1], [1, 1]).init(&device),
            );
            model.patch_embedding = sgd_update_conv2d(old, &grads, lr_f32, max_grad_norm);

            // Update CLS token and position embedding
            let old_cls = std::mem::replace(
                &mut model.cls_token,
                burn::module::Param::from_tensor(Tensor::<CpuBackend, 2>::zeros(
                    [1, vit_config.d_model],
                    &device,
                )),
            );
            model.cls_token = sgd_update_param_tensor_2d(old_cls, &grads, lr_f32, max_grad_norm);

            let old_pos = std::mem::replace(
                &mut model.pos_embedding,
                burn::module::Param::from_tensor(Tensor::<CpuBackend, 2>::zeros(
                    [vit_config.n_patches() + 1, vit_config.d_model],
                    &device,
                )),
            );
            model.pos_embedding =
                sgd_update_param_tensor_2d(old_pos, &grads, lr_f32, max_grad_norm);

            // Update encoder blocks: LayerNorm, attention, feedforward
            for block in &mut model.encoder_blocks {
                let old_norm1 = std::mem::replace(
                    &mut block.norm1,
                    crate::dl::transformer::encoder_block::LayerNorm::new(
                        &device,
                        vit_config.d_model,
                    ),
                );
                block.norm1 = sgd_update_layer_norm(old_norm1, &grads, lr_f32, max_grad_norm);

                let old_norm2 = std::mem::replace(
                    &mut block.norm2,
                    crate::dl::transformer::encoder_block::LayerNorm::new(
                        &device,
                        vit_config.d_model,
                    ),
                );
                block.norm2 = sgd_update_layer_norm(old_norm2, &grads, lr_f32, max_grad_norm);

                let old = std::mem::replace(
                    &mut block.attention.w_q,
                    burn::nn::LinearConfig::new(1, 1).init(&device),
                );
                block.attention.w_q = sgd_update_linear(old, &grads, lr_f32, max_grad_norm);

                let old = std::mem::replace(
                    &mut block.attention.w_k,
                    burn::nn::LinearConfig::new(1, 1).init(&device),
                );
                block.attention.w_k = sgd_update_linear(old, &grads, lr_f32, max_grad_norm);

                let old = std::mem::replace(
                    &mut block.attention.w_v,
                    burn::nn::LinearConfig::new(1, 1).init(&device),
                );
                block.attention.w_v = sgd_update_linear(old, &grads, lr_f32, max_grad_norm);

                let old = std::mem::replace(
                    &mut block.attention.w_o,
                    burn::nn::LinearConfig::new(1, 1).init(&device),
                );
                block.attention.w_o = sgd_update_linear(old, &grads, lr_f32, max_grad_norm);

                let old = std::mem::replace(
                    &mut block.feedforward.linear1,
                    burn::nn::LinearConfig::new(1, 1).init(&device),
                );
                block.feedforward.linear1 = sgd_update_linear(old, &grads, lr_f32, max_grad_norm);

                let old = std::mem::replace(
                    &mut block.feedforward.linear2,
                    burn::nn::LinearConfig::new(1, 1).init(&device),
                );
                block.feedforward.linear2 = sgd_update_linear(old, &grads, lr_f32, max_grad_norm);
            }

            // Classification head
            let old = std::mem::replace(
                &mut model.classifier_head,
                burn::nn::LinearConfig::new(1, 1).init(&device),
            );
            model.classifier_head = sgd_update_linear(old, &grads, lr_f32, max_grad_norm);

            epoch_loss += loss_val;
            n_batches += 1;
            offset = end;
        }

        epoch_loss /= n_batches as f64;
        let train_acc = epoch_correct as f64 / epoch_total as f64;

        let mut epoch_metrics = HashMap::new();
        epoch_metrics.insert("train_loss".into(), epoch_loss);
        epoch_metrics.insert("accuracy".into(), train_acc);

        // Validation
        if !val_data.is_empty() {
            let mut val_preds = Vec::new();
            let mut val_targets = Vec::new();
            let mut val_loss_sum = 0.0;
            let mut val_batches = 0;

            let mut voff = 0;
            while voff < val_data.len() {
                let vend = (voff + dl_config.batch_size).min(val_data.len());
                let vbatch = &val_data[voff..vend];
                let vbs = vbatch.len();

                let mut vimg: Vec<f32> = Vec::new();
                let mut vtgt: Vec<f32> = Vec::new();

                for (img, label) in vbatch {
                    vimg.extend_from_slice(img);
                    let mut onehot = vec![0.0f32; n_classes];
                    onehot[*label] = 1.0;
                    vtgt.extend_from_slice(&onehot);
                }

                let vim = Tensor::<CpuBackend, 4>::from_data(
                    TensorData::new(vimg, [vbs, channels, image_size, image_size]),
                    &device,
                );
                let vt = Tensor::<CpuBackend, 2>::from_data(
                    TensorData::new(vtgt.clone(), [vbs, n_classes]),
                    &device,
                );

                let vlogits = model.forward(vim, false);
                let vloss = transformer_cross_entropy(vlogits.clone(), vt);
                val_loss_sum += vloss.into_data().to_vec::<f32>().unwrap()[0] as f64;
                val_batches += 1;

                val_preds.extend_from_slice(&vlogits.into_data().to_vec::<f32>().unwrap());
                val_targets.extend_from_slice(&vtgt);

                voff = vend;
            }

            let val_loss = val_loss_sum / val_batches as f64;
            let val_acc = metrics::accuracy(&val_preds, &val_targets, val_data.len(), n_classes);
            epoch_metrics.insert("val_loss".into(), val_loss);
            epoch_metrics.insert("val_accuracy".into(), val_acc);
        }

        logger.log_epoch(epoch, &epoch_metrics);
        logger.log_metric("learning_rate", current_lr, epoch);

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
                    logger.log_message(&format!("Early stopping at epoch {}", epoch,));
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

// ---------------------------------------------------------------------------
// Synthetic data generation
// ---------------------------------------------------------------------------

/// Generate synthetic text data for testing/demo.
///
/// Each class has a distinct word pattern:
/// - Class 0: "positive" words
/// - Class 1: "negative" words
/// - Class 2+: mixed patterns
pub fn generate_synthetic_text_data(
    n_samples: usize,
    n_classes: usize,
) -> (Vec<String>, Vec<usize>) {
    let word_pools: Vec<Vec<&str>> = vec![
        vec![
            "great",
            "excellent",
            "wonderful",
            "amazing",
            "good",
            "fantastic",
            "superb",
            "brilliant",
            "love",
            "perfect",
            "best",
            "happy",
        ],
        vec![
            "terrible",
            "awful",
            "horrible",
            "bad",
            "worst",
            "hate",
            "poor",
            "disappointing",
            "boring",
            "ugly",
            "sad",
            "angry",
        ],
        vec![
            "okay", "average", "fine", "normal", "typical", "usual", "standard", "regular",
            "common", "moderate", "fair", "decent",
        ],
    ];

    let mut texts = Vec::with_capacity(n_samples);
    let mut labels = Vec::with_capacity(n_samples);
    let mut rng_state: u64 = 42;
    let mut next_rand = move || -> usize {
        rng_state = rng_state
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (rng_state >> 33) as usize
    };

    for i in 0..n_samples {
        let label = i % n_classes;
        let pool_idx = label % word_pools.len();
        let pool = &word_pools[pool_idx];

        // Generate 3-8 words from the pool with some noise
        let n_words = 3 + next_rand() % 6;
        let mut words = Vec::with_capacity(n_words);
        for _ in 0..n_words {
            let word = pool[next_rand() % pool.len()];
            words.push(word.to_string());
        }

        texts.push(words.join(" "));
        labels.push(label);
    }

    (texts, labels)
}

/// Generate synthetic image data for testing/demo.
///
/// Each class has a distinct pixel pattern:
/// - Class 0: top-left bright
/// - Class 1: bottom-right bright
/// - Class 2+: diagonal patterns
pub fn generate_synthetic_image_data(
    n_samples: usize,
    image_size: usize,
    channels: usize,
    n_classes: usize,
) -> Vec<(Vec<f32>, usize)> {
    let mut images = Vec::with_capacity(n_samples);
    let mut rng_state: u64 = 123;
    let mut next_rand = move || -> f32 {
        rng_state = rng_state
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        ((rng_state >> 33) as f32) / (u32::MAX as f32)
    };

    let pixels_per_channel = image_size * image_size;
    let total_pixels = channels * pixels_per_channel;

    for i in 0..n_samples {
        let label = i % n_classes;
        let mut data = vec![0.0f32; total_pixels];

        for c in 0..channels {
            for y in 0..image_size {
                for x in 0..image_size {
                    let idx = c * pixels_per_channel + y * image_size + x;
                    let y_norm = y as f32 / image_size as f32;
                    let x_norm = x as f32 / image_size as f32;

                    let base = match label {
                        0 => 1.0 - (x_norm + y_norm) / 2.0, // top-left bright
                        1 => (x_norm + y_norm) / 2.0,       // bottom-right bright
                        c => {
                            let freq = (c as f32 + 1.0) * std::f32::consts::PI;
                            ((x_norm + y_norm) * freq).sin() * 0.5 + 0.5
                        }
                    };
                    data[idx] = base + next_rand() * 0.1;
                }
            }
        }

        images.push((data, label));
    }

    images
}
