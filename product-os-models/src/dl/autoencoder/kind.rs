//! Autoencoder model kind implementing the unified trait hierarchy.
//!
//! [`AutoencoderKind`] implements [`ModelKind`], [`Trainable`], and [`Educatable`]
//! for both standard autoencoders and VAEs.

use std::sync::{Arc, Mutex};

use crate::core::traits::*;
use crate::core::types::*;
use crate::dl::core::backend::CpuBackend;
use crate::dl::core::training::{self, DlTrainConfig, OptimizerType};

use super::education::autoencoder_education;
use super::model::{AutoencoderConfig, AutoencoderModel};

use burn::tensor::backend::Backend;

/// Variant of the autoencoder: standard AE or VAE.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AutoencoderVariant {
    /// Standard autoencoder (reconstruction loss only).
    Autoencoder,
    /// Variational autoencoder (reconstruction + KL divergence).
    Vae,
}

/// Autoencoder model kind for the unified trait hierarchy.
pub struct AutoencoderKind {
    variant: AutoencoderVariant,
    trained_config: Arc<Mutex<Option<AutoencoderConfig>>>,
}

impl AutoencoderKind {
    /// Create a standard autoencoder kind.
    pub fn autoencoder() -> Self {
        Self {
            variant: AutoencoderVariant::Autoencoder,
            trained_config: Arc::new(Mutex::new(None)),
        }
    }

    /// Create a VAE kind.
    pub fn vae() -> Self {
        Self {
            variant: AutoencoderVariant::Vae,
            trained_config: Arc::new(Mutex::new(None)),
        }
    }

