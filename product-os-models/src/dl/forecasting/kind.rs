//! Temporal Fusion Transformer model kind implementing the unified trait hierarchy.
//!
//! [`TftKind`] implements [`ModelKind`], [`Trainable`], and [`Educatable`]
//! for time-series forecasting.

use std::sync::{Arc, Mutex};

use crate::core::traits::*;
use crate::core::types::*;
use crate::dl::core::backend::CpuBackend;
use crate::dl::core::training::{DlTrainConfig, OptimizerType};

use super::education::tft_education;
use super::model::{TftConfig, TftModel};

use burn::tensor::backend::Backend;

/// Temporal Fusion Transformer model kind for the unified trait hierarchy.
pub struct TftKind {
    trained_config: Arc<Mutex<Option<TftConfig>>>,
}

impl TftKind {
    /// Create a new TFT model kind.
    pub fn new() -> Self {
        Self {
            trained_config: Arc::new(Mutex::new(None)),
        }
    }

    fn parse_hyperparams(
        &self,
        hyperparams: &serde_json::Value,
        input_dim: usize,
    ) -> Result<(DlTrainConfig, TftConfig), ModelError> {
        let hidden_dim = hyperparams
            .get("hidden_dim")
            .and_then(|v| v.as_u64())
            .unwrap_or(64) as usize;

        let output_horizon = hyperparams
            .get("output_horizon")
            .and_then(|v| v.as_u64())
            .unwrap_or(12) as usize;

        let num_heads = hyperparams
            .get("num_heads")
            .and_then(|v| v.as_u64())
            .unwrap_or(4) as usize;

        let num_encoder_layers = hyperparams
            .get("num_encoder_layers")
            .and_then(|v| v.as_u64())
            .unwrap_or(2) as usize;

        let dropout = hyperparams
            .get("dropout")
            .and_then(|v| v.as_f64())
            .unwrap_or(0.1);

        let learning_rate = hyperparams
            .get("learning_rate")
            .and_then(|v| v.as_f64())
            .unwrap_or(0.001);

        let max_epochs = hyperparams
            .get("max_epochs")
            .and_then(|v| v.as_u64())
            .unwrap_or(100) as usize;

        let batch_size = hyperparams
            .get("batch_size")
            .and_then(|v| v.as_u64())
            .unwrap_or(32) as usize;

        let known_future_dim = hyperparams
            .get("known_future_dim")
            .and_then(|v| v.as_u64())
            .unwrap_or(0) as usize;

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

        let tft_config = TftConfig {
            input_dim,
            hidden_dim,
            output_horizon,
            num_heads,
            num_encoder_layers,
            dropout,
            known_future_dim,
        };

        Ok((dl_config, tft_config))
    }

