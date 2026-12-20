//! Core abstract types that wrap or replace candle-core types.
//!
//! These types provide a unified interface for tensors, inputs, outputs,
//! and errors across all model kinds. When the `llm` feature is enabled,
//! [`ModelTensor`] can wrap a `candle_core::Tensor` directly; otherwise
//! it uses lightweight representations.

use std::fmt;

/// Abstract tensor type for the ML platform.
///
/// Wraps `candle_core::Tensor` when the `llm` feature is on;
/// otherwise provides dense and sparse representations backed
/// by plain `Vec<f32>`.
///
/// # Examples
///
/// ```rust
/// use product_os_models::core::types::ModelTensor;
///
/// let t = ModelTensor::Dense {
///     shape: vec![2, 3],
///     data: vec![1.0, 2.0, 3.0, 4.0, 5.0, 6.0],
/// };
/// ```
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub enum ModelTensor {
    /// Dense float data stored as a flat vector with shape metadata.
    Dense {
        /// Dimensions of the tensor (e.g., `[batch, features]`).
        shape: Vec<usize>,
        /// Row-major flat data.
        data: Vec<f32>,
    },
    /// Sparse representation with explicit indices.
    Sparse {
        /// Dimensions of the tensor.
        shape: Vec<usize>,
        /// Non-zero indices.
        indices: Vec<usize>,
        /// Values at the corresponding indices.
        values: Vec<f32>,
    },
    /// Direct candle tensor (only available with the `local-inference` feature).
    ///
    /// This variant is **not** serialised (candle tensors are opaque).
    /// Convert to `Dense` or `Sparse` before persisting.
    #[cfg(feature = "local-inference")]
    #[serde(skip)]
    Candle(candle_core::Tensor),
}

impl fmt::Display for ModelTensor {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ModelTensor::Dense { shape, data } => {
                write!(f, "Dense(shape={:?}, len={})", shape, data.len())
            }
            ModelTensor::Sparse { shape, indices, .. } => {
                write!(f, "Sparse(shape={:?}, nnz={})", shape, indices.len())
            }
            #[cfg(feature = "local-inference")]
            ModelTensor::Candle(t) => {
                write!(f, "Candle({:?})", t.shape())
            }
        }
    }
}

/// Input to any model's `predict` or `generate` method.
///
/// Variants cover the common data modalities: tabular, text, image,
/// sequence, and raw tensor.
///
/// # Serialisation
///
/// Implements `Serialize` and `Deserialize` so that inputs can be
/// logged, persisted, or sent over the wire. The `Tensor` variant
/// serialises via the inner [`ModelTensor`]'s `Dense`/`Sparse` form.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub enum ModelInput {
    /// Single tabular row (feature vector).
    Tabular(Vec<f32>),
    /// Batch of tabular rows.
    TabularBatch(Vec<Vec<f32>>),
    /// Text prompt (for LLMs or text classifiers).
    Text(String),
    /// Image data in CHW layout with normalised floats.
    Image {
        /// Number of channels (e.g., 1 for greyscale, 3 for RGB).
        channels: usize,
        /// Image height in pixels.
        height: usize,
        /// Image width in pixels.
        width: usize,
        /// Flat pixel data in CHW order.
        data: Vec<f32>,
    },
    /// Sequence data (for RNNs, time-series).
    ///
    /// Outer vec = time steps, inner vec = features per step.
    Sequence(Vec<Vec<f32>>),
    /// Graph-structured data (for GNNs).
    Graph {
        /// Number of nodes in the graph.
        num_nodes: usize,
        /// Per-node feature vectors.
        node_features: Vec<Vec<f32>>,
        /// Edge list as `(source, target)` pairs.
        edge_index: Vec<(usize, usize)>,
        /// Optional per-edge feature vectors.
        edge_features: Option<Vec<Vec<f32>>>,
    },
    /// Time-series batch with optional metadata (for TFT and similar).
    TimeSeriesBatch {
        /// Batch of time-series, each series is `[time_steps x features]`.
        series: Vec<Vec<Vec<f32>>>,
        /// Optional Unix timestamps per time step.
        timestamps: Option<Vec<Vec<i64>>>,
        /// Optional known future covariates per series.
        known_future: Option<Vec<Vec<Vec<f32>>>>,
    },
    /// Reinforcement learning state / observation vector.
    RlState(Vec<f32>),
    /// Raw tensor input.
    Tensor(ModelTensor),
}

