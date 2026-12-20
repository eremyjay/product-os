//! Inference engine for Burn deep learning models.
//!
//! Loads JSON-serialized model artifacts produced by the `dl` module and runs
//! forward-pass inference using the Burn NdArray backend (no autodiff needed).
//!
//! # Architecture Dispatch
//!
//! Models fall into two categories:
//!
//! 1. **Directly supported** — MLP, CNN, RNN, Transformer. These are loaded
//!    into `BurnInferenceEngine` and inference runs entirely inside this
//!    engine via `predict()` / `predict_batch()`.
//!
//! 2. **Kind-delegated** — Autoencoder, Embedding, GAN, U-Net, Seq2Seq,
//!    YOLO, GNN, Diffusion, TFT, Multi-Task. Their artifacts are
//!    registered as `GenericDl` variants. Inference for these architectures
//!    is handled by each kind's own `predict()` method (accessed through
//!    the `ModelKind` trait) because they require architecture-specific
//!    forward passes (e.g., reverse diffusion, encoder-decoder, adversarial
//!    generation).
//!
//! # Example
//!
//! ```rust,ignore
//! use product_os_models::inference::BurnInferenceEngine;
//! use product_os_models::inference::InferenceEngine;
//! use product_os_models::core::types::ModelInput;
//!
//! let mut engine = BurnInferenceEngine::new();
//! engine.load("./data/artifacts/dl-mlp/model.json")?;
//!
//! let output = engine.predict(ModelInput::Tabular(vec![1.0, 2.0, 3.0, 4.0]))?;
//! println!("{:?}", output);
//! ```

use crate::core::traits::ArtifactFormat;
use crate::core::types::{ModelError, ModelInput, ModelOutput};

use crate::dl::core::backend::CpuBackend;
use burn::tensor::backend::Backend;

use super::engine::{InferenceEngine, InferenceMetadata};

// ---------------------------------------------------------------------------
// MLP artifact schema (mirrors dl::mlp::kind::MlpArtifact)
// ---------------------------------------------------------------------------

/// Serializable MLP artifact loaded from disk.
#[derive(serde::Serialize, serde::Deserialize)]
struct MlpArtifact {
    config: crate::dl::mlp::model::MlpConfig,
    class_labels: Option<Vec<String>>,
}

/// The loaded model state kept in memory.
enum LoadedBurnModel {
    /// An MLP model loaded with its config and optional class labels.
    Mlp {
        config: crate::dl::mlp::model::MlpConfig,
        class_labels: Option<Vec<String>>,
    },
    #[cfg(feature = "dl-cnn")]
    Cnn {
        artifact: crate::dl::cnn::kind::artifacts::CnnArtifact,
    },
    #[cfg(feature = "dl-rnn")]
    Rnn {
        artifact: crate::dl::rnn::kind::artifacts::RnnArtifact,
    },
    #[cfg(feature = "dl-transformer")]
    Transformer {
        artifact: crate::dl::transformer::kind::artifacts::TransformerArtifact,
    },
    /// Generic JSON artifact for architectures where inference is delegated
    /// to the kind's own `predict()` method (autoencoder, embedding, GAN,
    /// U-Net, seq2seq, YOLO, GNN, diffusion, TFT, multi-task).
    GenericDl { kind_id: String, _raw_json: String },
}

/// Inference engine for Burn deep learning models.
///
/// Supports direct inference for MLP, CNN, RNN, and Transformer models.
/// Other architectures (autoencoder, GAN, diffusion, etc.) load as
/// `GenericDl` and should be invoked via their kind's `predict()` method.
pub struct BurnInferenceEngine {
    /// The loaded model state.
    model: Option<LoadedBurnModel>,
    /// Metadata about the loaded model.
    metadata: Option<InferenceMetadata>,
}

impl BurnInferenceEngine {
    /// Create a new engine with no model loaded.
    pub fn new() -> Self {
        Self {
            model: None,
            metadata: None,
        }
    }

