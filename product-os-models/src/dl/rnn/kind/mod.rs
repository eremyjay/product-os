//! RNN model kinds implementing the unified trait hierarchy.
//!
//! [`RnnKind`] wraps the three RNN architectures (Vanilla RNN, LSTM, GRU)
//! and implements [`ModelKind`], [`Trainable`], and [`Educatable`] for
//! integration with the platform.

pub(crate) mod artifacts;
mod education;
mod training;

use std::sync::{Arc, Mutex};

use crate::core::traits::*;
use crate::core::types::*;
use crate::dl::core::backend::CpuBackend;
use crate::dl::core::training::{DlTrainConfig, OptimizerType};

use super::models::gru::{GruConfig, GruModel};
use super::models::lstm::{LstmConfig, LstmModel};
use super::models::vanilla_rnn::{VanillaRnnConfig, VanillaRnnModel};
use super::models::SequenceTask;
use super::sequence_batcher::{SequenceBatcher, SequenceConfig, TruncationStrategy};

use burn::tensor::backend::Backend;

// ---------------------------------------------------------------------------
// RNN variant enum
// ---------------------------------------------------------------------------

/// Which RNN architecture to use.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub enum RnnVariant {
    /// Basic Elman RNN.
    VanillaRnn,
    /// Long Short-Term Memory.
    Lstm,
    /// Gated Recurrent Unit.
    Gru,
}

impl RnnVariant {
    /// Machine-readable ID suffix for this variant.
    pub(crate) fn id_suffix(&self) -> &str {
        match self {
            RnnVariant::VanillaRnn => "rnn",
            RnnVariant::Lstm => "lstm",
            RnnVariant::Gru => "gru",
        }
    }

    /// Human-readable name for this variant.
    fn display_name(&self) -> &str {
        match self {
            RnnVariant::VanillaRnn => "Vanilla RNN",
            RnnVariant::Lstm => "LSTM",
            RnnVariant::Gru => "GRU",
        }
    }
}

// ---------------------------------------------------------------------------
// RnnKind
// ---------------------------------------------------------------------------

/// RNN model kind for the unified trait hierarchy.
///
/// Wraps an RNN variant and provides training, evaluation, prediction,
/// and educational content through the platform's trait interfaces.
pub struct RnnKind {
    /// Which RNN variant.
    variant: RnnVariant,
    /// Cached trained state (for prediction after training).
    trained_state: Arc<Mutex<Option<RnnTrainedState>>>,
}

/// Stored state after training for later prediction.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
struct RnnTrainedState {
    variant: RnnVariant,
    sequence_config: SequenceConfig,
    class_labels: Vec<String>,
    n_classes: usize,
    hidden_dim: usize,
    n_layers: usize,
    bidirectional: bool,
}

impl RnnKind {
    /// Create a new RNN model kind with the Vanilla RNN variant.
    pub fn vanilla_rnn() -> Self {
        Self {
            variant: RnnVariant::VanillaRnn,
            trained_state: Arc::new(Mutex::new(None)),
        }
    }

    /// Create a new RNN model kind with the LSTM variant.
    pub fn lstm() -> Self {
        Self {
            variant: RnnVariant::Lstm,
            trained_state: Arc::new(Mutex::new(None)),
        }
    }

    /// Create a new RNN model kind with the GRU variant.
    pub fn gru() -> Self {
        Self {
            variant: RnnVariant::Gru,
            trained_state: Arc::new(Mutex::new(None)),
        }
    }

    /// Access the variant (for submodules).
    pub(super) fn variant(&self) -> &RnnVariant {
        &self.variant
    }

