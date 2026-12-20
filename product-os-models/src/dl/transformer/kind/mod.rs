//! Transformer model kinds implementing the unified trait hierarchy.
//!
//! [`TransformerKind`] wraps the two Transformer architectures (Text
//! Classifier, ViT) and implements [`ModelKind`], [`Trainable`], and
//! [`Educatable`] for integration with the platform.

pub(crate) mod artifacts;
mod education;
mod training;

use std::sync::{Arc, Mutex};

use crate::core::traits::*;
use crate::core::types::*;
use crate::dl::core::backend::CpuBackend;
use crate::dl::core::training::{DlTrainConfig, OptimizerType};

use crate::dl::transformer::models::text_classifier::{TextClassifierConfig, TextClassifierModel};
use crate::dl::transformer::models::vit::{ViTConfig, ViTModel};
use crate::dl::transformer::positional_encoding::PEType;
use crate::dl::transformer::tokenizer::Tokenizer;

use burn::tensor::backend::Backend;
use burn::tensor::{Tensor, TensorData};

// Re-exports from submodules
pub use training::{generate_synthetic_image_data, generate_synthetic_text_data};

// ---------------------------------------------------------------------------
// Transformer variant enum
// ---------------------------------------------------------------------------

/// Which Transformer architecture to use.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub enum TransformerVariant {
    /// Encoder-only Transformer for text classification.
    TextClassifier,
    /// Vision Transformer (ViT) for image classification.
    ViT,
}

impl TransformerVariant {
    /// Machine-readable ID suffix for this variant.
    pub(crate) fn id_suffix(&self) -> &str {
        match self {
            TransformerVariant::TextClassifier => "text-classifier",
            TransformerVariant::ViT => "vit",
        }
    }

    /// Human-readable name for this variant.
    fn display_name(&self) -> &str {
        match self {
            TransformerVariant::TextClassifier => "Transformer Text Classifier",
            TransformerVariant::ViT => "Vision Transformer (ViT)",
        }
    }
}

// ---------------------------------------------------------------------------
// TransformerKind
// ---------------------------------------------------------------------------

/// Transformer model kind for the unified trait hierarchy.
///
/// Wraps a Transformer variant and provides training, evaluation,
/// prediction, and educational content through the platform's trait
/// interfaces.
pub struct TransformerKind {
    /// Which Transformer variant.
    pub(crate) variant: TransformerVariant,
    /// Cached trained state (for prediction after training).
    trained_state: Arc<Mutex<Option<TransformerTrainedState>>>,
}

/// Stored state after training for later prediction.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub(crate) struct TransformerTrainedState {
    pub(crate) variant: TransformerVariant,
    pub(crate) class_labels: Vec<String>,
    pub(crate) n_classes: usize,
    pub(crate) d_model: usize,
    pub(crate) n_heads: usize,
    pub(crate) n_layers: usize,
    pub(crate) d_ff: usize,
    /// Only for TextClassifier
    pub(crate) vocab_size: Option<usize>,
    pub(crate) max_seq_len: Option<usize>,
    /// Tokenizer for TextClassifier (used when predicting).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) tokenizer: Option<Tokenizer>,
    /// Only for ViT
    pub(crate) image_size: Option<usize>,
    pub(crate) patch_size: Option<usize>,
    pub(crate) channels: Option<usize>,
}

impl TransformerKind {
    /// Create a Transformer Text Classifier model kind.
    pub fn text_classifier() -> Self {
        Self {
            variant: TransformerVariant::TextClassifier,
            trained_state: Arc::new(Mutex::new(None)),
        }
    }

    /// Create a Vision Transformer (ViT) model kind.
    pub fn vit() -> Self {
        Self {
            variant: TransformerVariant::ViT,
            trained_state: Arc::new(Mutex::new(None)),
        }
    }