    /// Predict with an MLP model.
    fn predict_mlp(
        config: &crate::dl::mlp::model::MlpConfig,
        class_labels: &Option<Vec<String>>,
        features: &[Vec<f64>],
    ) -> Result<Vec<ModelOutput>, ModelError> {
        use crate::dl::core::training::vecs_to_tensor;
        use crate::dl::mlp::model::{MlpModel, TaskType};

        let device = <<CpuBackend as Backend>::Device>::default();
        let burn_model = MlpModel::<CpuBackend>::new(&device, config);

        let n_features = config.input_dim;
        let feat_tensor = vecs_to_tensor::<CpuBackend>(features, n_features, &device);
        let output = burn_model.forward(feat_tensor);

        let output_data = output.into_data().to_vec::<f32>().map_err(|e| {
            ModelError::InferenceError(format!("Failed to extract output data: {:?}", e))
        })?;

        let mut results = Vec::with_capacity(features.len());

        match config.task {
            TaskType::Regression => {
                for i in 0..features.len() {
                    let idx = i * config.output_dim;
                    let val = output_data.get(idx).copied().unwrap_or(0.0) as f64;
                    results.push(ModelOutput::Regression(val));
                }
            }
            TaskType::BinaryClassification | TaskType::MultiClassification { .. } => {
                let labels = class_labels.clone().unwrap_or_else(|| {
                    (0..config.output_dim)
                        .map(|i| format!("class_{}", i))
                        .collect()
                });

                let n_classes = config.output_dim;
                for i in 0..features.len() {
                    let start = i * n_classes;
                    let end = start + n_classes;
                    let scores = &output_data[start..end];

                    // Softmax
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

                    results.push(ModelOutput::Classification {
                        class: labels[max_idx].clone(),
                        probabilities,
                    });
                }
            }
        }

        Ok(results)
    }

    /// Predict with a CNN model.
    #[cfg(feature = "dl-cnn")]
    fn predict_cnn(
        artifact: &crate::dl::cnn::kind::artifacts::CnnArtifact,
        pixels: &[Vec<f32>],
    ) -> Result<Vec<ModelOutput>, ModelError> {
        use crate::dl::cnn::image_batcher::ImageBatcher;
        use crate::dl::cnn::kind::CnnVariant;
        use crate::dl::cnn::models::resnet::{ResNetStyleCnn, ResNetStyleConfig};
        use crate::dl::cnn::models::simple_cnn::{SimpleCnn, SimpleCnnConfig};
        use crate::dl::cnn::models::vgg::{VggStyleCnn, VggStyleConfig};

        let device = <<CpuBackend as Backend>::Device>::default();
        let batcher = ImageBatcher::new(artifact.image_config.clone(), None, artifact.n_classes);
        let labels_dummy = vec![0usize; pixels.len()];
        let batch = batcher.batch::<CpuBackend>(pixels, &labels_dummy, &device, false);

        let logits = match &artifact.variant {
            CnnVariant::SimpleCnn => {
                let config = SimpleCnnConfig {
                    input_channels: artifact.image_config.channels,
                    n_classes: artifact.n_classes,
                    image_height: artifact.image_config.image_size.0,
                    image_width: artifact.image_config.image_size.1,
                    ..SimpleCnnConfig::mnist_default()
                };
                let mut model = SimpleCnn::<CpuBackend>::new(&device, &config);
                model.set_training(false);
                model.forward(batch.images)
            }
            CnnVariant::VggStyle { .. } => {
                let config = VggStyleConfig {
                    input_channels: artifact.image_config.channels,
                    n_classes: artifact.n_classes,
                    image_height: artifact.image_config.image_size.0,
                    image_width: artifact.image_config.image_size.1,
                    ..VggStyleConfig::mnist_small()
                };
                let mut model = VggStyleCnn::<CpuBackend>::new(&device, &config);
                model.set_training(false);
                model.forward(batch.images)
            }
            CnnVariant::ResNetStyle { .. } => {
                let config = ResNetStyleConfig {
                    input_channels: artifact.image_config.channels,
                    n_classes: artifact.n_classes,
                    image_height: artifact.image_config.image_size.0,
                    image_width: artifact.image_config.image_size.1,
                    ..ResNetStyleConfig::mnist_small()
                };
                let model = ResNetStyleCnn::<CpuBackend>::new(&device, &config);
                model.forward(batch.images)
            }
        };

        let output_data = logits.into_data().to_vec::<f32>().map_err(|e| {
            ModelError::InferenceError(format!("Failed to extract output data: {:?}", e))
        })?;

        let labels = &artifact.class_labels;
        let n_classes = artifact.n_classes;
        let mut results = Vec::with_capacity(pixels.len());

        for i in 0..pixels.len() {
            let start = i * n_classes;
            let end = start + n_classes;
            let scores = &output_data[start..end];

            let max_s = scores.iter().cloned().fold(f32::NEG_INFINITY, f32::max);
            let exp_scores: Vec<f64> = scores.iter().map(|&s| ((s - max_s) as f64).exp()).collect();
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

            results.push(ModelOutput::Classification {
                class: labels[max_idx].clone(),
                probabilities,
            });
        }

        Ok(results)
    }

