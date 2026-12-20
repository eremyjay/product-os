//! [`CustomGraphKind`] -- unified trait implementation for custom graph models.
//!
//! Implements [`ModelKind`] and [`Trainable`] for custom graph models.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use crate::core::traits::*;
use crate::core::types::*;
use crate::dl::core::backend::CpuBackend;

use super::compiler::GraphCompiler;
use super::graph_spec::GraphSpec;

/// Custom computational graph model kind.
///
/// Wraps a [`GraphSpec`] and provides training, evaluation, and prediction
/// through the platform's unified trait interfaces.
pub struct CustomGraphKind {
    /// The graph specification.
    spec: GraphSpec,
    /// Whether the model has been trained (artifact path).
    trained_artifact: Arc<Mutex<Option<String>>>,
}

impl CustomGraphKind {
    /// Create a new custom graph model kind from a specification.
    pub fn new(spec: GraphSpec) -> Self {
        Self {
            spec,
            trained_artifact: Arc::new(Mutex::new(None)),
        }
    }

    /// Get the graph specification.
    pub fn spec(&self) -> &GraphSpec {
        &self.spec
    }

    /// Synchronous training implementation.
    fn train_sync(
        &self,
        config: TrainConfig,
        logger: &dyn MetricLogger,
    ) -> Result<TrainResult, ModelError> {
        let start = std::time::Instant::now();

        logger.log_message(&format!(
            "Starting custom graph training '{}' on dataset '{}'",
            self.spec.name, config.dataset_id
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
            use crate::dl::core::batcher;
            use burn::tensor::backend::Backend;

            // Determine task type from target column
            let n_cols = dataset.schema.columns.len();
            let target_col = &dataset.schema.columns[n_cols - 1];
            let is_classification = matches!(
                target_col.column_type,
                crate::data::dataset::ColumnType::Categorical
            );

            // Extract features and targets
            let (features, targets, _labels) =
                batcher::extract_features_targets(&dataset, None, is_classification)?;

            let n_features = features[0].len();
            let n_outputs = targets[0].len();
            let n_samples = features.len();

            logger.log_message(&format!(
                "Dataset: {} samples, {} features, {} outputs ({})",
                n_samples,
                n_features,
                n_outputs,
                if is_classification {
                    "classification"
                } else {
                    "regression"
                }
            ));

            // Parse training hyperparameters
            let epochs = config
                .hyperparameters
                .get("epochs")
                .and_then(|v| v.as_u64())
                .unwrap_or(config.max_epochs.unwrap_or(10) as u64)
                as usize;

            let batch_size = config
                .hyperparameters
                .get("batch_size")
                .and_then(|v| v.as_u64())
                .unwrap_or(32) as usize;

            let early_stopping_patience = config.early_stopping_patience;

            // Split train/val
            let (train_feat, train_tgt, val_feat, val_tgt) =
                batcher::train_val_split(&features, &targets, config.validation_split);

            logger.log_message(&format!(
                "Train: {} samples, Val: {} samples",
                train_feat.len(),
                val_feat.len()
            ));

            // Compile the graph
            let device = <<CpuBackend as Backend>::Device>::default();
            let mut compiled = GraphCompiler::compile::<CpuBackend>(&self.spec, &device)?;
            logger.log_message("Graph compiled successfully");

            // Training loop
            let n_train = train_feat.len();
            let mut final_metrics = HashMap::new();
            let mut epochs_completed = 0;
            let mut best_val_loss = f64::MAX;
            let mut epochs_no_improve = 0usize;

            for epoch in 0..epochs {
                let mut epoch_loss = 0.0;
                let mut n_batches = 0;

                // Mini-batch training
                let mut offset = 0;
                while offset < n_train {
                    let end = (offset + batch_size).min(n_train);
                    let batch_feat = &train_feat[offset..end];
                    let batch_tgt = &train_tgt[offset..end];

                    let feat_tensor = crate::dl::core::training::vecs_to_tensor::<CpuBackend>(
                        batch_feat, n_features, &device,
                    );
                    let tgt_tensor = crate::dl::core::training::vecs_to_tensor::<CpuBackend>(
                        batch_tgt, n_outputs, &device,
                    );

                    let loss = compiled.train_step(vec![feat_tensor], tgt_tensor)?;
                    epoch_loss += loss;
                    n_batches += 1;
                    offset = end;
                }

                if n_batches > 0 {
                    epoch_loss /= n_batches as f64;
                }

                let mut epoch_metrics = HashMap::new();
                epoch_metrics.insert("train_loss".into(), epoch_loss);

                // Validation
                if !val_feat.is_empty() {
                    let val_feat_tensor = crate::dl::core::training::vecs_to_tensor::<CpuBackend>(
                        &val_feat, n_features, &device,
                    );
                    let val_tgt_tensor = crate::dl::core::training::vecs_to_tensor::<CpuBackend>(
                        &val_tgt, n_outputs, &device,
                    );

                    let val_output = compiled.forward(vec![val_feat_tensor])?;
                    let val_loss = compiled
                        .compute_loss(val_output, val_tgt_tensor)?
                        .into_data()
                        .to_vec::<f32>()
                        .map_err(|e| ModelError::TrainingError(format!("{:?}", e)))?[0]
                        as f64;

                    epoch_metrics.insert("val_loss".into(), val_loss);
                }

                logger.log_epoch(epoch, &epoch_metrics);

                // Early stopping
                if let Some(patience) = early_stopping_patience {
                    let val_loss = epoch_metrics.get("val_loss").copied().unwrap_or(epoch_loss);
                    if val_loss < best_val_loss - 0.001 {
                        best_val_loss = val_loss;
                        epochs_no_improve = 0;
                    } else {
                        epochs_no_improve += 1;
                        if epochs_no_improve >= patience {
                            logger.log_message(&format!(
                                "Early stopping at epoch {} (no improvement for {} epochs)",
                                epoch, patience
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

            // Save artifact (graph spec as JSON)
            let artifact_path = format!(
                "./data/artifacts/custom-graph/{}.json",
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_millis()
            );
            if let Some(parent) = std::path::Path::new(&artifact_path).parent() {
                std::fs::create_dir_all(parent)?;
            }
            let artifact_data = serde_json::to_string_pretty(&self.spec)?;
            std::fs::write(&artifact_path, artifact_data)?;

            // Cache artifact path
            {
                let mut guard = self
                    .trained_artifact
                    .lock()
                    .map_err(|e| ModelError::Other(e.to_string()))?;
                *guard = Some(artifact_path.clone());
            }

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

impl ModelKind for CustomGraphKind {
    fn id(&self) -> &str {
        "custom-graph"
    }

    fn name(&self) -> &str {
        &self.spec.name
    }

    fn category(&self) -> ModelCategory {
        ModelCategory::Custom
    }

    fn capabilities(&self) -> ModelCapabilities {
        ModelCapabilities {
            trainable: true,
            streamable: false,
            gpu_accelerated: true,
            exportable_onnx: false,
            has_education: false,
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
            use burn::tensor::backend::Backend;

            let features = match &input {
                ModelInput::Tabular(v) => {
                    vec![v.iter().map(|x| *x as f64).collect::<Vec<f64>>()]
                }
                ModelInput::TabularBatch(rows) => rows
                    .iter()
                    .map(|r| r.iter().map(|x| *x as f64).collect())
                    .collect(),
                _ => {
                    return Err(ModelError::InvalidInput(
                        "Custom graph currently requires Tabular or TabularBatch input".into(),
                    ))
                }
            };

            let n_features = features[0].len();
            let device = <<CpuBackend as Backend>::Device>::default();
            let compiled = GraphCompiler::compile::<CpuBackend>(&self.spec, &device)?;

            let feat_tensor = crate::dl::core::training::vecs_to_tensor::<CpuBackend>(
                &features, n_features, &device,
            );

            let output = compiled.forward(vec![feat_tensor])?;
            let output_data: Vec<f32> = output.into_data().to_vec().unwrap();

            if features.len() == 1 {
                Ok(ModelOutput::Tensor(ModelTensor::Dense {
                    shape: vec![1, output_data.len()],
                    data: output_data,
                }))
            } else {
                Ok(ModelOutput::Tensor(ModelTensor::Dense {
                    shape: vec![features.len(), output_data.len() / features.len()],
                    data: output_data,
                }))
            }
        })
    }
}

impl Trainable for CustomGraphKind {
    fn hyperparameter_schema(&self) -> HyperparameterSchema {
        HyperparameterSchema {
            parameters: vec![
                HyperparameterDef {
                    name: "epochs".into(),
                    description: "Number of training epochs".into(),
                    param_type: ParamType::Int,
                    default: serde_json::json!(10),
                    constraints: Some(ParamConstraints {
                        min: Some(1.0),
                        max: Some(1000.0),
                        step: Some(1.0),
                    }),
                },
                HyperparameterDef {
                    name: "batch_size".into(),
                    description: "Number of samples per mini-batch".into(),
                    param_type: ParamType::Int,
                    default: serde_json::json!(32),
                    constraints: Some(ParamConstraints {
                        min: Some(1.0),
                        max: Some(512.0),
                        step: Some(1.0),
                    }),
                },
            ],
        }
    }

    fn data_requirements(&self) -> DataRequirements {
        DataRequirements {
            min_samples: 10,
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
        Box::pin(async move { result })
    }

    fn evaluate(
        &self,
        config: EvalConfig,
    ) -> std::pin::Pin<
        Box<dyn std::future::Future<Output = Result<EvalResult, ModelError>> + Send + '_>,
    > {
        Box::pin(async move {
            use burn::tensor::backend::Backend;

            // Load the graph spec from artifact
            let data = std::fs::read_to_string(&config.artifact_path).map_err(ModelError::Io)?;
            let spec: GraphSpec = serde_json::from_str(&data)?;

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
                use crate::dl::core::batcher;

                if dataset.schema.columns.is_empty() {
                    return Err(ModelError::InvalidInput(
                        "Eval dataset schema is empty".into(),
                    ));
                }
                let n_cols = dataset.schema.columns.len();
                let target_col = &dataset.schema.columns[n_cols - 1];
                let is_classification = matches!(
                    target_col.column_type,
                    crate::data::dataset::ColumnType::Categorical
                );

                let (features, targets, _) =
                    batcher::extract_features_targets(&dataset, None, is_classification)?;

                if features.is_empty() || targets.is_empty() {
                    return Err(ModelError::InvalidInput(
                        "Eval dataset has no features or targets".into(),
                    ));
                }
                let n_features = features[0].len();
                let n_outputs = targets[0].len();

                let device = <<CpuBackend as Backend>::Device>::default();
                let compiled = GraphCompiler::compile::<CpuBackend>(&spec, &device)?;

                let feat_tensor = crate::dl::core::training::vecs_to_tensor::<CpuBackend>(
                    &features, n_features, &device,
                );
                let output = compiled.forward(vec![feat_tensor])?;

                let pred_data: Vec<f32> = output.into_data().to_vec().unwrap();
                let tgt_flat: Vec<f32> = targets
                    .iter()
                    .flat_map(|r| r.iter().map(|&x| x as f32))
                    .collect();

                let eval_metrics = if is_classification {
                    let n_classes = n_outputs;
                    crate::dl::core::metrics::classification_metrics(
                        &pred_data,
                        &tgt_flat,
                        features.len(),
                        n_classes,
                    )
                } else {
                    crate::dl::core::metrics::regression_metrics(&pred_data, &tgt_flat)
                };

                Ok(EvalResult {
                    metrics: eval_metrics,
                    confusion_matrix: None,
                    per_class_metrics: None,
                })
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::custom::graph_spec::*;
    use crate::custom::losses::LossSpec;
    use crate::custom::operations::*;
    use crate::custom::optimizers::OptimizerSpec;

    fn simple_spec() -> GraphSpec {
        GraphSpec {
            name: "Test MLP".into(),
            description: Some("A test MLP for classification".into()),
            nodes: vec![
                NodeSpec {
                    id: "input".into(),
                    name: "Input".into(),
                    operation: OperationType::Input,
                    position: None,
                },
                NodeSpec {
                    id: "linear1".into(),
                    name: "Hidden".into(),
                    operation: OperationType::Linear {
                        in_features: 4,
                        out_features: 16,
                        bias: true,
                    },
                    position: None,
                },
                NodeSpec {
                    id: "relu".into(),
                    name: "ReLU".into(),
                    operation: OperationType::Activation {
                        function: ActivationFunction::ReLU,
                    },
                    position: None,
                },
                NodeSpec {
                    id: "linear2".into(),
                    name: "Output".into(),
                    operation: OperationType::Linear {
                        in_features: 16,
                        out_features: 3,
                        bias: true,
                    },
                    position: None,
                },
            ],
            edges: vec![
                EdgeSpec {
                    from_node: "input".into(),
                    from_port: 0,
                    to_node: "linear1".into(),
                    to_port: 0,
                },
                EdgeSpec {
                    from_node: "linear1".into(),
                    from_port: 0,
                    to_node: "relu".into(),
                    to_port: 0,
                },
                EdgeSpec {
                    from_node: "relu".into(),
                    from_port: 0,
                    to_node: "linear2".into(),
                    to_port: 0,
                },
            ],
            input_shapes: vec![GraphInput {
                name: "features".into(),
                shape: vec![0, 4],
                dtype: "float32".into(),
            }],
            output_node: "linear2".into(),
            loss: LossSpec::CrossEntropy,
            optimizer: OptimizerSpec::Adam {
                lr: 0.001,
                beta1: 0.9,
                beta2: 0.999,
                epsilon: 1e-8,
            },
        }
    }

    #[test]
    fn test_custom_kind_metadata() {
        let kind = CustomGraphKind::new(simple_spec());
        assert_eq!(kind.id(), "custom-graph");
        assert_eq!(kind.name(), "Test MLP");
        assert_eq!(kind.category(), ModelCategory::Custom);

        let caps = kind.capabilities();
        assert!(caps.trainable);
        assert!(caps.gpu_accelerated);
        assert!(!caps.streamable);
        assert!(!caps.has_education);
    }

    #[test]
    fn test_custom_kind_hyperparameter_schema() {
        let kind = CustomGraphKind::new(simple_spec());
        let schema = kind.hyperparameter_schema();
        assert!(schema.parameters.len() >= 2);

        let names: Vec<&str> = schema.parameters.iter().map(|p| p.name.as_str()).collect();
        assert!(names.contains(&"epochs"));
        assert!(names.contains(&"batch_size"));
    }

    #[test]
    fn test_custom_kind_data_requirements() {
        let kind = CustomGraphKind::new(simple_spec());
        let reqs = kind.data_requirements();
        assert_eq!(reqs.min_samples, 10);
        assert!(reqs.input_types.contains(&"numeric".to_string()));
    }
}
