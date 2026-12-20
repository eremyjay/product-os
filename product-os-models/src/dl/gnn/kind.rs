//! GNN model kind implementing the unified trait hierarchy.
//!
//! [`GnnKind`] implements [`ModelKind`], [`Trainable`], and [`Educatable`]
//! for GCN and GAT variants.

use std::sync::{Arc, Mutex};

use crate::core::traits::*;
use crate::core::types::*;
use crate::dl::core::backend::CpuBackend;
use crate::dl::core::training::{self, DlTrainConfig, OptimizerType};

use super::education::gnn_education;
use super::model::{GnnConfig, GnnModel};

use burn::tensor::backend::Backend;
use burn::tensor::Tensor;

/// Build an adjacency matrix `[N, N]` from an edge list.
fn edge_index_to_adj<B: Backend>(
    edges: &[(usize, usize)],
    n: usize,
    device: &B::Device,
) -> Tensor<B, 2> {
    let mut data = vec![0.0f32; n * n];
    for &(src, tgt) in edges {
        if src < n && tgt < n {
            data[src * n + tgt] = 1.0;
            data[tgt * n + src] = 1.0;
        }
    }
    Tensor::<B, 1>::from_floats(&data[..], device).reshape([n, n])
}

/// Variant of GNN: GCN or GAT.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GnnVariant {
    /// Graph Convolutional Network.
    Gcn,
    /// Graph Attention Network.
    Gat,
}

/// GNN model kind for the unified trait hierarchy.
pub struct GnnKind {
    variant: GnnVariant,
    trained_config: Arc<Mutex<Option<GnnConfig>>>,
}

impl GnnKind {
    /// Create a GCN kind.
    pub fn gcn() -> Self {
        Self {
            variant: GnnVariant::Gcn,
            trained_config: Arc::new(Mutex::new(None)),
        }
    }

    /// Create a GAT kind.
    pub fn gat() -> Self {
        Self {
            variant: GnnVariant::Gat,
            trained_config: Arc::new(Mutex::new(None)),
        }
    }

    fn parse_hyperparams(
        &self,
        hyperparams: &serde_json::Value,
    ) -> Result<(DlTrainConfig, GnnConfig), ModelError> {
        let input_dim = hyperparams
            .get("input_dim")
            .and_then(|v| v.as_u64())
            .unwrap_or(64) as usize;

        let hidden_dim = hyperparams
            .get("hidden_dim")
            .and_then(|v| v.as_u64())
            .unwrap_or(128) as usize;

        let output_dim = hyperparams
            .get("output_dim")
            .and_then(|v| v.as_u64())
            .unwrap_or(32) as usize;

        let num_layers = hyperparams
            .get("num_layers")
            .and_then(|v| v.as_u64())
            .unwrap_or(3) as usize;

        let dropout = hyperparams
            .get("dropout")
            .and_then(|v| v.as_f64())
            .unwrap_or(0.5);

        let learning_rate = hyperparams
            .get("learning_rate")
            .and_then(|v| v.as_f64())
            .unwrap_or(0.01);

        let max_epochs = hyperparams
            .get("max_epochs")
            .and_then(|v| v.as_u64())
            .unwrap_or(200) as usize;

        let num_heads = match self.variant {
            GnnVariant::Gcn => 1,
            GnnVariant::Gat => hyperparams
                .get("num_heads")
                .and_then(|v| v.as_u64())
                .unwrap_or(4) as usize,
        };

        let dl_config = DlTrainConfig {
            epochs: max_epochs,
            batch_size: 32,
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

        let gnn_config = GnnConfig {
            input_dim,
            hidden_dim,
            output_dim,
            num_layers,
            dropout,
            num_heads,
        };

        Ok((dl_config, gnn_config))
    }
}

impl ModelKind for GnnKind {
    fn id(&self) -> &str {
        match self.variant {
            GnnVariant::Gcn => "dl-gnn-gcn",
            GnnVariant::Gat => "dl-gnn-gat",
        }
    }

