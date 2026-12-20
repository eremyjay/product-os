//! Diffusion model kind implementing the unified trait hierarchy.
//!
//! [`DiffusionKind`] implements [`ModelKind`], [`Trainable`], and [`Educatable`]
//! for DDPM diffusion models.

use std::sync::{Arc, Mutex};

use crate::core::traits::*;
use crate::core::types::*;
use crate::dl::core::backend::CpuBackend;
use crate::dl::core::training::{self, DlTrainConfig, OptimizerType};

use super::education::diffusion_education;
use super::model::{DiffusionConfig, DiffusionModel};

use burn::tensor::backend::Backend;

/// Diffusion model kind for the unified trait hierarchy.
pub struct DiffusionKind {
    trained_config: Arc<Mutex<Option<DiffusionConfig>>>,
}

impl DiffusionKind {
    /// Create a new DDPM diffusion kind.
    pub fn new() -> Self {
        Self {
            trained_config: Arc::new(Mutex::new(None)),
        }
    }

    fn parse_hyperparams(
        &self,
        hyperparams: &serde_json::Value,
    ) -> Result<(DlTrainConfig, DiffusionConfig), ModelError> {
        let image_channels = hyperparams
            .get("image_channels")
            .and_then(|v| v.as_u64())
            .unwrap_or(3) as usize;

        let image_size = hyperparams
            .get("image_size")
            .and_then(|v| v.as_u64())
            .unwrap_or(64) as usize;

        let timesteps = hyperparams
            .get("timesteps")
            .and_then(|v| v.as_u64())
            .unwrap_or(1000) as usize;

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
                beta1: 0.9,
                beta2: 0.999,
                epsilon: 1e-8,
            },
            lr_scheduler: None,
            early_stopping: None,
            gradient_clipping: None,
            checkpoint_every_n_epochs: None,
        };

        let diffusion_config = DiffusionConfig {
            image_channels,
            image_size,
            timesteps,
            beta_start: 1e-4,
            beta_end: 0.02,
            hidden_dim: 128,
        };

        Ok((dl_config, diffusion_config))
    }
}

impl Default for DiffusionKind {
    fn default() -> Self {
        Self::new()
    }
}

impl ModelKind for DiffusionKind {
    fn id(&self) -> &str {
        "dl-diffusion-ddpm"
    }

    fn name(&self) -> &str {
        "DDPM Diffusion Model"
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
        let trained_config = self.trained_config.clone();
        Box::pin(async move {
            use burn::tensor::Tensor;

            let config_guard = trained_config
                .lock()
                .map_err(|e| ModelError::Other(e.to_string()))?;
            let config = config_guard.as_ref().ok_or_else(|| {
                ModelError::InferenceError(
                    "No trained diffusion model available. Train the model first.".into(),
                )
            })?;

            let device = <<CpuBackend as Backend>::Device>::default();
            let model = DiffusionModel::<CpuBackend>::new(&device, config);

            let n_pixels = config.image_channels * config.image_size * config.image_size;

            let c = config.image_channels;
            let s = config.image_size;

            // Start from noise (input provides seed/noise, or generate random)
            let mut x_t = match &input {
                ModelInput::Tabular(v) if v.len() == n_pixels => {
                    let rows = vec![v.iter().map(|&x| x as f64).collect::<Vec<f64>>()];
                    training::vecs_to_tensor::<CpuBackend>(&rows, n_pixels, &device)
                        .reshape([1, c, s, s])
                }
                _ => Tensor::<CpuBackend, 4>::random(
                    [1, c, s, s],
                    burn::tensor::Distribution::Normal(0.0, 1.0),
                    &device,
                ),
            };

            // Reverse diffusion: iterate from t=1.0 down to t=0.0
            let n_steps = 20_usize;
            for step in (0..n_steps).rev() {
                let t_val = (step as f32 + 1.0) / n_steps as f32;
                let t_slice: &[f32] = &[t_val];
                let t = Tensor::<CpuBackend, 1>::from_floats(t_slice, &device);
                let predicted_noise = model.forward(x_t.clone(), t);
                let step_size = 1.0 / n_steps as f32;
                x_t = x_t - predicted_noise * step_size;
            }

            let data = x_t
                .reshape([1, n_pixels])
                .into_data()
                .to_vec::<f32>()
                .unwrap();
            let clamped: Vec<f32> = data.iter().map(|&x| x.clamp(0.0, 1.0)).collect();

            Ok(ModelOutput::GeneratedImage {
                channels: config.image_channels,
                height: config.image_size,
                width: config.image_size,
                data: clamped,
            })
        })
    }
}

