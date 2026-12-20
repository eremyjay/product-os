//! Multi-Task Learning model kind implementing the unified trait hierarchy.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use crate::core::traits::*;
use crate::core::types::*;
use crate::dl::core::backend::CpuBackend;
use crate::dl::core::training::{self};
use burn::tensor::backend::Backend;

use super::education::multi_task_education;
use super::model::{MultiTaskConfig, MultiTaskModel};

/// Multi-Task Learning model kind.
pub struct MultiTaskKind {
    trained_config: Arc<Mutex<Option<MultiTaskConfig>>>,
}

impl MultiTaskKind {
    /// Create a new multi-task model kind.
    pub fn new() -> Self {
        Self {
            trained_config: Arc::new(Mutex::new(None)),
        }
    }
}

impl MultiTaskKind {
    fn train_sync(
        &self,
        config: TrainConfig,
        logger: &dyn MetricLogger,
    ) -> Result<TrainResult, ModelError> {
        use super::model::TaskType;
        use crate::dl::core::backend::CpuBackend;
        use crate::dl::core::training::{
            generate_synthetic_tabular, sgd_update_linear, vecs_to_tensor,
        };
        use burn::tensor::backend::Backend;
        use burn::tensor::Tensor;

        let start = std::time::Instant::now();

        let shared_dim = config
            .hyperparameters
            .get("shared_dim")
            .and_then(|v| v.as_u64())
            .unwrap_or(256) as usize;
        let learning_rate = config
            .hyperparameters
            .get("learning_rate")
            .and_then(|v| v.as_f64())
            .unwrap_or(0.001);
        let max_epochs = config
            .hyperparameters
            .get("max_epochs")
            .and_then(|v| v.as_u64())
            .unwrap_or(100) as usize;
        let batch_size = config
            .hyperparameters
            .get("batch_size")
            .and_then(|v| v.as_u64())
            .unwrap_or(32) as usize;
        let input_dim = config
            .hyperparameters
            .get("input_dim")
            .and_then(|v| v.as_u64())
            .unwrap_or(32) as usize;

        let mt_config = MultiTaskConfig {
            shared_dim,
            task_heads: vec![
                super::model::TaskHeadConfig {
                    name: "regression".into(),
                    output_dim: 1,
                    task_type: TaskType::Regression,
                },
                super::model::TaskHeadConfig {
                    name: "classification".into(),
                    output_dim: 3,
                    task_type: TaskType::Classification { n_classes: 3 },
                },
            ],
        };

        logger.log_message(&format!(
            "Starting MultiTask training on dataset '{}', shared_dim={}, tasks={}",
            config.dataset_id,
            shared_dim,
            mt_config.task_heads.len()
        ));

        let device = <<CpuBackend as Backend>::Device>::default();
        let mut model = MultiTaskModel::<CpuBackend>::new(&device, &mt_config, input_dim);

        let n_samples = 200;
        let total_target_dim: usize = mt_config.task_heads.iter().map(|h| h.output_dim).sum();
        let (features, targets) =
            generate_synthetic_tabular(n_samples, input_dim, total_target_dim);
        let n_train = n_samples;
        let max_grad_norm: Option<f64> = None;
        let lr = learning_rate as f32;

        let mut epochs_completed = 0;
        let mut final_metrics = std::collections::HashMap::new();

        for epoch in 0..max_epochs {
            let mut epoch_loss = 0.0_f64;
            let mut n_batches = 0;
            let mut offset = 0;

            while offset < n_train {
                let end = (offset + batch_size).min(n_train);
                let bs = end - offset;
                let batch_features = &features[offset..end];
                let batch_targets = &targets[offset..end];
                offset = end;

                let x = vecs_to_tensor::<CpuBackend>(batch_features, input_dim, &device);
                let task_outputs = model.forward(x);

                let mut total_loss: Option<Tensor<CpuBackend, 1>> = None;
                let mut target_offset = 0;
                for ((_name, out), head_cfg) in task_outputs.iter().zip(&mt_config.task_heads) {
                    let dim = head_cfg.output_dim;
                    let mut target_data = vec![0.0f32; bs * dim];
                    for (i, row) in batch_targets.iter().enumerate() {
                        for d in 0..dim {
                            if target_offset + d < row.len() {
                                target_data[i * dim + d] = row[target_offset + d] as f32;
                            }
                        }
                    }
                    let t = Tensor::<CpuBackend, 1>::from_floats(&target_data[..], &device)
                        .reshape([bs, dim]);
                    let loss = (out.clone() - t).powf_scalar(2.0).mean().reshape([1]);
                    total_loss = Some(match total_loss {
                        Some(prev) => prev + loss,
                        None => loss,
                    });
                    target_offset += dim;
                }

                let total_loss = total_loss.unwrap();
                let loss_val: f64 =
                    total_loss.clone().into_data().to_vec::<f32>().unwrap()[0] as f64;
                epoch_loss += loss_val;

                let grads = total_loss.backward();

                for i in 0..model.shared_layers.len() {
                    let old = std::mem::replace(
                        &mut model.shared_layers[i],
                        burn::nn::LinearConfig::new(1, 1).init(&device),
                    );
                    model.shared_layers[i] = sgd_update_linear(old, &grads, lr, max_grad_norm);
                }
                for i in 0..model.task_heads.len() {
                    let name = model.task_heads[i].0.clone();
                    let old = std::mem::replace(
                        &mut model.task_heads[i].1,
                        burn::nn::LinearConfig::new(1, 1).init(&device),
                    );
                    model.task_heads[i] = (name, sgd_update_linear(old, &grads, lr, max_grad_norm));
                }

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
            *guard = Some(mt_config.clone());
        }

        let artifact_path = format!(
            "./data/artifacts/dl-multi-task/{}.json",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis()
        );
        if let Some(parent) = std::path::Path::new(&artifact_path).parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let artifact = serde_json::json!({
            "config": mt_config,
            "input_dim": input_dim,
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

impl Default for MultiTaskKind {
    fn default() -> Self {
        Self::new()
    }
}

impl ModelKind for MultiTaskKind {
    fn id(&self) -> &str {
        "dl-multi-task"
    }

    fn name(&self) -> &str {
        "Multi-Task Learning"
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
                    "No trained multi-task model available. Train the model first.".into(),
                )
            })?;

            let rows = match &input {
                ModelInput::Tabular(v) => vec![v.clone()],
                ModelInput::TabularBatch(rows) => rows.clone(),
                _ => {
                    return Err(ModelError::InvalidInput(
                        "Multi-task requires Tabular or TabularBatch".into(),
                    ))
                }
            };

            if rows.is_empty() {
                return Err(ModelError::InvalidInput("Empty input".into()));
            }

            let input_dim = rows[0].len();
            let device = <<CpuBackend as Backend>::Device>::default();
            let model = MultiTaskModel::<CpuBackend>::new(&device, config, input_dim);

            let flat: Vec<f32> = rows.iter().flat_map(|r| r.iter().copied()).collect();
            let tensor =
                burn::tensor::Tensor::<CpuBackend, 1>::from_floats(flat.as_slice(), &device)
                    .reshape([rows.len(), input_dim]);

            let outputs = model.forward(tensor);
            let mut result = HashMap::new();
            for (name, out) in outputs {
                let data: Vec<f64> = out
                    .into_data()
                    .to_vec::<f32>()
                    .unwrap()
                    .iter()
                    .map(|&x| x as f64)
                    .collect();
                if data.len() == 1 {
                    result.insert(name, Box::new(ModelOutput::Regression(data[0])));
                } else {
                    result.insert(name, Box::new(ModelOutput::RegressionBatch(data)));
                }
            }
            Ok(ModelOutput::MultiTask(result))
        })
    }
}

