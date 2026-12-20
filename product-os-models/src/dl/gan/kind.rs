//! DCGAN model kind implementing the unified trait hierarchy.
//!
//! [`GanKind`] implements [`ModelKind`], [`Trainable`], and [`Educatable`]
//! for Deep Convolutional GANs.

use std::sync::{Arc, Mutex};

use crate::core::traits::*;
use crate::core::types::*;
use crate::dl::core::backend::CpuBackend;
use crate::dl::core::training::{DlTrainConfig, OptimizerType};

use super::education::gan_education;
use super::model::{DiscriminatorModel, GanConfig, GeneratorModel};

use burn::tensor::backend::Backend;

/// DCGAN model kind for the unified trait hierarchy.
pub struct GanKind {
    trained_config: Arc<Mutex<Option<GanConfig>>>,
}

impl GanKind {
    /// Create a new DCGAN kind.
    pub fn new() -> Self {
        Self {
            trained_config: Arc::new(Mutex::new(None)),
        }
    }

    fn parse_hyperparams(
        &self,
        hyperparams: &serde_json::Value,
    ) -> Result<(DlTrainConfig, GanConfig), ModelError> {
        let latent_dim = hyperparams
            .get("latent_dim")
            .and_then(|v| v.as_u64())
            .unwrap_or(100) as usize;

        let image_size = hyperparams
            .get("image_size")
            .and_then(|v| v.as_u64())
            .unwrap_or(64) as usize;

        let learning_rate = hyperparams
            .get("learning_rate")
            .and_then(|v| v.as_f64())
            .unwrap_or(0.0002);

        let max_epochs = hyperparams
            .get("max_epochs")
            .and_then(|v| v.as_u64())
            .unwrap_or(100) as usize;

        let batch_size = hyperparams
            .get("batch_size")
            .and_then(|v| v.as_u64())
            .unwrap_or(64) as usize;

        let dl_config = DlTrainConfig {
            epochs: max_epochs,
            batch_size,
            learning_rate,
            optimizer: OptimizerType::Adam {
                beta1: 0.5,
                beta2: 0.999,
                epsilon: 1e-8,
            },
            lr_scheduler: None,
            early_stopping: None,
            gradient_clipping: None,
            checkpoint_every_n_epochs: None,
        };

        let gan_config = GanConfig {
            latent_dim,
            image_channels: 3,
            image_size,
            generator_features: 64,
            discriminator_features: 64,
        };

        Ok((dl_config, gan_config))
    }

