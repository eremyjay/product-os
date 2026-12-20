#![warn(missing_docs)]

//! # product-os-models
//!
//! A unified machine learning library providing LLM inference, classical ML training,
//! deep learning (Burn), custom computational graph building, and
//! ML tooling -- all behind feature flags for minimal dependency footprint.
//!
//! ## Architecture
//!
//! This crate uses a **unified trait hierarchy** where all model types implement
//! the base [`ModelKind`] trait, with extension traits for specific capabilities:
//!
//! - [`Trainable`] -- models that can be trained on data
//! - **LlmCapable** -- large language models with generation capabilities (behind `llm-core`)
//! - [`Educatable`] -- models with educational content
//! - [`PretrainedLoadable`] -- models that can load pre-trained weights
//!
//! ## Feature Flags
//!
//! ### Core
//!
//! | Feature | Description |
//! |---------|-------------|
//! | `core` | Lightweight traits, types, and errors (no heavy dependencies) |
//! | `web` | Runtime-neutral browser model manifests and validation |
//! | `std` | Standard library support (enabled by default) |
//!
//! ### LLM Inference
//!
//! | Feature | Description |
//! |---------|-------------|
//! | `llm-core` | Shared LLM types and backend traits without local tensor dependencies |
//! | `local-inference` | Local Candle inference (`candle-core`, `candle-nn`, tokenizers, etc.) |
//! | `llm` | Backward-compatible alias for `local-inference` |
//! | `llm-api` | Remote LLM backends (requires `product-os-request`; no Candle dependency) |
//! | `llm-cli` | Vendor CLI subprocess backends (no Candle dependency) |
//! | `llm-ollama` | Ollama API backend (implies `llm-api`) |
//! | `llm-vllm` | vLLM API backend (implies `llm-api`) |
//! | `llm-sglang` | SGLang API backend (implies `llm-api`) |
//! | `llm-max` | MAX API backend (implies `llm-api`) |
//!
//! ### Hardware Acceleration (require `local-inference`)
//!
//! | Feature | Description |
//! |---------|-------------|
//! | `metal` | Apple Metal GPU backend for Candle (macOS / Apple Silicon) |
//! | `accelerate` | Apple Accelerate framework for BLAS on macOS |
//! | `cuda` | NVIDIA CUDA GPU backend for Candle |
//!
//! ### Deep Learning & Burn
//!
//! | Feature | Description |
//! |---------|-------------|
//! | `dl-core` | Deep learning foundation via Burn |
//! | `dl-mlp` | Multi-layer perceptron architecture (implies `dl-core`) |
//! | `dl-cnn` | Convolutional neural network architecture (implies `dl-core`) |
//! | `dl-rnn` | Recurrent neural network architecture (implies `dl-core`) |
//! | `dl-transformer` | Transformer architecture (implies `dl-core`) |
//! | `burn-backend` | Burn with Candle compute backend (implies `local-inference`) |
//!
//! ### ML Toolkit Modules
//!
//! | Feature | Description |
//! |---------|-------------|
//! | `classical` | Classical ML (linear regression, SVM, k-means, decision trees, etc.) |
//! | `data` | Data loading, schema inference, and dataset management |
//! | `preprocessing` | Feature engineering and data transformation pipelines |
//! | `experiments` | Experiment tracking, run comparison, and metric logging |
//! | `tuning` | Hyperparameter optimisation (grid, random, Bayesian) |
//! | `custom-graph` | Custom computational graph builder for research models |
//! | `inference` | Inference runtime for trained models |
//! | `onnx` | ONNX model export and import (implies `inference`) |
//!
//! **Moved to `product-os-ml-tooling`:** `eda`, `interpretability`, `registry`
//!
//! ### Other
//!
//! | Feature | Description |
//! |---------|-------------|
//!
//! ### Bundles
//!
//! | Feature | Description |
//! |---------|-------------|
//! | `ml-full` | All ML toolkit modules (classical + DL + data + preprocessing + ...) |
//! | `all` | Everything: `ml-full` + `llm` + all API backends |
//!
//! ## Quick Start
//!
//! ### Using the unified trait hierarchy (core only)
//!
//! ```rust
//! use product_os_models::core::traits::{ModelKind, ModelCategory};
//! // Implement ModelKind for your own model kind...
//! ```
//!
//! ### Using an Ollama backend (requires `llm` + `llm-api` features)
//!
//! ```rust,ignore
//! use product_os_models::llm::parameters::Parameters;
//! use product_os_models::llm::model::ModelDefinition;
//! use product_os_models::llm::backends::ollama::Ollama;
//!
//! let model_def = ModelDefinition {
//!     name: "llama3".to_string(),
//!     external_model_name: "llama3:8b".to_string(),
//!     ..Default::default()
//! };
//!
//! let mut params = Parameters::new(model_def);
//! params.root_url = Some("http://localhost:11434".to_string());
//!
//! let backend = Ollama::new(params);
//! ```

// ---------------------------------------------------------------------------
// Core types, traits, and error definitions (always available)
// ---------------------------------------------------------------------------