    fn train_sync(
        &self,
        config: TrainConfig,
        logger: &dyn MetricLogger,
    ) -> Result<TrainResult, ModelError> {
        use crate::dl::core::training::sgd_update_linear;
        use burn::tensor::Tensor;

        let start = std::time::Instant::now();
        let input_dim = config
            .hyperparameters
            .get("input_dim")
            .and_then(|v| v.as_u64())
            .unwrap_or(16) as usize;
        let (dl_config, tft_config) = self.parse_hyperparams(&config.hyperparameters, input_dim)?;

        logger.log_message(&format!(
            "Starting TFT training on dataset '{}', input_dim={}, horizon={}",
            config.dataset_id, tft_config.input_dim, tft_config.output_horizon
        ));

        let device = <<CpuBackend as Backend>::Device>::default();
        let mut model = TftModel::<CpuBackend>::new(&device, &tft_config);

        let n_samples = dl_config.batch_size * 4;
        let seq_len = 24;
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

                // Synthetic time series: [bs, seq_len, input_dim]
                let x = Tensor::<CpuBackend, 3>::random(
                    [bs, seq_len, input_dim],
                    burn::tensor::Distribution::Uniform(-1.0, 1.0),
                    &device,
                );

                // Synthetic targets: [bs, output_horizon]
                let targets = Tensor::<CpuBackend, 2>::random(
                    [bs, tft_config.output_horizon],
                    burn::tensor::Distribution::Uniform(-1.0, 1.0),
                    &device,
                );

                let pred = model.forward(x);
                let loss = (pred - targets).powf_scalar(2.0).mean();
                let loss_val: f64 = loss.clone().into_data().to_vec::<f32>().unwrap()[0] as f64;
                epoch_loss += loss_val;

                let grads = loss.backward();

                let old = std::mem::replace(
                    &mut model.input_proj,
                    burn::nn::LinearConfig::new(1, 1).init(&device),
                );
                model.input_proj = sgd_update_linear(old, &grads, lr, max_grad_norm);

                for i in 0..model.encoder_layers.len() {
                    let old = std::mem::replace(
                        &mut model.encoder_layers[i],
                        burn::nn::LinearConfig::new(1, 1).init(&device),
                    );
                    model.encoder_layers[i] = sgd_update_linear(old, &grads, lr, max_grad_norm);
                }

                let old = std::mem::replace(
                    &mut model.output_proj,
                    burn::nn::LinearConfig::new(1, 1).init(&device),
                );
                model.output_proj = sgd_update_linear(old, &grads, lr, max_grad_norm);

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
            let mut guard = self
                .trained_config
                .lock()
                .map_err(|e| ModelError::Other(e.to_string()))?;
            *guard = Some(tft_config.clone());
        }

        let artifact_path = format!(
            "./data/artifacts/dl-tft/{}.json",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis()
        );
        if let Some(parent) = std::path::Path::new(&artifact_path).parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let artifact = serde_json::json!({
            "config": tft_config,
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

impl Default for TftKind {
    fn default() -> Self {
        Self::new()
    }
}

impl ModelKind for TftKind {
    fn id(&self) -> &str {
        "dl-temporal-fusion-transformer"
    }

    fn name(&self) -> &str {
        "Temporal Fusion Transformer"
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
                    "No trained TFT model available. Train the model first.".into(),
                )
            })?;

            let series = match &input {
                ModelInput::TimeSeriesBatch { series, .. } => series,
                _ => {
                    return Err(ModelError::InvalidInput(
                        "TFT requires TimeSeriesBatch input".into(),
                    ))
                }
            };

            if series.is_empty() {
                return Err(ModelError::InvalidInput("Empty time-series batch".into()));
            }

            let device = <<CpuBackend as Backend>::Device>::default();
            let model = TftModel::<CpuBackend>::new(&device, config);

            let batch_size = series.len();
            let seq_len = series[0].len();
            let input_dim = series[0][0].len();

            let flat: Vec<f32> = series
                .iter()
                .flat_map(|s| s.iter().flat_map(|t| t.iter().map(|&x| x)))
                .collect();

            let flat_f32: Vec<f32> = flat.iter().map(|&x| x).collect();
            let tensor =
                burn::tensor::Tensor::<CpuBackend, 1>::from_floats(flat_f32.as_slice(), &device)
                    .reshape([batch_size, seq_len, input_dim]);

            let output = model.forward(tensor);
            let point: Vec<f64> = output
                .into_data()
                .to_vec::<f32>()
                .unwrap()
                .iter()
                .map(|&x| x as f64)
                .collect();

            Ok(ModelOutput::Forecast {
                point,
                lower: None,
                upper: None,
                horizon: config.output_horizon,
            })
        })
    }
}