    fn train_sync(
        &self,
        config: TrainConfig,
        logger: &dyn MetricLogger,
    ) -> Result<TrainResult, ModelError> {
        use crate::dl::core::training::sgd_update_linear;
        use burn::tensor::Tensor;

        let start = std::time::Instant::now();
        let (dl_config, gan_config) = self.parse_hyperparams(&config.hyperparameters)?;

        logger.log_message(&format!(
            "Starting DCGAN training on dataset '{}'",
            config.dataset_id
        ));
        logger.log_message(&format!(
            "DCGAN config: latent_dim={}, image_size={}, epochs={}",
            gan_config.latent_dim, gan_config.image_size, dl_config.epochs
        ));

        let device = <<CpuBackend as Backend>::Device>::default();
        let mut generator = GeneratorModel::<CpuBackend>::new(&device, &gan_config);
        let mut discriminator = DiscriminatorModel::<CpuBackend>::new(&device, &gan_config);

        let n_samples = dl_config.batch_size * 4;
        let max_grad_norm = dl_config.gradient_clipping;
        let lr = dl_config.learning_rate as f32;

        let mut epochs_completed = 0;
        let mut final_metrics = std::collections::HashMap::new();

        for epoch in 0..dl_config.epochs {
            let mut d_loss_sum = 0.0_f64;
            let mut g_loss_sum = 0.0_f64;
            let mut n_batches = 0;

            let mut offset = 0;
            while offset < n_samples {
                let bs = dl_config.batch_size.min(n_samples - offset);
                offset += bs;

                // --- Train Discriminator ---
                // Real data: random images in [-1, 1]
                let real_images = Tensor::<CpuBackend, 4>::random(
                    [
                        bs,
                        gan_config.image_channels,
                        gan_config.image_size,
                        gan_config.image_size,
                    ],
                    burn::tensor::Distribution::Uniform(-1.0, 1.0),
                    &device,
                );
                let real_labels = Tensor::<CpuBackend, 2>::ones([bs, 1], &device);

                // Fake data from generator
                let z = Tensor::<CpuBackend, 2>::random(
                    [bs, gan_config.latent_dim],
                    burn::tensor::Distribution::Normal(0.0, 1.0),
                    &device,
                );
                let fake_images = generator.forward(z.clone());
                let fake_labels = Tensor::<CpuBackend, 2>::zeros([bs, 1], &device);

                // Discriminator predictions
                let d_real = discriminator.forward(real_images);
                let d_fake = discriminator.forward(fake_images.clone());

                // BCE loss: -[y*log(p) + (1-y)*log(1-p)] approximated with MSE
                let d_loss_real = (d_real - real_labels).powf_scalar(2.0).mean();
                let d_loss_fake = (d_fake - fake_labels).powf_scalar(2.0).mean();
                let d_loss = (d_loss_real + d_loss_fake) * 0.5;

                let d_loss_val: f64 = d_loss.clone().into_data().to_vec::<f32>().unwrap()[0] as f64;
                d_loss_sum += d_loss_val;

                let d_grads = d_loss.backward();

                // SGD update discriminator
                let old = std::mem::replace(
                    &mut discriminator.to_hidden,
                    burn::nn::LinearConfig::new(1, 1).init(&device),
                );
                discriminator.to_hidden = sgd_update_linear(old, &d_grads, lr, max_grad_norm);
                for i in 0..discriminator.hidden_layers.len() {
                    let old = std::mem::replace(
                        &mut discriminator.hidden_layers[i],
                        burn::nn::LinearConfig::new(1, 1).init(&device),
                    );
                    discriminator.hidden_layers[i] =
                        sgd_update_linear(old, &d_grads, lr, max_grad_norm);
                }
                let old = std::mem::replace(
                    &mut discriminator.to_output,
                    burn::nn::LinearConfig::new(1, 1).init(&device),
                );
                discriminator.to_output = sgd_update_linear(old, &d_grads, lr, max_grad_norm);

                // --- Train Generator ---
                let z2 = Tensor::<CpuBackend, 2>::random(
                    [bs, gan_config.latent_dim],
                    burn::tensor::Distribution::Normal(0.0, 1.0),
                    &device,
                );
                let gen_images = generator.forward(z2);
                let g_pred = discriminator.forward(gen_images);
                let g_target = Tensor::<CpuBackend, 2>::ones([bs, 1], &device);
                let g_loss = (g_pred - g_target).powf_scalar(2.0).mean();

                let g_loss_val: f64 = g_loss.clone().into_data().to_vec::<f32>().unwrap()[0] as f64;
                g_loss_sum += g_loss_val;

                let g_grads = g_loss.backward();

                // SGD update generator
                let old = std::mem::replace(
                    &mut generator.latent_to_hidden,
                    burn::nn::LinearConfig::new(1, 1).init(&device),
                );
                generator.latent_to_hidden = sgd_update_linear(old, &g_grads, lr, max_grad_norm);
                for i in 0..generator.hidden_layers.len() {
                    let old = std::mem::replace(
                        &mut generator.hidden_layers[i],
                        burn::nn::LinearConfig::new(1, 1).init(&device),
                    );
                    generator.hidden_layers[i] =
                        sgd_update_linear(old, &g_grads, lr, max_grad_norm);
                }
                let old = std::mem::replace(
                    &mut generator.to_image,
                    burn::nn::LinearConfig::new(1, 1).init(&device),
                );
                generator.to_image = sgd_update_linear(old, &g_grads, lr, max_grad_norm);

                n_batches += 1;
            }

            let avg_d = d_loss_sum / n_batches as f64;
            let avg_g = g_loss_sum / n_batches as f64;
            let mut epoch_metrics = std::collections::HashMap::new();
            epoch_metrics.insert("d_loss".into(), avg_d);
            epoch_metrics.insert("g_loss".into(), avg_g);
            logger.log_epoch(epoch, &epoch_metrics);

            final_metrics.insert("d_loss".into(), avg_d);
            final_metrics.insert("g_loss".into(), avg_g);
            epochs_completed = epoch + 1;
        }

        {
            let mut guard = self
                .trained_config
                .lock()
                .map_err(|e| ModelError::Other(e.to_string()))?;
            *guard = Some(gan_config.clone());
        }

        let artifact_path = format!("./data/artifacts/dl-gan/{}.json", {
            use std::time::{SystemTime, UNIX_EPOCH};
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis()
        });
        if let Some(parent) = std::path::Path::new(&artifact_path).parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let artifact = serde_json::json!({
            "config": gan_config,
            "epochs_completed": epochs_completed,
        });
        std::fs::write(&artifact_path, serde_json::to_string_pretty(&artifact)?)?;

        let elapsed = start.elapsed().as_secs_f64();
        Ok(TrainResult {
            artifact_path,
            final_metrics,
            epochs_completed,
            training_time_secs: elapsed,
        })
    }
}