/// Core types, traits, and error definitions for the unified ML platform.
pub mod core;

/// Runtime-neutral manifests and validation for browser-deployed models.
#[cfg(feature = "web")]
pub mod web;

/// Optional shared inference runtimes (ONNX Runtime session helpers).
#[cfg(feature = "ort-runtime")]
pub mod runtime;

// ---------------------------------------------------------------------------
// LLM inference capabilities (existing product-os-models functionality)
// ---------------------------------------------------------------------------

/// LLM inference module: local Candle execution and remote API backends.
#[cfg(feature = "llm-core")]
pub mod llm;

// ---------------------------------------------------------------------------
// Backward-compatible re-exports
//
// The original public modules (model, parameters, model_response, model_runner,
// predefined_models, backends, local, models) are re-exported from their new
// locations under llm/ so that existing code using
// `product_os_models::model::*` continues to work.
// ---------------------------------------------------------------------------

/// Core LLM model traits and types (re-exported for backward compatibility).
#[cfg(feature = "llm-core")]
pub use llm::model;

/// LLM parameters (re-exported for backward compatibility).
#[cfg(feature = "llm-core")]
pub use llm::parameters;

/// LLM model response (re-exported for backward compatibility).
#[cfg(feature = "llm-core")]
pub use llm::model_response;

/// LLM model runner (re-exported for backward compatibility).
#[cfg(feature = "llm-core")]
pub use llm::model_runner;

/// Per-request chat HTTP overrides (Ollama `think`, etc.).
#[cfg(feature = "llm-core")]
pub use llm::ExecuteChatExtras;

/// Predefined LLM model configurations (re-exported for backward compatibility).
#[cfg(feature = "local-inference")]
pub use llm::predefined_models;

/// API backends: Ollama, vLLM, SGLang, MAX (re-exported for backward compatibility).
///
/// Requires the `llm-api` feature.
#[cfg(feature = "llm-api")]
pub use llm::backends;

/// CLI subprocess backends shared infrastructure (Codex, Claude, Cursor).
#[cfg(feature = "llm-cli")]
pub use llm::cli;

/// Local model execution: GGUF, SafeTensors (re-exported for backward compatibility).
#[cfg(feature = "local-inference")]
pub use llm::local;

/// Model architectures: Llama, Qwen, Phi, Generic (re-exported for backward compatibility).
#[cfg(feature = "local-inference")]
pub use llm::models;

// ---------------------------------------------------------------------------
// New ML toolkit modules (stubs -- implemented in subsequent sub-plans)
// ---------------------------------------------------------------------------

/// Data loading, schema inference, and dataset management.
#[cfg(feature = "data")]
pub mod data;

/// Data preprocessing and feature engineering pipelines.
#[cfg(feature = "preprocessing")]
pub mod preprocessing;

/// Classical ML models (linear regression, SVM, k-means, decision trees, etc.).
#[cfg(feature = "classical")]
pub mod classical;

/// Deep learning models and training via Burn.
#[cfg(feature = "dl-core")]
#[path = "dl/mod.rs"]
pub mod dl;

/// Experiment tracking and run comparison.
#[cfg(feature = "experiments")]
pub mod experiments;

/// Hyperparameter tuning: grid search, random search, and Bayesian optimization.
#[cfg(feature = "tuning")]
pub mod tuning;

/// Reinforcement learning (DQN, PPO).
#[cfg(feature = "rl")]
pub mod rl;

/// Custom computational graph builder.
///
/// Provides a DSL over Burn's autodiff for building custom ML architectures
/// from first principles. Users define computational graphs with operations,
/// activations, losses, and optimizers using mathematical expressions.
#[cfg(feature = "custom-graph")]
pub mod custom;

/// Inference runtime and model serving.
#[cfg(feature = "inference")]
pub mod inference;

/// Local speech recognition models and runtime-neutral transcription contracts.
pub mod speech;
/// Text-to-speech (TTS) inference from path-loaded safetensors.
///
/// For embedded use (e.g. iOS/Android): app downloads model weights,
/// then passes the directory path. No network in this crate.
#[cfg(feature = "tts")]
pub mod tts;

// NOTE: The following modules have been moved to product-os-ml-tooling:
// - `registry` -- model registry (now in product_os_ml_tooling::ml::registry)
// - `interpretability` -- model explainability (now in product_os_ml_tooling::ml::interpretability)
// - `eda` -- exploratory data analysis (now in product_os_ml_tooling::ml::eda)

// ---------------------------------------------------------------------------
// Convenience re-exports from core
// ---------------------------------------------------------------------------

#[cfg(feature = "llm-core")]
pub use core::LlmCapable;
pub use core::{
    ArtifactFormat, DetectedObject, Educatable, MetricLogger, ModelCapabilities, ModelCategory,
    ModelError, ModelInput, ModelKind, ModelOutput, ModelTensor, PretrainedLoadable, Trainable,
};

#[cfg(feature = "inference")]
pub use inference::{InferenceEngine, InferenceMetadata};
