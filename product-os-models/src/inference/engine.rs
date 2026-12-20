//! [`InferenceEngine`] trait: the unified interface for loading and serving trained models.
//!
//! Every inference backend (Classical, Burn, ONNX) implements this trait so that
//! the server and downstream consumers can use a single API regardless of the
//! underlying model format.

use crate::core::traits::ArtifactFormat;
use crate::core::types::{ModelError, ModelInput, ModelOutput};

/// Metadata describing a loaded model's capabilities and schema.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct InferenceMetadata {
    /// ID of the model kind (e.g., `"classical-linear-regression"`, `"dl-mlp"`).
    pub model_kind_id: String,
    /// Human-readable names for input columns / features.
    pub input_schema: Vec<String>,
    /// Description of the output type (e.g., `"regression"`, `"classification"`).
    pub output_type: String,
    /// Format of the loaded artifact.
    pub artifact_format: ArtifactFormat,
    /// ID of an associated preprocessing pipeline (if any).
    pub preprocessing_pipeline_id: Option<String>,
}

/// Trait for inference engines that load and serve trained models.
///
/// Implementors must be `Send + Sync` so they can be shared across async tasks.
///
/// # Default Implementations
///
/// - [`predict_batch`](InferenceEngine::predict_batch) iterates over inputs
///   calling [`predict`](InferenceEngine::predict) sequentially. Engines with
///   native batch support should override this.
/// - [`predict_stream`](InferenceEngine::predict_stream) returns
///   `NotSupported` by default. Engines that support streaming (e.g., LLMs)
///   should override this.
pub trait InferenceEngine: Send + Sync {
    /// Load a trained model artifact from the given filesystem path.
    ///
    /// After this returns successfully, the engine is ready for prediction.
    fn load(&mut self, artifact_path: &str) -> Result<(), ModelError>;

    /// Run inference on a single input.
    fn predict(&self, input: ModelInput) -> Result<ModelOutput, ModelError>;

    /// Run inference on a batch of inputs.
    ///
    /// The default implementation calls [`predict`](InferenceEngine::predict)
    /// in a loop. Engines with native batch support should override this for
    /// better performance.
    fn predict_batch(&self, inputs: Vec<ModelInput>) -> Result<Vec<ModelOutput>, ModelError> {
        let mut outputs = Vec::with_capacity(inputs.len());
        for input in inputs {
            outputs.push(self.predict(input)?);
        }
        Ok(outputs)
    }

    /// Stream predictions token by token (for LLMs or large batches).
    ///
    /// Returns a channel receiver that yields `ModelOutput` chunks.
    /// The default implementation runs a single predict and sends the result
    /// through a channel.
    fn predict_stream(
        &self,
        input: ModelInput,
    ) -> Result<std::sync::mpsc::Receiver<Result<ModelOutput, ModelError>>, ModelError> {
        let (tx, rx) = std::sync::mpsc::channel();
        let result = self.predict(input);
        let _ = tx.send(result);
        Ok(rx)
    }

    /// Unload the model to free memory.
    fn unload(&mut self) -> Result<(), ModelError>;

    /// Check whether a model is currently loaded and ready for prediction.
    fn is_loaded(&self) -> bool;

    /// Get metadata about the currently loaded model.
    ///
    /// Returns `None` if no model is loaded.
    fn metadata(&self) -> Option<&InferenceMetadata>;
}