/// A single detected object from an object detection model.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct DetectedObject {
    /// Top-left x coordinate (normalised 0..1 or pixel).
    pub x: f32,
    /// Top-left y coordinate.
    pub y: f32,
    /// Bounding box width.
    pub w: f32,
    /// Bounding box height.
    pub h: f32,
    /// Predicted class label.
    pub class: String,
    /// Detection confidence score.
    pub confidence: f32,
}

/// Output from any model's `predict` or `generate` method.
///
/// # Serialisation
///
/// Implements `Serialize` and `Deserialize` so that outputs can be
/// logged in experiment stores, returned via REST APIs, or streamed
/// over SSE / WebSocket channels.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub enum ModelOutput {
    /// Classification result with class label and per-class probabilities.
    Classification {
        /// Predicted class label.
        class: String,
        /// `(class_name, probability)` pairs sorted by probability descending.
        probabilities: Vec<(String, f64)>,
    },
    /// Single regression value.
    Regression(f64),
    /// Batch of regression values.
    RegressionBatch(Vec<f64>),
    /// Regression with uncertainty bounds (Bayesian models).
    RegressionWithUncertainty {
        /// Point estimate (posterior mean).
        mean: f64,
        /// Standard deviation of the posterior predictive.
        std: f64,
        /// Lower credible interval bound.
        lower: f64,
        /// Upper credible interval bound.
        upper: f64,
    },
    /// Cluster assignment index.
    Cluster(usize),
    /// Generated text (e.g., from an LLM).
    Text(String),
    /// Dense embedding vector (for embedding models, autoencoders, etc.).
    Embedding(Vec<f32>),
    /// Anomaly / outlier detection score.
    AnomalyScore {
        /// Anomaly score (higher = more anomalous).
        score: f64,
        /// Whether the sample is classified as anomalous.
        is_anomaly: bool,
    },
    /// Reconstruction output (autoencoders).
    Reconstruction {
        /// Original input vector.
        input: Vec<f32>,
        /// Reconstructed output vector.
        output: Vec<f32>,
        /// Reconstruction loss.
        loss: f64,
    },
    /// Generated image (GANs, diffusion models).
    GeneratedImage {
        /// Number of channels (e.g., 1 for greyscale, 3 for RGB).
        channels: usize,
        /// Image height in pixels.
        height: usize,
        /// Image width in pixels.
        width: usize,
        /// Flat pixel data in CHW order.
        data: Vec<f32>,
    },
    /// Semantic segmentation mask.
    SegmentationMask {
        /// Mask height in pixels.
        height: usize,
        /// Mask width in pixels.
        width: usize,
        /// Per-pixel class assignment (row-major).
        class_map: Vec<usize>,
    },
    /// Object detection result with bounding boxes.
    Detection {
        /// Detected objects with bounding boxes, classes, and confidence.
        boxes: Vec<DetectedObject>,
    },
    /// Node-level embeddings from a graph neural network.
    NodeEmbeddings(Vec<Vec<f32>>),
    /// Multi-step time-series forecast with optional prediction intervals.
    Forecast {
        /// Point forecast values for each horizon step.
        point: Vec<f64>,
        /// Lower prediction interval (optional).
        lower: Option<Vec<f64>>,
        /// Upper prediction interval (optional).
        upper: Option<Vec<f64>>,
        /// Number of forecast horizon steps.
        horizon: usize,
    },
    /// Named outputs from a multi-task model.
    MultiTask(std::collections::HashMap<String, Box<ModelOutput>>),
    /// Reinforcement learning action selection.
    RlAction {
        /// Selected action index (discrete) or action vector index.
        action: usize,
        /// Q-values for each action (DQN).
        q_values: Option<Vec<f64>>,
        /// Policy probabilities for each action (PPO).
        policy: Option<Vec<f64>>,
    },
    /// Raw tensor output.
    Tensor(ModelTensor),
}

/// Unified error type for all model operations.
///
/// Covers shape mismatches, invalid inputs, training/inference failures,
/// I/O, serialisation, and (when the `llm` feature is enabled) candle errors.
#[derive(Debug)]
pub enum ModelError {
    /// Tensor shape mismatch.
    ShapeMismatch {
        /// Expected shape.
        expected: Vec<usize>,
        /// Actual shape.
        got: Vec<usize>,
    },
    /// Invalid input data.
    InvalidInput(String),
    /// Error during training.
    TrainingError(String),
    /// Error during inference.
    InferenceError(String),
    /// I/O error.
    Io(std::io::Error),
    /// Serialisation / deserialisation error.
    Serialization(String),
    /// Operation not supported by this model kind.
    NotSupported(String),
    /// Candle error (only available with the `local-inference` feature).
    #[cfg(feature = "local-inference")]
    Candle(candle_core::Error),
    /// Catch-all for other errors.
    Other(String),
}

