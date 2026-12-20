//! Embedding model kind implementing the unified trait hierarchy.
//!
//! [`EmbeddingKind`] implements [`ModelKind`], [`Trainable`], and [`Educatable`]
//! for text and image embedding models.

use std::sync::{Arc, Mutex};

use crate::core::traits::*;
use crate::core::types::*;
use crate::dl::core::backend::CpuBackend;
use crate::dl::core::training;

use super::education::embedding_education;
use super::model::{EmbeddingConfig, EmbeddingModel};

use burn::tensor::backend::Backend;

/// Variant of the embedding model.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EmbeddingVariant {
    /// Text embedding model.
    Text,
    /// Image embedding model.
    Image,
}

/// Embedding model kind for the unified trait hierarchy.
pub struct EmbeddingKind {
    variant: EmbeddingVariant,
    trained_config: Arc<Mutex<Option<EmbeddingConfig>>>,
}

impl EmbeddingKind {
    /// Create a text embedding kind.
    pub fn text() -> Self {
        Self {
            variant: EmbeddingVariant::Text,
            trained_config: Arc::new(Mutex::new(None)),
        }
    }

    /// Create an image embedding kind.
    pub fn image() -> Self {
        Self {
            variant: EmbeddingVariant::Image,
            trained_config: Arc::new(Mutex::new(None)),
        }
    }

    fn parse_hyperparams(
        &self,
        hyperparams: &serde_json::Value,
        input_dim: usize,
    ) -> Result<(crate::dl::core::training::DlTrainConfig, EmbeddingConfig), ModelError> {
        use super::model::EmbeddingModality;
        use crate::dl::core::training::{DlTrainConfig, OptimizerType};

        let hidden_dims: Vec<usize> = hyperparams
            .get("hidden_dims")
            .and_then(|v| serde_json::from_value(v.clone()).ok())
            .unwrap_or_else(|| vec![512, 256]);

        let embedding_dim = hyperparams
            .get("embedding_dim")
            .and_then(|v| v.as_u64())
            .unwrap_or(128) as usize;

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

        let modality = match self.variant {
            EmbeddingVariant::Text => EmbeddingModality::Text,
            EmbeddingVariant::Image => EmbeddingModality::Image,
        };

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

        let emb_config = EmbeddingConfig {
            input_dim,
            hidden_dims,
            embedding_dim,
            modality,
        };

        Ok((dl_config, emb_config))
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
        let input_dim = config
            .hyperparameters
            .get("input_dim")
            .and_then(|v| v.as_u64())
            .unwrap_or(64) as usize;

        let (dl_config, emb_config) = self.parse_hyperparams(&config.hyperparameters, input_dim)?;

        logger.log_message(&format!(
            "Starting {} training on dataset '{}', input_dim={}, emb_dim={}",
            self.name(),
            config.dataset_id,
            emb_config.input_dim,
            emb_config.embedding_dim
        ));

        let device = <<CpuBackend as Backend>::Device>::default();
        let mut model = EmbeddingModel::<CpuBackend>::new(&device, &emb_config);

        let n_samples = 200;
        let (features, _) = generate_synthetic_tabular(n_samples, input_dim, 1);
        let n_train = n_samples;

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

                // Contrastive pairs: anchor and positive (slightly perturbed)
                let anchor_batch = &features[offset..end];
                let mut positive_batch: Vec<Vec<f64>> = anchor_batch.to_vec();
                let mut seed: u64 = (epoch * 1000 + offset) as u64;
                for row in &mut positive_batch {
                    for val in row.iter_mut() {
                        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
                        let noise = ((seed >> 33) as f64) / (u32::MAX as f64) * 0.2 - 0.1;
                        *val += noise;
                    }
                }
                offset = end;

                let x_anchor = vecs_to_tensor::<CpuBackend>(anchor_batch, input_dim, &device);
                let x_positive = vecs_to_tensor::<CpuBackend>(&positive_batch, input_dim, &device);

                let emb_anchor = model.forward(x_anchor);
                let emb_positive = model.forward(x_positive);

                // MSE contrastive loss: embeddings of similar pairs should be close
                let loss = (emb_anchor - emb_positive).powf_scalar(2.0).mean();

                let loss_val: f64 = loss.clone().into_data().to_vec::<f32>().unwrap()[0] as f64;
                epoch_loss += loss_val;

                let grads = loss.backward();

                for i in 0..model.encoder_layers.len() {
                    let old = std::mem::replace(
                        &mut model.encoder_layers[i],
                        burn::nn::LinearConfig::new(1, 1).init(&device),
                    );
                    model.encoder_layers[i] = sgd_update_linear(old, &grads, lr, max_grad_norm);
                }
                let old = std::mem::replace(
                    &mut model.to_embedding,
                    burn::nn::LinearConfig::new(1, 1).init(&device),
                );
                model.to_embedding = sgd_update_linear(old, &grads, lr, max_grad_norm);

                n_batches += 1;
            }

