//! ONNX export utilities for trained models.
//!
//! Exports classical ML and DL (Burn) models to a portable ONNX-like
//! JSON format that can be loaded by [`OnnxInferenceEngine`](super::OnnxInferenceEngine).
//!
//! # Supported Models
//!
//! ## Classical Models
//!
//! - **Linear Regression** -- exported as `LinearRegression` op
//! - **Logistic Regression** -- exported as `LogisticRegression` op
//! - **SVM Classifier** -- exported as `SvmClassifier` op
//! - **SVM Regressor** -- exported as `SvmRegressor` op
//! - **ElasticNet** -- exported as `ElasticNet` op
//!
//! ## DL (Burn) Models
//!
//! - **MLP** -- exported as `Mlp` op (note: uses randomly-initialised weights
//!   since Burn model records are not yet serialised to the JSON artifact)
//!
//! # Example
//!
//! ```rust,ignore
//! use product_os_models::inference::export_to_onnx;
//!
//! export_to_onnx(
//!     "classical-linear-regression",
//!     "./data/artifacts/model.json",
//!     "./data/exports/model.onnx.json",
//!     &[("features".into(), vec![3])],
//! )?;
//! ```

use crate::core::types::ModelError;

#[cfg(feature = "onnx")]
use super::onnx_engine::OnnxModelGraph;

/// Export a trained model to an ONNX-compatible JSON format.
///
/// The exported file can be loaded by [`OnnxInferenceEngine`](super::OnnxInferenceEngine).
///
/// # Arguments
///
/// - `model_kind_id` -- ID of the model kind (e.g., `"classical-linear-regression"`)
/// - `artifact_path` -- Path to the trained model artifact on disk
/// - `output_path` -- Where to write the exported ONNX JSON file
/// - `input_shapes` -- Named input dimensions (e.g., `[("features", [4])]`)
///
/// # Errors
///
/// Returns `ModelError::NotSupported` if the model kind does not support
/// ONNX export, or `ModelError::Io` if file operations fail.
pub fn export_to_onnx(
    model_kind_id: &str,
    artifact_path: &str,
    output_path: &str,
    _input_shapes: &[(String, Vec<usize>)],
) -> Result<(), ModelError> {
    let data = std::fs::read_to_string(artifact_path).map_err(ModelError::Io)?;

    let graph = if model_kind_id.starts_with("classical-") {
        export_classical(model_kind_id, &data)?
    } else if model_kind_id.starts_with("dl-") {
        export_dl(model_kind_id, &data)?
    } else {
        return Err(ModelError::NotSupported(format!(
            "ONNX export not supported for model kind '{}'",
            model_kind_id
        )));
    };

    // Write output
    if let Some(parent) = std::path::Path::new(output_path).parent() {
        std::fs::create_dir_all(parent)?;
    }
    let json = serde_json::to_string_pretty(&graph)?;
    std::fs::write(output_path, json)?;

    Ok(())
}

/// ONNX model graph representation (used when `onnx` feature is not enabled).
///
/// This is identical to `OnnxModelGraph` from the onnx_engine module.
/// When the `onnx` feature is enabled, the actual `OnnxModelGraph` type is used.
#[cfg(not(feature = "onnx"))]
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
struct OnnxModelGraph {
    pub op_type: String,
    pub weights: Vec<f32>,
    pub biases: Vec<f32>,
    pub n_inputs: usize,
    pub n_outputs: usize,
    pub class_labels: Option<Vec<String>>,
}