impl ModelError {
    /// Stable failure category and reviewed explanation for operational logs.
    ///
    /// Payloads, paths, tensor values, and arbitrary source messages are excluded.
    /// Suggested checks describe possible causes, not verified root causes.
    pub fn diagnostic_detail(&self) -> (&'static str, &'static str) {
        match self {
            Self::ShapeMismatch { .. } => ("shape_mismatch", "Input dimensions do not match the model contract. Check preprocessing output and model input shape."),
            Self::InvalidInput(_) => ("invalid_input", "The model rejected its input. Check dataset schema, value constraints, and operation parameters."),
            Self::TrainingError(_) => ("training_failed", "Training could not complete. Check training configuration, data suitability, and compute availability."),
            Self::InferenceError(_) => ("inference_failed", "Inference could not complete. Check loaded model compatibility and runtime resources."),
            Self::Io(error) => match error.kind() {
                std::io::ErrorKind::NotFound => ("resource_not_found", "A model or data resource was not found. Check that required artifacts have been provisioned."),
                std::io::ErrorKind::PermissionDenied => ("permission_denied", "Access to a model or data resource was denied. Check process permissions and storage ownership."),
                std::io::ErrorKind::TimedOut => ("io_timeout", "A model I/O operation timed out. Check storage or network dependency latency."),
                _ => ("io_failed", "A model I/O operation failed. Check storage capacity and dependency availability."),
            },
            Self::Serialization(_) => ("serialization_failed", "Model data could not be encoded or decoded. Check artifact format and schema compatibility."),
            Self::NotSupported(_) => ("unsupported_operation", "This model kind does not support the requested operation. Select a compatible model or operation."),
            #[cfg(feature = "local-inference")]
            Self::Candle(_) => ("tensor_runtime_failed", "The tensor runtime failed. Check device availability, tensor compatibility, and memory capacity."),
            Self::Other(_) => ("internal_error", "An unclassified model failure prevented completion. Inspect correlated component diagnostics."),
        }
    }
}

impl fmt::Display for ModelError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ModelError::ShapeMismatch { expected, got } => {
                write!(f, "Shape mismatch: expected {:?}, got {:?}", expected, got)
            }
            ModelError::InvalidInput(msg) => write!(f, "Invalid input: {}", msg),
            ModelError::TrainingError(msg) => write!(f, "Training error: {}", msg),
            ModelError::InferenceError(msg) => write!(f, "Inference error: {}", msg),
            ModelError::Io(e) => write!(f, "IO error: {}", e),
            ModelError::Serialization(msg) => write!(f, "Serialization error: {}", msg),
            ModelError::NotSupported(msg) => write!(f, "Not supported: {}", msg),
            #[cfg(feature = "local-inference")]
            ModelError::Candle(e) => write!(f, "Candle error: {}", e),
            ModelError::Other(msg) => write!(f, "{}", msg),
        }
    }
}

impl std::error::Error for ModelError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            ModelError::Io(e) => Some(e),
            #[cfg(feature = "local-inference")]
            ModelError::Candle(e) => Some(e),
            _ => None,
        }
    }
}

impl From<std::io::Error> for ModelError {
    fn from(e: std::io::Error) -> Self {
        ModelError::Io(e)
    }
}

#[cfg(feature = "local-inference")]
impl From<candle_core::Error> for ModelError {
    fn from(e: candle_core::Error) -> Self {
        ModelError::Candle(e)
    }
}

impl From<serde_json::Error> for ModelError {
    fn from(e: serde_json::Error) -> Self {
        ModelError::Serialization(e.to_string())
    }
}

impl From<String> for ModelError {
    fn from(s: String) -> Self {
        ModelError::Other(s)
    }
}