    /// Predict with an RNN model.
    #[cfg(feature = "dl-rnn")]
    fn predict_rnn(
        artifact: &crate::dl::rnn::kind::artifacts::RnnArtifact,
        sequences: &[Vec<Vec<f32>>],
    ) -> Result<Vec<ModelOutput>, ModelError> {
        use crate::dl::rnn::kind::RnnVariant;
        use crate::dl::rnn::models::gru::{GruConfig, GruModel};
        use crate::dl::rnn::models::lstm::{LstmConfig, LstmModel};
        use crate::dl::rnn::models::vanilla_rnn::{VanillaRnnConfig, VanillaRnnModel};
        use crate::dl::rnn::models::SequenceTask;
        use crate::dl::rnn::sequence_batcher::{
            SequenceBatcher, SequenceConfig, TruncationStrategy,
        };

        let feature_dim = sequences
            .first()
            .and_then(|s| s.first().map(|step| step.len()))
            .unwrap_or(1);
        let max_seq_len = sequences
            .iter()
            .map(|s| s.len())
            .max()
            .unwrap_or(1)
            .min(256);

        let seq_config = SequenceConfig {
            max_sequence_length: max_seq_len,
            feature_dim,
            padding_value: 0.0,
            truncation: TruncationStrategy::Left,
        };

        let device = <<CpuBackend as Backend>::Device>::default();
        let batcher = SequenceBatcher::new(seq_config);

        let batch_data: Vec<(Vec<Vec<f32>>, usize)> =
            sequences.iter().map(|s| (s.clone(), 0usize)).collect();
        let batch = batcher.batch::<CpuBackend>(&batch_data, artifact.n_classes, &device);

        let logits = match &artifact.variant {
            RnnVariant::VanillaRnn => {
                let config = VanillaRnnConfig {
                    input_dim: feature_dim,
                    hidden_dim: artifact.hidden_dim,
                    n_layers: artifact.n_layers,
                    bidirectional: artifact.bidirectional,
                    dropout: 0.0,
                    output_dim: artifact.n_classes,
                    task: SequenceTask::Classification {
                        n_classes: artifact.n_classes,
                    },
                };
                let mut model = VanillaRnnModel::<CpuBackend>::new(&device, &config);
                model.set_training(false);
                model.forward(batch.sequences)
            }
            RnnVariant::Lstm => {
                let config = LstmConfig {
                    input_dim: feature_dim,
                    hidden_dim: artifact.hidden_dim,
                    n_layers: artifact.n_layers,
                    bidirectional: artifact.bidirectional,
                    dropout: 0.0,
                    output_dim: artifact.n_classes,
                    task: SequenceTask::Classification {
                        n_classes: artifact.n_classes,
                    },
                };
                let mut model = LstmModel::<CpuBackend>::new(&device, &config);
                model.set_training(false);
                model.forward(batch.sequences)
            }
            RnnVariant::Gru => {
                let config = GruConfig {
                    input_dim: feature_dim,
                    hidden_dim: artifact.hidden_dim,
                    n_layers: artifact.n_layers,
                    bidirectional: artifact.bidirectional,
                    dropout: 0.0,
                    output_dim: artifact.n_classes,
                    task: SequenceTask::Classification {
                        n_classes: artifact.n_classes,
                    },
                };
                let mut model = GruModel::<CpuBackend>::new(&device, &config);
                model.set_training(false);
                model.forward(batch.sequences)
            }
        };

        let output_data = logits.into_data().to_vec::<f32>().map_err(|e| {
            ModelError::InferenceError(format!("Failed to extract output data: {:?}", e))
        })?;

        let labels: Vec<String> = (0..artifact.n_classes)
            .map(|i| format!("class_{}", i))
            .collect();
        let n_classes = artifact.n_classes;
        let mut results = Vec::with_capacity(sequences.len());

        for i in 0..sequences.len() {
            let start = i * n_classes;
            let end = start + n_classes;
            let scores = &output_data[start..end];

            let max_s = scores.iter().cloned().fold(f32::NEG_INFINITY, f32::max);
            let exp_scores: Vec<f64> = scores.iter().map(|&s| ((s - max_s) as f64).exp()).collect();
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

            results.push(ModelOutput::Classification {
                class: labels[max_idx].clone(),
                probabilities,
            });
        }

        Ok(results)
    }