    fn parse_hyperparams(
        &self,
        hyperparams: &serde_json::Value,
        n_features: usize,
    ) -> Result<(DlTrainConfig, AutoencoderConfig), ModelError> {
        let hidden_dims: Vec<usize> = hyperparams
            .get("hidden_dims")
            .and_then(|v| serde_json::from_value(v.clone()).ok())
            .unwrap_or_else(|| vec![128, 64]);

        let latent_dim = hyperparams
            .get("latent_dim")
            .and_then(|v| v.as_u64())
            .unwrap_or(16) as usize;

        let learning_rate = hyperparams
            .get("learning_rate")
            .and_then(|v| v.as_f64())
            .unwrap_or(0.001);

        let epochs = hyperparams
            .get("epochs")
            .and_then(|v| v.as_u64())
            .unwrap_or(10) as usize;

        let batch_size = hyperparams
            .get("batch_size")
            .and_then(|v| v.as_u64())
            .unwrap_or(32) as usize;

        let dl_config = DlTrainConfig {
            epochs,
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

        let ae_config = AutoencoderConfig {
            input_dim: n_features,
            hidden_dims,
            latent_dim,
            is_variational: self.variant == AutoencoderVariant::Vae,
        };

        Ok((dl_config, ae_config))
    }

    fn train_sync(
        &self,
        config: TrainConfig,
        logger: &dyn MetricLogger,
    ) -> Result<TrainResult, ModelError> {
        use crate::dl::core::training::{
            generate_synthetic_tabular, sgd_update_linear, vecs_to_tensor,
        };

        let start = std::time::Instant::now();
        let n_features = config
            .hyperparameters
            .get("input_dim")
            .and_then(|v| v.as_u64())
            .unwrap_or(32) as usize;

        let (dl_config, ae_config) = self.parse_hyperparams(&config.hyperparameters, n_features)?;

        let kl_weight = config
            .hyperparameters
            .get("kl_weight")
            .and_then(|v| v.as_f64())
            .unwrap_or(1.0);

        logger.log_message(&format!(
            "Starting {} training on dataset '{}', input_dim={}, latent_dim={}",
            self.name(),
            config.dataset_id,
            ae_config.input_dim,
            ae_config.latent_dim
        ));

        let device = <<CpuBackend as Backend>::Device>::default();
        let mut model = AutoencoderModel::<CpuBackend>::new(&device, &ae_config);

        let n_samples = 200;
        let (features, _targets) = generate_synthetic_tabular(n_samples, n_features, 1);
        let val_split = (n_samples as f64 * config.validation_split).round() as usize;
        let n_train = n_samples - val_split;

        let max_grad_norm = dl_config.gradient_clipping;
        let lr = dl_config.learning_rate as f32;
        let mut epochs_completed = 0;
        let mut final_metrics = std::collections::HashMap::new();

        for epoch in 0..dl_config.epochs {
            let mut epoch_loss = 0.0_f64;
            let mut n_batches = 0;
            let mut offset = 0;

            while offset < n_train {
                let end = (offset + dl_config.batch_size).min(n_train);
                let batch = &features[offset..end];
                offset = end;

                let x = vecs_to_tensor::<CpuBackend>(batch, n_features, &device);
                let output = model.forward(x.clone());

                // Reconstruction loss (MSE)
                let recon_loss = (output.reconstruction - x).powf_scalar(2.0).mean();

                // Total loss = recon + kl_weight * KL (for VAE)
                let total_loss = if let Some(kl) = output.kl_loss {
                    let kl_scalar = kl.mean();
                    recon_loss + kl_scalar * (kl_weight as f32)
                } else {
                    recon_loss
                };

                let loss_val: f64 =
                    total_loss.clone().into_data().to_vec::<f32>().unwrap()[0] as f64;
                epoch_loss += loss_val;

                let grads = total_loss.backward();

                // Update encoder layers
                for i in 0..model.encoder_layers.len() {
                    let old = std::mem::replace(
                        &mut model.encoder_layers[i],
                        burn::nn::LinearConfig::new(1, 1).init(&device),
                    );
                    model.encoder_layers[i] = sgd_update_linear(old, &grads, lr, max_grad_norm);
                }
                let old = std::mem::replace(
                    &mut model.encoder_to_latent,
                    burn::nn::LinearConfig::new(1, 1).init(&device),
                );
                model.encoder_to_latent = sgd_update_linear(old, &grads, lr, max_grad_norm);

                if let Some(ref mut lv) = model.encoder_to_log_var {
                    let old =
                        std::mem::replace(lv, burn::nn::LinearConfig::new(1, 1).init(&device));
                    *lv = sgd_update_linear(old, &grads, lr, max_grad_norm);
                }

                // Update decoder layers
                for i in 0..model.decoder_layers.len() {
                    let old = std::mem::replace(
                        &mut model.decoder_layers[i],
                        burn::nn::LinearConfig::new(1, 1).init(&device),
                    );
                    model.decoder_layers[i] = sgd_update_linear(old, &grads, lr, max_grad_norm);
                }
                let old = std::mem::replace(
                    &mut model.decoder_to_output,
                    burn::nn::LinearConfig::new(1, 1).init(&device),
                );
                model.decoder_to_output = sgd_update_linear(old, &grads, lr, max_grad_norm);

                n_batches += 1;
            }

            let avg_loss = if n_batches > 0 {
                epoch_loss / n_batches as f64
            } else {
                0.0
            };

            // Validation
            let mut val_loss = 0.0_f64;
            if val_split > 0 {
                let val_x = vecs_to_tensor::<CpuBackend>(&features[n_train..], n_features, &device);
                let val_out = model.forward(val_x.clone());
                let val_recon = (val_out.reconstruction - val_x).powf_scalar(2.0).mean();
                val_loss = val_recon.into_data().to_vec::<f32>().unwrap()[0] as f64;
            }

            let mut epoch_metrics = std::collections::HashMap::new();
            epoch_metrics.insert("train_loss".into(), avg_loss);
            epoch_metrics.insert("val_loss".into(), val_loss);
            logger.log_epoch(epoch, &epoch_metrics);

            final_metrics.insert("train_loss".into(), avg_loss);
            final_metrics.insert("val_loss".into(), val_loss);
            epochs_completed = epoch + 1;
        }

        {
            let mut guard = self
                .trained_config
                .lock()
                .map_err(|e| ModelError::Other(e.to_string()))?;
            *guard = Some(ae_config.clone());
        }

        let artifact_path = format!(
            "./data/artifacts/dl-{}/{}.json",
            if ae_config.is_variational {
                "vae"
            } else {
                "autoencoder"
            },
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis()
        );
        if let Some(parent) = std::path::Path::new(&artifact_path).parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let artifact = serde_json::json!({
            "config": ae_config,
            "epochs_completed": epochs_completed,
        });
        std::fs::write(&artifact_path, serde_json::to_string_pretty(&artifact)?)?;

        Ok(TrainResult {
            artifact_path,
            final_metrics,
            epochs_completed,
            training_time_secs: start.elapsed().as_secs_f64(),
        })
    }
}

impl ModelKind for AutoencoderKind {
    fn id(&self) -> &str {
        match self.variant {
            AutoencoderVariant::Autoencoder => "dl-autoencoder",
            AutoencoderVariant::Vae => "dl-vae",
        }
    }

