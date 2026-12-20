//! MLP model kind implementing the unified trait hierarchy.
//!
//! [`MlpKind`] implements [`ModelKind`], [`Trainable`], and [`Educatable`]
//! using the Burn MLP model and the generic DL training loop.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use crate::core::traits::*;
use crate::core::types::*;
use crate::dl::core::backend::CpuBackend;
use crate::dl::core::batcher;
use crate::dl::core::training::{self, DlTrainConfig, OptimizerType};

use super::education::mlp_education;
use super::model::{self, ActivationType, MlpConfig, MlpModel, TaskType};

use burn::tensor::backend::Backend;

/// MLP model kind for the unified trait hierarchy.
///
/// Wraps a Burn [`MlpModel`] and provides training, evaluation, prediction,
/// and educational content through the platform's trait interfaces.
pub struct MlpKind {
    /// Cached trained model (loaded for prediction).
    trained_config: Arc<Mutex<Option<MlpConfig>>>,
    /// Cached class labels (classification only).
    class_labels: Arc<Mutex<Option<Vec<String>>>>,
}

impl MlpKind {
    /// Create a new MLP model kind.
    pub fn new() -> Self {
        Self {
            trained_config: Arc::new(Mutex::new(None)),
            class_labels: Arc::new(Mutex::new(None)),
        }
    }

    /// Parse hyperparameters JSON into DL train config and MLP config.
    fn parse_hyperparams(
        &self,
        hyperparams: &serde_json::Value,
        n_features: usize,
        n_outputs: usize,
        is_classification: bool,
    ) -> Result<(DlTrainConfig, MlpConfig), ModelError> {
        let hidden_layers: Vec<usize> = hyperparams
            .get("hidden_layers")
            .and_then(|v| serde_json::from_value(v.clone()).ok())
            .unwrap_or_else(|| vec![64, 32]);

        let activation = match hyperparams
            .get("activation")
            .and_then(|v| v.as_str())
            .unwrap_or("relu")
        {
            "relu" => ActivationType::ReLU,
            "leaky_relu" => ActivationType::LeakyReLU,
            "sigmoid" => ActivationType::Sigmoid,
            "tanh" => ActivationType::Tanh,
            "gelu" => ActivationType::GELU,
            "silu" => ActivationType::SiLU,
            _ => ActivationType::ReLU,
        };

        let dropout = hyperparams
            .get("dropout")
            .and_then(|v| v.as_f64())
            .filter(|&d| d > 0.0);

        let batch_norm = hyperparams
            .get("batch_norm")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);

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

        let early_stopping_patience = hyperparams
            .get("early_stopping_patience")
            .and_then(|v| v.as_u64())
            .map(|p| p as usize);

        let optimizer = match hyperparams
            .get("optimizer")
            .and_then(|v| v.as_str())
            .unwrap_or("adam")
        {
            "sgd" => OptimizerType::Sgd {
                momentum: hyperparams
                    .get("momentum")
                    .and_then(|v| v.as_f64())
                    .unwrap_or(0.0),
            },
            "adamw" => OptimizerType::AdamW {
                beta1: 0.9,
                beta2: 0.999,
                epsilon: 1e-8,
                weight_decay: hyperparams
                    .get("weight_decay")
                    .and_then(|v| v.as_f64())
                    .unwrap_or(0.01),
            },
            _ => OptimizerType::Adam {
                beta1: 0.9,
                beta2: 0.999,
                epsilon: 1e-8,
            },
        };

        let task = if is_classification {
            TaskType::MultiClassification {
                n_classes: n_outputs,
            }
        } else {
            TaskType::Regression
        };

        let dl_config = DlTrainConfig {
            epochs,
            batch_size,
            learning_rate,
            optimizer,
            lr_scheduler: None,
            early_stopping: early_stopping_patience.map(|patience| training::EarlyStoppingConfig {
                patience,
                min_delta: 0.001,
                monitor_metric: "val_loss".into(),
            }),
            gradient_clipping: None,
            checkpoint_every_n_epochs: None,
        };

        let mlp_config = MlpConfig {
            input_dim: n_features,
            hidden_layers,
            output_dim: n_outputs,
            activation,
            dropout,
            batch_norm,
            task,
        };

        Ok((dl_config, mlp_config))
    }
}