    /// Predict with a Transformer model.
    #[cfg(feature = "dl-transformer")]
    fn predict_transformer(
        artifact: &crate::dl::transformer::kind::artifacts::TransformerArtifact,
        inputs: &[TransformerInput],
    ) -> Result<Vec<ModelOutput>, ModelError> {
        use crate::dl::transformer::kind::TransformerVariant;
        use crate::dl::transformer::models::text_classifier::{
            TextClassifierConfig, TextClassifierModel,
        };
        use crate::dl::transformer::models::vit::ViTModel;
        use crate::dl::transformer::positional_encoding::PEType;
        use crate::dl::transformer::tokenizer::Tokenizer;
        use burn::tensor::{Tensor, TensorData};

        let device = <<CpuBackend as Backend>::Device>::default();
        let labels: Vec<String> = (0..artifact.n_classes)
            .map(|i| format!("class_{}", i))
            .collect();
        let n_classes = artifact.n_classes;

        let mut results = Vec::with_capacity(inputs.len());

        for input in inputs {
            let output = match &artifact.variant {
                TransformerVariant::TextClassifier => {
                    let text = match input {
                        TransformerInput::Text(t) => t.clone(),
                        TransformerInput::Tabular(v) => v
                            .iter()
                            .map(|x| x.to_string())
                            .collect::<Vec<_>>()
                            .join(" "),
                        TransformerInput::Image { .. } => {
                            return Err(ModelError::InvalidInput(
                                "TextClassifier requires Text or Tabular input, not Image".into(),
                            ))
                        }
                    };

                    let max_seq_len = 64;
                    let vocab_size = 1000;
                    let mut tok = Tokenizer::simple(vocab_size.max(100));
                    tok.fit(&[text.clone()]);
                    let token_ids: Vec<i32> = tok
                        .encode(&text, max_seq_len)
                        .into_iter()
                        .map(|id| id as i32)
                        .collect();

                    let token_tensor = Tensor::<CpuBackend, 2, burn::tensor::Int>::from_data(
                        TensorData::new(token_ids, [1, max_seq_len]),
                        &device,
                    );

                    let model_config = TextClassifierConfig {
                        vocab_size,
                        d_model: artifact.d_model,
                        n_heads: 4,
                        n_layers: 2,
                        d_ff: 4 * artifact.d_model,
                        max_seq_len,
                        n_classes,
                        dropout: 0.0,
                        positional_encoding: PEType::Sinusoidal,
                    };

                    let model = TextClassifierModel::<CpuBackend>::new(&device, &model_config);
                    let logits = model.forward(token_tensor, None, false);
                    Self::classify_from_logits(logits, &labels, n_classes)?
                }
                TransformerVariant::ViT => {
                    let (image_data, channels, image_size) = match input {
                        TransformerInput::Image {
                            channels: c,
                            height: h,
                            width: w,
                            data,
                        } => (data.clone(), *c, (*h).max(*w)),
                        _ => {
                            return Err(ModelError::InvalidInput("ViT requires Image input".into()))
                        }
                    };

                    let patch_size = 4;
                    let expected_len = channels * image_size * image_size;
                    if image_data.len() != expected_len {
                        return Err(ModelError::InvalidInput(format!(
                            "Expected {} values for {}x{} image, got {}",
                            expected_len,
                            image_size,
                            image_size,
                            image_data.len()
                        )));
                    }

                    let image_tensor = Tensor::<CpuBackend, 4>::from_data(
                        TensorData::new(image_data, [1, channels, image_size, image_size]),
                        &device,
                    );

                    let vit_config = crate::dl::transformer::models::vit::ViTConfig {
                        image_size,
                        patch_size,
                        channels,
                        d_model: artifact.d_model,
                        n_heads: 4,
                        n_layers: 2,
                        d_ff: 4 * artifact.d_model,
                        n_classes,
                        dropout: 0.0,
                    };

                    let model = ViTModel::<CpuBackend>::new(&device, &vit_config);
                    let logits = model.forward(image_tensor, false);
                    Self::classify_from_logits(logits, &labels, n_classes)?
                }
            };
            results.push(output);
        }

        Ok(results)
    }