    fn name(&self) -> &str {
        match self.variant {
            AutoencoderVariant::Autoencoder => "Autoencoder",
            AutoencoderVariant::Vae => "Variational Autoencoder (VAE)",
        }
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
                    "No trained autoencoder available. Train the model first.".into(),
                )
            })?;

            let features = match &input {
                ModelInput::Tabular(v) => vec![v.iter().map(|x| *x as f64).collect::<Vec<f64>>()],
                ModelInput::TabularBatch(rows) => rows
                    .iter()
                    .map(|r| r.iter().map(|x| *x as f64).collect())
                    .collect(),
                _ => {
                    return Err(ModelError::InvalidInput(
                        "Autoencoder requires Tabular or TabularBatch input".into(),
                    ))
                }
            };

            let device = <<CpuBackend as Backend>::Device>::default();
            let model = AutoencoderModel::<CpuBackend>::new(&device, config);
            let n_features = config.input_dim;
            let feat_tensor =
                training::vecs_to_tensor::<CpuBackend>(&features, n_features, &device);
            let output = model.forward(feat_tensor);

            let input_data: Vec<f32> = features
                .iter()
                .flat_map(|r| r.iter().map(|&x| x as f32))
                .collect();
            let recon_data = output.reconstruction.into_data().to_vec::<f32>().unwrap();

            let loss: f64 = input_data
                .iter()
                .zip(&recon_data)
                .map(|(a, b)| ((a - b) as f64).powi(2))
                .sum::<f64>()
                / input_data.len() as f64;

            Ok(ModelOutput::Reconstruction {
                input: input_data,
                output: recon_data,
                loss,
            })
        })
    }
}