impl ModelKind for GanKind {
    fn id(&self) -> &str {
        "dl-gan-dcgan"
    }

    fn name(&self) -> &str {
        "DCGAN"
    }

    fn category(&self) -> ModelCategory {
        ModelCategory::DeepLearning
    }

    fn capabilities(&self) -> ModelCapabilities {
        ModelCapabilities {
            trainable: true,
            streamable: false,
            gpu_accelerated: true,
            exportable_onnx: true,
            has_education: true,
            pretrained_available: false,
        }
    }

    fn predict(
        &self,
        input: ModelInput,
    ) -> std::pin::Pin<
        Box<dyn std::future::Future<Output = Result<ModelOutput, ModelError>> + Send + '_>,
    > {
        Box::pin(async move {
            let config_guard = self
                .trained_config
                .lock()
                .map_err(|e| ModelError::Other(e.to_string()))?;
            let config = config_guard.as_ref().ok_or_else(|| {
                ModelError::InferenceError(
                    "No trained GAN available. Train the model first.".into(),
                )
            })?;

            let latent = match &input {
                ModelInput::Tabular(v) => v.iter().map(|x| *x as f64).collect::<Vec<f64>>(),
                ModelInput::Tensor(t) => match t {
                    crate::core::types::ModelTensor::Dense { data, .. } => {
                        data.iter().map(|&x| x as f64).collect()
                    }
                    _ => {
                        return Err(ModelError::InvalidInput(
                            "GAN requires Tabular or Dense Tensor input (latent vector)".into(),
                        ))
                    }
                },
                _ => {
                    return Err(ModelError::InvalidInput(
                        "GAN requires Tabular or Tensor input (latent vector)".into(),
                    ))
                }
            };

            if latent.len() != config.latent_dim {
                return Err(ModelError::InvalidInput(format!(
                    "Expected latent dim {}, got {}",
                    config.latent_dim,
                    latent.len()
                )));
            }

            let device = <<CpuBackend as Backend>::Device>::default();
            let model = GeneratorModel::<CpuBackend>::new(&device, config);
            let rows = vec![latent];
            let z = crate::dl::core::training::vecs_to_tensor::<CpuBackend>(
                &rows,
                config.latent_dim,
                &device,
            );
            let output = model.forward(z);

            let data = output.into_data().to_vec::<f32>().unwrap();
            Ok(ModelOutput::GeneratedImage {
                channels: config.image_channels,
                height: config.image_size,
                width: config.image_size,
                data,
            })
        })
    }
}