    #[cfg(feature = "dl-transformer")]
    fn classify_from_logits<B: burn::tensor::backend::Backend>(
        logits: burn::tensor::Tensor<B, 2>,
        class_labels: &[String],
        n_classes: usize,
    ) -> Result<ModelOutput, ModelError> {
        let output_data = logits.into_data().to_vec::<f32>().map_err(|e| {
            ModelError::InferenceError(format!("Failed to extract output data: {:?}", e))
        })?;
        let scores = &output_data[..n_classes.min(output_data.len())];

        let max_s = scores.iter().cloned().fold(f32::NEG_INFINITY, f32::max);
        let exp_scores: Vec<f64> = scores.iter().map(|&s| ((s - max_s) as f64).exp()).collect();
        let sum: f64 = exp_scores.iter().sum();
        let probs: Vec<f64> = exp_scores.iter().map(|&e| e / sum).collect();

        let (max_idx, _) = probs
            .iter()
            .enumerate()
            .max_by(|a, b| a.1.partial_cmp(b.1).unwrap_or(std::cmp::Ordering::Equal))
            .unwrap_or((0, &0.0));

        let probabilities: Vec<(String, f64)> = class_labels
            .iter()
            .zip(probs.iter())
            .map(|(l, &p)| (l.clone(), p))
            .collect();

        Ok(ModelOutput::Classification {
            class: class_labels[max_idx].clone(),
            probabilities,
        })
    }
}

/// Input type for Transformer inference (text, tabular, or image).
#[cfg(feature = "dl-transformer")]
enum TransformerInput {
    Text(String),
    Tabular(Vec<f32>),
    Image {
        channels: usize,
        height: usize,
        width: usize,
        data: Vec<f32>,
    },
}