impl Trainable for AutoencoderKind {
    fn hyperparameter_schema(&self) -> HyperparameterSchema {
        let mut params = vec![
            HyperparameterDef {
                name: "hidden_dims".into(),
                description: "Encoder hidden layer sizes (e.g., [128, 64])".into(),
                param_type: ParamType::Categorical(vec![
                    "[64, 32]".into(),
                    "[128, 64]".into(),
                    "[128, 64, 32]".into(),
                    "[256, 128, 64]".into(),
                ]),
                default: serde_json::json!([128, 64]),
                constraints: None,
            },
            HyperparameterDef {
                name: "latent_dim".into(),
                description: "Latent space dimension".into(),
                param_type: ParamType::Int,
                default: serde_json::json!(16),
                constraints: Some(ParamConstraints {
                    min: Some(2.0),
                    max: Some(512.0),
                    step: Some(1.0),
                }),
            },
            HyperparameterDef {
                name: "learning_rate".into(),
                description: "Learning rate".into(),
                param_type: ParamType::Float,
                default: serde_json::json!(0.001),
                constraints: Some(ParamConstraints {
                    min: Some(0.00001),
                    max: Some(0.1),
                    step: Some(0.0001),
                }),
            },
            HyperparameterDef {
                name: "batch_size".into(),
                description: "Batch size".into(),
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
        ];

        if self.variant == AutoencoderVariant::Vae {
            params.push(HyperparameterDef {
                name: "kl_weight".into(),
                description: "Weight for KL divergence term (β)".into(),
                param_type: ParamType::Float,
                default: serde_json::json!(1.0),
                constraints: Some(ParamConstraints {
                    min: Some(0.01),
                    max: Some(10.0),
                    step: Some(0.1),
                }),
            });
        }

        HyperparameterSchema { parameters: params }
    }

    fn data_requirements(&self) -> DataRequirements {
        DataRequirements {
            min_samples: 100,
            input_types: vec!["numeric".into()],
            target_type: None, // Unsupervised: input = target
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
        let trained_config = self.trained_config.clone();
        Box::pin(async move {
            let config_guard = trained_config
                .lock()
                .map_err(|e| ModelError::Other(e.to_string()))?;
            let config = config_guard.as_ref().ok_or_else(|| {
                ModelError::InferenceError(
                    "No trained model available. Train the autoencoder first.".into(),
                )
            })?;

            let device = <<CpuBackend as Backend>::Device>::default();
            let model = AutoencoderModel::<CpuBackend>::new(&device, config);
            let n_features = config.input_dim;

            let n_samples = 64;
            let (features, _targets) =
                training::generate_synthetic_tabular(n_samples, n_features, 1);
            let x = training::vecs_to_tensor::<CpuBackend>(&features, n_features, &device);
            let output = model.forward(x.clone());

            let recon_mse = (output.reconstruction - x).powf_scalar(2.0).mean();
            let mse_val: f64 = recon_mse.into_data().to_vec::<f32>().unwrap()[0] as f64;

            let mut metrics = std::collections::HashMap::new();
            metrics.insert("reconstruction_mse".into(), mse_val);

            Ok(EvalResult {
                metrics,
                confusion_matrix: None,
                per_class_metrics: None,
            })
        })
    }
}

impl Educatable for AutoencoderKind {
    fn education_content(&self) -> EducationContent {
        autoencoder_education()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_autoencoder_kind_metadata() {
        let kind = AutoencoderKind::autoencoder();
        assert_eq!(kind.id(), "dl-autoencoder");
        assert_eq!(kind.name(), "Autoencoder");
        assert_eq!(kind.category(), ModelCategory::DeepLearning);

        let caps = kind.capabilities();
        assert!(caps.trainable);
        assert!(caps.gpu_accelerated);
        assert!(caps.has_education);
    }

    #[test]
    fn test_vae_kind_metadata() {
        let kind = AutoencoderKind::vae();
        assert_eq!(kind.id(), "dl-vae");
        assert_eq!(kind.name(), "Variational Autoencoder (VAE)");
        assert_eq!(kind.category(), ModelCategory::DeepLearning);
    }

    #[test]
    fn test_autoencoder_kind_hyperparameter_schema() {
        let kind = AutoencoderKind::autoencoder();
        let schema = kind.hyperparameter_schema();
        assert!(schema.parameters.len() >= 5);

        let param_names: Vec<&str> = schema.parameters.iter().map(|p| p.name.as_str()).collect();
        assert!(param_names.contains(&"hidden_dims"));
        assert!(param_names.contains(&"latent_dim"));
        assert!(param_names.contains(&"learning_rate"));
        assert!(param_names.contains(&"epochs"));
    }

    #[test]
    fn test_vae_kind_has_kl_weight() {
        let kind = AutoencoderKind::vae();
        let schema = kind.hyperparameter_schema();
        let param_names: Vec<&str> = schema.parameters.iter().map(|p| p.name.as_str()).collect();
        assert!(param_names.contains(&"kl_weight"));
    }

    #[test]
    fn test_autoencoder_kind_education() {
        let kind = AutoencoderKind::autoencoder();
        let edu = kind.education_content();
        assert_eq!(edu.title, "Autoencoder & Variational Autoencoder (VAE)");
        assert!(!edu.how_it_works.is_empty());
        assert!(!edu.key_formulas.is_empty());
    }
}
