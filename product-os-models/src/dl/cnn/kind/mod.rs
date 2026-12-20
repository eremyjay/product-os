//! CNN model kinds implementing the unified trait hierarchy.
//!
//! [`CnnKind`] wraps the three CNN architectures (Simple CNN, VGG-style,
//! ResNet-style) and implements [`ModelKind`], [`Trainable`], and
//! [`Educatable`] for integration with the platform.

pub(crate) mod artifacts;
mod education;
mod training;

use std::sync::{Arc, Mutex};

use crate::core::traits::*;
use crate::core::types::*;
use crate::dl::core::backend::CpuBackend;
use crate::dl::core::training::{DlTrainConfig, OptimizerType};

use super::image_batcher::{ImageBatcher, ImageDataConfig};
use super::models::resnet::{ResNetStyleCnn, ResNetStyleConfig};
use super::models::simple_cnn::{SimpleCnn, SimpleCnnConfig};
use super::models::vgg::{VggStyleCnn, VggStyleConfig};

use burn::tensor::backend::Backend;

// ---------------------------------------------------------------------------
// CNN variant enum
// ---------------------------------------------------------------------------

/// Which CNN architecture to use.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub enum CnnVariant {
    /// Basic configurable CNN.
    SimpleCnn,
    /// VGG-style deep stacked 3×3 blocks.
    VggStyle {
        /// VGG depth variant (11, 13, 16).
        depth: usize,
    },
    /// ResNet-style with skip connections.
    ResNetStyle {
        /// ResNet depth variant (18, 34).
        depth: usize,
    },
}

impl CnnVariant {
    /// Machine-readable ID suffix for this variant.
    pub(crate) fn id_suffix(&self) -> &str {
        match self {
            CnnVariant::SimpleCnn => "simple",
            CnnVariant::VggStyle { depth: 11 } => "vgg11",
            CnnVariant::VggStyle { depth: 13 } => "vgg13",
            CnnVariant::VggStyle { depth: 16 } => "vgg16",
            CnnVariant::VggStyle { .. } => "vgg",
            CnnVariant::ResNetStyle { depth: 18 } => "resnet18",
            CnnVariant::ResNetStyle { depth: 34 } => "resnet34",
            CnnVariant::ResNetStyle { .. } => "resnet",
        }
    }

    /// Human-readable name for this variant.
    pub(crate) fn display_name(&self) -> &str {
        match self {
            CnnVariant::SimpleCnn => "Simple CNN",
            CnnVariant::VggStyle { depth: 11 } => "VGG-11 Style CNN",
            CnnVariant::VggStyle { depth: 13 } => "VGG-13 Style CNN",
            CnnVariant::VggStyle { depth: 16 } => "VGG-16 Style CNN",
            CnnVariant::VggStyle { .. } => "VGG-Style CNN",
            CnnVariant::ResNetStyle { depth: 18 } => "ResNet-18 Style CNN",
            CnnVariant::ResNetStyle { depth: 34 } => "ResNet-34 Style CNN",
            CnnVariant::ResNetStyle { .. } => "ResNet-Style CNN",
        }
    }
}

// ---------------------------------------------------------------------------
// CnnKind
// ---------------------------------------------------------------------------

/// CNN model kind for the unified trait hierarchy.
///
/// Wraps a CNN variant and provides training, evaluation, prediction,
/// and educational content through the platform's trait interfaces.
pub struct CnnKind {
    /// Which CNN variant.
    pub(crate) variant: CnnVariant,
    /// Cached trained config (for prediction after training).
    pub(crate) trained_config: Arc<Mutex<Option<CnnTrainedState>>>,
}

/// Stored state after training for later prediction.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub(crate) struct CnnTrainedState {
    pub(crate) variant: CnnVariant,
    pub(crate) image_config: ImageDataConfig,
    pub(crate) class_labels: Vec<String>,
    pub(crate) n_classes: usize,
}

impl CnnKind {
    /// Create a new CNN model kind with the Simple CNN variant.
    pub fn simple() -> Self {
        Self {
            variant: CnnVariant::SimpleCnn,
            trained_config: Arc::new(Mutex::new(None)),
        }
    }

    /// Create a new CNN model kind with a VGG-style variant.
    pub fn vgg(depth: usize) -> Self {
        Self {
            variant: CnnVariant::VggStyle { depth },
            trained_config: Arc::new(Mutex::new(None)),
        }
    }

    /// Create a new CNN model kind with a ResNet-style variant.
    pub fn resnet(depth: usize) -> Self {
        Self {
            variant: CnnVariant::ResNetStyle { depth },
            trained_config: Arc::new(Mutex::new(None)),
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
            .unwrap_or(0.001);
        let epochs = hp.get("epochs").and_then(|v| v.as_u64()).unwrap_or(10) as usize;
        let batch_size = hp.get("batch_size").and_then(|v| v.as_u64()).unwrap_or(32) as usize;
        let early_stopping_patience = hp
            .get("early_stopping_patience")
            .and_then(|v| v.as_u64())
            .map(|p| p as usize);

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
            gradient_clipping: None,
            checkpoint_every_n_epochs: None,
        })
    }
}

// ---------------------------------------------------------------------------
// ModelKind impl
// ---------------------------------------------------------------------------