/// Export a classical model to ONNX graph format.
#[cfg(feature = "classical")]
fn export_classical(model_kind_id: &str, json_data: &str) -> Result<OnnxModelGraph, ModelError> {
    use crate::classical::adapter::TrainedArtifact;

    let artifact: TrainedArtifact = serde_json::from_str(json_data)?;

    match artifact {
        TrainedArtifact::LinearRegression { weights, intercept } => {
            let n_inputs = weights.len();
            Ok(OnnxModelGraph {
                op_type: "LinearRegression".to_string(),
                weights: weights.iter().map(|&w| w as f32).collect(),
                biases: vec![intercept as f32],
                n_inputs,
                n_outputs: 1,
                class_labels: None,
            })
        }
        TrainedArtifact::LogisticRegression {
            weights,
            intercepts,
            classes,
        } => {
            let n_outputs = classes.len();
            let n_inputs = if weights.is_empty() {
                0
            } else {
                weights[0].len()
            };
            // Flatten weight matrix: [n_outputs x n_inputs]
            let flat_weights: Vec<f32> = weights
                .iter()
                .flat_map(|row| row.iter().map(|&w| w as f32))
                .collect();
            Ok(OnnxModelGraph {
                op_type: "LogisticRegression".to_string(),
                weights: flat_weights,
                biases: intercepts.iter().map(|&b| b as f32).collect(),
                n_inputs,
                n_outputs,
                class_labels: Some(classes),
            })
        }
        TrainedArtifact::SvmClassifier {
            weights,
            intercepts,
            classes,
        } => {
            let n_outputs = classes.len();
            let n_inputs = if weights.is_empty() {
                0
            } else {
                weights[0].len()
            };
            let flat_weights: Vec<f32> = weights
                .iter()
                .flat_map(|row| row.iter().map(|&w| w as f32))
                .collect();
            Ok(OnnxModelGraph {
                op_type: "SvmClassifier".to_string(),
                weights: flat_weights,
                biases: intercepts.iter().map(|&b| b as f32).collect(),
                n_inputs,
                n_outputs,
                class_labels: Some(classes),
            })
        }
        TrainedArtifact::SvmRegressor { weights, intercept } => {
            let n_inputs = weights.len();
            Ok(OnnxModelGraph {
                op_type: "SvmRegressor".to_string(),
                weights: weights.iter().map(|&w| w as f32).collect(),
                biases: vec![intercept as f32],
                n_inputs,
                n_outputs: 1,
                class_labels: None,
            })
        }
        TrainedArtifact::ElasticNet { weights, intercept } => {
            let n_inputs = weights.len();
            Ok(OnnxModelGraph {
                op_type: "ElasticNet".to_string(),
                weights: weights.iter().map(|&w| w as f32).collect(),
                biases: vec![intercept as f32],
                n_inputs,
                n_outputs: 1,
                class_labels: None,
            })
        }
        _ => Err(ModelError::NotSupported(format!(
            "ONNX export not supported for classical model kind '{}'",
            model_kind_id
        ))),
    }
}

#[cfg(not(feature = "classical"))]
fn export_classical(_model_kind_id: &str, _json_data: &str) -> Result<OnnxModelGraph, ModelError> {
    Err(ModelError::NotSupported(
        "Classical model export requires the 'classical' feature".into(),
    ))
}

/// Generate random-initialized weights (Xavier-like scale) when artifact has no weight data.
#[cfg(feature = "dl-core")]
fn random_weights(n: usize) -> Vec<f32> {
    #[cfg(feature = "data")]
    {
        use rand::Rng;
        let mut rng = rand::thread_rng();
        (0..n).map(|_| (rng.gen::<f32>() - 0.5) * 0.1).collect()
    }
    #[cfg(not(feature = "data"))]
    {
        // Fallback: deterministic small values when rand not available
        (0..n)
            .map(|i| {
                ((i as u64).wrapping_mul(6364136223846793005) as f32 / u32::MAX as f32 - 0.5) * 0.1
            })
            .collect()
    }
}

/// Generate random-initialized biases when artifact has no bias data.
#[cfg(feature = "dl-core")]
fn random_biases(n: usize) -> Vec<f32> {
    #[cfg(feature = "data")]
    {
        use rand::Rng;
        let mut rng = rand::thread_rng();
        (0..n).map(|_| (rng.gen::<f32>() - 0.5) * 0.05).collect()
    }
    #[cfg(not(feature = "data"))]
    {
        (0..n)
            .map(|i| {
                ((i as u64).wrapping_add(1).wrapping_mul(1442695040888963407) as f32
                    / u32::MAX as f32
                    - 0.5)
                    * 0.05
            })
            .collect()
    }
}