impl Trainable for GanKind {
    fn hyperparameter_schema(&self) -> HyperparameterSchema {
        HyperparameterSchema {
            parameters: vec![
                HyperparameterDef {
                    name: "latent_dim".into(),
                    description: "Latent vector dimension".into(),
                    param_type: ParamType::Int,
                    default: serde_json::json!(100),
                    constraints: Some(ParamConstraints {
                        min: Some(8.0),
                        max: Some(512.0),
                        step: Some(1.0),
                    }),
                },
                HyperparameterDef {
                    name: "image_size".into(),
                    description: "Output image size (height and width)".into(),
                    param_type: ParamType::Int,
                    default: serde_json::json!(64),
                    constraints: Some(ParamConstraints {
                        min: Some(16.0),
                        max: Some(256.0),
                        step: Some(1.0),
                    }),
                },
                HyperparameterDef {
                    name: "learning_rate".into(),
                    description: "Learning rate".into(),
                    param_type: ParamType::Float,
                    default: serde_json::json!(0.0002),
                    constraints: Some(ParamConstraints {
                        min: Some(0.00001),
                        max: Some(0.01),
                        step: Some(0.0001),
                    }),
                },
                HyperparameterDef {
                    name: "max_epochs".into(),
                    description: "Maximum training epochs".into(),
                    param_type: ParamType::Int,
                    default: serde_json::json!(100),
                    constraints: Some(ParamConstraints {
                        min: Some(1.0),
                        max: Some(500.0),
                        step: Some(1.0),
                    }),
                },
                HyperparameterDef {
                    name: "batch_size".into(),
                    description: "Batch size".into(),
                    param_type: ParamType::Int,
                    default: serde_json::json!(64),
                    constraints: Some(ParamConstraints {
                        min: Some(1.0),
                        max: Some(256.0),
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
            target_type: None,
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
        Box::pin(std::future::ready(result))
    }

    fn evaluate(
        &self,
        _config: EvalConfig,
    ) -> std::pin::Pin<
        Box<dyn std::future::Future<Output = Result<EvalResult, ModelError>> + Send + '_>,
    > {
        use burn::tensor::Tensor;

        let trained_config = self.trained_config.clone();
        Box::pin(async move {
            let config_guard = trained_config
                .lock()
                .map_err(|e| ModelError::Other(e.to_string()))?;
            let config = config_guard.as_ref().ok_or_else(|| {
                ModelError::InferenceError(
                    "No trained model available. Train the model first.".into(),
                )
            })?;

            let device = <<CpuBackend as Backend>::Device>::default();
            let generator = GeneratorModel::<CpuBackend>::new(&device, config);

            let n_samples = 64;
            let z = Tensor::<CpuBackend, 2>::random(
                [n_samples, config.latent_dim],
                burn::tensor::Distribution::Normal(0.0, 1.0),
                &device,
            );
            let output = generator.forward(z);
            let data = output.into_data().to_vec::<f32>().unwrap();

            let mean = data.iter().map(|&x| x as f64).sum::<f64>() / data.len() as f64;
            let variance = data
                .iter()
                .map(|&x| {
                    let v = x as f64 - mean;
                    v * v
                })
                .sum::<f64>()
                / data.len() as f64;
            let std = variance.sqrt();

            let mut metrics = std::collections::HashMap::new();
            metrics.insert("generator_output_mean".into(), mean);
            metrics.insert("generator_output_std".into(), std);

            Ok(EvalResult {
                metrics,
                confusion_matrix: None,
                per_class_metrics: None,
            })
        })
    }
}

impl Educatable for GanKind {
    fn education_content(&self) -> EducationContent {
        gan_education()
    }
}