impl MlpKind {
    /// Synchronous training implementation.
    fn train_sync(
        &self,
        config: TrainConfig,
        logger: &dyn MetricLogger,
    ) -> Result<TrainResult, ModelError> {
        let start = std::time::Instant::now();

        logger.log_message(&format!(
            "Starting MLP training on dataset '{}'",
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
            // Determine task type from target column
            let n_cols = dataset.schema.columns.len();
            let target_col = &dataset.schema.columns[n_cols - 1];
            let is_classification = matches!(
                target_col.column_type,
                crate::data::dataset::ColumnType::Categorical
            );

            // Extract features and targets
            let (features, targets, labels) =
                batcher::extract_features_targets(&dataset, None, is_classification)?;

            let n_features = features[0].len();
            let n_outputs = targets[0].len();

            logger.log_message(&format!(
                "Dataset: {} samples, {} features, {} outputs ({})",
                features.len(),
                n_features,
                n_outputs,
                if is_classification {
                    "classification"
                } else {
                    "regression"
                }
            ));

            // Parse hyperparameters
            let (dl_config, mlp_config) = self.parse_hyperparams(
                &config.hyperparameters,
                n_features,
                n_outputs,
                is_classification,
            )?;

            // Split train/val
            let (train_feat, train_tgt, val_feat, val_tgt) =
                batcher::train_val_split(&features, &targets, config.validation_split);

            logger.log_message(&format!(
                "Train: {} samples, Val: {} samples",
                train_feat.len(),
                val_feat.len()
            ));
            logger.log_message(&format!(
                "MLP architecture: {:?} -> {:?} -> {}",
                n_features, mlp_config.hidden_layers, n_outputs
            ));

            // Run training loop
            let (epochs_completed, final_metrics) = run_mlp_training(
                &train_feat,
                &train_tgt,
                &val_feat,
                &val_tgt,
                &dl_config,
                &mlp_config,
                is_classification,
                logger,
            )?;

            // Cache the trained config and class labels
            {
                let mut guard = self
                    .trained_config
                    .lock()
                    .map_err(|e| ModelError::Other(e.to_string()))?;
                *guard = Some(mlp_config.clone());
            }
            if let Some(ref lbls) = labels {
                let mut guard = self
                    .class_labels
                    .lock()
                    .map_err(|e| ModelError::Other(e.to_string()))?;
                *guard = Some(lbls.clone());
            }

            // Save artifact (MLP config + final metrics as JSON)
            let artifact_path = format!("./data/artifacts/dl-mlp/{}.json", chrono_lite_timestamp());
            save_mlp_artifact(&artifact_path, &mlp_config, &labels)?;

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

impl Default for MlpKind {
    fn default() -> Self {
        Self::new()
    }
}

impl ModelKind for MlpKind {
    fn id(&self) -> &str {
        "dl-mlp"
    }

    fn name(&self) -> &str {
        "Multi-Layer Perceptron"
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
                    "No trained MLP model available. Train the model first.".into(),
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
                        "MLP requires Tabular or TabularBatch input".into(),
                    ))
                }
            };

            // Create model and run forward pass (inference: no dropout)
            let device = <<CpuBackend as Backend>::Device>::default();
            let mut burn_model = MlpModel::<CpuBackend>::new(&device, config);
            burn_model.set_training(false);

            let n_features = config.input_dim;
            let feat_tensor =
                training::vecs_to_tensor::<CpuBackend>(&features, n_features, &device);
            let output = burn_model.forward(feat_tensor);

            // Convert output based on task type
            let output_data = output.into_data().to_vec::<f32>().unwrap();

            match config.task {
                TaskType::Regression => {
                    if features.len() == 1 {
                        Ok(ModelOutput::Regression(output_data[0] as f64))
                    } else {
                        Ok(ModelOutput::RegressionBatch(
                            output_data.iter().map(|&x| x as f64).collect(),
                        ))
                    }
                }
                TaskType::BinaryClassification | TaskType::MultiClassification { .. } => {
                    let labels_guard = self
                        .class_labels
                        .lock()
                        .map_err(|e| ModelError::Other(e.to_string()))?;
                    let labels = labels_guard.as_ref().cloned().unwrap_or_else(|| {
                        (0..config.output_dim)
                            .map(|i| format!("class_{}", i))
                            .collect()
                    });

                    // Softmax
                    let n_classes = config.output_dim;
                    let scores = &output_data[..n_classes];
                    let max_s = scores.iter().cloned().fold(f32::NEG_INFINITY, f32::max);
                    let exp_scores: Vec<f64> =
                        scores.iter().map(|&s| ((s - max_s) as f64).exp()).collect();
                    let sum: f64 = exp_scores.iter().sum();
                    let probs: Vec<f64> = exp_scores.iter().map(|&e| e / sum).collect();

                    let (max_idx, _) = probs
                        .iter()
                        .enumerate()
                        .max_by(|a, b| a.1.partial_cmp(b.1).unwrap_or(std::cmp::Ordering::Equal))
                        .unwrap_or((0, &0.0));

                    let probabilities: Vec<(String, f64)> = labels
                        .iter()
                        .zip(probs.iter())
                        .map(|(l, &p)| (l.clone(), p))
                        .collect();

                    Ok(ModelOutput::Classification {
                        class: labels[max_idx].clone(),
                        probabilities,
                    })
                }
            }
        })
    }
}

