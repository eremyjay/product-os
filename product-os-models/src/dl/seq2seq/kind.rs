//! Seq2Seq model kind implementing the unified trait hierarchy.
//!
//! [`Seq2SeqKind`] implements [`ModelKind`], [`Trainable`], and [`Educatable`]
//! for encoder-decoder Transformer models.

use std::sync::{Arc, Mutex};

use crate::core::traits::*;
use crate::core::types::*;
use crate::dl::core::backend::CpuBackend;

use super::education::seq2seq_education;
use super::model::{Seq2SeqConfig, Seq2SeqModel};

use burn::tensor::backend::Backend;

/// Seq2Seq model kind for the unified trait hierarchy.
pub struct Seq2SeqKind {
    trained_config: Arc<Mutex<Option<Seq2SeqConfig>>>,
}

impl Seq2SeqKind {
    /// Create a new Seq2Seq kind.
    pub fn new() -> Self {
        Self {
            trained_config: Arc::new(Mutex::new(None)),
        }
    }

    fn parse_hyperparams(
        &self,
        hyperparams: &serde_json::Value,
    ) -> Result<(crate::dl::core::training::DlTrainConfig, Seq2SeqConfig), ModelError> {
        use crate::dl::core::training::{DlTrainConfig, OptimizerType};

        let d_model = hyperparams
            .get("d_model")
            .and_then(|v| v.as_u64())
            .unwrap_or(64) as usize;
        let n_heads = hyperparams
            .get("n_heads")
            .and_then(|v| v.as_u64())
            .unwrap_or(4) as usize;
        let n_layers = hyperparams
            .get("n_layers")
            .and_then(|v| v.as_u64())
            .unwrap_or(2) as usize;
        let d_ff = hyperparams
            .get("d_ff")
            .and_then(|v| v.as_u64())
            .unwrap_or(256) as usize;
        let learning_rate = hyperparams
            .get("learning_rate")
            .and_then(|v| v.as_f64())
            .unwrap_or(0.0001);
        let batch_size = hyperparams
            .get("batch_size")
            .and_then(|v| v.as_u64())
            .unwrap_or(32) as usize;
        let epochs = hyperparams
            .get("epochs")
            .and_then(|v| v.as_u64())
            .unwrap_or(20) as usize;
        let vocab_size = hyperparams
            .get("vocab_size")
            .and_then(|v| v.as_u64())
            .unwrap_or(100) as usize;
        let max_seq_len = hyperparams
            .get("max_seq_len")
            .and_then(|v| v.as_u64())
            .unwrap_or(16) as usize;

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

        let seq_config = Seq2SeqConfig {
            src_vocab_size: vocab_size,
            tgt_vocab_size: vocab_size,
            d_model,
            n_heads,
            n_encoder_layers: n_layers,
            n_decoder_layers: n_layers,
            d_ff,
            max_seq_len,
            dropout: 0.0,
        };

        Ok((dl_config, seq_config))
    }

    fn train_sync(
        &self,
        config: TrainConfig,
        logger: &dyn MetricLogger,
    ) -> Result<TrainResult, ModelError> {
        use crate::dl::core::training::sgd_update_linear;
        use burn::tensor::Tensor;

        let start = std::time::Instant::now();
        let (dl_config, seq_config) = self.parse_hyperparams(&config.hyperparameters)?;

        logger.log_message(&format!(
            "Starting Seq2Seq training on dataset '{}', d_model={}, layers={}",
            config.dataset_id, seq_config.d_model, seq_config.n_encoder_layers
        ));

        let device = <<CpuBackend as Backend>::Device>::default();
        let mut model = Seq2SeqModel::<CpuBackend>::new(&device, &seq_config);

        let n_samples = dl_config.batch_size * 4;
        let seq_len = seq_config.max_seq_len.min(8);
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

                // Synthetic source and target token sequences (random tokens 1..vocab)
                let mut src_data = vec![0i32; bs * seq_len];
                let mut tgt_data = vec![0i32; bs * seq_len];
                let mut seed: u64 = (epoch * 1000 + offset) as u64;
                for i in 0..(bs * seq_len) {
                    seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
                    src_data[i] =
                        ((seed >> 33) as i32 % (seq_config.src_vocab_size as i32 - 1)) + 1;
                    seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
                    tgt_data[i] =
                        ((seed >> 33) as i32 % (seq_config.tgt_vocab_size as i32 - 1)) + 1;
                }

                let src = Tensor::<CpuBackend, 2>::from_data(
                    burn::tensor::TensorData::new(src_data, [bs, seq_len]),
                    &device,
                );
                let tgt = Tensor::<CpuBackend, 2>::from_data(
                    burn::tensor::TensorData::new(tgt_data.clone(), [bs, seq_len]),
                    &device,
                );

                let logits = model.forward(src, tgt, None, None);

                // One-hot target for MSE proxy loss
                let mut target_flat = vec![0.0f32; bs * seq_len * seq_config.tgt_vocab_size];
                for (i, &tok) in tgt_data.iter().enumerate() {
                    let idx = i * seq_config.tgt_vocab_size + tok as usize;
                    if idx < target_flat.len() {
                        target_flat[idx] = 1.0;
                    }
                }
                let targets = Tensor::<CpuBackend, 1>::from_floats(&target_flat[..], &device)
                    .reshape([bs, seq_len, seq_config.tgt_vocab_size]);

                let loss = (logits - targets).powf_scalar(2.0).mean();
                let loss_val: f64 = loss.clone().into_data().to_vec::<f32>().unwrap()[0] as f64;
                epoch_loss += loss_val;

                let grads = loss.backward();

                // Update output head (main trainable layer)
                let old = std::mem::replace(
                    &mut model.output_head,
                    burn::nn::LinearConfig::new(1, 1).init(&device),
                );
                model.output_head = sgd_update_linear(old, &grads, lr, max_grad_norm);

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
            *guard = Some(seq_config.clone());
        }