    /// Parse hyperparameters JSON into DL training config.
    pub(crate) fn parse_hyperparams(
        &self,
        hp: &serde_json::Value,
    ) -> Result<DlTrainConfig, ModelError> {
        let learning_rate = hp
            .get("learning_rate")
            .and_then(|v| v.as_f64())
            .unwrap_or(0.0003); // Smaller default LR for Transformers
        let epochs = hp.get("epochs").and_then(|v| v.as_u64()).unwrap_or(10) as usize;
        let batch_size = hp.get("batch_size").and_then(|v| v.as_u64()).unwrap_or(32) as usize;
        let early_stopping_patience = hp
            .get("early_stopping_patience")
            .and_then(|v| v.as_u64())
            .map(|p| p as usize);

        let gradient_clipping = hp
            .get("gradient_clipping")
            .and_then(|v| v.as_f64())
            .or(Some(1.0)); // Default gradient clipping for Transformers

        let optimizer = match hp
            .get("optimizer")
            .and_then(|v| v.as_str())
            .unwrap_or("adamw")
        {
            "sgd" => OptimizerType::Sgd {
                momentum: hp.get("momentum").and_then(|v| v.as_f64()).unwrap_or(0.9),
            },
            "adam" => OptimizerType::Adam {
                beta1: 0.9,
                beta2: 0.999,
                epsilon: 1e-8,
            },
            _ => OptimizerType::AdamW {
                beta1: 0.9,
                beta2: 0.999,
                epsilon: 1e-8,
                weight_decay: hp
                    .get("weight_decay")
                    .and_then(|v| v.as_f64())
                    .unwrap_or(0.01),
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

    /// Parse Transformer-specific hyperparameters.
    pub(crate) fn parse_transformer_hyperparams(
        &self,
        hp: &serde_json::Value,
    ) -> (usize, usize, usize, usize, f64) {
        let d_model = hp.get("d_model").and_then(|v| v.as_u64()).unwrap_or(64) as usize;
        let n_heads = hp.get("n_heads").and_then(|v| v.as_u64()).unwrap_or(4) as usize;
        let n_layers = hp.get("n_layers").and_then(|v| v.as_u64()).unwrap_or(2) as usize;
        let d_ff = hp
            .get("d_ff")
            .and_then(|v| v.as_u64())
            .unwrap_or((4 * d_model) as u64) as usize;
        let dropout = hp.get("dropout").and_then(|v| v.as_f64()).unwrap_or(0.1);
        (d_model, n_heads, n_layers, d_ff, dropout)
    }
}

impl ModelKind for TransformerKind {
    fn id(&self) -> &str {
        match &self.variant {
            TransformerVariant::TextClassifier => "dl-transformer-text-classifier",
            TransformerVariant::ViT => "dl-transformer-vit",
        }
    }

    fn name(&self) -> &str {
        self.variant.display_name()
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
                    "No trained Transformer model available. Train the model first.".into(),
                )
            })?;

            let device = <<CpuBackend as Backend>::Device>::default();

            match &state.variant {
                TransformerVariant::TextClassifier => {
                    let text = match &input {
                        ModelInput::Text(t) => t.clone(),
                        ModelInput::Tabular(v) => {
                            // Treat tabular values as a simple text representation
                            v.iter()
                                .map(|x| x.to_string())
                                .collect::<Vec<_>>()
                                .join(" ")
                        }
                        _ => {
                            return Err(ModelError::InvalidInput(
                                "TextClassifier requires Text or Tabular input".into(),
                            ))
                        }
                    };

                    let max_seq_len = state.max_seq_len.unwrap_or(20);
                    let vocab_size = state.vocab_size.unwrap_or(100);

                    // Use stored tokenizer if available; otherwise fallback to fitting on input
                    let token_ids: Vec<i32> = if let Some(ref tok) = state.tokenizer {
                        tok.encode(&text, max_seq_len)
                            .into_iter()
                            .map(|id| id as i32)
                            .collect()
                    } else {
                        // Fallback: create tokenizer and fit on input for proper mapping
                        let mut fallback_tok = Tokenizer::simple(vocab_size.max(100));
                        fallback_tok.fit(&[text.clone()]);
                        fallback_tok
                            .encode(&text, max_seq_len)
                            .into_iter()
                            .map(|id| id as i32)
                            .collect()
                    };

                    let token_tensor = Tensor::<CpuBackend, 2, burn::tensor::Int>::from_data(
                        TensorData::new(token_ids, [1, max_seq_len]),
                        &device,
                    );

                    let model_config = TextClassifierConfig {
                        vocab_size,
                        d_model: state.d_model,
                        n_heads: state.n_heads,
                        n_layers: state.n_layers,
                        d_ff: state.d_ff,
                        max_seq_len,
                        n_classes: state.n_classes,
                        dropout: 0.0,
                        positional_encoding: PEType::Sinusoidal,
                    };

                    let model = TextClassifierModel::<CpuBackend>::new(&device, &model_config);
                    let logits = model.forward(token_tensor, None, false);
                    classify_from_logits(logits, &state.class_labels, state.n_classes)
                }
                TransformerVariant::ViT => {
                    let (image_data, _img_channels, _img_h, _img_w) = match &input {
                        ModelInput::Image {
                            channels,
                            height,
                            width,
                            data,
                        } => (data.clone(), *channels, *height, *width),
                        _ => {
                            return Err(ModelError::InvalidInput("ViT requires Image input".into()))
                        }
                    };

                    let image_size = state.image_size.unwrap_or(32);
                    let channels = state.channels.unwrap_or(3);
                    let patch_size = state.patch_size.unwrap_or(4);

                    let expected_len = channels * image_size * image_size;
                    if image_data.len() != expected_len {
                        return Err(ModelError::InvalidInput(format!(
                            "Expected {} values for {}x{}x{} image, got {}",
                            expected_len,
                            channels,
                            image_size,
                            image_size,
                            image_data.len()
                        )));
                    }

                    let image_tensor = Tensor::<CpuBackend, 4>::from_data(
                        TensorData::new(image_data, [1, channels, image_size, image_size]),
                        &device,
                    );

                    let vit_config = ViTConfig {
                        image_size,
                        patch_size,
                        channels,
                        d_model: state.d_model,
                        n_heads: state.n_heads,
                        n_layers: state.n_layers,
                        d_ff: state.d_ff,
                        n_classes: state.n_classes,
                        dropout: 0.0,
                    };

                    let model = ViTModel::<CpuBackend>::new(&device, &vit_config);
                    let logits = model.forward(image_tensor, false);
                    classify_from_logits(logits, &state.class_labels, state.n_classes)
                }
            }
        })
    }
}

