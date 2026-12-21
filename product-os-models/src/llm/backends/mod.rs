//! API-based backend implementations for remote model inference.
//!
//! This module provides implementations for various API-based model serving platforms,
//! each offering HTTP chat or custom REST APIs for model inference.
//!
//! ## Available Backends
//!
//! - `ollama`: Local Ollama server with custom API
//! - `vllm`: vLLM HTTP chat API for high-throughput inference
//! - `sglang`: SGLang HTTP chat API for fast structured generation
//! - `max`: MAX/Module Max HTTP chat API for modular deployment
//! - `codex_cli`, `claude_cli`, `cursor_cli`: subprocess CLI backends (feature `llm-cli`)
//!
//! ## Common Usage Pattern
//!
//! All backends follow a similar initialization pattern:
//!
//! ```rust
//! use product_os_models::{
//!     model::ModelDefinition,
//!     parameters::Parameters,
//!     backends::ollama::Ollama,
//! };
//!
//! let model_def = ModelDefinition {
//!     name: "my-model".to_string(),
//!     external_model_name: "llama3:8b".to_string(),
//!     ..Default::default()
//! };
//!
//! let mut params = Parameters::new(model_def);
//! params.root_url = Some("http://localhost:11434".to_string());
//!
//! let backend = Ollama::new(params);
//! ```
//!
//! ## Backend Selection Guide
//!
//! - **Ollama**: Best for local development and testing
//! - **vLLM**: Best for production deployments requiring high throughput
//! - **SGLang**: Best for structured output and complex prompting
//! - **MAX**: Best for modular, cloud-native deployments

#[cfg(feature = "llm-api")]
mod http_client;

/// MAX HTTP chat API backend.
#[cfg(feature = "llm-api")]
pub mod max;
/// Ollama API backend.
#[cfg(feature = "llm-api")]
pub mod ollama;
/// SGLang HTTP chat API backend.
#[cfg(feature = "llm-api")]
pub mod sglang;
/// vLLM HTTP chat API backend.
#[cfg(feature = "llm-api")]
pub mod vllm;

#[cfg(feature = "llm-claude-cli")]
/// Anthropic Claude Code CLI subprocess backend.
pub mod claude_cli;
#[cfg(any(
    feature = "llm-claude-cli",
    feature = "llm-codex-cli",
    feature = "llm-cursor-cli"
))]
pub(crate) mod cli_common;
#[cfg(feature = "llm-codex-cli")]
/// OpenAI Codex CLI subprocess backend.
pub mod codex_cli;
#[cfg(feature = "llm-cursor-cli")]
/// Cursor agent CLI subprocess backend.
pub mod cursor_cli;

#[cfg(feature = "llm-claude-cli")]
pub use claude_cli::ClaudeCli;
#[cfg(feature = "llm-codex-cli")]
pub use codex_cli::CodexCli;
#[cfg(feature = "llm-cursor-cli")]
pub use cursor_cli::CursorCli;
/// Re-export of the MAX backend.
#[cfg(feature = "llm-api")]
pub use max::Max;
/// Re-export of the Ollama backend.
#[cfg(feature = "llm-api")]
pub use ollama::Ollama;
/// Re-export of the SGLang backend.
#[cfg(feature = "llm-api")]
pub use sglang::SGLang;
/// Re-export of the vLLM backend.
#[cfg(feature = "llm-api")]
pub use vllm::VLlm;