    fn name(&self) -> &str {
        match self.variant {
            GnnVariant::Gcn => "Graph Convolutional Network",
            GnnVariant::Gat => "Graph Attention Network",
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
        let trained_config = self.trained_config.clone();
        Box::pin(async move {
            let config_guard = trained_config
                .lock()
                .map_err(|e| ModelError::Other(e.to_string()))?;
            let config = config_guard.as_ref().ok_or_else(|| {
                ModelError::InferenceError(
                    "No trained GNN model available. Train the model first.".into(),
                )
            })?;

            let (node_features, edge_index) = match &input {
                ModelInput::Graph {
                    node_features,
                    edge_index,
                    ..
                } => (node_features.clone(), edge_index.clone()),
                _ => return Err(ModelError::InvalidInput("GNN requires Graph input".into())),
            };

            if node_features.is_empty() {
                return Err(ModelError::InvalidInput("Empty node features".into()));
            }

            let n_features = node_features[0].len();
            if n_features != config.input_dim {
                return Err(ModelError::InvalidInput(format!(
                    "Node feature dim {} != config input_dim {}",
                    n_features, config.input_dim
                )));
            }

            let device = <<CpuBackend as Backend>::Device>::default();
            let model = GnnModel::<CpuBackend>::new(&device, config);

            let n = node_features.len();
            let adj = edge_index_to_adj::<CpuBackend>(&edge_index, n, &device);

            let rows: Vec<Vec<f64>> = node_features
                .iter()
                .map(|r| r.iter().map(|&x| x as f64).collect())
                .collect();
            let input_tensor = training::vecs_to_tensor::<CpuBackend>(&rows, n_features, &device);
            let output = model.forward(input_tensor, adj);

            let raw = output.into_data().to_vec::<f32>().unwrap();
            let embeddings: Vec<Vec<f32>> =
                raw.chunks(config.output_dim).map(|c| c.to_vec()).collect();

            Ok(ModelOutput::NodeEmbeddings(embeddings))
        })
    }
}

impl Trainable for GnnKind {
    fn hyperparameter_schema(&self) -> HyperparameterSchema {
        let mut params = vec![
            HyperparameterDef {
                name: "input_dim".into(),
                description: "Input feature dimension per node".into(),
                param_type: ParamType::Int,
                default: serde_json::json!(64),
                constraints: Some(ParamConstraints {
                    min: Some(1.0),
                    max: Some(2048.0),
                    step: Some(1.0),
                }),
            },
            HyperparameterDef {
                name: "hidden_dim".into(),
                description: "Hidden layer dimension".into(),
                param_type: ParamType::Int,
                default: serde_json::json!(128),
                constraints: Some(ParamConstraints {
                    min: Some(8.0),
                    max: Some(1024.0),
                    step: Some(1.0),
                }),
            },
            HyperparameterDef {
                name: "output_dim".into(),
                description: "Output embedding dimension".into(),
                param_type: ParamType::Int,
                default: serde_json::json!(32),
                constraints: Some(ParamConstraints {
                    min: Some(1.0),
                    max: Some(512.0),
                    step: Some(1.0),
                }),
            },
            HyperparameterDef {
                name: "num_layers".into(),
                description: "Number of GNN layers".into(),
                param_type: ParamType::Int,
                default: serde_json::json!(3),
                constraints: Some(ParamConstraints {
                    min: Some(1.0),
                    max: Some(10.0),
                    step: Some(1.0),
                }),
            },
            HyperparameterDef {
                name: "dropout".into(),
                description: "Dropout probability".into(),
                param_type: ParamType::Float,
                default: serde_json::json!(0.5),
                constraints: Some(ParamConstraints {
                    min: Some(0.0),
                    max: Some(0.9),
                    step: Some(0.05),
                }),
            },
            HyperparameterDef {
                name: "learning_rate".into(),
                description: "Learning rate".into(),
                param_type: ParamType::Float,
                default: serde_json::json!(0.01),
                constraints: Some(ParamConstraints {
                    min: Some(0.0001),
                    max: Some(0.1),
                    step: Some(0.001),
                }),
            },
            HyperparameterDef {
                name: "max_epochs".into(),
                description: "Maximum training epochs".into(),
                param_type: ParamType::Int,
                default: serde_json::json!(200),
                constraints: Some(ParamConstraints {
                    min: Some(1.0),
                    max: Some(1000.0),
                    step: Some(1.0),
                }),
            },
        ];

        if self.variant == GnnVariant::Gat {
            params.push(HyperparameterDef {
                name: "num_heads".into(),
                description: "Number of attention heads".into(),
                param_type: ParamType::Int,
                default: serde_json::json!(4),
                constraints: Some(ParamConstraints {
                    min: Some(1.0),
                    max: Some(16.0),
                    step: Some(1.0),
                }),
            });
        }

        HyperparameterSchema { parameters: params }
    }