impl Trainable for MultiTaskKind {
    fn hyperparameter_schema(&self) -> HyperparameterSchema {
        HyperparameterSchema {
            parameters: vec![
                HyperparameterDef {
                    name: "shared_dim".into(),
                    description: "Shared representation dimension".into(),
                    param_type: ParamType::Int,
                    default: serde_json::json!(256),
                    constraints: Some(ParamConstraints {
                        min: Some(16.0),
                        max: Some(1024.0),
                        step: Some(1.0),
                    }),
                },
                HyperparameterDef {
                    name: "num_shared_layers".into(),
                    description: "Number of shared encoder layers".into(),
                    param_type: ParamType::Int,
                    default: serde_json::json!(3),
                    constraints: Some(ParamConstraints {
                        min: Some(1.0),
                        max: Some(8.0),
                        step: Some(1.0),
                    }),
                },
                HyperparameterDef {
                    name: "task_definitions".into(),
                    description: "JSON array of task definitions".into(),
                    param_type: ParamType::Categorical(vec!["[]".into()]),
                    default: serde_json::json!([]),
                    constraints: None,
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
                    "No trained model available. Train the multi-task model first.".into(),
                )
            })?;

            let device = <<CpuBackend as Backend>::Device>::default();
            let input_dim = 32;
            let model = MultiTaskModel::<CpuBackend>::new(&device, config, input_dim);

            let n_samples = 64;
            let total_target_dim: usize = config.task_heads.iter().map(|h| h.output_dim).sum();
            let (features, targets) =
                training::generate_synthetic_tabular(n_samples, input_dim, total_target_dim);

            let x = training::vecs_to_tensor::<CpuBackend>(&features, input_dim, &device);
            let task_outputs = model.forward(x);

            let mut total_mse = 0.0_f64;
            let mut target_offset = 0;
            for ((_name, out), head_cfg) in task_outputs.iter().zip(&config.task_heads) {
                let dim = head_cfg.output_dim;
                let mut target_data = vec![0.0f32; n_samples * dim];
                for (i, row) in targets.iter().enumerate() {
                    for d in 0..dim {
                        if target_offset + d < row.len() {
                            target_data[i * dim + d] = row[target_offset + d] as f32;
                        }
                    }
                }
                let t =
                    burn::tensor::Tensor::<CpuBackend, 1>::from_floats(&target_data[..], &device)
                        .reshape([n_samples, dim]);
                let mse = (out.clone() - t).powf_scalar(2.0).mean();
                total_mse += mse.into_data().to_vec::<f32>().unwrap()[0] as f64;
                target_offset += dim;
            }

            let mut metrics = std::collections::HashMap::new();
            metrics.insert("total_mse".into(), total_mse);

            Ok(EvalResult {
                metrics,
                confusion_matrix: None,
                per_class_metrics: None,
            })
        })
    }
}

impl Educatable for MultiTaskKind {
    fn education_content(&self) -> EducationContent {
        multi_task_education()
    }
}
