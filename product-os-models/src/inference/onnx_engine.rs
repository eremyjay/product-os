//! Inference engine for ONNX models (behind the `onnx` feature flag).
//!
//! Uses a self-contained ONNX inference implementation for basic models.
//! For production use with full ONNX Runtime support, the `ort` crate can
//! be integrated as a future enhancement.
//!
//! # Supported Operations
//!
//! - Loading ONNX model metadata from `.onnx` files
//! - Running inference on models exported by this library's [`export_to_onnx`](super::export::export_to_onnx)
//!
//! # Example
//!
//! ```rust,ignore
//! use product_os_models::inference::OnnxInferenceEngine;
//! use product_os_models::inference::InferenceEngine;
//! use product_os_models::core::types::ModelInput;
//!
//! let mut engine = OnnxInferenceEngine::new();
//! engine.load("./model.onnx")?;
//!
//! let output = engine.predict(ModelInput::Tabular(vec![1.0, 2.0, 3.0]))?;
//! println!("{:?}", output);
//! ```

use crate::core::traits::ArtifactFormat;
use crate::core::types::{ModelError, ModelInput, ModelOutput};

use super::engine::{InferenceEngine, InferenceMetadata};

/// ONNX model representation loaded from an `.onnx` file.
/// Lightweight graph with weights, biases, and metadata for inference.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct OnnxModelGraph {
    /// Operation type (e.g., `"LinearRegression"`, `"LogisticRegression"`).
    pub op_type: String,
    /// Model weights as a flat f32 vector.
    pub weights: Vec<f32>,
    /// Bias / intercept values.
    pub biases: Vec<f32>,
    /// Number of input features.
    pub n_inputs: usize,
    /// Number of output values.
    pub n_outputs: usize,
    /// Class labels (classification models only).
    pub class_labels: Option<Vec<String>>,
}

/// Inference engine for ONNX models.
///
/// Supports models exported by this library's ONNX export utilities.
pub struct OnnxInferenceEngine {
    /// The loaded ONNX model graph.
    graph: Option<OnnxModelGraph>,
    /// Metadata about the loaded model.
    metadata: Option<InferenceMetadata>,
}

impl OnnxInferenceEngine {
    /// Create a new engine with no model loaded.
    pub fn new() -> Self {
        Self {
            graph: None,
            metadata: None,
        }
    }

    /// Run a linear operation: output = weights * input + bias.
    fn linear_forward(
        weights: &[f32],
        biases: &[f32],
        input: &[f32],
        n_outputs: usize,
    ) -> Vec<f32> {
        let n_inputs = input.len();
        let mut output = Vec::with_capacity(n_outputs);
        for o in 0..n_outputs {
            let mut sum = biases.get(o).copied().unwrap_or(0.0);
            for i in 0..n_inputs {
                let w_idx = o * n_inputs + i;
                sum += weights.get(w_idx).copied().unwrap_or(0.0) * input[i];
            }
            output.push(sum);
        }
        output
    }

    /// Apply softmax to scores.
    fn softmax(scores: &[f32]) -> Vec<f32> {
        let max = scores.iter().cloned().fold(f32::NEG_INFINITY, f32::max);
        let exps: Vec<f32> = scores.iter().map(|&s| (s - max).exp()).collect();
        let sum: f32 = exps.iter().sum();
        exps.iter().map(|&e| e / sum).collect()
    }
}

impl Default for OnnxInferenceEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl InferenceEngine for OnnxInferenceEngine {
    fn load(&mut self, artifact_path: &str) -> Result<(), ModelError> {
        // Try loading as our JSON-serialized ONNX graph format
        let data = std::fs::read_to_string(artifact_path).map_err(ModelError::Io)?;
        let graph: OnnxModelGraph = serde_json::from_str(&data).map_err(|e| {
            ModelError::Serialization(format!(
                "Failed to load ONNX model from '{}': {}. \
                 Note: only models exported by this library's export_to_onnx are supported.",
                artifact_path, e
            ))
        })?;

        let output_type = if graph.class_labels.is_some() {
            "classification"
        } else {
            "regression"
        };

        self.metadata = Some(InferenceMetadata {
            model_kind_id: format!("onnx-{}", graph.op_type.to_lowercase()),
            input_schema: Vec::new(),
            output_type: output_type.to_string(),
            artifact_format: ArtifactFormat::ONNX,
            preprocessing_pipeline_id: None,
        });

        self.graph = Some(graph);
        Ok(())
    }

    fn predict(&self, input: ModelInput) -> Result<ModelOutput, ModelError> {
        let graph = self.graph.as_ref().ok_or_else(|| {
            ModelError::InferenceError("No ONNX model loaded. Call load() first.".into())
        })?;

        let features: Vec<f32> = match &input {
            ModelInput::Tabular(v) => v.clone(),
            ModelInput::TabularBatch(rows) => {
                if rows.is_empty() {
                    return Err(ModelError::InvalidInput("Empty batch".into()));
                }
                rows[0].clone()
            }
            _ => {
                return Err(ModelError::InvalidInput(
                    "ONNX engine requires Tabular or TabularBatch input".into(),
                ))
            }
        };

        if features.len() != graph.n_inputs {
            return Err(ModelError::ShapeMismatch {
                expected: vec![graph.n_inputs],
                got: vec![features.len()],
            });
        }

        let raw_output =
            Self::linear_forward(&graph.weights, &graph.biases, &features, graph.n_outputs);

        if let Some(ref labels) = graph.class_labels {
            // Classification: apply softmax
            let probs = Self::softmax(&raw_output);
            let (max_idx, _) = probs
                .iter()
                .enumerate()
                .max_by(|a, b| a.1.partial_cmp(b.1).unwrap_or(std::cmp::Ordering::Equal))
                .unwrap_or((0, &0.0));

            let probabilities: Vec<(String, f64)> = labels
                .iter()
                .zip(probs.iter())
                .map(|(l, &p)| (l.clone(), p as f64))
                .collect();

            Ok(ModelOutput::Classification {
                class: labels[max_idx].clone(),
                probabilities,
            })
        } else {
            // Regression
            if raw_output.len() == 1 {
                Ok(ModelOutput::Regression(raw_output[0] as f64))
            } else {
                Ok(ModelOutput::RegressionBatch(
                    raw_output.iter().map(|&x| x as f64).collect(),
                ))
            }
        }
    }