impl ModelKind for CnnKind {
    fn id(&self) -> &str {
        match &self.variant {
            CnnVariant::SimpleCnn => "dl-cnn-simple",
            CnnVariant::VggStyle { depth: 11 } => "dl-cnn-vgg11",
            CnnVariant::VggStyle { depth: 13 } => "dl-cnn-vgg13",
            CnnVariant::VggStyle { depth: 16 } => "dl-cnn-vgg16",
            CnnVariant::VggStyle { .. } => "dl-cnn-vgg",
            CnnVariant::ResNetStyle { depth: 18 } => "dl-cnn-resnet18",
            CnnVariant::ResNetStyle { depth: 34 } => "dl-cnn-resnet34",
            CnnVariant::ResNetStyle { .. } => "dl-cnn-resnet",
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
            pretrained_available: true,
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
                .trained_config
                .lock()
                .map_err(|e| ModelError::Other(e.to_string()))?;
            let state = state_guard.as_ref().ok_or_else(|| {
                ModelError::InferenceError(
                    "No trained CNN model available. Train the model first.".into(),
                )
            })?;

            // Extract image pixels from input
            let pixels = match &input {
                ModelInput::Image {
                    channels: _,
                    height: _,
                    width: _,
                    data,
                } => {
                    vec![data.clone()]
                }
                ModelInput::Tabular(v) => {
                    vec![v.clone()]
                }
                _ => {
                    return Err(ModelError::InvalidInput(
                        "CNN requires Image or Tabular (pixel) input".into(),
                    ))
                }
            };

            let device = <<CpuBackend as Backend>::Device>::default();
            let batcher = ImageBatcher::new(state.image_config.clone(), None, state.n_classes);
            let labels_dummy = vec![0usize; pixels.len()];
            let batch = batcher.batch::<CpuBackend>(&pixels, &labels_dummy, &device, false);

            // Forward pass through the appropriate model (inference: no dropout)
            let logits = match &state.variant {
                CnnVariant::SimpleCnn => {
                    let config = SimpleCnnConfig {
                        input_channels: state.image_config.channels,
                        n_classes: state.n_classes,
                        image_height: state.image_config.image_size.0,
                        image_width: state.image_config.image_size.1,
                        ..SimpleCnnConfig::mnist_default()
                    };
                    let mut model = SimpleCnn::<CpuBackend>::new(&device, &config);
                    model.set_training(false);
                    model.forward(batch.images)
                }
                CnnVariant::VggStyle { .. } => {
                    let config = VggStyleConfig {
                        input_channels: state.image_config.channels,
                        n_classes: state.n_classes,
                        image_height: state.image_config.image_size.0,
                        image_width: state.image_config.image_size.1,
                        ..VggStyleConfig::mnist_small()
                    };
                    let mut model = VggStyleCnn::<CpuBackend>::new(&device, &config);
                    model.set_training(false);
                    model.forward(batch.images)
                }
                CnnVariant::ResNetStyle { .. } => {
                    let config = ResNetStyleConfig {
                        input_channels: state.image_config.channels,
                        n_classes: state.n_classes,
                        image_height: state.image_config.image_size.0,
                        image_width: state.image_config.image_size.1,
                        ..ResNetStyleConfig::mnist_small()
                    };
                    let model = ResNetStyleCnn::<CpuBackend>::new(&device, &config);
                    model.forward(batch.images)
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
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_cnn_kind_simple_metadata() {
        let kind = CnnKind::simple();
        assert_eq!(kind.id(), "dl-cnn-simple");
        assert_eq!(kind.name(), "Simple CNN");
        assert_eq!(kind.category(), ModelCategory::DeepLearning);

        let caps = kind.capabilities();
        assert!(caps.trainable);
        assert!(caps.gpu_accelerated);
        assert!(caps.has_education);
        assert!(caps.pretrained_available);
    }

    #[test]
    fn test_cnn_kind_vgg_metadata() {
        let kind = CnnKind::vgg(11);
        assert_eq!(kind.id(), "dl-cnn-vgg11");
        assert_eq!(kind.name(), "VGG-11 Style CNN");
    }

    #[test]
    fn test_cnn_kind_resnet_metadata() {
        let kind = CnnKind::resnet(18);
        assert_eq!(kind.id(), "dl-cnn-resnet18");
        assert_eq!(kind.name(), "ResNet-18 Style CNN");
    }

    #[test]
    fn test_cnn_variant_serialization() {
        let variants = vec![
            CnnVariant::SimpleCnn,
            CnnVariant::VggStyle { depth: 11 },
            CnnVariant::ResNetStyle { depth: 18 },
        ];
        for v in variants {
            let json = serde_json::to_string(&v).unwrap();
            let _de: CnnVariant = serde_json::from_str(&json).unwrap();
        }
    }

    #[test]
    fn test_cnn_parse_hyperparams() {
        let kind = CnnKind::simple();
        let hp = serde_json::json!({
            "learning_rate": 0.01,
            "optimizer": "sgd",
            "momentum": 0.9,
            "batch_size": 64,
            "epochs": 5,
            "early_stopping_patience": 3
        });
        let dl_config = kind.parse_hyperparams(&hp).unwrap();
        assert_eq!(dl_config.epochs, 5);
        assert_eq!(dl_config.batch_size, 64);
        assert!((dl_config.learning_rate - 0.01).abs() < 1e-9);
        assert!(dl_config.early_stopping.is_some());
    }
}
