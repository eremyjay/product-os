//! Shared optional runtimes (ONNX Runtime, etc.).

#[cfg(feature = "ort-runtime")]
mod ort_inference;

#[cfg(feature = "ort-runtime")]
mod ort_providers;

#[cfg(feature = "ort-runtime")]
pub use ort::session::SessionOutputs;

#[cfg(feature = "ort-runtime")]
pub use ort::value::{DynValue, Tensor};

#[cfg(feature = "ort-runtime")]
pub use ort_inference::{
    execution_provider_mode, set_execution_provider_mode, OrtInferenceSession,
};
#[cfg(feature = "ort-runtime")]
pub use ort_providers::{execution_providers_for_mode, OrtExecutionProviderMode};