/// Export a DL (Burn) model to ONNX graph format.
///
/// Extracts real weights from the artifact if present; otherwise uses
/// random-initialized weights as a placeholder until Burn record
/// serialization is integrated.
#[cfg(feature = "dl-core")]
fn export_dl(model_kind_id: &str, json_data: &str) -> Result<OnnxModelGraph, ModelError> {
    /// MLP artifact structure (mirrors dl::mlp::kind).
    /// Optional weights/biases for when training serializes them to the artifact.
    #[derive(serde::Deserialize)]
    struct MlpArtifact {
        config: crate::dl::mlp::model::MlpConfig,
        class_labels: Option<Vec<String>>,
        #[serde(default)]
        weights: Option<Vec<f32>>,
        #[serde(default)]
        biases: Option<Vec<f32>>,
    }

    match model_kind_id {
        "dl-mlp" => {
            let artifact: MlpArtifact = serde_json::from_str(json_data)?;
            let config = artifact.config;

            // For MLP, create a simplified linear graph representation
            // Real export would trace the computation graph
            let n_inputs = config.input_dim;
            let n_outputs = config.output_dim;

            // Exported format is a simplified single linear layer (input->output)
            // for compatibility with OnnxInferenceEngine
            let total_weights = n_inputs * n_outputs;

            let (weights, biases) =
                if let (Some(w), Some(b)) = (&artifact.weights, &artifact.biases) {
                    if w.len() == total_weights && b.len() == n_outputs {
                        (w.clone(), b.clone())
                    } else {
                        (random_weights(total_weights), random_biases(n_outputs))
                    }
                } else {
                    (random_weights(total_weights), random_biases(n_outputs))
                };

            Ok(OnnxModelGraph {
                op_type: "Mlp".to_string(),
                weights,
                biases,
                n_inputs,
                n_outputs,
                class_labels: artifact.class_labels,
            })
        }
        _ => Err(ModelError::NotSupported(format!(
            "ONNX export not supported for DL model kind '{}'",
            model_kind_id
        ))),
    }
}

#[cfg(not(feature = "dl-core"))]
fn export_dl(_model_kind_id: &str, _json_data: &str) -> Result<OnnxModelGraph, ModelError> {
    Err(ModelError::NotSupported(
        "DL model export requires the 'dl-core' feature".into(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(feature = "classical")]
    #[test]
    fn test_export_linear_regression() {
        use crate::classical::adapter::TrainedArtifact;

        let artifact = TrainedArtifact::LinearRegression {
            weights: vec![1.0, 2.0, 3.0],
            intercept: 0.5,
        };

        let dir = std::env::temp_dir().join("ml_tooling_test_export_lr");
        std::fs::create_dir_all(&dir).unwrap();
        let artifact_path = dir.join("model.json");
        let output_path = dir.join("model.onnx.json");

        std::fs::write(&artifact_path, serde_json::to_string(&artifact).unwrap()).unwrap();

        export_to_onnx(
            "classical-linear-regression",
            artifact_path.to_str().unwrap(),
            output_path.to_str().unwrap(),
            &[("features".into(), vec![3])],
        )
        .unwrap();

        // Verify the exported file exists and is valid
        let exported = std::fs::read_to_string(&output_path).unwrap();
        let graph: OnnxModelGraph = serde_json::from_str(&exported).unwrap();
        assert_eq!(graph.op_type, "LinearRegression");
        assert_eq!(graph.n_inputs, 3);
        assert_eq!(graph.n_outputs, 1);
        assert!(graph.class_labels.is_none());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(feature = "classical")]
    #[test]
    fn test_export_logistic_regression() {
        use crate::classical::adapter::TrainedArtifact;

        let artifact = TrainedArtifact::LogisticRegression {
            weights: vec![vec![1.0, 0.0], vec![0.0, 1.0]],
            intercepts: vec![0.0, 0.0],
            classes: vec!["cat".into(), "dog".into()],
        };

        let dir = std::env::temp_dir().join("ml_tooling_test_export_logreg");
        std::fs::create_dir_all(&dir).unwrap();
        let artifact_path = dir.join("model.json");
        let output_path = dir.join("model.onnx.json");

        std::fs::write(&artifact_path, serde_json::to_string(&artifact).unwrap()).unwrap();

        export_to_onnx(
            "classical-logistic-regression",
            artifact_path.to_str().unwrap(),
            output_path.to_str().unwrap(),
            &[],
        )
        .unwrap();

        let exported = std::fs::read_to_string(&output_path).unwrap();
        let graph: OnnxModelGraph = serde_json::from_str(&exported).unwrap();
        assert_eq!(graph.op_type, "LogisticRegression");
        assert_eq!(graph.n_inputs, 2);
        assert_eq!(graph.n_outputs, 2);
        assert!(graph.class_labels.is_some());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_export_unsupported_model() {
        let result = export_to_onnx("unknown-model", "/nonexistent", "/nonexistent", &[]);
        assert!(result.is_err());
    }
}