impl Default for BurnInferenceEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl InferenceEngine for BurnInferenceEngine {
    fn load(&mut self, artifact_path: &str) -> Result<(), ModelError> {
        let data = std::fs::read_to_string(artifact_path).map_err(ModelError::Io)?;

        // Try MLP artifact first
        if let Ok(artifact) = serde_json::from_str::<MlpArtifact>(&data) {
            let output_type = if artifact.config.task.is_classification() {
                "classification"
            } else {
                "regression"
            };

            self.metadata = Some(InferenceMetadata {
                model_kind_id: "dl-mlp".to_string(),
                input_schema: Vec::new(),
                output_type: output_type.to_string(),
                artifact_format: ArtifactFormat::Json,
                preprocessing_pipeline_id: None,
            });

            self.model = Some(LoadedBurnModel::Mlp {
                config: artifact.config,
                class_labels: artifact.class_labels,
            });

            return Ok(());
        }

        // Try CNN artifact
        #[cfg(feature = "dl-cnn")]
        if let Ok(artifact) =
            serde_json::from_str::<crate::dl::cnn::kind::artifacts::CnnArtifact>(&data)
        {
            self.metadata = Some(InferenceMetadata {
                model_kind_id: "dl-cnn".to_string(),
                input_schema: Vec::new(),
                output_type: "classification".to_string(),
                artifact_format: ArtifactFormat::Json,
                preprocessing_pipeline_id: None,
            });
            self.model = Some(LoadedBurnModel::Cnn { artifact });
            return Ok(());
        }

        // Try RNN artifact
        #[cfg(feature = "dl-rnn")]
        if let Ok(artifact) =
            serde_json::from_str::<crate::dl::rnn::kind::artifacts::RnnArtifact>(&data)
        {
            self.metadata = Some(InferenceMetadata {
                model_kind_id: "dl-rnn".to_string(),
                input_schema: Vec::new(),
                output_type: "classification".to_string(),
                artifact_format: ArtifactFormat::Json,
                preprocessing_pipeline_id: None,
            });
            self.model = Some(LoadedBurnModel::Rnn { artifact });
            return Ok(());
        }

        // Try Transformer artifact
        #[cfg(feature = "dl-transformer")]
        if let Ok(artifact) = serde_json::from_str::<
            crate::dl::transformer::kind::artifacts::TransformerArtifact,
        >(&data)
        {
            self.metadata = Some(InferenceMetadata {
                model_kind_id: "dl-transformer".to_string(),
                input_schema: Vec::new(),
                output_type: "classification".to_string(),
                artifact_format: ArtifactFormat::Json,
                preprocessing_pipeline_id: None,
            });
            self.model = Some(LoadedBurnModel::Transformer { artifact });
            return Ok(());
        }

        // Fallback: try to parse a generic DL artifact that includes a "kind_id" field.
        // This covers autoencoder, embedding, GAN, U-Net, seq2seq, YOLO, GNN,
        // diffusion, TFT, and multi-task models whose inference is delegated
        // to the respective kind's predict() method.
        if let Ok(generic) = serde_json::from_str::<serde_json::Value>(&data) {
            if let Some(kind_id) = generic.get("kind_id").and_then(|v| v.as_str()) {
                self.metadata = Some(InferenceMetadata {
                    model_kind_id: kind_id.to_string(),
                    input_schema: Vec::new(),
                    output_type: "generic".to_string(),
                    artifact_format: ArtifactFormat::Json,
                    preprocessing_pipeline_id: None,
                });
                self.model = Some(LoadedBurnModel::GenericDl {
                    kind_id: kind_id.to_string(),
                    _raw_json: data,
                });
                return Ok(());
            }
        }

        Err(ModelError::Serialization(
            "Could not deserialize artifact as any supported Burn model format".into(),
        ))
    }