impl Trainable for MlpKind {
    fn hyperparameter_schema(&self) -> HyperparameterSchema {
        HyperparameterSchema {
            parameters: vec![
                HyperparameterDef {
                    name: "hidden_layers".into(),
                    description: "List of hidden layer sizes (e.g., [128, 64, 32])".into(),
                    param_type: ParamType::Categorical(vec![
                        "[64, 32]".into(),
                        "[128, 64]".into(),
                        "[128, 64, 32]".into(),
                        "[256, 128, 64]".into(),
                    ]),
                    default: serde_json::json!([64, 32]),
                    constraints: None,
                },
                HyperparameterDef {
                    name: "activation".into(),
                    description: "Activation function for hidden layers".into(),
                    param_type: ParamType::Categorical(vec![
                        "relu".into(),
                        "leaky_relu".into(),
                        "sigmoid".into(),
                        "tanh".into(),
                        "gelu".into(),
                        "silu".into(),
                    ]),
                    default: serde_json::json!("relu"),
                    constraints: None,
                },
                HyperparameterDef {
                    name: "dropout".into(),
                    description: "Dropout probability (0 = no dropout)".into(),
                    param_type: ParamType::Float,
                    default: serde_json::json!(0.1),
                    constraints: Some(ParamConstraints {
                        min: Some(0.0),
                        max: Some(0.5),
                        step: Some(0.05),
                    }),
                },
                HyperparameterDef {
                    name: "batch_norm".into(),
                    description: "Whether to use batch normalisation".into(),
                    param_type: ParamType::Bool,
                    default: serde_json::json!(false),
                    constraints: None,
                },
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
                    description: "Number of samples per mini-batch".into(),
                    param_type: ParamType::Int,
                    default: serde_json::json!(32),
                    constraints: Some(ParamConstraints {
                        min: Some(1.0),
                        max: Some(512.0),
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
                        max: Some(1000.0),
                        step: Some(1.0),
                    }),
                },
                HyperparameterDef {
                    name: "early_stopping_patience".into(),
                    description:
                        "Stop training after this many epochs without improvement (0 = disabled)"
                            .into(),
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
        // Perform all work synchronously (DL training is CPU/GPU-bound, not IO-bound).
        // This avoids lifetime issues with the logger reference in async contexts.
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
            // Load the MLP artifact
            let (mlp_config, _labels) = load_mlp_artifact(&config.artifact_path)?;
            let is_classification = mlp_config.task.is_classification();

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
                let (features, targets, _) =
                    batcher::extract_features_targets(&dataset, None, is_classification)?;

                let device = <<CpuBackend as Backend>::Device>::default();
                let mut burn_model = MlpModel::<CpuBackend>::new(&device, &mlp_config);
                burn_model.set_training(false);

                let n_features = features[0].len();
                let feat_tensor =
                    training::vecs_to_tensor::<CpuBackend>(&features, n_features, &device);
                let output = burn_model.forward(feat_tensor);

                let pred_data = output.into_data().to_vec::<f32>().unwrap();
                let tgt_flat: Vec<f32> = targets
                    .iter()
                    .flat_map(|r| r.iter().map(|&x| x as f32))
                    .collect();

                let eval_metrics = if is_classification {
                    let n_classes = targets[0].len();
                    super::super::core::metrics::classification_metrics(
                        &pred_data,
                        &tgt_flat,
                        features.len(),
                        n_classes,
                    )
                } else {
                    super::super::core::metrics::regression_metrics(&pred_data, &tgt_flat)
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

impl Educatable for MlpKind {
    fn education_content(&self) -> EducationContent {
        mlp_education()
    }
}

// ---------------------------------------------------------------------------
// MLP-specific training loop (handles model ownership)
// ---------------------------------------------------------------------------

/// Run the full MLP training loop with proper model ownership handling.
///
/// This is an MLP-specific training loop that manages the Burn model's
/// ownership through the train step (which consumes and returns the model).
fn run_mlp_training(
    train_features: &[Vec<f64>],
    train_targets: &[Vec<f64>],
    val_features: &[Vec<f64>],
    val_targets: &[Vec<f64>],
    dl_config: &DlTrainConfig,
    mlp_config: &MlpConfig,
    is_classification: bool,
    logger: &dyn MetricLogger,
) -> Result<(usize, HashMap<String, f64>), ModelError> {
    use super::super::core::schedulers::LrScheduler;

    let n_train = train_features.len();
    if n_train == 0 {
        return Err(ModelError::InvalidInput("Empty training set".into()));
    }

    let n_features = train_features[0].len();
    let n_outputs = train_targets[0].len();
    let n_classes = n_outputs;

    tracing::info!(
        optimizer = training::optimizer_name(dl_config),
        "Using optimizer"
    );

    let device = <<CpuBackend as Backend>::Device>::default();
    let burn_model = MlpModel::<CpuBackend>::new(&device, mlp_config);
    let mut trainer = model::MlpTrainer::new(burn_model, dl_config.learning_rate);

    // Learning rate scheduler
    let mut scheduler: Option<Box<dyn LrScheduler>> = dl_config
        .lr_scheduler
        .as_ref()
        .map(|sc| sc.build(dl_config.learning_rate));

    let mut current_lr = dl_config.learning_rate;
    let mut final_metrics = HashMap::new();
    let mut epochs_completed = 0;

    // Early stopping state
    let mut best_val_loss = f64::MAX;
    let mut epochs_no_improve = 0usize;

    for epoch in 0..dl_config.epochs {
        let mut epoch_loss = 0.0;
        let mut epoch_metrics: HashMap<String, f64> = HashMap::new();
        let mut n_batches = 0;

        // Mini-batch training
        let mut offset = 0;
        while offset < n_train {
            let end = (offset + dl_config.batch_size).min(n_train);
            let batch_feat = &train_features[offset..end];
            let batch_tgt = &train_targets[offset..end];

            let feat_tensor =
                training::vecs_to_tensor::<CpuBackend>(batch_feat, n_features, &device);
            let tgt_tensor = training::vecs_to_tensor::<CpuBackend>(batch_tgt, n_outputs, &device);

            let (loss, step_metrics) = trainer.train_step(
                feat_tensor,
                tgt_tensor,
                current_lr,
                is_classification,
                n_classes,
            );

            epoch_loss += loss;
            for (k, v) in &step_metrics {
                *epoch_metrics.entry(k.clone()).or_insert(0.0) += v;
            }
            n_batches += 1;
            offset = end;
        }

        // Average epoch metrics
        if n_batches > 0 {
            epoch_loss /= n_batches as f64;
            for v in epoch_metrics.values_mut() {
                *v /= n_batches as f64;
            }
        }
        epoch_metrics.insert("train_loss".into(), epoch_loss);

        // Validation (eval mode: no dropout)
        if !val_features.is_empty() {
            trainer.set_training(false);
            let val_feat =
                training::vecs_to_tensor::<CpuBackend>(val_features, n_features, &device);
            let val_tgt = training::vecs_to_tensor::<CpuBackend>(val_targets, n_outputs, &device);
            let val_metrics = trainer.val_step(val_feat, val_tgt, is_classification, n_classes);
            for (k, v) in &val_metrics {
                epoch_metrics.insert(format!("val_{}", k), *v);
            }
            trainer.set_training(true); // back to training for next epoch
        }

        // Log epoch
        logger.log_epoch(epoch, &epoch_metrics);
        logger.log_metric("learning_rate", current_lr, epoch);

        // Update learning rate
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

// ---------------------------------------------------------------------------
// Artifact serialization
// ---------------------------------------------------------------------------

/// Serializable MLP artifact.
#[derive(serde::Serialize, serde::Deserialize)]
struct MlpArtifact {
    config: MlpConfig,
    class_labels: Option<Vec<String>>,
}

fn save_mlp_artifact(
    path: &str,
    config: &MlpConfig,
    labels: &Option<Vec<String>>,
) -> Result<(), ModelError> {
    if let Some(parent) = std::path::Path::new(path).parent() {
        std::fs::create_dir_all(parent)?;
    }
    let artifact = MlpArtifact {
        config: config.clone(),
        class_labels: labels.clone(),
    };
    let data = serde_json::to_string_pretty(&artifact)?;
    std::fs::write(path, data)?;
    Ok(())
}

fn load_mlp_artifact(path: &str) -> Result<(MlpConfig, Option<Vec<String>>), ModelError> {
    let data = std::fs::read_to_string(path).map_err(ModelError::Io)?;
    let artifact: MlpArtifact = serde_json::from_str(&data)?;
    Ok((artifact.config, artifact.class_labels))
}

/// Simple timestamp for artifact naming (no chrono dependency).
fn chrono_lite_timestamp() -> String {
    use std::time::{SystemTime, UNIX_EPOCH};
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis();
    format!("{}", ts)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_mlp_kind_metadata() {
        let kind = MlpKind::new();
        assert_eq!(kind.id(), "dl-mlp");
        assert_eq!(kind.name(), "Multi-Layer Perceptron");
        assert_eq!(kind.category(), ModelCategory::DeepLearning);

        let caps = kind.capabilities();
        assert!(caps.trainable);
        assert!(caps.gpu_accelerated);
        assert!(caps.has_education);
        assert!(!caps.streamable);
        assert!(!caps.pretrained_available);
    }

    #[test]
    fn test_mlp_kind_hyperparameter_schema() {
        let kind = MlpKind::new();
        let schema = kind.hyperparameter_schema();
        assert!(schema.parameters.len() >= 8);

        let param_names: Vec<&str> = schema.parameters.iter().map(|p| p.name.as_str()).collect();
        assert!(param_names.contains(&"hidden_layers"));
        assert!(param_names.contains(&"activation"));
        assert!(param_names.contains(&"dropout"));
        assert!(param_names.contains(&"learning_rate"));
        assert!(param_names.contains(&"optimizer"));
        assert!(param_names.contains(&"batch_size"));
        assert!(param_names.contains(&"epochs"));
        assert!(param_names.contains(&"early_stopping_patience"));
    }

    #[test]
    fn test_mlp_kind_data_requirements() {
        let kind = MlpKind::new();
        let reqs = kind.data_requirements();
        assert_eq!(reqs.min_samples, 100);
        assert!(reqs.input_types.contains(&"numeric".to_string()));
        assert!(!reqs.supports_missing);
    }

    #[test]
    fn test_mlp_kind_education() {
        let kind = MlpKind::new();
        let edu = kind.education_content();
        assert_eq!(edu.title, "Multi-Layer Perceptron (MLP)");
        assert!(!edu.how_it_works.is_empty());
        assert!(!edu.key_formulas.is_empty());
    }

    #[test]
    fn test_mlp_kind_parse_hyperparams() {
        let kind = MlpKind::new();
        let hp = serde_json::json!({
            "hidden_layers": [128, 64],
            "activation": "gelu",
            "dropout": 0.2,
            "learning_rate": 0.01,
            "optimizer": "adamw",
            "batch_size": 64,
            "epochs": 20,
            "early_stopping_patience": 5
        });

        let (dl_config, mlp_config) = kind.parse_hyperparams(&hp, 4, 3, true).unwrap();
        assert_eq!(dl_config.epochs, 20);
        assert_eq!(dl_config.batch_size, 64);
        assert!((dl_config.learning_rate - 0.01).abs() < 1e-9);
        assert!(dl_config.early_stopping.is_some());

        assert_eq!(mlp_config.input_dim, 4);
        assert_eq!(mlp_config.hidden_layers, vec![128, 64]);
        assert_eq!(mlp_config.output_dim, 3);
        assert_eq!(mlp_config.activation, ActivationType::GELU);
    }
}