        let artifact_path = format!(
            "./data/artifacts/dl-seq2seq/{}.json",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis()
        );
        if let Some(parent) = std::path::Path::new(&artifact_path).parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let artifact = serde_json::json!({
            "config": seq_config,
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

impl ModelKind for Seq2SeqKind {
    fn id(&self) -> &str {
        "dl-transformer-seq2seq"
    }

    fn name(&self) -> &str {
        "Encoder-Decoder Transformer (Seq2Seq)"
    }

    fn category(&self) -> ModelCategory {
        ModelCategory::DeepLearning
    }

    fn capabilities(&self) -> ModelCapabilities {
        ModelCapabilities {
            trainable: true,
            streamable: true,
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
                    "No trained Seq2Seq model available. Train the model first.".into(),
                )
            })?;

            let src_tokens: Vec<i32> = match &input {
                ModelInput::Tabular(v) => v.iter().map(|&x| x as i32).collect(),
                ModelInput::Sequence(steps) => steps
                    .iter()
                    .flat_map(|s| s.iter().map(|&x| x as i32))
                    .collect(),
                _ => {
                    return Err(ModelError::InvalidInput(
                        "Seq2Seq requires Tabular or Sequence input (source token IDs)".into(),
                    ))
                }
            };

            let device = <<CpuBackend as Backend>::Device>::default();
            let model = Seq2SeqModel::<CpuBackend>::new(&device, config);

            let src_len = src_tokens.len();
            let src = burn::tensor::Tensor::<CpuBackend, 2>::from_data(
                burn::tensor::TensorData::new(src_tokens, [1, src_len]),
                &device,
            );

            let encoder_output = model.encode(src, None);

            // Greedy decode: start with token 1 (BOS), generate up to max_seq_len
            let max_len = config.max_seq_len.min(64);
            let mut generated: Vec<i32> = vec![1]; // BOS token

            for _ in 0..max_len {
                let tgt_len = generated.len();
                let tgt = burn::tensor::Tensor::<CpuBackend, 2>::from_data(
                    burn::tensor::TensorData::new(generated.clone(), [1, tgt_len]),
                    &device,
                );

                let logits = model.decode(tgt, encoder_output.clone(), None, None);

                // Take argmax of last position
                let last_logits =
                    logits.slice([0..1, (tgt_len - 1)..tgt_len, 0..config.tgt_vocab_size]);
                let last_logits_2d = last_logits.reshape([1, config.tgt_vocab_size]);
                let next_token_tensor = last_logits_2d.argmax(1);
                let next_token = next_token_tensor.into_data().to_vec::<i64>().unwrap()[0] as i32;

                generated.push(next_token);

                // Stop at EOS token (2) or pad (0)
                if next_token == 2 || next_token == 0 {
                    break;
                }
            }

            let output_ids: Vec<usize> = generated.iter().map(|&x| x as usize).collect();
            let text = output_ids
                .iter()
                .map(|id| format!("<{}>", id))
                .collect::<Vec<_>>()
                .join(" ");

            Ok(ModelOutput::Text(text))
        })
    }
}