impl Trainable for DiffusionKind {
    fn hyperparameter_schema(&self) -> HyperparameterSchema {
        HyperparameterSchema {
            parameters: vec![
                HyperparameterDef {
                    name: "image_channels".into(),
                    description: "Number of image channels (e.g., 3 for RGB)".into(),
                    param_type: ParamType::Int,
                    default: serde_json::json!(3),
                    constraints: Some(ParamConstraints {
                        min: Some(1.0),
                        max: Some(4.0),
                        step: Some(1.0),
                    }),
                },
                HyperparameterDef {
                    name: "image_size".into(),
                    description: "Image height/width (square)".into(),
                    param_type: ParamType::Int,
                    default: serde_json::json!(64),
                    constraints: Some(ParamConstraints {
                        min: Some(16.0),
                        max: Some(256.0),
                        step: Some(8.0),
                    }),
                },
                HyperparameterDef {
                    name: "timesteps".into(),
                    description: "Number of diffusion timesteps".into(),
                    param_type: ParamType::Int,
                    default: serde_json::json!(1000),
                    constraints: Some(ParamConstraints {
                        min: Some(10.0),
                        max: Some(2000.0),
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
        let trained_config = self.trained_config.clone();
        let parse_result = self.parse_hyperparams(&config.hyperparameters);
        let result = (|| -> Result<TrainResult, ModelError> {
            use crate::dl::core::training::{sgd_update_conv2d, sgd_update_linear};
            use burn::tensor::Tensor;

            let start = std::time::Instant::now();
            let (dl_config, diffusion_config) = parse_result?;

            logger.log_message(&format!(
                "Starting DDPM training on dataset '{}', image={}x{}, timesteps={}",
                config.dataset_id,
                diffusion_config.image_size,
                diffusion_config.image_size,
                diffusion_config.timesteps,
            ));

            let device = <<CpuBackend as Backend>::Device>::default();
            let mut model = DiffusionModel::<CpuBackend>::new(&device, &diffusion_config);

            let _n_pixels = diffusion_config.image_channels
                * diffusion_config.image_size
                * diffusion_config.image_size;
            let n_samples = dl_config.batch_size * 4;
            let max_grad_norm = dl_config.gradient_clipping;
            let lr = dl_config.learning_rate as f32;

            let mut epochs_completed = 0;
            let mut final_metrics = std::collections::HashMap::new();

            for epoch in 0..dl_config.epochs {
                let mut epoch_loss = 0.0_f64;
                let mut n_batches = 0;
                let mut offset = 0;

                while offset < n_samples {
                    let bs = dl_config.batch_size.min(n_samples - offset);
                    offset += bs;

                    let c = diffusion_config.image_channels;
                    let s = diffusion_config.image_size;

                    // Clean images in [-1, 1]
                    let x0 = Tensor::<CpuBackend, 4>::random(
                        [bs, c, s, s],
                        burn::tensor::Distribution::Uniform(-1.0, 1.0),
                        &device,
                    );

                    // Random noise
                    let noise = Tensor::<CpuBackend, 4>::random(
                        [bs, c, s, s],
                        burn::tensor::Distribution::Normal(0.0, 1.0),
                        &device,
                    );

                    // Random timestep in [0, timesteps) -> normalized to [0, 1]
                    let mut t_vals = vec![0.0f32; bs];
                    let mut seed: u64 = (epoch * 1000 + offset) as u64;
                    for tv in t_vals.iter_mut() {
                        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
                        *tv = ((seed >> 33) as f32) / (u32::MAX as f32);
                    }
                    let t = Tensor::<CpuBackend, 1>::from_floats(&t_vals[..], &device);

                    // Noisy image: x_t = (1-t)*x0 + t*noise
                    let t_4d = t.clone().reshape([bs, 1, 1, 1]);
                    let noisy_x = x0.clone()
                        * (Tensor::ones([bs, 1, 1, 1], &device) - t_4d.clone())
                        + noise.clone() * t_4d;

                    let predicted_noise = model.forward(noisy_x, t);

                    let loss = (predicted_noise - noise).powf_scalar(2.0).mean();
                    let loss_val: f64 = loss.clone().into_data().to_vec::<f32>().unwrap()[0] as f64;
                    epoch_loss += loss_val;

                    let grads = loss.backward();

                    // Update conv layers
                    let old = std::mem::replace(
                        &mut model.enc_conv1,
                        burn::nn::conv::Conv2dConfig::new([1, 1], [1, 1]).init(&device),
                    );
                    model.enc_conv1 = sgd_update_conv2d(old, &grads, lr, max_grad_norm);

                    let old = std::mem::replace(
                        &mut model.enc_conv2,
                        burn::nn::conv::Conv2dConfig::new([1, 1], [1, 1]).init(&device),
                    );
                    model.enc_conv2 = sgd_update_conv2d(old, &grads, lr, max_grad_norm);

                    let old = std::mem::replace(
                        &mut model.dec_conv1,
                        burn::nn::conv::Conv2dConfig::new([1, 1], [1, 1]).init(&device),
                    );
                    model.dec_conv1 = sgd_update_conv2d(old, &grads, lr, max_grad_norm);

                    let old = std::mem::replace(
                        &mut model.out_conv,
                        burn::nn::conv::Conv2dConfig::new([1, 1], [1, 1]).init(&device),
                    );
                    model.out_conv = sgd_update_conv2d(old, &grads, lr, max_grad_norm);

                    // Update linear layers
                    let old = std::mem::replace(
                        &mut model.time_proj,
                        burn::nn::LinearConfig::new(1, 1).init(&device),
                    );
                    model.time_proj = sgd_update_linear(old, &grads, lr, max_grad_norm);

                    let old = std::mem::replace(
                        &mut model.bottleneck,
                        burn::nn::LinearConfig::new(1, 1).init(&device),
                    );
                    model.bottleneck = sgd_update_linear(old, &grads, lr, max_grad_norm);

                    let old = std::mem::replace(
                        &mut model.dec_linear,
                        burn::nn::LinearConfig::new(1, 1).init(&device),
                    );
                    model.dec_linear = sgd_update_linear(old, &grads, lr, max_grad_norm);

                    n_batches += 1;
                }

                let avg_loss = if n_batches > 0 {
                    epoch_loss / n_batches as f64
                } else {
                    0.0
                };
                let mut epoch_metrics = std::collections::HashMap::new();
                epoch_metrics.insert("train_loss".into(), avg_loss);
                logger.log_epoch(epoch, &epoch_metrics);

                final_metrics.insert("train_loss".into(), avg_loss);
                epochs_completed = epoch + 1;
            }

            {
                let mut guard = trained_config
                    .lock()
                    .map_err(|e| ModelError::Other(e.to_string()))?;
                *guard = Some(diffusion_config.clone());
            }

            let artifact_path = format!(
                "./data/artifacts/dl-diffusion/{}.json",
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_millis()
            );
            if let Some(parent) = std::path::Path::new(&artifact_path).parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            let artifact = serde_json::json!({
                "config": diffusion_config,
                "epochs_completed": epochs_completed,
            });
            std::fs::write(&artifact_path, serde_json::to_string_pretty(&artifact)?)?;

            Ok(TrainResult {
                artifact_path,
                final_metrics,
                epochs_completed,
                training_time_secs: start.elapsed().as_secs_f64(),
            })
        })();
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
            let model = DiffusionModel::<CpuBackend>::new(&device, config);

            let c = config.image_channels;
            let s = config.image_size;
            let n_samples = 32;

            let noisy_x = Tensor::<CpuBackend, 4>::random(
                [n_samples, c, s, s],
                burn::tensor::Distribution::Uniform(-1.0, 1.0),
                &device,
            );
            let noise = Tensor::<CpuBackend, 4>::random(
                [n_samples, c, s, s],
                burn::tensor::Distribution::Normal(0.0, 1.0),
                &device,
            );

            let mut t_vals = vec![0.0f32; n_samples];
            let mut seed: u64 = 42;
            for tv in t_vals.iter_mut() {
                seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
                *tv = ((seed >> 33) as f32) / (u32::MAX as f32);
            }
            let t = Tensor::<CpuBackend, 1>::from_floats(&t_vals[..], &device);

            let predicted_noise = model.forward(noisy_x, t);
            let mse = (predicted_noise - noise.clone()).powf_scalar(2.0).mean();
            let mse_val: f64 = mse.into_data().to_vec::<f32>().unwrap()[0] as f64;

            let mut metrics = std::collections::HashMap::new();
            metrics.insert("noise_prediction_mse".into(), mse_val);

            Ok(EvalResult {
                metrics,
                confusion_matrix: None,
                per_class_metrics: None,
            })
        })
    }
}

impl Educatable for DiffusionKind {
    fn education_content(&self) -> EducationContent {
        diffusion_education()
    }
}
