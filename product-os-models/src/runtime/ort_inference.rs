//! Minimal ONNX Runtime session load and single-step `run` helpers.
//!
//! Callers supply fully-built [`DynValue`] inputs (e.g. from [`Tensor::from_array`]) and own
//! tensor layout / dtype semantics. This module does not perform tokenization or pooling.

use std::path::Path;
use std::sync::OnceLock;

use ort::session::{Session, SessionOutputs};
use ort::value::DynValue;

use crate::core::types::ModelError;

use super::ort_providers::{execution_providers_for_mode, OrtExecutionProviderMode};

static ORT_EP_MODE: OnceLock<OrtExecutionProviderMode> = OnceLock::new();

/// Set the execution provider mode for all subsequent [`OrtInferenceSession::from_file`] loads.
///
/// Defaults to [`OrtExecutionProviderMode::Auto`] when unset. Override with env
/// `SEMANTIC_LAYER_ORT_EP` (`auto`, `cpu`, `coreml`, `cuda`) or config `[models].execution_providers`.
pub fn set_execution_provider_mode(mode: OrtExecutionProviderMode) {
    let _ = ORT_EP_MODE.set(mode);
}

/// Resolved global EP mode (`set_execution_provider_mode`, then `SEMANTIC_LAYER_ORT_EP`, else `Auto`).
pub fn execution_provider_mode() -> OrtExecutionProviderMode {
    if let Some(mode) = ORT_EP_MODE.get() {
        return *mode;
    }
    if let Ok(env) = std::env::var("SEMANTIC_LAYER_ORT_EP") {
        if let Some(mode) = OrtExecutionProviderMode::parse(&env) {
            return mode;
        }
    }
    OrtExecutionProviderMode::Auto
}

/// Loaded ONNX Runtime session for one frozen graph.
#[derive(Debug)]
pub struct OrtInferenceSession {
    session: Session,
}

impl OrtInferenceSession {
    /// Load a model from an `.onnx` file path using the configured execution providers.
    pub fn from_file(path: impl AsRef<Path>) -> Result<Self, ModelError> {
        Self::from_file_with_mode(path, execution_provider_mode())
    }

    /// Load with an explicit execution provider mode (tests / one-off).
    pub fn from_file_with_mode(
        path: impl AsRef<Path>,
        mode: OrtExecutionProviderMode,
    ) -> Result<Self, ModelError> {
        let path = path.as_ref();
        let eps = execution_providers_for_mode(mode);
        let mut builder = Session::builder().map_err(|e| {
            ModelError::InferenceError(format!("ONNX Runtime session builder failed: {e}"))
        })?;
        if !eps.is_empty() {
            builder = builder.with_execution_providers(eps).map_err(|e| {
                ModelError::InferenceError(format!(
                    "ONNX Runtime execution provider setup failed: {e}"
                ))
            })?;
        }
        let session = builder.commit_from_file(path).map_err(|e| {
            ModelError::InferenceError(format!(
                "Failed to load ONNX model from {}: {e}",
                path.display()
            ))
        })?;
        Ok(Self { session })
    }

    /// Immutable access to the underlying ORT session (input/output metadata, etc.).
    pub fn session(&self) -> &Session {
        &self.session
    }

    /// Run one forward pass with named inputs; index outputs by name or position via [`SessionOutputs`].
    pub fn run<'s>(
        &'s self,
        inputs: Vec<(String, DynValue)>,
    ) -> Result<SessionOutputs<'s, 's>, ModelError> {
        self.session
            .run(inputs)
            .map_err(|e| ModelError::InferenceError(format!("ONNX Runtime run failed: {e}")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn from_file_missing_errors() {
        let path = Path::new("/nonexistent/product_os_models_ort_missing.onnx");
        let err = OrtInferenceSession::from_file(path).unwrap_err();
        match err {
            ModelError::InferenceError(msg) => {
                assert!(msg.contains("Failed to load ONNX model"));
            }
            other => panic!("unexpected error: {other:?}"),
        }
    }
}
