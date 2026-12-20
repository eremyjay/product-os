//! RNN training logic: Trainable impl, training loops, and helpers.

use std::collections::HashMap;

use crate::core::traits::*;
use crate::core::types::ModelError;
use crate::dl::core::backend::CpuBackend;
use crate::dl::core::training as dl_training;
use crate::dl::core::training::DlTrainConfig;
use crate::dl::rnn::models::gru::{GruConfig, GruModel};
use crate::dl::rnn::models::lstm::{LstmConfig, LstmModel};
use crate::dl::rnn::models::vanilla_rnn::{VanillaRnnConfig, VanillaRnnModel};
use crate::dl::rnn::models::SequenceTask;
use crate::dl::rnn::sequence_batcher::{SequenceBatcher, SequenceConfig, TruncationStrategy};

use burn::tensor::activation as act;
use burn::tensor::backend::Backend;
use burn::tensor::Tensor;

use super::artifacts;
use super::RnnVariant;

// ---------------------------------------------------------------------------
// Trainable impl
// ---------------------------------------------------------------------------
impl crate::core::traits::Trainable for super::RnnKind {
    fn hyperparameter_schema(&self) -> HyperparameterSchema {
        HyperparameterSchema {
            parameters: vec![
                HyperparameterDef {
                    name: "hidden_dim".into(),
                    description: "Hidden state dimension".into(),
                    param_type: ParamType::Int,
                    default: serde_json::json!(32),
                    constraints: Some(ParamConstraints {
                        min: Some(4.0),
                        max: Some(512.0),
                        step: Some(1.0),
                    }),
                },
                HyperparameterDef {
                    name: "n_layers".into(),
                    description: "Number of stacked RNN layers".into(),
                    param_type: ParamType::Int,
                    default: serde_json::json!(1),
                    constraints: Some(ParamConstraints {
                        min: Some(1.0),
                        max: Some(8.0),
                        step: Some(1.0),
                    }),
                },
                HyperparameterDef {
                    name: "bidirectional".into(),
                    description: "Process sequences in both directions".into(),
                    param_type: ParamType::Bool,
                    default: serde_json::json!(false),
                    constraints: None,
                },
                HyperparameterDef {
                    name: "dropout".into(),
                    description: "Dropout probability between RNN layers".into(),
                    param_type: ParamType::Float,
                    default: serde_json::json!(0.0),
                    constraints: Some(ParamConstraints {
                        min: Some(0.0),
                        max: Some(0.5),
                        step: Some(0.05),
                    }),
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
                    description: "Number of sequences per mini-batch".into(),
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
                HyperparameterDef {
                    name: "gradient_clipping".into(),
                    description: "Max gradient norm for clipping (prevents exploding gradients)"
                        .into(),
                    param_type: ParamType::Float,
                    default: serde_json::json!(5.0),
                    constraints: Some(ParamConstraints {
                        min: Some(0.1),
                        max: Some(100.0),
                        step: Some(0.1),
                    }),
                },
                HyperparameterDef {
                    name: "early_stopping_patience".into(),
                    description: "Stop after N epochs without improvement (0 = disabled)".into(),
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
            min_samples: 50,
            input_types: vec!["sequence".into(), "text".into()],
            target_type: Some("categorical".into()),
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
            let (_variant, artifact) = artifacts::load_rnn_artifact(&config.artifact_path)?;

            // Generate synthetic eval data
            let n_eval = 50;
            let feature_dim = 4;
            let max_seq_len = 10;
            let sequences =
                generate_synthetic_sequences(n_eval, max_seq_len, feature_dim, artifact.n_classes);

            let seq_config = SequenceConfig {
                max_sequence_length: max_seq_len,
                feature_dim,
                padding_value: 0.0,
                truncation: TruncationStrategy::Left,
            };

            let device = <<CpuBackend as Backend>::Device>::default();
            let batcher = SequenceBatcher::new(seq_config);
            let batch = batcher.batch::<CpuBackend>(&sequences, artifact.n_classes, &device);

            // Forward pass (inference: no dropout)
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

            let pred_data = logits.into_data().to_vec::<f32>().unwrap();
            let tgt_flat: Vec<f32> = batch.targets_onehot.into_data().to_vec::<f32>().unwrap();

            let eval_metrics = crate::dl::core::metrics::classification_metrics(
                &pred_data,
                &tgt_flat,
                n_eval,
                artifact.n_classes,
            );

            Ok(EvalResult {
                metrics: eval_metrics,
                confusion_matrix: None,
                per_class_metrics: None,
            })
        })
    }
}

// ---------------------------------------------------------------------------
// RNN training loop
// ---------------------------------------------------------------------------

/// Cross-entropy loss for sequence classification.
fn rnn_cross_entropy<B: Backend>(logits: Tensor<B, 2>, targets: Tensor<B, 2>) -> Tensor<B, 1> {
    let batch_size = logits.dims()[0];
    let log_probs = act::log_softmax(logits, 1);
    let nll = (targets * log_probs).sum().neg();
    nll / (batch_size as f32)
}

/// Manual SGD update for a linear layer (same pattern as CNN/MLP).
fn sgd_update_linear<B: burn::tensor::backend::AutodiffBackend>(
    layer: burn::nn::Linear<B>,
    grads: &B::Gradients,
    lr: f32,
    max_grad_norm: Option<f64>,
) -> burn::nn::Linear<B> {
    use burn::tensor::Tensor;

    let w_inner = layer.weight.val().inner();
    let w_grad = layer.weight.val().grad(grads);
    let new_w_inner = match w_grad {
        Some(g) => {
            let g = clip_grad_tensor(g, max_grad_norm);
            w_inner - g * lr
        }
        None => w_inner,
    };
    let new_w = Tensor::<B, 2>::from_inner(new_w_inner);

    let new_b = layer.bias.as_ref().map(|b| {
        let b_inner = b.val().inner();
        let b_grad = b.val().grad(grads);
        let new_b_inner = match b_grad {
            Some(g) => {
                let g = clip_grad_tensor(g, max_grad_norm);
                b_inner - g * lr
            }
            None => b_inner,
        };
        Tensor::<B, 1>::from_inner(new_b_inner)
    });

    let device = <B::Device as Default>::default();
    let dims = new_w.dims();
    let has_bias = layer.bias.is_some();
    let mut new_layer = burn::nn::LinearConfig::new(dims[1], dims[0])
        .with_bias(has_bias)
        .init(&device);

    new_layer.weight = burn::module::Param::from_tensor(new_w);
    if let (Some(nb), Some(_)) = (new_b, &new_layer.bias) {
        new_layer.bias = Some(burn::module::Param::from_tensor(nb));
    }
    new_layer
}

/// Clip gradient tensor by max norm (proper norm-based clipping).
fn clip_grad_tensor<B: Backend, const D: usize>(
    grad: Tensor<B, D>,
    max_norm: Option<f64>,
) -> Tensor<B, D> {
    match max_norm {
        Some(max_n) => {
            let flat = grad.clone().flatten::<1>(0, D - 1);
            let norm = flat.clone().powf_scalar(2.0).sum().sqrt();
            let norm_val: f32 = norm
                .clone()
                .into_data()
                .to_vec::<f32>()
                .unwrap_or_else(|_| vec![0.0])[0];
            if norm_val > max_n as f32 {
                grad * (max_n as f32 / norm_val.max(1e-8))
            } else {
                grad
            }
        }
        None => grad,
    }
}

/// Run the RNN training loop.
#[allow(clippy::too_many_arguments)]
pub(super) fn run_rnn_training(
    variant: &RnnVariant,
    train_sequences: &[(Vec<Vec<f32>>, usize)],
    val_sequences: &[(Vec<Vec<f32>>, usize)],
    seq_config: &SequenceConfig,
    n_classes: usize,
    hidden_dim: usize,
    n_layers: usize,
    bidirectional: bool,
    dropout: f64,
    dl_config: &DlTrainConfig,
    logger: &dyn MetricLogger,
) -> Result<(usize, HashMap<String, f64>), ModelError> {
    let n_train = train_sequences.len();
    if n_train == 0 {
        return Err(ModelError::InvalidInput("Empty training set".into()));
    }

    tracing::info!(
        optimizer = dl_training::optimizer_name(dl_config),
        "Using optimizer"
    );

    let feature_dim = seq_config.feature_dim;
    let output_dim = n_classes;

    match variant {
        RnnVariant::VanillaRnn => {
            let config = VanillaRnnConfig {
                input_dim: feature_dim,
                hidden_dim,
                n_layers,
                bidirectional,
                dropout,
                output_dim,
                task: SequenceTask::Classification { n_classes },
            };
            run_training_loop_vanilla(
                &config,
                train_sequences,
                val_sequences,
                seq_config,
                n_classes,
                dl_config,
                logger,
            )
        }
        RnnVariant::Lstm => {
            let config = LstmConfig {
                input_dim: feature_dim,
                hidden_dim,
                n_layers,
                bidirectional,
                dropout,
                output_dim,
                task: SequenceTask::Classification { n_classes },
            };
            run_training_loop_lstm(
                &config,
                train_sequences,
                val_sequences,
                seq_config,
                n_classes,
                dl_config,
                logger,
            )
        }
        RnnVariant::Gru => {
            let config = GruConfig {
                input_dim: feature_dim,
                hidden_dim,
                n_layers,
                bidirectional,
                dropout,
                output_dim,
                task: SequenceTask::Classification { n_classes },
            };
            run_training_loop_gru(
                &config,
                train_sequences,
                val_sequences,
                seq_config,
                n_classes,
                dl_config,
                logger,
            )
        }
    }
}

/// Training loop for Vanilla RNN.
pub(super) fn run_training_loop_vanilla(
    model_config: &VanillaRnnConfig,
    train_sequences: &[(Vec<Vec<f32>>, usize)],
    val_sequences: &[(Vec<Vec<f32>>, usize)],
    seq_config: &SequenceConfig,
    n_classes: usize,
    dl_config: &DlTrainConfig,
    logger: &dyn MetricLogger,
) -> Result<(usize, HashMap<String, f64>), ModelError> {
    use crate::dl::core::metrics;

    let device = <<CpuBackend as Backend>::Device>::default();
    let mut model = VanillaRnnModel::<CpuBackend>::new(&device, model_config);
    let batcher = SequenceBatcher::new(seq_config.clone());

    logger.log_message(&format!("Vanilla RNN: {} parameters", model.num_params()));

    let n_train = train_sequences.len();
    let current_lr = dl_config.learning_rate;
    let max_grad_norm = dl_config.gradient_clipping;
    let mut final_metrics = HashMap::new();
    let mut epochs_completed = 0;
    let mut best_val_loss = f64::MAX;
    let mut epochs_no_improve = 0usize;

    for epoch in 0..dl_config.epochs {
        let mut epoch_loss = 0.0;
        let mut epoch_correct = 0usize;
        let mut epoch_total = 0usize;
        let mut n_batches = 0;

        let mut offset = 0;
        while offset < n_train {
            let end = (offset + dl_config.batch_size).min(n_train);
            let batch_seqs = &train_sequences[offset..end];
            let batch = batcher.batch::<CpuBackend>(batch_seqs, n_classes, &device);
            let bs = batch_seqs.len();

            model.set_training(true);
            let logits = model.forward(batch.sequences);
            let loss = rnn_cross_entropy(logits.clone(), batch.targets_onehot.clone());
            let loss_val: f64 = loss.clone().into_data().to_vec::<f32>().unwrap()[0] as f64;

            let pred_data = logits.clone().into_data().to_vec::<f32>().unwrap();
            let tgt_data = batch.targets_onehot.into_data().to_vec::<f32>().unwrap();
            let acc = metrics::accuracy(&pred_data, &tgt_data, bs, n_classes);
            epoch_correct += (acc * bs as f64).round() as usize;
            epoch_total += bs;

            // Backward + SGD
            let grads = loss.backward();
            let lr_f32 = current_lr as f32;

            // Update forward cells
            for i in 0..model.forward_cells.len() {
                let old_w_ih = std::mem::replace(
                    &mut model.forward_cells[i].w_ih,
                    burn::nn::LinearConfig::new(1, 1).init(&device),
                );
                model.forward_cells[i].w_ih =
                    sgd_update_linear(old_w_ih, &grads, lr_f32, max_grad_norm);

                let old_w_hh = std::mem::replace(
                    &mut model.forward_cells[i].w_hh,
                    burn::nn::LinearConfig::new(1, 1).init(&device),
                );
                model.forward_cells[i].w_hh =
                    sgd_update_linear(old_w_hh, &grads, lr_f32, max_grad_norm);
            }

            // Update backward cells (if bidirectional)
            for i in 0..model.backward_cells.len() {
                let old_w_ih = std::mem::replace(
                    &mut model.backward_cells[i].w_ih,
                    burn::nn::LinearConfig::new(1, 1).init(&device),
                );
                model.backward_cells[i].w_ih =
                    sgd_update_linear(old_w_ih, &grads, lr_f32, max_grad_norm);

                let old_w_hh = std::mem::replace(
                    &mut model.backward_cells[i].w_hh,
                    burn::nn::LinearConfig::new(1, 1).init(&device),
                );
                model.backward_cells[i].w_hh =
                    sgd_update_linear(old_w_hh, &grads, lr_f32, max_grad_norm);
            }

            // Update FC
            let old_fc = std::mem::replace(
                &mut model.fc,
                burn::nn::LinearConfig::new(1, 1).init(&device),
            );
            model.fc = sgd_update_linear(old_fc, &grads, lr_f32, max_grad_norm);

            epoch_loss += loss_val;
            n_batches += 1;
            offset = end;
        }

        epoch_loss /= n_batches as f64;
        let train_acc = epoch_correct as f64 / epoch_total as f64;

        let mut epoch_metrics = HashMap::new();
        epoch_metrics.insert("train_loss".into(), epoch_loss);
        epoch_metrics.insert("accuracy".into(), train_acc);

        // Validation (eval mode: no dropout)
        if !val_sequences.is_empty() {
            model.set_training(false);
            let val_batch = batcher.batch::<CpuBackend>(val_sequences, n_classes, &device);
            let val_logits = model.forward(val_batch.sequences);
            let val_loss = rnn_cross_entropy(val_logits.clone(), val_batch.targets_onehot.clone());
            let vl: f64 = val_loss.into_data().to_vec::<f32>().unwrap()[0] as f64;
            let val_pred = val_logits.into_data().to_vec::<f32>().unwrap();
            let val_tgt = val_batch
                .targets_onehot
                .into_data()
                .to_vec::<f32>()
                .unwrap();
            let val_acc = metrics::accuracy(&val_pred, &val_tgt, val_sequences.len(), n_classes);
            epoch_metrics.insert("val_loss".into(), vl);
            epoch_metrics.insert("val_accuracy".into(), val_acc);
        }

        logger.log_epoch(epoch, &epoch_metrics);
        logger.log_metric("learning_rate", current_lr, epoch);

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

/// Training loop for LSTM.
pub(super) fn run_training_loop_lstm(
    model_config: &LstmConfig,
    train_sequences: &[(Vec<Vec<f32>>, usize)],
    val_sequences: &[(Vec<Vec<f32>>, usize)],
    seq_config: &SequenceConfig,
    n_classes: usize,
    dl_config: &DlTrainConfig,
    logger: &dyn MetricLogger,
) -> Result<(usize, HashMap<String, f64>), ModelError> {
    use crate::dl::core::metrics;

    let device = <<CpuBackend as Backend>::Device>::default();
    let mut model = LstmModel::<CpuBackend>::new(&device, model_config);
    let batcher = SequenceBatcher::new(seq_config.clone());

    logger.log_message(&format!("LSTM: {} parameters", model.num_params()));

    let n_train = train_sequences.len();
    let current_lr = dl_config.learning_rate;
    let max_grad_norm = dl_config.gradient_clipping;
    let mut final_metrics = HashMap::new();
    let mut epochs_completed = 0;
    let mut best_val_loss = f64::MAX;
    let mut epochs_no_improve = 0usize;

    for epoch in 0..dl_config.epochs {
        let mut epoch_loss = 0.0;
        let mut epoch_correct = 0usize;
        let mut epoch_total = 0usize;
        let mut n_batches = 0;

        let mut offset = 0;
        while offset < n_train {
            let end = (offset + dl_config.batch_size).min(n_train);
            let batch_seqs = &train_sequences[offset..end];
            let batch = batcher.batch::<CpuBackend>(batch_seqs, n_classes, &device);
            let bs = batch_seqs.len();

            model.set_training(true);
            let logits = model.forward(batch.sequences);
            let loss = rnn_cross_entropy(logits.clone(), batch.targets_onehot.clone());
            let loss_val: f64 = loss.clone().into_data().to_vec::<f32>().unwrap()[0] as f64;

            let pred_data = logits.clone().into_data().to_vec::<f32>().unwrap();
            let tgt_data = batch.targets_onehot.into_data().to_vec::<f32>().unwrap();
            let acc = metrics::accuracy(&pred_data, &tgt_data, bs, n_classes);
            epoch_correct += (acc * bs as f64).round() as usize;
            epoch_total += bs;

            let grads = loss.backward();
            let lr_f32 = current_lr as f32;

            // Update LSTM forward cells
            for i in 0..model.forward_cells.len() {
                let old_w_ih = std::mem::replace(
                    &mut model.forward_cells[i].w_ih,
                    burn::nn::LinearConfig::new(1, 1).init(&device),
                );
                model.forward_cells[i].w_ih =
                    sgd_update_linear(old_w_ih, &grads, lr_f32, max_grad_norm);

                let old_w_hh = std::mem::replace(
                    &mut model.forward_cells[i].w_hh,
                    burn::nn::LinearConfig::new(1, 1).init(&device),
                );
                model.forward_cells[i].w_hh =
                    sgd_update_linear(old_w_hh, &grads, lr_f32, max_grad_norm);
            }

            // Update backward cells
            for i in 0..model.backward_cells.len() {
                let old_w_ih = std::mem::replace(
                    &mut model.backward_cells[i].w_ih,
                    burn::nn::LinearConfig::new(1, 1).init(&device),
                );
                model.backward_cells[i].w_ih =
                    sgd_update_linear(old_w_ih, &grads, lr_f32, max_grad_norm);

                let old_w_hh = std::mem::replace(
                    &mut model.backward_cells[i].w_hh,
                    burn::nn::LinearConfig::new(1, 1).init(&device),
                );
                model.backward_cells[i].w_hh =
                    sgd_update_linear(old_w_hh, &grads, lr_f32, max_grad_norm);
            }

            let old_fc = std::mem::replace(
                &mut model.fc,
                burn::nn::LinearConfig::new(1, 1).init(&device),
            );
            model.fc = sgd_update_linear(old_fc, &grads, lr_f32, max_grad_norm);

            epoch_loss += loss_val;
            n_batches += 1;
            offset = end;
        }

        epoch_loss /= n_batches as f64;
        let train_acc = epoch_correct as f64 / epoch_total as f64;

        let mut epoch_metrics = HashMap::new();
        epoch_metrics.insert("train_loss".into(), epoch_loss);
        epoch_metrics.insert("accuracy".into(), train_acc);

        if !val_sequences.is_empty() {
            let val_batch = batcher.batch::<CpuBackend>(val_sequences, n_classes, &device);
            let val_logits = model.forward(val_batch.sequences);
            let val_loss = rnn_cross_entropy(val_logits.clone(), val_batch.targets_onehot.clone());
            let vl: f64 = val_loss.into_data().to_vec::<f32>().unwrap()[0] as f64;
            let val_pred = val_logits.into_data().to_vec::<f32>().unwrap();
            let val_tgt = val_batch
                .targets_onehot
                .into_data()
                .to_vec::<f32>()
                .unwrap();
            let val_acc = metrics::accuracy(&val_pred, &val_tgt, val_sequences.len(), n_classes);
            epoch_metrics.insert("val_loss".into(), vl);
            epoch_metrics.insert("val_accuracy".into(), val_acc);
        }

        logger.log_epoch(epoch, &epoch_metrics);
        logger.log_metric("learning_rate", current_lr, epoch);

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

/// Training loop for GRU.
pub(super) fn run_training_loop_gru(
    model_config: &GruConfig,
    train_sequences: &[(Vec<Vec<f32>>, usize)],
    val_sequences: &[(Vec<Vec<f32>>, usize)],
    seq_config: &SequenceConfig,
    n_classes: usize,
    dl_config: &DlTrainConfig,
    logger: &dyn MetricLogger,
) -> Result<(usize, HashMap<String, f64>), ModelError> {
    use crate::dl::core::metrics;

    let device = <<CpuBackend as Backend>::Device>::default();
    let mut model = GruModel::<CpuBackend>::new(&device, model_config);
    let batcher = SequenceBatcher::new(seq_config.clone());

    logger.log_message(&format!("GRU: {} parameters", model.num_params()));

    let n_train = train_sequences.len();
    let current_lr = dl_config.learning_rate;
    let max_grad_norm = dl_config.gradient_clipping;
    let mut final_metrics = HashMap::new();
    let mut epochs_completed = 0;
    let mut best_val_loss = f64::MAX;
    let mut epochs_no_improve = 0usize;

    for epoch in 0..dl_config.epochs {
        let mut epoch_loss = 0.0;
        let mut epoch_correct = 0usize;
        let mut epoch_total = 0usize;
        let mut n_batches = 0;

        let mut offset = 0;
        while offset < n_train {
            let end = (offset + dl_config.batch_size).min(n_train);
            let batch_seqs = &train_sequences[offset..end];
            let batch = batcher.batch::<CpuBackend>(batch_seqs, n_classes, &device);
            let bs = batch_seqs.len();

            model.set_training(true);
            let logits = model.forward(batch.sequences);
            let loss = rnn_cross_entropy(logits.clone(), batch.targets_onehot.clone());
            let loss_val: f64 = loss.clone().into_data().to_vec::<f32>().unwrap()[0] as f64;

            let pred_data = logits.clone().into_data().to_vec::<f32>().unwrap();
            let tgt_data = batch.targets_onehot.into_data().to_vec::<f32>().unwrap();
            let acc = metrics::accuracy(&pred_data, &tgt_data, bs, n_classes);
            epoch_correct += (acc * bs as f64).round() as usize;
            epoch_total += bs;

            let grads = loss.backward();
            let lr_f32 = current_lr as f32;

            // Update GRU forward cells
            for i in 0..model.forward_cells.len() {
                let old = std::mem::replace(
                    &mut model.forward_cells[i].w_gates_ih,
                    burn::nn::LinearConfig::new(1, 1).init(&device),
                );
                model.forward_cells[i].w_gates_ih =
                    sgd_update_linear(old, &grads, lr_f32, max_grad_norm);

                let old = std::mem::replace(
                    &mut model.forward_cells[i].w_gates_hh,
                    burn::nn::LinearConfig::new(1, 1).init(&device),
                );
                model.forward_cells[i].w_gates_hh =
                    sgd_update_linear(old, &grads, lr_f32, max_grad_norm);

                let old = std::mem::replace(
                    &mut model.forward_cells[i].w_candidate_ih,
                    burn::nn::LinearConfig::new(1, 1).init(&device),
                );
                model.forward_cells[i].w_candidate_ih =
                    sgd_update_linear(old, &grads, lr_f32, max_grad_norm);

                let old = std::mem::replace(
                    &mut model.forward_cells[i].w_candidate_hh,
                    burn::nn::LinearConfig::new(1, 1).init(&device),
                );
                model.forward_cells[i].w_candidate_hh =
                    sgd_update_linear(old, &grads, lr_f32, max_grad_norm);
            }

            // Update backward cells
            for i in 0..model.backward_cells.len() {
                let old = std::mem::replace(
                    &mut model.backward_cells[i].w_gates_ih,
                    burn::nn::LinearConfig::new(1, 1).init(&device),
                );
                model.backward_cells[i].w_gates_ih =
                    sgd_update_linear(old, &grads, lr_f32, max_grad_norm);

                let old = std::mem::replace(
                    &mut model.backward_cells[i].w_gates_hh,
                    burn::nn::LinearConfig::new(1, 1).init(&device),
                );
                model.backward_cells[i].w_gates_hh =
                    sgd_update_linear(old, &grads, lr_f32, max_grad_norm);

                let old = std::mem::replace(
                    &mut model.backward_cells[i].w_candidate_ih,
                    burn::nn::LinearConfig::new(1, 1).init(&device),
                );
                model.backward_cells[i].w_candidate_ih =
                    sgd_update_linear(old, &grads, lr_f32, max_grad_norm);

                let old = std::mem::replace(
                    &mut model.backward_cells[i].w_candidate_hh,
                    burn::nn::LinearConfig::new(1, 1).init(&device),
                );
                model.backward_cells[i].w_candidate_hh =
                    sgd_update_linear(old, &grads, lr_f32, max_grad_norm);
            }

            let old_fc = std::mem::replace(
                &mut model.fc,
                burn::nn::LinearConfig::new(1, 1).init(&device),
            );
            model.fc = sgd_update_linear(old_fc, &grads, lr_f32, max_grad_norm);

            epoch_loss += loss_val;
            n_batches += 1;
            offset = end;
        }

        epoch_loss /= n_batches as f64;
        let train_acc = epoch_correct as f64 / epoch_total as f64;

        let mut epoch_metrics = HashMap::new();
        epoch_metrics.insert("train_loss".into(), epoch_loss);
        epoch_metrics.insert("accuracy".into(), train_acc);

        if !val_sequences.is_empty() {
            let val_batch = batcher.batch::<CpuBackend>(val_sequences, n_classes, &device);
            let val_logits = model.forward(val_batch.sequences);
            let val_loss = rnn_cross_entropy(val_logits.clone(), val_batch.targets_onehot.clone());
            let vl: f64 = val_loss.into_data().to_vec::<f32>().unwrap()[0] as f64;
            let val_pred = val_logits.into_data().to_vec::<f32>().unwrap();
            let val_tgt = val_batch
                .targets_onehot
                .into_data()
                .to_vec::<f32>()
                .unwrap();
            let val_acc = metrics::accuracy(&val_pred, &val_tgt, val_sequences.len(), n_classes);
            epoch_metrics.insert("val_loss".into(), vl);
            epoch_metrics.insert("val_accuracy".into(), val_acc);
        }

        logger.log_epoch(epoch, &epoch_metrics);
        logger.log_metric("learning_rate", current_lr, epoch);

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
// Synthetic data generation
// ---------------------------------------------------------------------------

/// Generate synthetic sequence data for testing/demo purposes.
///
/// Each class has a distinct pattern:
/// - Class 0: ascending values
/// - Class 1: descending values
/// - Class 2+: oscillating patterns with different frequencies
pub(super) fn generate_synthetic_sequences(
    n_samples: usize,
    seq_len: usize,
    feature_dim: usize,
    n_classes: usize,
) -> Vec<(Vec<Vec<f32>>, usize)> {
    let mut sequences = Vec::with_capacity(n_samples);

    // Simple deterministic PRNG for reproducibility (no external deps)
    let mut rng_state: u64 = 42;
    let mut next_rand = || -> f32 {
        rng_state = rng_state
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        ((rng_state >> 33) as f32) / (u32::MAX as f32) * 2.0 - 1.0
    };

    for i in 0..n_samples {
        let label = i % n_classes;
        let mut seq = Vec::with_capacity(seq_len);

        for t in 0..seq_len {
            let mut features = Vec::with_capacity(feature_dim);
            let t_norm = t as f32 / seq_len as f32;

            for f in 0..feature_dim {
                let base = match label {
                    0 => t_norm * (1.0 + f as f32 * 0.1),         // ascending
                    1 => (1.0 - t_norm) * (1.0 + f as f32 * 0.1), // descending
                    c => {
                        let freq = (c as f32 + 1.0) * std::f32::consts::PI;
                        (t_norm * freq + f as f32 * 0.5).sin() // oscillating
                    }
                };
                let noise = next_rand() * 0.1;
                features.push(base + noise);
            }
            seq.push(features);
        }

        sequences.push((seq, label));
    }

    sequences
}

// ---------------------------------------------------------------------------
// Tests - Tier 2 integration tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dl::core::training::OptimizerType;
    use crate::dl::rnn::models::gru::GruConfig;
    use crate::dl::rnn::models::lstm::LstmConfig;
    use crate::dl::rnn::models::vanilla_rnn::VanillaRnnConfig;
    use crate::dl::rnn::models::SequenceTask;

    /// Helper: a no-op metric logger for integration tests.
    struct SilentLogger;
    impl MetricLogger for SilentLogger {
        fn log_epoch(&self, _epoch: usize, _metrics: &HashMap<String, f64>) {}
        fn log_metric(&self, _name: &str, _value: f64, _step: usize) {}
        fn log_message(&self, _message: &str) {}
    }

    #[test]
    fn test_lstm_training_loss_decreases() {
        let n_samples = 100;
        let seq_len = 10;
        let feature_dim = 4;
        let n_classes = 3;
        let sequences = generate_synthetic_sequences(n_samples, seq_len, feature_dim, n_classes);

        let seq_config = SequenceConfig {
            max_sequence_length: seq_len,
            feature_dim,
            padding_value: 0.0,
            truncation: TruncationStrategy::Left,
        };

        let dl_config = DlTrainConfig {
            epochs: 10,
            batch_size: 32,
            learning_rate: 0.01,
            optimizer: OptimizerType::Sgd { momentum: 0.0 },
            gradient_clipping: Some(5.0),
            ..DlTrainConfig::default()
        };

        let lstm_config = LstmConfig {
            input_dim: feature_dim,
            hidden_dim: 16,
            n_layers: 1,
            bidirectional: false,
            dropout: 0.0,
            output_dim: n_classes,
            task: SequenceTask::Classification { n_classes },
        };

        use std::sync::{Arc, Mutex};
        struct CapturingLogger {
            epoch_losses: Arc<Mutex<Vec<f64>>>,
        }
        impl MetricLogger for CapturingLogger {
            fn log_epoch(&self, _epoch: usize, metrics: &HashMap<String, f64>) {
                if let Some(&loss) = metrics.get("train_loss") {
                    self.epoch_losses
                        .lock()
                        .expect("training metrics lock poisoned")
                        .push(loss);
                }
            }
            fn log_metric(&self, _name: &str, _value: f64, _step: usize) {}
            fn log_message(&self, _message: &str) {}
        }

        let epoch_losses = Arc::new(Mutex::new(Vec::new()));
        let logger = CapturingLogger {
            epoch_losses: epoch_losses.clone(),
        };

        let n_val = 20;
        let train_seqs = &sequences[..n_samples - n_val];
        let val_seqs = &sequences[n_samples - n_val..];

        let result = run_training_loop_lstm(
            &lstm_config,
            train_seqs,
            val_seqs,
            &seq_config,
            n_classes,
            &dl_config,
            &logger,
        );

        assert!(result.is_ok(), "Training should complete without errors");
        let (epochs_completed, final_metrics) = result.unwrap();
        assert_eq!(epochs_completed, 10, "Should train for all 10 epochs");

        let losses = epoch_losses.lock().expect("training metrics lock poisoned");
        assert!(
            losses.len() >= 2,
            "Should have at least 2 epochs of loss data"
        );

        let first_loss = losses[0];
        let last_loss = losses[losses.len() - 1];
        assert!(
            last_loss < first_loss,
            "Loss should decrease over training: first={:.4}, last={:.4}",
            first_loss,
            last_loss,
        );

        assert!(final_metrics.contains_key("train_loss"));
        assert!(final_metrics.contains_key("accuracy"));
    }

    #[test]
    fn test_gru_training_loss_decreases() {
        let n_samples = 120;
        let seq_len = 10;
        let feature_dim = 4;
        let n_classes = 3;
        let sequences = generate_synthetic_sequences(n_samples, seq_len, feature_dim, n_classes);

        let seq_config = SequenceConfig {
            max_sequence_length: seq_len,
            feature_dim,
            padding_value: 0.0,
            truncation: TruncationStrategy::Left,
        };

        let dl_config = DlTrainConfig {
            epochs: 15,
            batch_size: 32,
            learning_rate: 0.01,
            optimizer: OptimizerType::Sgd { momentum: 0.0 },
            gradient_clipping: Some(5.0),
            ..DlTrainConfig::default()
        };

        let gru_config = GruConfig {
            input_dim: feature_dim,
            hidden_dim: 16,
            n_layers: 1,
            bidirectional: false,
            dropout: 0.0,
            output_dim: n_classes,
            task: SequenceTask::Classification { n_classes },
        };

        use std::sync::{Arc, Mutex};
        struct CapturingLogger2 {
            epoch_losses: Arc<Mutex<Vec<f64>>>,
        }
        impl MetricLogger for CapturingLogger2 {
            fn log_epoch(&self, _epoch: usize, metrics: &HashMap<String, f64>) {
                if let Some(&loss) = metrics.get("train_loss") {
                    self.epoch_losses
                        .lock()
                        .expect("training metrics lock poisoned")
                        .push(loss);
                }
            }
            fn log_metric(&self, _name: &str, _value: f64, _step: usize) {}
            fn log_message(&self, _message: &str) {}
        }

        let epoch_losses = Arc::new(Mutex::new(Vec::new()));
        let logger = CapturingLogger2 {
            epoch_losses: epoch_losses.clone(),
        };

        let n_val = 20;
        let train_seqs = &sequences[..n_samples - n_val];
        let val_seqs = &sequences[n_samples - n_val..];

        let result = run_training_loop_gru(
            &gru_config,
            train_seqs,
            val_seqs,
            &seq_config,
            n_classes,
            &dl_config,
            &logger,
        );

        assert!(result.is_ok(), "Training should complete without errors");
        let (epochs_completed, final_metrics) = result.unwrap();
        assert_eq!(epochs_completed, 15);

        let losses = epoch_losses.lock().expect("training metrics lock poisoned");
        assert!(losses.len() >= 2);

        let first_loss = losses[0];
        let last_loss = losses[losses.len() - 1];
        assert!(
            last_loss < first_loss,
            "GRU loss should decrease: first={:.4}, last={:.4}",
            first_loss,
            last_loss,
        );

        let final_acc = final_metrics.get("accuracy").copied().unwrap_or(0.0);
        assert!(
            final_acc >= 0.30,
            "Final accuracy ({:.3}) should show learning (>= 0.30)",
            final_acc,
        );
    }

    #[test]
    fn test_vanilla_rnn_training_runs() {
        let n_samples = 60;
        let seq_len = 8;
        let feature_dim = 4;
        let n_classes = 3;
        let sequences = generate_synthetic_sequences(n_samples, seq_len, feature_dim, n_classes);

        let seq_config = SequenceConfig {
            max_sequence_length: seq_len,
            feature_dim,
            padding_value: 0.0,
            truncation: TruncationStrategy::Left,
        };

        let dl_config = DlTrainConfig {
            epochs: 5,
            batch_size: 16,
            learning_rate: 0.005,
            optimizer: OptimizerType::Sgd { momentum: 0.0 },
            gradient_clipping: Some(5.0),
            ..DlTrainConfig::default()
        };

        let rnn_config = VanillaRnnConfig {
            input_dim: feature_dim,
            hidden_dim: 16,
            n_layers: 1,
            bidirectional: false,
            dropout: 0.0,
            output_dim: n_classes,
            task: SequenceTask::Classification { n_classes },
        };

        let logger = SilentLogger;

        let n_val = 10;
        let train_seqs = &sequences[..n_samples - n_val];
        let val_seqs = &sequences[n_samples - n_val..];

        let result = run_training_loop_vanilla(
            &rnn_config,
            train_seqs,
            val_seqs,
            &seq_config,
            n_classes,
            &dl_config,
            &logger,
        );

        assert!(result.is_ok(), "Vanilla RNN training should succeed");
        let (epochs_completed, final_metrics) = result.unwrap();
        assert_eq!(epochs_completed, 5);
        assert!(final_metrics.contains_key("train_loss"));
        assert!(final_metrics.contains_key("accuracy"));
    }
}
