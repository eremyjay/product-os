//! Specific LLM architecture implementations.
//!
//! This module contains implementations for different model architectures,
//! each with their own specific configurations and prompt formatting.
//!
//! ## Supported Architectures
//!
//! - `llama`: Llama family models (Llama 2, Llama 3, etc.)
//! - `qwen`: Qwen family models (Qwen, Qwen2, etc.)
//! - `phi`: Phi family models (Phi-2, Phi-3, etc.)
//! - `generic`: Generic model implementation for other architectures
//!
//! ## Architecture Selection
//!
//! The appropriate architecture is typically selected automatically based on
//! the `ModelDefinition::kind` field or via `predefined_models::PredefinedModels`.
//!
//! ## Example
//!
//! ```rust,no_run
//! use product_os_models::{
//!     parameters::Parameters,
//!     model::ModelDefinition,
//!     models::llama::Llama,
//! };
//!
//! let model_def = ModelDefinition {
//!     name: "llama-8b".to_string(),
//!     kind: "llama".to_string(),
//!     ..Default::default()
//! };
//!
//! let params = Parameters::new(model_def);
//! // let (model, runner) = Llama::new(params)?;
//! ```

/// Generic model wrapper for API-only backends.
pub mod generic;
/// Llama-family model implementation.
pub mod llama;
/// Phi-family model implementation.
pub mod phi;
/// Qwen-family model implementation.
pub mod qwen;

/// Re-export of the Generic model.
pub use generic::Generic;
/// Re-export of the Llama model.
pub use llama::Llama;
/// Re-export of the Phi model.
pub use phi::Phi;
/// Re-export of the Qwen model.
pub use qwen::Qwen;
