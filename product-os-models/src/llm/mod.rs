//! LLM inference capabilities (existing product-os-models functionality).
//!
//! This module provides Large Language Model inference through two execution
//! modes:
//!
//! - **Local execution** -- Run models directly via Candle (GGUF, SafeTensors)
//!   with optional GPU acceleration (Metal, CUDA).
//! - **Remote API backends** -- Connect to external inference servers:
//!   Ollama, vLLM, SGLang, MAX.
//!
//! # Module Structure
//!
//! | Module | Description |
//! |--------|-------------|
//! | **model** | Core model traits and types (`ModelDefinition`, `ModelLocation`, `ModelFormat`) |
//! | **parameters** | Inference parameters (temperature, top-k, etc.) |
//! | **model_response** | Structured response from model inference |
//! | **model_runner** | Unified runner dispatching to local or remote backends |
//! | **predefined_models** | Pre-configured model definitions for popular models |
//! | **backends** | Remote API backends (Ollama, vLLM, SGLang, MAX) -- requires `llm-api` |
//! | **local** | Local execution: GGUF loading, SafeTensors, tokenizer bootstrap |
//! | **models** | Architecture implementations: Llama, Qwen, Phi, Generic |
//! | **adapter** | Bridge from LLM models to the unified `ModelKind` trait hierarchy |
//!
//! Shared types and remote backends are gated behind `llm-core`; local Candle
//! inference is independently gated behind `local-inference`.

/// HTTP chat message JSON for backends (`llm-api`).
#[cfg(feature = "llm-api")]
pub mod chat_http;
/// Optional per-request chat HTTP overrides (Ollama `think`, etc.).
#[cfg(feature = "llm-core")]
pub mod execute_chat_extras;
/// Core model traits and types (`ModelDefinition`, `ModelLocation`, `ModelFormat`).
pub mod model;
#[cfg(feature = "llm-api")]
pub(crate) mod model_io_log;
/// Structured response from model inference.
pub mod model_response;
/// Unified runner dispatching to local or remote backends.
pub mod model_runner;
/// Inference parameters (temperature, top-k, top-p, etc.).
pub mod parameters;
/// Structured diagnostics for API response processing.
#[cfg(any(feature = "llm-api", feature = "llm-cli"))]
pub mod response_events;
pub use parameters::{
    structured_output_support_for_format, StructuredOutputMode, StructuredOutputSpec,
    StructuredOutputSupport,
};
/// Pre-configured model definitions for popular models.
#[cfg(feature = "local-inference")]
pub mod predefined_models;
/// Lightweight token estimation without loading a tokenizer.
pub mod token_estimator;

#[cfg(feature = "llm-core")]
pub use execute_chat_extras::ExecuteChatExtras;
pub use model_response::{
    ModelResponseFailure, ProviderFailureClass, ProviderFailureMetadata, ProviderRetryClass,
    RequestDelivery, TokenUsage,
};

/// CLI subprocess backend helpers -- requires `llm-cli`.
#[cfg(feature = "llm-cli")]
pub mod cli;

/// Remote API and CLI backends -- requires `llm-api` and/or `llm-cli`.
#[cfg(any(feature = "llm-api", feature = "llm-cli"))]
pub mod backends;

/// Local execution: GGUF loading, SafeTensors, tokenizer bootstrap.
#[cfg(feature = "local-inference")]
pub mod local;

/// Architecture implementations: Llama, Qwen, Phi, Generic.
#[cfg(feature = "local-inference")]
pub mod models;

/// Bridge from LLM models to the unified `ModelKind` trait hierarchy.
#[cfg(feature = "local-inference")]
pub mod adapter;

/// Shared error type for remote model requests and local inference.
#[cfg(feature = "local-inference")]
pub use candle_core::Error as ModelError;

/// Shared error type for remote model requests when local inference is absent.
#[cfg(not(feature = "local-inference"))]
#[derive(Debug, thiserror::Error)]
pub enum ModelError {
    /// A backend, transport, or response parsing error.
    #[error("{0}")]
    Msg(String),
}

#[cfg(not(feature = "local-inference"))]
impl ModelError {
    /// Create a message-backed model error.
    pub fn msg(message: impl std::fmt::Display) -> Self {
        Self::Msg(message.to_string())
    }
}