impl From<&str> for ModelError {
    fn from(s: &str) -> Self {
        ModelError::Other(s.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diagnostic_detail_preserves_categories_without_payloads() {
        let private = || "PRIVATE_PAYLOAD".to_string();
        let cases = vec![
            (
                ModelError::ShapeMismatch {
                    expected: vec![1, 4],
                    got: vec![1, 8],
                },
                "shape_mismatch",
            ),
            (ModelError::InvalidInput(private()), "invalid_input"),
            (ModelError::TrainingError(private()), "training_failed"),
            (ModelError::InferenceError(private()), "inference_failed"),
            (ModelError::Serialization(private()), "serialization_failed"),
            (ModelError::NotSupported(private()), "unsupported_operation"),
            (ModelError::Other(private()), "internal_error"),
            (
                ModelError::Io(std::io::Error::new(std::io::ErrorKind::NotFound, private())),
                "resource_not_found",
            ),
            (
                ModelError::Io(std::io::Error::new(
                    std::io::ErrorKind::PermissionDenied,
                    private(),
                )),
                "permission_denied",
            ),
            (
                ModelError::Io(std::io::Error::new(std::io::ErrorKind::TimedOut, private())),
                "io_timeout",
            ),
            (
                ModelError::Io(std::io::Error::new(std::io::ErrorKind::Other, private())),
                "io_failed",
            ),
        ];
        for (error, expected) in cases {
            let (reason, explanation) = error.diagnostic_detail();
            assert_eq!(reason, expected);
            assert!(!explanation.is_empty());
            assert!(!explanation.contains("PRIVATE_PAYLOAD"));
        }
    }

    #[test]
    fn test_model_tensor_dense_display() {
        let t = ModelTensor::Dense {
            shape: vec![2, 3],
            data: vec![1.0, 2.0, 3.0, 4.0, 5.0, 6.0],
        };
        let s = format!("{}", t);
        assert!(s.contains("Dense"));
        assert!(s.contains("[2, 3]"));
    }

    #[test]
    fn test_model_tensor_sparse_display() {
        let t = ModelTensor::Sparse {
            shape: vec![10],
            indices: vec![0, 5, 9],
            values: vec![1.0, 2.0, 3.0],
        };
        let s = format!("{}", t);
        assert!(s.contains("Sparse"));
        assert!(s.contains("nnz=3"));
    }

    #[test]
    fn test_model_error_display() {
        let e = ModelError::InvalidInput("bad data".to_string());
        assert_eq!(format!("{}", e), "Invalid input: bad data");

        let e = ModelError::ShapeMismatch {
            expected: vec![2, 3],
            got: vec![3, 2],
        };
        let s = format!("{}", e);
        assert!(s.contains("[2, 3]"));
        assert!(s.contains("[3, 2]"));
    }

    #[test]
    fn test_model_error_from_io() {
        let io_err = std::io::Error::new(std::io::ErrorKind::NotFound, "file not found");
        let e: ModelError = io_err.into();
        assert!(format!("{}", e).contains("IO error"));
    }

    #[test]
    fn test_model_error_from_string() {
        let e: ModelError = "something went wrong".into();
        assert!(format!("{}", e).contains("something went wrong"));
    }

    #[test]
    fn test_model_error_from_serde_json() {
        let json_err = serde_json::from_str::<serde_json::Value>("not json").unwrap_err();
        let e: ModelError = json_err.into();
        assert!(format!("{}", e).contains("Serialization error"));
    }

    #[test]
    fn test_model_input_tabular() {
        let input = ModelInput::Tabular(vec![1.0, 2.0, 3.0]);
        match input {
            ModelInput::Tabular(v) => assert_eq!(v.len(), 3),
            _ => unreachable!("Expected Tabular"),
        }
    }

    #[test]
    fn test_model_input_text() {
        let input = ModelInput::Text("hello world".to_string());
        match input {
            ModelInput::Text(s) => assert_eq!(s, "hello world"),
            _ => unreachable!("Expected Text"),
        }
    }

    #[test]
    fn test_model_output_classification() {
        let output = ModelOutput::Classification {
            class: "cat".to_string(),
            probabilities: vec![("cat".to_string(), 0.9), ("dog".to_string(), 0.1)],
        };
        match output {
            ModelOutput::Classification {
                class,
                probabilities,
            } => {
                assert_eq!(class, "cat");
                assert_eq!(probabilities.len(), 2);
            }
            _ => unreachable!("Expected Classification"),
        }
    }

    #[test]
    fn test_model_output_regression() {
        let output = ModelOutput::Regression(42.0);
        match output {
            ModelOutput::Regression(v) => assert_eq!(v, 42.0),
            _ => unreachable!("Expected Regression"),
        }
    }
}