    fn unload(&mut self) -> Result<(), ModelError> {
        self.graph = None;
        self.metadata = None;
        Ok(())
    }

    fn is_loaded(&self) -> bool {
        self.graph.is_some()
    }

    fn metadata(&self) -> Option<&InferenceMetadata> {
        self.metadata.as_ref()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_regression_graph() -> OnnxModelGraph {
        OnnxModelGraph {
            op_type: "LinearRegression".to_string(),
            weights: vec![1.0, 2.0, 3.0],
            biases: vec![0.5],
            n_inputs: 3,
            n_outputs: 1,
            class_labels: None,
        }
    }

    fn make_classification_graph() -> OnnxModelGraph {
        OnnxModelGraph {
            op_type: "LogisticRegression".to_string(),
            weights: vec![1.0, 0.0, 0.0, 1.0],
            biases: vec![0.0, 0.0],
            n_inputs: 2,
            n_outputs: 2,
            class_labels: Some(vec!["cat".into(), "dog".into()]),
        }
    }

    #[test]
    fn test_onnx_engine_not_loaded() {
        let engine = OnnxInferenceEngine::new();
        assert!(!engine.is_loaded());
        assert!(engine.metadata().is_none());
    }

    #[test]
    fn test_onnx_engine_predict_without_load() {
        let engine = OnnxInferenceEngine::new();
        let result = engine.predict(ModelInput::Tabular(vec![1.0, 2.0, 3.0]));
        assert!(result.is_err());
    }

    #[test]
    fn test_onnx_engine_regression() {
        let graph = make_regression_graph();
        let dir = std::env::temp_dir().join("ml_tooling_test_onnx_reg");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("model.onnx.json");
        std::fs::write(&path, serde_json::to_string(&graph).unwrap()).unwrap();

        let mut engine = OnnxInferenceEngine::new();
        engine.load(path.to_str().unwrap()).unwrap();

        assert!(engine.is_loaded());
        let meta = engine.metadata().unwrap();
        assert_eq!(meta.output_type, "regression");
        assert_eq!(meta.artifact_format, ArtifactFormat::ONNX);

        // 1*1 + 2*2 + 3*3 + 0.5 = 14.5
        let output = engine
            .predict(ModelInput::Tabular(vec![1.0, 2.0, 3.0]))
            .unwrap();
        match output {
            ModelOutput::Regression(v) => assert!((v - 14.5).abs() < 1e-4),
            _ => unreachable!("Expected Regression output"),
        }

        engine.unload().unwrap();
        assert!(!engine.is_loaded());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_onnx_engine_classification() {
        let graph = make_classification_graph();
        let dir = std::env::temp_dir().join("ml_tooling_test_onnx_cls");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("model.onnx.json");
        std::fs::write(&path, serde_json::to_string(&graph).unwrap()).unwrap();

        let mut engine = OnnxInferenceEngine::new();
        engine.load(path.to_str().unwrap()).unwrap();

        let output = engine.predict(ModelInput::Tabular(vec![5.0, 1.0])).unwrap();
        match output {
            ModelOutput::Classification {
                class,
                probabilities,
            } => {
                assert_eq!(class, "cat"); // higher score for first class
                assert_eq!(probabilities.len(), 2);
                let sum: f64 = probabilities.iter().map(|(_, p)| p).sum();
                assert!((sum - 1.0).abs() < 1e-6);
            }
            _ => unreachable!("Expected Classification output"),
        }

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_onnx_engine_shape_mismatch() {
        let graph = make_regression_graph();
        let dir = std::env::temp_dir().join("ml_tooling_test_onnx_shape");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("model.onnx.json");
        std::fs::write(&path, serde_json::to_string(&graph).unwrap()).unwrap();

        let mut engine = OnnxInferenceEngine::new();
        engine.load(path.to_str().unwrap()).unwrap();

        // Wrong number of features
        let result = engine.predict(ModelInput::Tabular(vec![1.0, 2.0]));
        assert!(result.is_err());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_linear_forward() {
        // weights = [[1,2],[3,4]] (2 outputs, 2 inputs), biases = [0.5, -0.5]
        let output = OnnxInferenceEngine::linear_forward(
            &[1.0, 2.0, 3.0, 4.0],
            &[0.5, -0.5],
            &[1.0, 1.0],
            2,
        );
        // out[0] = 1*1 + 2*1 + 0.5 = 3.5
        // out[1] = 3*1 + 4*1 - 0.5 = 6.5
        assert!((output[0] - 3.5).abs() < 1e-6);
        assert!((output[1] - 6.5).abs() < 1e-6);
    }
}
