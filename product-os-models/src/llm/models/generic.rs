#[cfg(feature = "llm-api")]
use crate::llm::backends::ollama::Ollama;
use crate::llm::model::{Model, ModelFormat};
use crate::llm::model_runner::ModelRunner;
use crate::llm::parameters::Parameters;
use candle_core::{Error, Tensor};

/// Generic model wrapper for API-only backends (e.g., Ollama) without local weights.
pub struct Generic {
    #[allow(dead_code)]
    params: Parameters,
}

impl Generic {
    /// Creates a Generic model and runner (Ollama only) from the given parameters.
    pub fn new<'a>(params: Parameters) -> Result<(Self, ModelRunner<'a>), Error> {
        match params.model_format {
            ModelFormat::GGUF | ModelFormat::GGML => Err(Error::Msg("Format not support for generic".to_string())),
            ModelFormat::SafeTensors => Err(Error::Msg("Format not support for generic".to_string())),
            ModelFormat::Burn => Err(Error::msg("Burn backend not supported for generic model. Use specific model types (Llama, Qwen, Phi).")),
            #[cfg(feature = "llm-api")]
            ModelFormat::Ollama => {
                let ol = Ollama::new(params.to_owned());
                Ok((Self { params }, ModelRunner::Ollama(ol)))
            }
            #[cfg(not(feature = "llm-api"))]
            ModelFormat::Ollama => {
                Err(Error::msg("Ollama backend requires the `llm-api` feature"))
            }
            ModelFormat::VLlm | ModelFormat::SGLang | ModelFormat::Max => {
                Err(Error::msg("Generic model does not support remote HTTP chat API execution. Use ModelRunner directly with vLLM/SGLang/MAX."))
            }
            #[cfg(feature = "llm-codex-cli")]
            ModelFormat::CodexCli => {
                let cx = crate::llm::backends::codex_cli::CodexCli::new(params.to_owned());
                Ok((Self { params }, ModelRunner::CodexCli(cx)))
            }
            #[cfg(feature = "llm-claude-cli")]
            ModelFormat::ClaudeCli => {
                let cl = crate::llm::backends::claude_cli::ClaudeCli::new(params.to_owned());
                Ok((Self { params }, ModelRunner::ClaudeCli(cl)))
            }
            #[cfg(feature = "llm-cursor-cli")]
            ModelFormat::CursorCli => {
                let cu = crate::llm::backends::cursor_cli::CursorCli::new(params.to_owned());
                Ok((Self { params }, ModelRunner::CursorCli(cu)))
            }
            #[cfg(all(feature = "llm-cli", not(feature = "llm-codex-cli")))]
            ModelFormat::CodexCli => {
                Err(Error::msg("Codex CLI backend requires the `llm-codex-cli` feature"))
            }
            #[cfg(all(feature = "llm-cli", not(feature = "llm-claude-cli")))]
            ModelFormat::ClaudeCli => {
                Err(Error::msg("Claude CLI backend requires the `llm-claude-cli` feature"))
            }
            #[cfg(all(feature = "llm-cli", not(feature = "llm-cursor-cli")))]
            ModelFormat::CursorCli => {
                Err(Error::msg("Cursor CLI backend requires the `llm-cursor-cli` feature"))
            }
        }
    }
}

impl Model for Generic {
    fn forward(
        &mut self,
        _input: &Tensor,
        _context_index: usize,
        _: Option<&Tensor>,
    ) -> Result<Tensor, Error> {
        Err(Error::msg("Unsupported model format"))
    }

    fn format_input(&self, prompt: &str) -> String {
        prompt.to_string()
    }

    fn end_of_string_token(&self) -> String {
        String::new()
    }

    fn end_of_string_token_ids(&self) -> Vec<u32> {
        vec![]
    }

    fn use_kv_cache(&self) -> bool {
        false
    }
}
