//! Local model loading and execution utilities.
//!
//! This module provides functionality for loading and running models directly
//! using the Candle framework, without requiring external API services.
//!
//! ## Supported Formats
//!
//! - **GGUF**: Quantized models (most common format)
//! - **GGML**: Legacy quantized format
//! - **SafeTensors**: Full precision models with memory-safe loading
//! - **Burn** (with `burn-backend` feature): Burn framework with Candle backend
//!
//! ## Sub-modules
//!
//! - `gg`: GGUF and GGML format handling
//! - `safetensors`: SafeTensors format handling
//! - `burn_backend` (with `burn-backend` feature): Burn framework integration
//! - `burn_loader` (with `burn-backend` feature): Model loading for Burn
//!
//! ## Example: Loading a Local GGUF Model
//!
//! ```rust,no_run
//! use product_os_models::{
//!     model::ModelDefinition,
//!     parameters::Parameters,
//!     local::gg::GG,
//! };
//!
//! let model_def = ModelDefinition {
//!     name: "llama".to_string(),
//!     gg_filename: "model.gguf".to_string(),
//!     ..Default::default()
//! };
//!
//! let params = Parameters::new(model_def);
//! let gg = GG::new(params).expect("Failed to load model");
//! ```

mod bootstrap;
mod device;
mod token_output_stream;

/// GGUF and GGML format handling.
pub mod gg;
/// SafeTensors format handling.
pub mod safetensors;

/// Burn framework with Candle backend.
#[cfg(feature = "burn-backend")]
pub mod burn_backend;

/// Model loading for Burn.
#[cfg(feature = "burn-backend")]
pub mod burn_loader;

/// Re-export of the GG runner for GGUF/GGML models.
pub use gg::GG;
/// Re-export of the SafeTensors runner.
pub use safetensors::SafeTensors;

#[cfg(feature = "burn-backend")]
pub use burn_backend::BurnBackend;