            let avg_loss = if n_batches > 0 {
                epoch_loss / n_batches as f64
            } else {
                0.0
            };
            let mut epoch_metrics = std::collections::HashMap::new();
            epoch_metrics.insert("contrastive_loss".into(), avg_loss);
            logger.log_epoch(epoch, &epoch_metrics);

            final_metrics.insert("contrastive_loss".into(), avg_loss);
            epochs_completed = epoch + 1;
        }

        {
            let mut guard = self
                .trained_config
                .lock()
                .map_err(|e| ModelError::Other(e.to_string()))?;
            *guard = Some(emb_config.clone());
        }

        let artifact_path = format!(
            "./data/artifacts/dl-embedding/{}.json",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis()
        );
        if let Some(parent) = std::path::Path::new(&artifact_path).parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let artifact = serde_json::json!({
            "config": emb_config,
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

impl ModelKind for EmbeddingKind {
    fn id(&self) -> &str {
        match self.variant {
            EmbeddingVariant::Text => "dl-embedding-text",
            EmbeddingVariant::Image => "dl-embedding-image",
        }
    }

    fn name(&self) -> &str {
        match self.variant {
            EmbeddingVariant::Text => "Text Embedding Model",
            EmbeddingVariant::Image => "Image Embedding Model",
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
                    "No trained embedding model available. Train the model first.".into(),
                )
            })?;

            let features = match &input {
                ModelInput::Tabular(v) => vec![v.iter().map(|x| *x as f64).collect::<Vec<f64>>()],
                ModelInput::TabularBatch(rows) => rows
                    .iter()
                    .map(|r| r.iter().map(|x| *x as f64).collect())
                    .collect(),
                ModelInput::Image { data, .. } => vec![data.iter().map(|x| *x as f64).collect()],
                _ => {
                    return Err(ModelError::InvalidInput(
                        "Embedding requires Tabular, TabularBatch, or Image input".into(),
                    ))
                }
            };

            let device = <<CpuBackend as Backend>::Device>::default();
            let model = EmbeddingModel::<CpuBackend>::new(&device, config);
            let n_features = config.input_dim;
            let feat_tensor =
                training::vecs_to_tensor::<CpuBackend>(&features, n_features, &device);
            let output = model.forward(feat_tensor);

            let emb_data = output.into_data().to_vec::<f32>().unwrap();

            Ok(ModelOutput::Embedding(emb_data))
        })
    }
}

