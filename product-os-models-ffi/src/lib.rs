//! product-os-models-ffi: FFI facade for running ONNX, safetensors, and GGUF models on iOS/Android.
//!
//! Exposes TtsSession, LlmSession, and InferenceSession via uniffi for use from Swift (iOS) and Kotlin (Android).
//! See MOBILE.md for build and integration.

#![warn(missing_docs)]
#![warn(clippy::unwrap_used)]

#[cfg(feature = "ffi")]
uniffi::setup_scaffolding!();

pub mod error;
pub mod config;

#[cfg(feature = "speech")]
pub mod speech;

#[cfg(any(feature = "llm", feature = "onnx_llm"))]
pub mod callbacks;

#[cfg(feature = "inference_onnx")]
pub mod ort_init;
#[cfg(any(
    feature = "inference_onnx",
    feature = "inference_classical",
    feature = "inference_burn"
))]
pub mod inference;

#[cfg(feature = "tts")]
pub mod tts;

#[cfg(feature = "llm")]
pub mod llm;

#[cfg(feature = "onnx_llm")]
pub mod onnx_llm;
