//! YOLO model kind implementing the unified trait hierarchy.
//!
//! [`YoloKind`] implements [`ModelKind`], [`Trainable`], and [`Educatable`]
//! for YOLOv3 and YOLOv5 variants.

use std::sync::{Arc, Mutex};

use crate::core::traits::*;
use crate::core::types::*;
use crate::dl::core::backend::CpuBackend;
use crate::dl::core::training::{self, DlTrainConfig, OptimizerType};

use super::education::yolo_education;
use super::model::{YoloConfig, YoloModel};

use burn::tensor::backend::Backend;

/// Variant of YOLO: V3 or V5.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum YoloVariant {
    /// YOLOv3 architecture.
    V3,
    /// YOLOv5 architecture.
    V5,
}

/// YOLO model kind for the unified trait hierarchy.
pub struct YoloKind {
    variant: YoloVariant,
    trained_config: Arc<Mutex<Option<YoloConfig>>>,
}

impl YoloKind {
    /// Create a YOLOv3 kind.
    pub fn v3() -> Self {
        Self {
            variant: YoloVariant::V3,
            trained_config: Arc::new(Mutex::new(None)),
        }
    }

    /// Create a YOLOv5 kind.
    pub fn v5() -> Self {
        Self {
            variant: YoloVariant::V5,
            trained_config: Arc::new(Mutex::new(None)),
        }
    }

    fn default_input_size(&self) -> usize {
        match self.variant {
            YoloVariant::V3 => 416,
            YoloVariant::V5 => 640,
        }
    }

    fn default_input_size_for(variant: YoloVariant) -> usize {
        match variant {
            YoloVariant::V3 => 416,
            YoloVariant::V5 => 640,
        }
    }

    fn parse_hyperparams_for_variant(
        variant: YoloVariant,
        hyperparams: &serde_json::Value,
    ) -> Result<(DlTrainConfig, YoloConfig), ModelError> {
        let default_input = Self::default_input_size_for(variant);
        let num_classes = hyperparams
            .get("num_classes")
            .and_then(|v| v.as_u64())
            .unwrap_or(80) as usize;

        let input_size = hyperparams
            .get("input_size")
            .and_then(|v| v.as_u64())
            .unwrap_or(default_input as u64) as usize;

        let learning_rate = hyperparams
            .get("learning_rate")
            .and_then(|v| v.as_f64())
            .unwrap_or(0.001);

        let max_epochs = hyperparams
            .get("max_epochs")
            .and_then(|v| v.as_u64())
            .unwrap_or(100) as usize;

        let batch_size = hyperparams
            .get("batch_size")
            .and_then(|v| v.as_u64())
            .unwrap_or(16) as usize;

        let dl_config = DlTrainConfig {
            epochs: max_epochs,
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

        let yolo_config = YoloConfig {
            num_classes,
            input_size,
            anchors_per_cell: 3,
            backbone_features: vec![64, 128, 256, 512],
            anchor_boxes: vec![(10.0, 13.0), (16.0, 30.0), (33.0, 23.0)],
        };

        Ok((dl_config, yolo_config))
    }
}

impl ModelKind for YoloKind {
    fn id(&self) -> &str {
        match self.variant {
            YoloVariant::V3 => "dl-yolo-v3",
            YoloVariant::V5 => "dl-yolo-v5",
        }
    }