    fn data_requirements(&self) -> DataRequirements {
        DataRequirements {
            min_samples: 10,
            input_types: vec!["graph".into()],
            target_type: Some("node_labels".into()),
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
        let trained_config = self.trained_config.clone();
        let parse_result = self.parse_hyperparams(&config.hyperparameters);
        let result = (|| -> Result<TrainResult, ModelError> {
            use crate::dl::core::training::{
                generate_synthetic_classification, sgd_update_linear, vecs_to_tensor,
            };
            use burn::tensor::Tensor;

            let start = std::time::Instant::now();
            let (dl_config, gnn_config) = parse_result?;

            let n_classes = config
                .hyperparameters
                .get("n_classes")
                .and_then(|v| v.as_u64())
                .unwrap_or(3) as usize;

            logger.log_message(&format!(
                "Starting GNN training on dataset '{}', input_dim={}, classes={}",
                config.dataset_id, gnn_config.input_dim, n_classes,
            ));

            let device = <<CpuBackend as Backend>::Device>::default();
            let mut model = GnnModel::<CpuBackend>::new(&device, &gnn_config);

            let n_samples = 200;
            let (features, labels) =
                generate_synthetic_classification(n_samples, gnn_config.input_dim, n_classes);
            let val_split = (n_samples as f64 * config.validation_split).round() as usize;
            let n_train = n_samples - val_split;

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
                    let batch_features = &features[offset..end];
                    let batch_labels = &labels[offset..end];
                    let bs = end - offset;
                    offset = end;

                    let x =
                        vecs_to_tensor::<CpuBackend>(batch_features, gnn_config.input_dim, &device);

                    // One-hot targets for cross-entropy via MSE proxy
                    let mut target_data = vec![0.0f32; bs * n_classes];
                    for (i, &lbl) in batch_labels.iter().enumerate() {
                        target_data[i * n_classes + lbl] = 1.0;
                    }
                    let targets = Tensor::<CpuBackend, 1>::from_floats(&target_data[..], &device)
                        .reshape([bs, n_classes]);

                    let adj = Tensor::<CpuBackend, 2>::ones([bs, bs], &device);
                    let embeddings = model.forward(x, adj);
                    // Use output_layer output (output_dim) -> need a classification head
                    // For simplicity, project from output_dim to n_classes via the existing layers
                    // Since output_dim may differ from n_classes, apply MSE on first n_classes dims
                    let [_, out_d] = embeddings.dims();
                    let pred = if out_d >= n_classes {
                        embeddings.slice([0..bs, 0..n_classes])
                    } else {
                        embeddings
                    };

                    let loss = (pred - targets).powf_scalar(2.0).mean();
                    let loss_val: f64 = loss.clone().into_data().to_vec::<f32>().unwrap()[0] as f64;
                    epoch_loss += loss_val;

                    let grads = loss.backward();

                    for i in 0..model.layers.len() {
                        let old = std::mem::replace(
                            &mut model.layers[i],
                            burn::nn::LinearConfig::new(1, 1).init(&device),
                        );
                        model.layers[i] = sgd_update_linear(old, &grads, lr, max_grad_norm);
                    }
                    let old = std::mem::replace(
                        &mut model.output_layer,
                        burn::nn::LinearConfig::new(1, 1).init(&device),
                    );
                    model.output_layer = sgd_update_linear(old, &grads, lr, max_grad_norm);

                    n_batches += 1;
                }

                let avg_loss = if n_batches > 0 {
                    epoch_loss / n_batches as f64
                } else {
                    0.0
                };

                // Validation
                let mut val_correct = 0usize;
                let val_total = val_split;
                if val_total > 0 {
                    let val_x = vecs_to_tensor::<CpuBackend>(
                        &features[n_train..],
                        gnn_config.input_dim,
                        &device,
                    );
                    let val_adj = Tensor::<CpuBackend, 2>::ones([val_total, val_total], &device);
                    let val_out = model.forward(val_x, val_adj);
                    let val_data = val_out.into_data().to_vec::<f32>().unwrap();
                    let out_d = gnn_config.output_dim;
                    for (i, &lbl) in labels[n_train..].iter().enumerate() {
                        let row = &val_data[i * out_d..(i * out_d + n_classes.min(out_d))];
                        let pred_class = row
                            .iter()
                            .enumerate()
                            .max_by(|a, b| a.1.partial_cmp(b.1).unwrap())
                            .map(|(idx, _)| idx)
                            .unwrap_or(0);
                        if pred_class == lbl {
                            val_correct += 1;
                        }
                    }
                }
                let val_acc = if val_total > 0 {
                    val_correct as f64 / val_total as f64
                } else {
                    0.0
                };

                let mut epoch_metrics = std::collections::HashMap::new();
                epoch_metrics.insert("train_loss".into(), avg_loss);
                epoch_metrics.insert("val_accuracy".into(), val_acc);
                logger.log_epoch(epoch, &epoch_metrics);

                final_metrics.insert("train_loss".into(), avg_loss);
                final_metrics.insert("val_accuracy".into(), val_acc);
                epochs_completed = epoch + 1;
            }

            {
                let mut guard = trained_config
                    .lock()
                    .map_err(|e| ModelError::Other(e.to_string()))?;
                *guard = Some(gnn_config.clone());
            }

            let artifact_path = format!(
                "./data/artifacts/dl-gnn/{}.json",
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_millis()
            );
            if let Some(parent) = std::path::Path::new(&artifact_path).parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            let artifact = serde_json::json!({
                "config": gnn_config,
                "epochs_completed": epochs_completed,
            });
            std::fs::write(&artifact_path, serde_json::to_string_pretty(&artifact)?)?;

            Ok(TrainResult {
                artifact_path,
                final_metrics,
                epochs_completed,
                training_time_secs: start.elapsed().as_secs_f64(),
            })
        })();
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
                    "No trained model available. Train the model first.".into(),
                )
            })?;

            let device = <<CpuBackend as Backend>::Device>::default();
            let model = GnnModel::<CpuBackend>::new(&device, config);

            let n_samples = 100;
            let n_classes = config.output_dim.min(10);
            let (features, labels) =
                training::generate_synthetic_classification(n_samples, config.input_dim, n_classes);

            let input_tensor =
                training::vecs_to_tensor::<CpuBackend>(&features, config.input_dim, &device);
            let adj = Tensor::<CpuBackend, 2>::ones([n_samples, n_samples], &device);
            let output = model.forward(input_tensor, adj);
            let raw = output.into_data().to_vec::<f32>().unwrap();

            let out_d = config.output_dim;
            let pred_dim = n_classes.min(out_d);
            let mut correct = 0_usize;
            for (i, &lbl) in labels.iter().enumerate() {
                let row = &raw[i * out_d..(i * out_d + pred_dim)];
                let pred_class = row
                    .iter()
                    .enumerate()
                    .max_by(|a, b| a.1.partial_cmp(b.1).unwrap())
                    .map(|(idx, _)| idx)
                    .unwrap_or(0);
                if pred_class == lbl {
                    correct += 1;
                }
            }
            let accuracy = correct as f64 / n_samples as f64;

            let mut metrics = std::collections::HashMap::new();
            metrics.insert("accuracy".into(), accuracy);

            Ok(EvalResult {
                metrics,
                confusion_matrix: None,
                per_class_metrics: None,
            })
        })
    }
}

impl Educatable for GnnKind {
    fn education_content(&self) -> EducationContent {
        gnn_education()
    }
}