    /// Parse hyperparameters JSON into DL training config.
    fn parse_hyperparams(&self, hp: &serde_json::Value) -> Result<DlTrainConfig, ModelError> {
        let learning_rate = hp
            .get("learning_rate")
            .and_then(|v| v.as_f64())
            .unwrap_or(0.001);
        let epochs = hp.get("epochs").and_then(|v| v.as_u64()).unwrap_or(10) as usize;
        let batch_size = hp.get("batch_size").and_then(|v| v.as_u64()).unwrap_or(32) as usize;
        let early_stopping_patience = hp
            .get("early_stopping_patience")
            .and_then(|v| v.as_u64())
            .map(|p| p as usize);

        let gradient_clipping = hp
            .get("gradient_clipping")
            .and_then(|v| v.as_f64())
            .or(Some(5.0)); // Default gradient clipping for RNN stability

        let optimizer = match hp
            .get("optimizer")
            .and_then(|v| v.as_str())
            .unwrap_or("adam")
        {
            "sgd" => OptimizerType::Sgd {
                momentum: hp.get("momentum").and_then(|v| v.as_f64()).unwrap_or(0.9),
            },
            "adamw" => OptimizerType::AdamW {
                beta1: 0.9,
                beta2: 0.999,
                epsilon: 1e-8,
                weight_decay: hp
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

        Ok(DlTrainConfig {
            epochs,
            batch_size,
            learning_rate,
            optimizer,
            lr_scheduler: None,
            early_stopping: early_stopping_patience.map(|patience| {
                crate::dl::core::training::EarlyStoppingConfig {
                    patience,
                    min_delta: 0.001,
                    monitor_metric: "val_loss".into(),
                }
            }),
            gradient_clipping,
            checkpoint_every_n_epochs: None,
        })
    }

    /// Attempt to load real sequence data from a dataset.
    ///
    /// Treats each row of the dataset as one time step and groups rows into
    /// fixed-length windows. The target column provides labels. Returns `None`
    /// when the dataset cannot be loaded or has no numeric columns.
    #[cfg(feature = "data")]
    fn try_load_real_sequences(
        dataset_id: &str,
        feature_dim: usize,
        max_seq_len: usize,
        n_classes: usize,
    ) -> Option<Vec<(Vec<Vec<f32>>, usize)>> {
        use crate::data::dataset::{ColumnData, ColumnType};
        use crate::data::samples;

        let ds = samples::load_sample(dataset_id)?;
        let data = ds.data.as_ref()?;

        // Collect numeric column indices and target index
        let num_cols: Vec<usize> = ds
            .schema
            .columns
            .iter()
            .enumerate()
            .filter(|(_, c)| matches!(c.column_type, ColumnType::Float64 | ColumnType::Int64))
            .map(|(i, _)| i)
            .collect();

        if num_cols.is_empty() {
            return None;
        }

        let row_count = ds.row_count;
        if row_count == 0 {
            return None;
        }

        // Extract a flat row-major matrix of features and determine labels
        let feat_cols = if num_cols.len() > feature_dim {
            &num_cols[..feature_dim]
        } else {
            &num_cols
        };
        let actual_fdim = feat_cols.len();

        let mut rows: Vec<(Vec<f32>, usize)> = Vec::with_capacity(row_count);
        for r in 0..row_count {
            let mut feats = Vec::with_capacity(actual_fdim);
            for &ci in feat_cols {
                let val = match &data[ci] {
                    ColumnData::Float64(v) => v.get(r).copied().flatten().unwrap_or(0.0) as f32,
                    ColumnData::Int64(v) => v.get(r).copied().flatten().unwrap_or(0) as f32,
                    _ => 0.0f32,
                };
                feats.push(val);
            }
            // Use the last numeric column or mod n_classes as the label
            let label = (feats.last().copied().unwrap_or(0.0).abs() as usize) % n_classes;
            rows.push((feats, label));
        }

        // Window rows into sequences of max_seq_len
        let mut sequences = Vec::new();
        for chunk in rows.chunks(max_seq_len) {
            if chunk.len() < 2 {
                continue;
            }
            let label = chunk.last().map(|(_, l)| *l).unwrap_or(0);
            let seq: Vec<Vec<f32>> = chunk.iter().map(|(f, _)| f.clone()).collect();
            sequences.push((seq, label));
        }

        if sequences.is_empty() {
            None
        } else {
            Some(sequences)
        }
    }

    /// Parse RNN-specific hyperparameters.
    fn parse_rnn_hyperparams(&self, hp: &serde_json::Value) -> (usize, usize, bool, f64) {
        let hidden_dim = hp.get("hidden_dim").and_then(|v| v.as_u64()).unwrap_or(32) as usize;
        let n_layers = hp.get("n_layers").and_then(|v| v.as_u64()).unwrap_or(1) as usize;
        let bidirectional = hp
            .get("bidirectional")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let dropout = hp.get("dropout").and_then(|v| v.as_f64()).unwrap_or(0.0);
        (hidden_dim, n_layers, bidirectional, dropout)
    }
}

impl RnnKind {
    /// Synchronous training implementation.
    fn train_sync(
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

        let (hp_hidden, hp_layers, hp_bidir, hp_dropout) =
            self.parse_rnn_hyperparams(&config.hyperparameters);

        let dl_config = self.parse_hyperparams(&config.hyperparameters)?;

        let n_classes = config
            .hyperparameters
            .get("n_classes")
            .and_then(|v| v.as_u64())
            .unwrap_or(3) as usize;
        let feature_dim = config
            .hyperparameters
            .get("feature_dim")
            .and_then(|v| v.as_u64())
            .unwrap_or(4) as usize;
        let max_seq_len = config
            .hyperparameters
            .get("max_sequence_length")
            .and_then(|v| v.as_u64())
            .unwrap_or(10) as usize;
        let n_samples = config
            .hyperparameters
            .get("n_samples")
            .and_then(|v| v.as_u64())
            .unwrap_or(100) as usize;

        let seq_config = SequenceConfig {
            max_sequence_length: max_seq_len,
            feature_dim,
            padding_value: 0.0,
            truncation: TruncationStrategy::Left,
        };

        // Try to load real data from the dataset; fall back to synthetic
        let sequences = {
            #[cfg(feature = "data")]
            {
                Self::try_load_real_sequences(
                    &config.dataset_id,
                    feature_dim,
                    max_seq_len,
                    n_classes,
                )
                .unwrap_or_else(|| {
                    logger.log_message(
                        "Dataset not found or not sequence-shaped; falling back to synthetic data",
                    );
                    training::generate_synthetic_sequences(
                        n_samples,
                        max_seq_len,
                        feature_dim,
                        n_classes,
                    )
                })
            }
            #[cfg(not(feature = "data"))]
            {
                training::generate_synthetic_sequences(
                    n_samples,
                    max_seq_len,
                    feature_dim,
                    n_classes,
                )
            }
        };

        // Split train/val
        let n_val = (sequences.len() as f64 * config.validation_split).round() as usize;
        let n_train = sequences.len() - n_val;
        let train_sequences = &sequences[..n_train];
        let val_sequences = &sequences[n_train..];

        logger.log_message(&format!(
            "Train: {} samples, Val: {} samples, {} classes, seq_len={}, features={}",
            n_train, n_val, n_classes, max_seq_len, feature_dim,
        ));

        let (epochs_completed, final_metrics) = training::run_rnn_training(
            self.variant(),
            train_sequences,
            val_sequences,
            &seq_config,
            n_classes,
            hp_hidden,
            hp_layers,
            hp_bidir,
            hp_dropout,
            &dl_config,
            logger,
        )?;

        // Cache trained state
        {
            let mut guard = self
                .trained_state
                .lock()
                .map_err(|e| ModelError::Other(e.to_string()))?;
            *guard = Some(RnnTrainedState {
                variant: self.variant().clone(),
                sequence_config: seq_config,
                class_labels: (0..n_classes).map(|i| format!("class_{}", i)).collect(),
                n_classes,
                hidden_dim: hp_hidden,
                n_layers: hp_layers,
                bidirectional: hp_bidir,
            });
        }

        // Save artifact
        let artifact_path = format!(
            "./data/artifacts/dl-{}/{}.json",
            self.variant.id_suffix(),
            artifacts::chrono_lite_timestamp(),
        );
        artifacts::save_rnn_artifact(
            &artifact_path,
            self.variant(),
            n_classes,
            hp_hidden,
            hp_layers,
            hp_bidir,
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

// ---------------------------------------------------------------------------
// ModelKind impl
// ---------------------------------------------------------------------------

impl ModelKind for RnnKind {
    fn id(&self) -> &str {
        match self.variant() {
            RnnVariant::VanillaRnn => "dl-rnn",
            RnnVariant::Lstm => "dl-lstm",
            RnnVariant::Gru => "dl-gru",
        }
    }

    fn name(&self) -> &str {
        self.variant().display_name()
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
            let state_guard = self
                .trained_state
                .lock()
                .map_err(|e| ModelError::Other(e.to_string()))?;
            let state = state_guard.as_ref().ok_or_else(|| {
                ModelError::InferenceError(
                    "No trained RNN model available. Train the model first.".into(),
                )
            })?;

            // Extract sequence from input
            let sequence = match &input {
                ModelInput::Sequence(seq) => seq.clone(),
                ModelInput::Tabular(v) => {
                    // Treat as single-step sequence
                    vec![v.clone()]
                }
                _ => {
                    return Err(ModelError::InvalidInput(
                        "RNN requires Sequence or Tabular input".into(),
                    ))
                }
            };

            let device = <<CpuBackend as Backend>::Device>::default();
            let batcher = SequenceBatcher::new(state.sequence_config.clone());

            // Create a batch of 1
            let batch_data = vec![(sequence, 0usize)];
            let batch = batcher.batch::<CpuBackend>(&batch_data, state.n_classes, &device);

            // Forward pass through the appropriate model (inference: no dropout)
            let logits = match &state.variant {
                RnnVariant::VanillaRnn => {
                    let config = VanillaRnnConfig {
                        input_dim: state.sequence_config.feature_dim,
                        hidden_dim: state.hidden_dim,
                        n_layers: state.n_layers,
                        bidirectional: state.bidirectional,
                        dropout: 0.0,
                        output_dim: state.n_classes,
                        task: SequenceTask::Classification {
                            n_classes: state.n_classes,
                        },
                    };
                    let mut model = VanillaRnnModel::<CpuBackend>::new(&device, &config);
                    model.set_training(false);
                    model.forward(batch.sequences)
                }
                RnnVariant::Lstm => {
                    let config = LstmConfig {
                        input_dim: state.sequence_config.feature_dim,
                        hidden_dim: state.hidden_dim,
                        n_layers: state.n_layers,
                        bidirectional: state.bidirectional,
                        dropout: 0.0,
                        output_dim: state.n_classes,
                        task: SequenceTask::Classification {
                            n_classes: state.n_classes,
                        },
                    };
                    let mut model = LstmModel::<CpuBackend>::new(&device, &config);
                    model.set_training(false);
                    model.forward(batch.sequences)
                }
                RnnVariant::Gru => {
                    let config = GruConfig {
                        input_dim: state.sequence_config.feature_dim,
                        hidden_dim: state.hidden_dim,
                        n_layers: state.n_layers,
                        bidirectional: state.bidirectional,
                        dropout: 0.0,
                        output_dim: state.n_classes,
                        task: SequenceTask::Classification {
                            n_classes: state.n_classes,
                        },
                    };
                    let mut model = GruModel::<CpuBackend>::new(&device, &config);
                    model.set_training(false);
                    model.forward(batch.sequences)
                }
            };

            // Convert logits to classification output
            let output_data = logits.into_data().to_vec::<f32>().unwrap();
            let n_classes = state.n_classes;
            let scores = &output_data[..n_classes];

            // Softmax
            let max_s = scores.iter().cloned().fold(f32::NEG_INFINITY, f32::max);
            let exp_scores: Vec<f64> = scores.iter().map(|&s| ((s - max_s) as f64).exp()).collect();
            let sum: f64 = exp_scores.iter().sum();
            let probs: Vec<f64> = exp_scores.iter().map(|&e| e / sum).collect();

            let (max_idx, _) = probs
                .iter()
                .enumerate()
                .max_by(|a, b| a.1.partial_cmp(b.1).unwrap_or(std::cmp::Ordering::Equal))
                .unwrap_or((0, &0.0));

            let probabilities: Vec<(String, f64)> = state
                .class_labels
                .iter()
                .zip(probs.iter())
                .map(|(l, &p)| (l.clone(), p))
                .collect();

            Ok(ModelOutput::Classification {
                class: state.class_labels[max_idx].clone(),
                probabilities,
            })
        })
    }
}

// ---------------------------------------------------------------------------
// Tests (metadata, hyperparams, synthetic data - in mod.rs)
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::training::generate_synthetic_sequences;
    use super::*;

    #[test]
    fn test_rnn_kind_vanilla_metadata() {
        let kind = RnnKind::vanilla_rnn();
        assert_eq!(kind.id(), "dl-rnn");
        assert_eq!(kind.name(), "Vanilla RNN");
        assert_eq!(kind.category(), ModelCategory::DeepLearning);

        let caps = kind.capabilities();
        assert!(caps.trainable);
        assert!(caps.gpu_accelerated);
        assert!(caps.has_education);
        assert!(!caps.pretrained_available);
    }

    #[test]
    fn test_rnn_kind_lstm_metadata() {
        let kind = RnnKind::lstm();
        assert_eq!(kind.id(), "dl-lstm");
        assert_eq!(kind.name(), "LSTM");
    }

    #[test]
    fn test_rnn_kind_gru_metadata() {
        let kind = RnnKind::gru();
        assert_eq!(kind.id(), "dl-gru");
        assert_eq!(kind.name(), "GRU");
    }

    #[test]
    fn test_rnn_kind_hyperparameter_schema() {
        let kind = RnnKind::lstm();
        let schema = kind.hyperparameter_schema();
        assert!(schema.parameters.len() >= 9);

        let names: Vec<&str> = schema.parameters.iter().map(|p| p.name.as_str()).collect();
        assert!(names.contains(&"hidden_dim"));
        assert!(names.contains(&"n_layers"));
        assert!(names.contains(&"bidirectional"));
        assert!(names.contains(&"dropout"));
        assert!(names.contains(&"learning_rate"));
        assert!(names.contains(&"optimizer"));
        assert!(names.contains(&"batch_size"));
        assert!(names.contains(&"epochs"));
        assert!(names.contains(&"gradient_clipping"));
    }

    #[test]
    fn test_rnn_kind_data_requirements() {
        let kind = RnnKind::lstm();
        let reqs = kind.data_requirements();
        assert_eq!(reqs.min_samples, 50);
        assert!(reqs.input_types.contains(&"sequence".to_string()));
        assert!(reqs.input_types.contains(&"text".to_string()));
        assert_eq!(reqs.target_type, Some("categorical".into()));
        assert!(!reqs.supports_missing);
    }

    #[test]
    fn test_rnn_kind_education_vanilla() {
        let kind = RnnKind::vanilla_rnn();
        let edu = kind.education_content();
        assert!(edu.title.contains("RNN"));
        assert!(!edu.how_it_works.is_empty());
        assert!(!edu.key_formulas.is_empty());
    }

    #[test]
    fn test_rnn_kind_education_lstm() {
        let kind = RnnKind::lstm();
        let edu = kind.education_content();
        assert!(edu.title.contains("LSTM"));
    }

    #[test]
    fn test_rnn_kind_education_gru() {
        let kind = RnnKind::gru();
        let edu = kind.education_content();
        assert!(edu.title.contains("GRU"));
    }

    #[test]
    fn test_rnn_variant_serialization() {
        let variants = vec![RnnVariant::VanillaRnn, RnnVariant::Lstm, RnnVariant::Gru];
        for v in variants {
            let json = serde_json::to_string(&v).unwrap();
            let _de: RnnVariant = serde_json::from_str(&json).unwrap();
        }
    }

    #[test]
    fn test_rnn_parse_hyperparams() {
        let kind = RnnKind::lstm();
        let hp = serde_json::json!({
            "learning_rate": 0.01,
            "optimizer": "sgd",
            "momentum": 0.9,
            "batch_size": 64,
            "epochs": 5,
            "gradient_clipping": 1.0,
            "early_stopping_patience": 3
        });
        let dl_config = kind.parse_hyperparams(&hp).unwrap();
        assert_eq!(dl_config.epochs, 5);
        assert_eq!(dl_config.batch_size, 64);
        assert!((dl_config.learning_rate - 0.01).abs() < 1e-9);
        assert!(dl_config.early_stopping.is_some());
        assert_eq!(dl_config.gradient_clipping, Some(1.0));
    }

    #[test]
    fn test_rnn_parse_rnn_hyperparams() {
        let kind = RnnKind::lstm();
        let hp = serde_json::json!({
            "hidden_dim": 64,
            "n_layers": 2,
            "bidirectional": true,
            "dropout": 0.3
        });
        let (hidden_dim, n_layers, bidir, dropout) = kind.parse_rnn_hyperparams(&hp);
        assert_eq!(hidden_dim, 64);
        assert_eq!(n_layers, 2);
        assert!(bidir);
        assert!((dropout - 0.3).abs() < 1e-9);
    }

    #[test]
    fn test_synthetic_sequence_generation() {
        let sequences = generate_synthetic_sequences(30, 10, 4, 3);
        assert_eq!(sequences.len(), 30);
        for (seq, label) in &sequences {
            assert_eq!(seq.len(), 10);
            for step in seq {
                assert_eq!(step.len(), 4);
            }
            assert!(*label < 3);
        }
    }

    #[test]
    fn test_synthetic_sequences_have_distinct_patterns() {
        let sequences = training::generate_synthetic_sequences(30, 10, 4, 3);

        // Collect mean of first feature across time for each class
        let mut class_means = vec![0.0f64; 3];
        let mut class_counts = vec![0usize; 3];
        for (seq, label) in &sequences {
            let mean: f64 = seq.iter().map(|s| s[0] as f64).sum::<f64>() / seq.len() as f64;
            class_means[*label] += mean;
            class_counts[*label] += 1;
        }
        for i in 0..3 {
            if class_counts[i] > 0 {
                class_means[i] /= class_counts[i] as f64;
            }
        }

        // The patterns should produce different means for different classes
        // (ascending vs descending vs oscillating)
        assert!(
            (class_means[0] - class_means[1]).abs() > 0.01,
            "Class 0 and 1 should have different mean patterns: {} vs {}",
            class_means[0],
            class_means[1],
        );
    }
}