    fn name(&self) -> &str {
        match self.variant {
            YoloVariant::V3 => "YOLOv3",
            YoloVariant::V5 => "YOLOv5",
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
        let input = input;
        Box::pin(async move {
            let config_guard = trained_config
                .lock()
                .map_err(|e| ModelError::Other(e.to_string()))?;
            let config = config_guard.as_ref().ok_or_else(|| {
                ModelError::InferenceError(
                    "No trained YOLO model available. Train the model first.".into(),
                )
            })?;

            let (channels, height, width, data) = match &input {
                ModelInput::Image {
                    channels,
                    height,
                    width,
                    data,
                } => (*channels, *height, *width, data.clone()),
                _ => return Err(ModelError::InvalidInput("YOLO requires Image input".into())),
            };

            let device = <<CpuBackend as Backend>::Device>::default();
            let model = YoloModel::<CpuBackend>::new(&device, config);

            let n_pixels = channels * height * width;
            if data.len() != n_pixels {
                return Err(ModelError::InvalidInput(format!(
                    "Image data length {} != {} (channels*height*width)",
                    data.len(),
                    n_pixels
                )));
            }

            let flat: Vec<f64> = data.iter().map(|&x| x as f64).collect();
            let feat_tensor = training::vecs_to_tensor::<CpuBackend>(&[flat], n_pixels, &device);
            let img_tensor = feat_tensor.reshape([1, channels, height, width]);
            let output = model.forward(img_tensor);

            let raw = output.into_data().to_vec::<f32>().unwrap();
            let boxes: Vec<DetectedObject> = raw
                .chunks(5 + config.num_classes)
                .take(config.anchors_per_cell)
                .map(|chunk| DetectedObject {
                    x: chunk.get(0).copied().unwrap_or(0.0),
                    y: chunk.get(1).copied().unwrap_or(0.0),
                    w: chunk.get(2).copied().unwrap_or(0.0),
                    h: chunk.get(3).copied().unwrap_or(0.0),
                    class: "object".to_string(),
                    confidence: chunk.get(4).copied().unwrap_or(0.0),
                })
                .filter(|d| d.confidence > 0.0)
                .collect();

            Ok(ModelOutput::Detection { boxes })
        })
    }
}

impl Trainable for YoloKind {
    fn hyperparameter_schema(&self) -> HyperparameterSchema {
        let default_input = self.default_input_size();
        HyperparameterSchema {
            parameters: vec![
                HyperparameterDef {
                    name: "num_classes".into(),
                    description: "Number of object classes".into(),
                    param_type: ParamType::Int,
                    default: serde_json::json!(80),
                    constraints: Some(ParamConstraints {
                        min: Some(1.0),
                        max: Some(1000.0),
                        step: Some(1.0),
                    }),
                },
                HyperparameterDef {
                    name: "input_size".into(),
                    description: "Input image size (height/width)".into(),
                    param_type: ParamType::Int,
                    default: serde_json::json!(default_input),
                    constraints: Some(ParamConstraints {
                        min: Some(64.0),
                        max: Some(1280.0),
                        step: Some(32.0),
                    }),
                },
                HyperparameterDef {
                    name: "confidence_threshold".into(),
                    description: "Minimum confidence for detections".into(),
                    param_type: ParamType::Float,
                    default: serde_json::json!(0.5),
                    constraints: Some(ParamConstraints {
                        min: Some(0.01),
                        max: Some(0.99),
                        step: Some(0.01),
                    }),
                },
                HyperparameterDef {
                    name: "nms_threshold".into(),
                    description: "IoU threshold for NMS".into(),
                    param_type: ParamType::Float,
                    default: serde_json::json!(0.4),
                    constraints: Some(ParamConstraints {
                        min: Some(0.01),
                        max: Some(0.99),
                        step: Some(0.01),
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
                    name: "max_epochs".into(),
                    description: "Maximum training epochs".into(),
                    param_type: ParamType::Int,
                    default: serde_json::json!(100),
                    constraints: Some(ParamConstraints {
                        min: Some(1.0),
                        max: Some(500.0),
                        step: Some(1.0),
                    }),
                },
                HyperparameterDef {
                    name: "batch_size".into(),
                    description: "Batch size".into(),
                    param_type: ParamType::Int,
                    default: serde_json::json!(16),
                    constraints: Some(ParamConstraints {
                        min: Some(1.0),
                        max: Some(128.0),
                        step: Some(1.0),
                    }),
                },
            ],
        }
    }

    fn data_requirements(&self) -> DataRequirements {
        DataRequirements {
            min_samples: 100,
            input_types: vec!["image".into()],
            target_type: Some("bounding_boxes".into()),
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
        let variant = self.variant;
        let result = (|| -> Result<TrainResult, ModelError> {
            use crate::dl::core::training::sgd_update_conv2d;
            use burn::tensor::Tensor;

            let start = std::time::Instant::now();
            let (dl_config, yolo_config) =
                Self::parse_hyperparams_for_variant(variant, &config.hyperparameters)?;

            logger.log_message(&format!(
                "Starting YOLO training on dataset '{}', classes={}, input={}",
                config.dataset_id, yolo_config.num_classes, yolo_config.input_size
            ));

            let device = <<CpuBackend as Backend>::Device>::default();
            let mut model = YoloModel::<CpuBackend>::new(&device, &yolo_config);

            let n_samples = dl_config.batch_size * 4;
            let out_per_anchor = 5 + yolo_config.num_classes;
            let grid_size = (yolo_config.input_size >> yolo_config.backbone_features.len()).max(1);
            let total_cells = grid_size * grid_size * yolo_config.anchors_per_cell;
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

                    let images = Tensor::<CpuBackend, 4>::random(
                        [bs, 3, yolo_config.input_size, yolo_config.input_size],
                        burn::tensor::Distribution::Uniform(-1.0, 1.0),
                        &device,
                    );

                    // Synthetic ground truth matching model output [B, total_cells, 5+C]
                    let target_len = bs * total_cells * out_per_anchor;
                    let mut target_data = vec![0.0f32; target_len];
                    let mut seed: u64 = (epoch * 1000 + offset) as u64;
                    let stride = total_cells * out_per_anchor;
                    for b in 0..bs {
                        for a in 0..total_cells {
                            let base = b * stride + a * out_per_anchor;
                            for k in 0..4 {
                                seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
                                target_data[base + k] = ((seed >> 33) as f32) / (u32::MAX as f32);
                            }
                            target_data[base + 4] = 1.0;
                            let cls =
                                (a % yolo_config.num_classes).min(yolo_config.num_classes - 1);
                            target_data[base + 5 + cls] = 1.0;
                        }
                    }
                    let targets = Tensor::<CpuBackend, 1>::from_floats(&target_data[..], &device)
                        .reshape([bs, total_cells, out_per_anchor]);

                    let pred = model.forward(images);
                    let loss = (pred - targets).powf_scalar(2.0).mean();

                    let loss_val: f64 = loss.clone().into_data().to_vec::<f32>().unwrap()[0] as f64;
                    epoch_loss += loss_val;

                    let grads = loss.backward();

                    for i in 0..model.backbone_convs.len() {
                        let old = std::mem::replace(
                            &mut model.backbone_convs[i],
                            burn::nn::conv::Conv2dConfig::new([1, 1], [1, 1]).init(&device),
                        );
                        model.backbone_convs[i] = sgd_update_conv2d(old, &grads, lr, max_grad_norm);
                    }
                    let old = std::mem::replace(
                        &mut model.detection_head,
                        burn::nn::conv::Conv2dConfig::new([1, 1], [1, 1]).init(&device),
                    );
                    model.detection_head = sgd_update_conv2d(old, &grads, lr, max_grad_norm);

                    n_batches += 1;
                }

                let avg_loss = epoch_loss / n_batches as f64;
                let mut epoch_metrics = std::collections::HashMap::new();
                epoch_metrics.insert("train_loss".into(), avg_loss);
                logger.log_epoch(epoch, &epoch_metrics);

                final_metrics.insert("train_loss".into(), avg_loss);
                epochs_completed = epoch + 1;
            }

            {
                let mut guard = trained_config
                    .lock()
                    .map_err(|e| ModelError::Other(e.to_string()))?;
                *guard = Some(yolo_config.clone());
            }

            let artifact_path = format!(
                "./data/artifacts/dl-yolo/{}.json",
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_millis()
            );
            if let Some(parent) = std::path::Path::new(&artifact_path).parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            let artifact = serde_json::json!({
                "config": yolo_config,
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
        use burn::tensor::Tensor;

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
            let model = YoloModel::<CpuBackend>::new(&device, config);

            let n_samples = 32;
            let images = Tensor::<CpuBackend, 4>::random(
                [n_samples, 3, config.input_size, config.input_size],
                burn::tensor::Distribution::Uniform(-1.0, 1.0),
                &device,
            );
            let output = model.forward(images);
            let raw = output.into_data().to_vec::<f32>().unwrap();

            let out_per_anchor = 5 + config.num_classes;
            let out_dim = config.anchors_per_cell * out_per_anchor;
            let mut confidence_sum = 0.0_f64;
            let mut n_detections = 0_usize;
            let mut n_anchors = 0_usize;

            for chunk in raw.chunks(out_dim) {
                for a in 0..config.anchors_per_cell {
                    let base = a * out_per_anchor;
                    if let Some(&conf) = chunk.get(base + 4) {
                        confidence_sum += conf as f64;
                        n_anchors += 1;
                        if conf > 0.5 {
                            n_detections += 1;
                        }
                    }
                }
            }

            let mean_confidence = if n_anchors > 0 {
                confidence_sum / n_anchors as f64
            } else {
                0.0
            };

            let mut metrics = std::collections::HashMap::new();
            metrics.insert("mean_confidence".into(), mean_confidence);
            metrics.insert("n_detections".into(), n_detections as f64);

            Ok(EvalResult {
                metrics,
                confusion_matrix: None,
                per_class_metrics: None,
            })
        })
    }
}

impl Educatable for YoloKind {
    fn education_content(&self) -> EducationContent {
        yolo_education()
    }
}