    fn predict(&self, input: ModelInput) -> Result<ModelOutput, ModelError> {
        let model = self.model.as_ref().ok_or_else(|| {
            ModelError::InferenceError("No model loaded. Call load() first.".into())
        })?;

        match model {
            LoadedBurnModel::Mlp {
                config,
                class_labels,
            } => {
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
                            "MLP requires Tabular or TabularBatch input".into(),
                        ))
                    }
                };
                let mut results = Self::predict_mlp(config, class_labels, &features)?;
                Ok(results.remove(0))
            }
            #[cfg(feature = "dl-cnn")]
            LoadedBurnModel::Cnn { artifact } => {
                let pixels = match &input {
                    ModelInput::Image {
                        channels: _,
                        height: _,
                        width: _,
                        data,
                    } => vec![data.clone()],
                    ModelInput::Tabular(v) => vec![v.iter().map(|x| *x).collect::<Vec<f32>>()],
                    _ => {
                        return Err(ModelError::InvalidInput(
                            "CNN requires Image or Tabular (pixel) input".into(),
                        ))
                    }
                };
                let mut results = Self::predict_cnn(artifact, &pixels)?;
                Ok(results.remove(0))
            }
            #[cfg(feature = "dl-rnn")]
            LoadedBurnModel::Rnn { artifact } => {
                let sequence = match &input {
                    ModelInput::Sequence(seq) => seq.clone(),
                    ModelInput::Tabular(v) => vec![v.clone()],
                    _ => {
                        return Err(ModelError::InvalidInput(
                            "RNN requires Sequence or Tabular input".into(),
                        ))
                    }
                };
                let mut results = Self::predict_rnn(artifact, &[sequence])?;
                Ok(results.remove(0))
            }
            #[cfg(feature = "dl-transformer")]
            LoadedBurnModel::Transformer { artifact } => {
                let transformer_input = match &input {
                    ModelInput::Text(t) => TransformerInput::Text(t.clone()),
                    ModelInput::Tabular(v) => TransformerInput::Tabular(v.clone()),
                    ModelInput::Image {
                        channels,
                        height,
                        width,
                        data,
                    } => TransformerInput::Image {
                        channels: *channels,
                        height: *height,
                        width: *width,
                        data: data.clone(),
                    },
                    _ => {
                        return Err(ModelError::InvalidInput(
                            "Transformer requires Text, Tabular, or Image input".into(),
                        ))
                    }
                };
                let mut results = Self::predict_transformer(artifact, &[transformer_input])?;
                Ok(results.remove(0))
            }
            LoadedBurnModel::GenericDl { kind_id, .. } => Err(ModelError::NotSupported(format!(
                "Direct inference for '{}' is not supported via BurnInferenceEngine. \
                     Use the model kind's predict() method instead.",
                kind_id
            ))),
        }
    }

    fn predict_batch(&self, inputs: Vec<ModelInput>) -> Result<Vec<ModelOutput>, ModelError> {
        let model = self.model.as_ref().ok_or_else(|| {
            ModelError::InferenceError("No model loaded. Call load() first.".into())
        })?;

        match model {
            LoadedBurnModel::Mlp {
                config,
                class_labels,
            } => {
                let mut all_features = Vec::with_capacity(inputs.len());
                for input in &inputs {
                    let feats = match input {
                        ModelInput::Tabular(v) => v.iter().map(|x| *x as f64).collect::<Vec<f64>>(),
                        _ => {
                            return Err(ModelError::InvalidInput(
                                "MLP batch requires Tabular input".into(),
                            ))
                        }
                    };
                    all_features.push(feats);
                }
                Self::predict_mlp(config, class_labels, &all_features)
            }
            #[cfg(feature = "dl-cnn")]
            LoadedBurnModel::Cnn { artifact } => {
                let mut pixels = Vec::with_capacity(inputs.len());
                for input in &inputs {
                    let p = match input {
                        ModelInput::Image {
                            channels: _,
                            height: _,
                            width: _,
                            data,
                        } => data.clone(),
                        ModelInput::Tabular(v) => v.iter().map(|x| *x).collect::<Vec<f32>>(),
                        _ => {
                            return Err(ModelError::InvalidInput(
                                "CNN batch requires Image or Tabular (pixel) input".into(),
                            ))
                        }
                    };
                    pixels.push(p);
                }
                Self::predict_cnn(artifact, &pixels)
            }
            #[cfg(feature = "dl-rnn")]
            LoadedBurnModel::Rnn { artifact } => {
                let mut sequences = Vec::with_capacity(inputs.len());
                for input in &inputs {
                    let seq = match input {
                        ModelInput::Sequence(s) => s.clone(),
                        ModelInput::Tabular(v) => vec![v.clone()],
                        _ => {
                            return Err(ModelError::InvalidInput(
                                "RNN batch requires Sequence or Tabular input".into(),
                            ))
                        }
                    };
                    sequences.push(seq);
                }
                Self::predict_rnn(artifact, &sequences)
            }
            #[cfg(feature = "dl-transformer")]
            LoadedBurnModel::Transformer { artifact } => {
                let mut transformer_inputs = Vec::with_capacity(inputs.len());
                for input in &inputs {
                    let ti = match input {
                        ModelInput::Text(t) => TransformerInput::Text(t.clone()),
                        ModelInput::Tabular(v) => TransformerInput::Tabular(v.clone()),
                        ModelInput::Image {
                            channels,
                            height,
                            width,
                            data,
                        } => TransformerInput::Image {
                            channels: *channels,
                            height: *height,
                            width: *width,
                            data: data.clone(),
                        },
                        _ => {
                            return Err(ModelError::InvalidInput(
                                "Transformer batch requires Text, Tabular, or Image input".into(),
                            ))
                        }
                    };
                    transformer_inputs.push(ti);
                }
                Self::predict_transformer(artifact, &transformer_inputs)
            }
            LoadedBurnModel::GenericDl { kind_id, .. } => Err(ModelError::NotSupported(format!(
                "Batch inference for '{}' is not supported via BurnInferenceEngine. \
                     Use the model kind's predict() method instead.",
                kind_id
            ))),
        }
    }

    fn unload(&mut self) -> Result<(), ModelError> {
        self.model = None;
        self.metadata = None;
        Ok(())
    }

    fn is_loaded(&self) -> bool {
        self.model.is_some()
    }

    fn metadata(&self) -> Option<&InferenceMetadata> {
        self.metadata.as_ref()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_burn_engine_not_loaded() {
        let engine = BurnInferenceEngine::new();
        assert!(!engine.is_loaded());
        assert!(engine.metadata().is_none());
    }

    #[test]
    fn test_burn_engine_predict_without_load() {
        let engine = BurnInferenceEngine::new();
        let result = engine.predict(ModelInput::Tabular(vec![1.0, 2.0, 3.0]));
        assert!(result.is_err());
    }

    #[test]
    fn test_burn_engine_load_mlp_artifact() {
        use crate::dl::mlp::model::{ActivationType, MlpConfig, TaskType};

        let artifact = MlpArtifact {
            config: MlpConfig {
                input_dim: 4,
                hidden_layers: vec![8, 4],
                output_dim: 3,
                activation: ActivationType::ReLU,
                dropout: None,
                batch_norm: false,
                task: TaskType::MultiClassification { n_classes: 3 },
            },
            class_labels: Some(vec![
                "setosa".into(),
                "versicolor".into(),
                "virginica".into(),
            ]),
        };

        let dir = std::env::temp_dir().join("ml_tooling_test_burn_engine");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("mlp.json");
        std::fs::write(&path, serde_json::to_string_pretty(&artifact).unwrap()).unwrap();

        let mut engine = BurnInferenceEngine::new();
        engine.load(path.to_str().unwrap()).unwrap();

        assert!(engine.is_loaded());
        let meta = engine.metadata().unwrap();
        assert_eq!(meta.model_kind_id, "dl-mlp");
        assert_eq!(meta.output_type, "classification");

        // Predict (output values are random due to uninitialized weights, but shape should be correct)
        let output = engine
            .predict(ModelInput::Tabular(vec![5.1, 3.5, 1.4, 0.2]))
            .unwrap();
        match output {
            ModelOutput::Classification {
                class,
                probabilities,
            } => {
                assert!(!class.is_empty());
                assert_eq!(probabilities.len(), 3);
                // Probabilities should sum to ~1
                let sum: f64 = probabilities.iter().map(|(_, p)| p).sum();
                assert!((sum - 1.0).abs() < 1e-6);
            }
            _ => unreachable!("Expected Classification output"),
        }

        // Batch predict
        let outputs = engine
            .predict_batch(vec![
                ModelInput::Tabular(vec![5.1, 3.5, 1.4, 0.2]),
                ModelInput::Tabular(vec![7.0, 3.2, 4.7, 1.4]),
            ])
            .unwrap();
        assert_eq!(outputs.len(), 2);

        engine.unload().unwrap();
        assert!(!engine.is_loaded());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_burn_engine_regression() {
        use crate::dl::mlp::model::{ActivationType, MlpConfig, TaskType};

        let artifact = MlpArtifact {
            config: MlpConfig {
                input_dim: 3,
                hidden_layers: vec![8],
                output_dim: 1,
                activation: ActivationType::ReLU,
                dropout: None,
                batch_norm: false,
                task: TaskType::Regression,
            },
            class_labels: None,
        };

        let dir = std::env::temp_dir().join("ml_tooling_test_burn_regression");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("mlp_reg.json");
        std::fs::write(&path, serde_json::to_string_pretty(&artifact).unwrap()).unwrap();

        let mut engine = BurnInferenceEngine::new();
        engine.load(path.to_str().unwrap()).unwrap();

        let output = engine
            .predict(ModelInput::Tabular(vec![1.0, 2.0, 3.0]))
            .unwrap();
        match output {
            ModelOutput::Regression(_) => {} // any value is fine
            _ => unreachable!("Expected Regression output"),
        }

        let _ = std::fs::remove_dir_all(&dir);
    }
}