// ---------------------------------------------------------------------------
// Helper: convert logits to classification output
// ---------------------------------------------------------------------------

fn classify_from_logits<B: Backend>(
    logits: Tensor<B, 2>,
    class_labels: &[String],
    n_classes: usize,
) -> Result<ModelOutput, ModelError> {
    let output_data = logits.into_data().to_vec::<f32>().unwrap();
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

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::traits::Trainable;

    #[test]
    fn test_transformer_kind_text_classifier_metadata() {
        let kind = TransformerKind::text_classifier();
        assert_eq!(kind.id(), "dl-transformer-text-classifier");
        assert_eq!(kind.name(), "Transformer Text Classifier");
        assert_eq!(kind.category(), ModelCategory::DeepLearning);

        let caps = kind.capabilities();
        assert!(caps.trainable);
        assert!(caps.gpu_accelerated);
        assert!(caps.has_education);
        assert!(!caps.pretrained_available);
    }

    #[test]
    fn test_transformer_kind_vit_metadata() {
        let kind = TransformerKind::vit();
        assert_eq!(kind.id(), "dl-transformer-vit");
        assert_eq!(kind.name(), "Vision Transformer (ViT)");
    }

    #[test]
    fn test_transformer_kind_hyperparameter_schema_text() {
        let kind = TransformerKind::text_classifier();
        let schema = kind.hyperparameter_schema();
        assert!(schema.parameters.len() >= 11);

        let names: Vec<&str> = schema.parameters.iter().map(|p| p.name.as_str()).collect();
        assert!(names.contains(&"d_model"));
        assert!(names.contains(&"n_heads"));
        assert!(names.contains(&"n_layers"));
        assert!(names.contains(&"d_ff"));
        assert!(names.contains(&"dropout"));
        assert!(names.contains(&"learning_rate"));
        assert!(names.contains(&"optimizer"));
        assert!(names.contains(&"batch_size"));
        assert!(names.contains(&"epochs"));
        assert!(names.contains(&"gradient_clipping"));
        assert!(names.contains(&"max_seq_len"));
    }

    #[test]
    fn test_transformer_kind_hyperparameter_schema_vit() {
        let kind = TransformerKind::vit();
        let schema = kind.hyperparameter_schema();

        let names: Vec<&str> = schema.parameters.iter().map(|p| p.name.as_str()).collect();
        assert!(names.contains(&"patch_size"));
        assert!(!names.contains(&"max_seq_len")); // text-specific
    }

    #[test]
    fn test_transformer_kind_data_requirements_text() {
        let kind = TransformerKind::text_classifier();
        let reqs = kind.data_requirements();
        assert_eq!(reqs.min_samples, 50);
        assert!(reqs.input_types.contains(&"text".to_string()));
        assert_eq!(reqs.target_type, Some("categorical".into()));
    }

    #[test]
    fn test_transformer_kind_data_requirements_vit() {
        let kind = TransformerKind::vit();
        let reqs = kind.data_requirements();
        assert!(reqs.input_types.contains(&"image".to_string()));
    }

    #[test]
    fn test_transformer_kind_education_text_classifier() {
        let kind = TransformerKind::text_classifier();
        let edu = kind.education_content();
        assert!(edu.title.contains("Text Classifier"));
        assert!(!edu.how_it_works.is_empty());
        assert!(!edu.key_formulas.is_empty());
    }

    #[test]
    fn test_transformer_kind_education_vit() {
        let kind = TransformerKind::vit();
        let edu = kind.education_content();
        assert!(edu.title.contains("Vision Transformer"));
    }

    #[test]
    fn test_transformer_parse_hyperparams() {
        let kind = TransformerKind::text_classifier();
        let hp = serde_json::json!({
            "learning_rate": 0.001,
            "optimizer": "adamw",
            "weight_decay": 0.01,
            "batch_size": 64,
            "epochs": 5,
            "gradient_clipping": 1.0,
            "early_stopping_patience": 3
        });
        let dl_config = kind.parse_hyperparams(&hp).unwrap();
        assert_eq!(dl_config.epochs, 5);
        assert_eq!(dl_config.batch_size, 64);
        assert!((dl_config.learning_rate - 0.001).abs() < 1e-9);
        assert!(dl_config.early_stopping.is_some());
    }

    #[test]
    fn test_transformer_parse_transformer_hyperparams() {
        let kind = TransformerKind::text_classifier();
        let hp = serde_json::json!({
            "d_model": 128,
            "n_heads": 8,
            "n_layers": 4,
            "d_ff": 512,
            "dropout": 0.2
        });
        let (d_model, n_heads, n_layers, d_ff, dropout) = kind.parse_transformer_hyperparams(&hp);
        assert_eq!(d_model, 128);
        assert_eq!(n_heads, 8);
        assert_eq!(n_layers, 4);
        assert_eq!(d_ff, 512);
        assert!((dropout - 0.2).abs() < 1e-9);
    }

    #[test]
    fn test_transformer_variant_serialization() {
        let variants = vec![TransformerVariant::TextClassifier, TransformerVariant::ViT];
        for v in variants {
            let json = serde_json::to_string(&v).unwrap();
            let _de: TransformerVariant = serde_json::from_str(&json).unwrap();
        }
    }

    #[test]
    fn test_synthetic_text_data_generation() {
        let (texts, labels) = generate_synthetic_text_data(30, 3);
        assert_eq!(texts.len(), 30);
        assert_eq!(labels.len(), 30);
        for &label in &labels {
            assert!(label < 3);
        }
        for text in &texts {
            assert!(!text.is_empty());
        }
    }

    #[test]
    fn test_synthetic_image_data_generation() {
        let images = generate_synthetic_image_data(20, 16, 1, 3);
        assert_eq!(images.len(), 20);
        for (data, label) in &images {
            assert_eq!(data.len(), 16 * 16); // 1 channel * 16 * 16
            assert!(*label < 3);
        }
    }

    #[test]
    fn test_synthetic_text_distinct_classes() {
        let (texts, labels) = generate_synthetic_text_data(30, 3);
        // Class 0 should have "positive" words, class 1 "negative"
        let class0_texts: Vec<&String> = texts
            .iter()
            .zip(labels.iter())
            .filter(|(_, &l)| l == 0)
            .map(|(t, _)| t)
            .collect();
        let class1_texts: Vec<&String> = texts
            .iter()
            .zip(labels.iter())
            .filter(|(_, &l)| l == 1)
            .map(|(t, _)| t)
            .collect();

        // At least some class 0 texts should contain positive words
        let has_positive = class0_texts.iter().any(|t| {
            t.contains("great")
                || t.contains("excellent")
                || t.contains("wonderful")
                || t.contains("amazing")
        });
        assert!(has_positive, "Class 0 should contain positive words");

        let has_negative = class1_texts.iter().any(|t| {
            t.contains("terrible")
                || t.contains("awful")
                || t.contains("horrible")
                || t.contains("bad")
        });
        assert!(has_negative, "Class 1 should contain negative words");
    }
}