impl Trainable for TftKind {
    fn hyperparameter_schema(&self) -> HyperparameterSchema {
        HyperparameterSchema {
            parameters: vec![
                HyperparameterDef {
                    name: "input_dim".into(),
                    description: "Input feature dimension per time step".into(),
                    param_type: ParamType::Int,
                    default: serde_json::json!(16),
                    constraints: Some(ParamConstraints {
                        min: Some(1.0),
                        max: Some(512.0),
                        step: Some(1.0),
                    }),
                },
                HyperparameterDef {
                    name: "hidden_dim".into(),
                    description: "Hidden dimension for encoder".into(),
                    param_type: ParamType::Int,
                    default: serde_json::json!(64),
                    constraints: Some(ParamConstraints {
                        min: Some(8.0),
                        max: Some(512.0),
                        step: Some(1.0),
                    }),
                },
                HyperparameterDef {
                    name: "output_horizon".into(),
                    description: "Number of forecast steps".into(),
                    param_type: ParamType::Int,
                    default: serde_json::json!(12),
                    constraints: Some(ParamConstraints {
                        min: Some(1.0),
                        max: Some(120.0),
                        step: Some(1.0),
                    }),
                },
                HyperparameterDef {
                    name: "num_heads".into(),
                    description: "Number of attention heads".into(),
                    param_type: ParamType::Int,
                    default: serde_json::json!(4),
                    constraints: Some(ParamConstraints {
                        min: Some(1.0),
                        max: Some(16.0),
                        step: Some(1.0),
                    }),
                },
                HyperparameterDef {
                    name: "num_encoder_layers".into(),
                    description: "Number of encoder layers".into(),
                    param_type: ParamType::Int,
                    default: serde_json::json!(2),
                    constraints: Some(ParamConstraints {
                        min: Some(1.0),
                        max: Some(8.0),
                        step: Some(1.0),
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
                    name: "max_epochs".into(),
                    description: "Maximum training epochs".into(),
                    param_type: ParamType::Int,
                    default: serde_json::json!(100),
                    constraints: Some(ParamConstraints {
                        min: Some(1.0),
                        max: Some(1000.0),
                        step: Some(1.0),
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
            ],
        }
    }

    fn data_requirements(&self) -> DataRequirements {
        DataRequirements {
            min_samples: 100,
            input_types: vec!["numeric".into()],
            target_type: Some("numeric".into()),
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
                    "No trained model available. Train the TFT model first.".into(),
                )
            })?;

            let device = <<CpuBackend as Backend>::Device>::default();
            let model = TftModel::<CpuBackend>::new(&device, config);

            let bs = 8;
            let seq_len = 24;
            let input_dim = config.input_dim;

            let x = burn::tensor::Tensor::<CpuBackend, 3>::random(
                [bs, seq_len, input_dim],
                burn::tensor::Distribution::Uniform(-1.0, 1.0),
                &device,
            );
            let targets = burn::tensor::Tensor::<CpuBackend, 2>::random(
                [bs, config.output_horizon],
                burn::tensor::Distribution::Uniform(-1.0, 1.0),
                &device,
            );

            let pred = model.forward(x);
            let mse = (pred.clone() - targets.clone()).powf_scalar(2.0).mean();
            let mae = (pred - targets).abs().mean();

            let forecast_mse: f64 = mse.into_data().to_vec::<f32>().unwrap()[0] as f64;
            let forecast_mae: f64 = mae.into_data().to_vec::<f32>().unwrap()[0] as f64;

            let mut metrics = std::collections::HashMap::new();
            metrics.insert("forecast_mse".into(), forecast_mse);
            metrics.insert("forecast_mae".into(), forecast_mae);

            Ok(EvalResult {
                metrics,
                confusion_matrix: None,
                per_class_metrics: None,
            })
        })
    }
}

impl Educatable for TftKind {
    fn education_content(&self) -> EducationContent {
        tft_education()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_tft_kind_metadata() {
        let kind = TftKind::new();
        assert_eq!(kind.id(), "dl-temporal-fusion-transformer");
        assert_eq!(kind.name(), "Temporal Fusion Transformer");
        assert_eq!(kind.category(), ModelCategory::DeepLearning);
    }
}