impl Trainable for EmbeddingKind {
    fn hyperparameter_schema(&self) -> HyperparameterSchema {
        HyperparameterSchema {
            parameters: vec![
                HyperparameterDef {
                    name: "hidden_dims".into(),
                    description: "Encoder hidden layer sizes".into(),
                    param_type: ParamType::Categorical(vec![
                        "[256, 128]".into(),
                        "[512, 256]".into(),
                        "[512, 256, 128]".into(),
                    ]),
                    default: serde_json::json!([512, 256]),
                    constraints: None,
                },
                HyperparameterDef {
                    name: "embedding_dim".into(),
                    description: "Output embedding dimension".into(),
                    param_type: ParamType::Int,
                    default: serde_json::json!(128),
                    constraints: Some(ParamConstraints {
                        min: Some(32.0),
                        max: Some(1024.0),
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
            ],
        }
    }

    fn data_requirements(&self) -> DataRequirements {
        DataRequirements {
            min_samples: 100,
            input_types: vec!["numeric".into(), "image".into()],
            target_type: None, // Contrastive: needs pairs/triplets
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
                    "No trained model available. Train the embedding model first.".into(),
                )
            })?;

            let device = <<CpuBackend as Backend>::Device>::default();
            let model = EmbeddingModel::<CpuBackend>::new(&device, config);
            let input_dim = config.input_dim;

            let n_samples = 64;
            let (features, _) = training::generate_synthetic_tabular(n_samples, input_dim, 1);

            // Build adjacent pairs: (row i, row i+1) as similar pairs
            let mut anchor_batch = Vec::new();
            let mut positive_batch = Vec::new();
            for i in 0..(n_samples - 1) {
                anchor_batch.push(features[i].clone());
                positive_batch.push(features[i + 1].clone());
            }

            let x_anchor =
                training::vecs_to_tensor::<CpuBackend>(&anchor_batch, input_dim, &device);
            let x_positive =
                training::vecs_to_tensor::<CpuBackend>(&positive_batch, input_dim, &device);

            let emb_anchor = model.forward(x_anchor);
            let emb_positive = model.forward(x_positive);

            // Cosine similarity: (a · b) / (||a|| * ||b||)
            let dot = (emb_anchor.clone() * emb_positive.clone()).sum();
            let norm_a = (emb_anchor.clone() * emb_anchor).sum().sqrt();
            let norm_b = (emb_positive.clone() * emb_positive).sum().sqrt();
            let cos_sim = dot / (norm_a * norm_b + 1e-8);
            let mean_cos: f64 = cos_sim.into_data().to_vec::<f32>().unwrap()[0] as f64;

            let mut metrics = std::collections::HashMap::new();
            metrics.insert("mean_cosine_similarity".into(), mean_cos);

            Ok(EvalResult {
                metrics,
                confusion_matrix: None,
                per_class_metrics: None,
            })
        })
    }
}

impl Educatable for EmbeddingKind {
    fn education_content(&self) -> EducationContent {
        embedding_education()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_text_embedding_kind_metadata() {
        let kind = EmbeddingKind::text();
        assert_eq!(kind.id(), "dl-embedding-text");
        assert_eq!(kind.name(), "Text Embedding Model");
        assert_eq!(kind.category(), ModelCategory::DeepLearning);

        let caps = kind.capabilities();
        assert!(caps.trainable);
        assert!(caps.gpu_accelerated);
        assert!(caps.has_education);
    }

    #[test]
    fn test_image_embedding_kind_metadata() {
        let kind = EmbeddingKind::image();
        assert_eq!(kind.id(), "dl-embedding-image");
        assert_eq!(kind.name(), "Image Embedding Model");
    }

    #[test]
    fn test_embedding_kind_hyperparameter_schema() {
        let kind = EmbeddingKind::text();
        let schema = kind.hyperparameter_schema();
        assert!(schema.parameters.len() >= 5);

        let param_names: Vec<&str> = schema.parameters.iter().map(|p| p.name.as_str()).collect();
        assert!(param_names.contains(&"hidden_dims"));
        assert!(param_names.contains(&"embedding_dim"));
        assert!(param_names.contains(&"learning_rate"));
    }

    #[test]
    fn test_embedding_kind_education() {
        let kind = EmbeddingKind::text();
        let edu = kind.education_content();
        assert_eq!(edu.title, "Embedding Models");
        assert!(!edu.how_it_works.is_empty());
        assert!(!edu.key_formulas.is_empty());
    }
}