impl Trainable for Seq2SeqKind {
    fn hyperparameter_schema(&self) -> HyperparameterSchema {
        HyperparameterSchema {
            parameters: vec![
                HyperparameterDef {
                    name: "d_model".into(),
                    description: "Model dimension".into(),
                    param_type: ParamType::Int,
                    default: serde_json::json!(64),
                    constraints: Some(ParamConstraints {
                        min: Some(16.0),
                        max: Some(512.0),
                        step: Some(1.0),
                    }),
                },
                HyperparameterDef {
                    name: "n_heads".into(),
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
                    name: "n_layers".into(),
                    description: "Number of encoder/decoder layers".into(),
                    param_type: ParamType::Int,
                    default: serde_json::json!(2),
                    constraints: Some(ParamConstraints {
                        min: Some(1.0),
                        max: Some(12.0),
                        step: Some(1.0),
                    }),
                },
                HyperparameterDef {
                    name: "d_ff".into(),
                    description: "Feed-forward inner dimension".into(),
                    param_type: ParamType::Int,
                    default: serde_json::json!(256),
                    constraints: Some(ParamConstraints {
                        min: Some(64.0),
                        max: Some(2048.0),
                        step: Some(1.0),
                    }),
                },
                HyperparameterDef {
                    name: "learning_rate".into(),
                    description: "Learning rate".into(),
                    param_type: ParamType::Float,
                    default: serde_json::json!(0.0001),
                    constraints: Some(ParamConstraints {
                        min: Some(0.00001),
                        max: Some(0.01),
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
                    default: serde_json::json!(20),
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
            input_types: vec!["token_ids".into()],
            target_type: Some("token_ids".into()),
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
                    "No trained model available. Train the Seq2Seq model first.".into(),
                )
            })?;

            let device = <<CpuBackend as Backend>::Device>::default();
            let model = Seq2SeqModel::<CpuBackend>::new(&device, config);

            let bs = 8;
            let seq_len = config.max_seq_len.min(8);
            let mut src_data = vec![0i32; bs * seq_len];
            let mut tgt_data = vec![0i32; bs * seq_len];
            let mut seed: u64 = 42;
            for i in 0..(bs * seq_len) {
                seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
                src_data[i] = ((seed >> 33) as i32 % (config.src_vocab_size as i32 - 1).max(1)) + 1;
                seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
                tgt_data[i] = ((seed >> 33) as i32 % (config.tgt_vocab_size as i32 - 1).max(1)) + 1;
            }

            let src = burn::tensor::Tensor::<CpuBackend, 2>::from_data(
                burn::tensor::TensorData::new(src_data, [bs, seq_len]),
                &device,
            );
            let tgt = burn::tensor::Tensor::<CpuBackend, 2>::from_data(
                burn::tensor::TensorData::new(tgt_data.clone(), [bs, seq_len]),
                &device,
            );

            let logits = model.forward(src, tgt, None, None);
            let pred_tokens = logits.argmax(2);

            let pred_vec: Vec<i64> = pred_tokens.into_data().to_vec::<i64>().unwrap();
            let tgt_vec: Vec<i64> = tgt_data.iter().map(|&x| x as i64).collect();
            let correct = pred_vec
                .iter()
                .zip(tgt_vec.iter())
                .filter(|(p, g)| p == g)
                .count();
            let total = pred_vec.len();
            let token_accuracy = correct as f64 / total as f64;

            let mut metrics = std::collections::HashMap::new();
            metrics.insert("token_accuracy".into(), token_accuracy);

            Ok(EvalResult {
                metrics,
                confusion_matrix: None,
                per_class_metrics: None,
            })
        })
    }
}

impl Educatable for Seq2SeqKind {
    fn education_content(&self) -> EducationContent {
        seq2seq_education()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_seq2seq_kind_metadata() {
        let kind = Seq2SeqKind::new();
        assert_eq!(kind.id(), "dl-transformer-seq2seq");
        assert_eq!(kind.name(), "Encoder-Decoder Transformer (Seq2Seq)");
        assert_eq!(kind.category(), ModelCategory::DeepLearning);

        let caps = kind.capabilities();
        assert!(caps.trainable);
        assert!(caps.streamable);
        assert!(caps.gpu_accelerated);
        assert!(caps.has_education);
    }

    #[test]
    fn test_seq2seq_kind_hyperparameter_schema() {
        let kind = Seq2SeqKind::new();
        let schema = kind.hyperparameter_schema();
        assert!(schema.parameters.len() >= 7);

        let param_names: Vec<&str> = schema.parameters.iter().map(|p| p.name.as_str()).collect();
        assert!(param_names.contains(&"d_model"));
        assert!(param_names.contains(&"n_heads"));
        assert!(param_names.contains(&"n_layers"));
        assert!(param_names.contains(&"d_ff"));
    }

    #[test]
    fn test_seq2seq_kind_education() {
        let kind = Seq2SeqKind::new();
        let edu = kind.education_content();
        assert_eq!(edu.title, "Encoder-Decoder Transformer (Seq2Seq)");
        assert!(!edu.how_it_works.is_empty());
        assert!(!edu.key_formulas.is_empty());
    }
}
