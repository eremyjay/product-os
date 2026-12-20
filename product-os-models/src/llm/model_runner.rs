use super::model::{ChatMessage, Model, ModelImplementation};
use super::model_response::ModelResponse;
use super::ExecuteChatExtras;
use super::ModelError as Error;

#[cfg(feature = "local-inference")]
use super::local::gg::GG;

#[cfg(feature = "local-inference")]
use super::local::safetensors::SafeTensors;

#[cfg(feature = "burn-backend")]
use super::local::burn_backend::BurnBackend;

#[cfg(feature = "llm-api")]
use super::backends::ollama::Ollama;

#[cfg(feature = "llm-api")]
use super::backends::vllm::VLlm;

#[cfg(feature = "llm-api")]
use super::backends::sglang::SGLang;

#[cfg(feature = "llm-api")]
use super::backends::max::Max;

#[cfg(feature = "llm-codex-cli")]
use super::backends::codex_cli::CodexCli;

#[cfg(feature = "llm-claude-cli")]
use super::backends::claude_cli::ClaudeCli;

#[cfg(feature = "llm-cursor-cli")]
use super::backends::cursor_cli::CursorCli;

#[cfg(any())]
use tokenizers::{Result as TokenizerResult, Tokenizer};

/// Enum of supported model execution backends (GGUF, SafeTensors, Ollama, vLLM, etc.).
pub enum ModelRunner<'a> {
    /// GGUF/GGML quantized model execution via Candle.
    #[cfg(feature = "local-inference")]
    GG(GG),
    /// SafeTensors full-precision model execution via Candle.
    #[cfg(feature = "local-inference")]
    SafeTensors(SafeTensors<'a>),
    /// Burn framework with NdArray backend.
    #[cfg(feature = "burn-backend")]
    Burn(BurnBackend<burn::backend::NdArray>),
    /// Ollama API backend (localhost:11434).
    #[cfg(feature = "llm-api")]
    Ollama(Ollama),
    /// vLLM HTTP chat API backend.
    #[cfg(feature = "llm-api")]
    VLlm(VLlm),
    /// SGLang HTTP chat API backend.
    #[cfg(feature = "llm-api")]
    SGLang(SGLang),
    /// MAX HTTP chat API backend.
    #[cfg(feature = "llm-api")]
    Max(Max),
    /// Codex CLI subprocess backend.
    #[cfg(feature = "llm-codex-cli")]
    CodexCli(CodexCli),
    /// Claude CLI subprocess backend.
    #[cfg(feature = "llm-claude-cli")]
    ClaudeCli(ClaudeCli),
    /// Cursor CLI subprocess backend.
    #[cfg(feature = "llm-cursor-cli")]
    CursorCli(CursorCli),
    /// Keeps the local-inference lifetime parameter present in lean feature builds.
    #[doc(hidden)]
    #[cfg(not(feature = "local-inference"))]
    NoLocalInference(std::marker::PhantomData<&'a ()>),
}

impl ModelRunner<'_> {
    /// Supplies the host hook to API requests and API or CLI responses.
    /// Local inference backends do not consume this hook.
    #[cfg(any(feature = "llm-api", feature = "llm-cli"))]
    pub fn set_log_trace(&mut self, log_trace: product_os_log_trace::LogTrace) {
        match self {
            #[cfg(feature = "llm-api")]
            Self::Ollama(backend) => backend.set_log_trace(log_trace),
            #[cfg(feature = "llm-api")]
            Self::VLlm(backend) => backend.set_log_trace(log_trace),
            #[cfg(feature = "llm-api")]
            Self::SGLang(backend) => backend.set_log_trace(log_trace),
            #[cfg(feature = "llm-api")]
            Self::Max(backend) => backend.set_log_trace(log_trace),
            #[cfg(feature = "llm-codex-cli")]
            Self::CodexCli(backend) => backend.set_log_trace(log_trace),
            #[cfg(feature = "llm-claude-cli")]
            Self::ClaudeCli(backend) => backend.set_log_trace(log_trace),
            #[cfg(feature = "llm-cursor-cli")]
            Self::CursorCli(backend) => backend.set_log_trace(log_trace),
            _ => {}
        }
    }

    /// Runs GGUF inference, emitting accumulated generated text after each token (for UI streaming).
    #[cfg(feature = "local-inference")]
    pub async fn execute_stream(
        &mut self,
        prompt: &str,
        model: &mut Box<dyn Model>,
        silent: bool,
        on_chunk: &mut (dyn FnMut(&str) + Send),
    ) -> Result<ModelResponse, Error> {
        match self {
            ModelRunner::GG(ref mut gg) => gg.execute_stream(prompt, model, silent, on_chunk).await,
            ModelRunner::SafeTensors(ref mut st) => {
                st.execute_stream(prompt, model, silent, on_chunk).await
            }
            #[cfg(feature = "burn-backend")]
            ModelRunner::Burn(_) => Err(Error::msg(
                "Streaming generation is only supported for GGUF and SafeTensors (Candle) local models",
            )),
            #[cfg(feature = "llm-api")]
            ModelRunner::Ollama(_) => Err(Error::msg(
                "Streaming generation is only supported for GGUF and SafeTensors (Candle) local models",
            )),
            #[cfg(feature = "llm-api")]
            ModelRunner::VLlm(_) => Err(Error::msg(
                "Streaming generation is only supported for GGUF and SafeTensors (Candle) local models",
            )),
            #[cfg(feature = "llm-api")]
            ModelRunner::SGLang(_) => Err(Error::msg(
                "Streaming generation is only supported for GGUF and SafeTensors (Candle) local models",
            )),
            #[cfg(feature = "llm-api")]
            ModelRunner::Max(_) => Err(Error::msg(
                "Streaming generation is only supported for GGUF and SafeTensors (Candle) local models",
            )),
            #[cfg(feature = "llm-codex-cli")]
            ModelRunner::CodexCli(_) => Err(Error::msg(
                "Streaming generation is only supported for GGUF and SafeTensors (Candle) local models",
            )),
            #[cfg(feature = "llm-claude-cli")]
            ModelRunner::ClaudeCli(_) => Err(Error::msg(
                "Streaming generation is only supported for GGUF and SafeTensors (Candle) local models",
            )),
            #[cfg(feature = "llm-cursor-cli")]
            ModelRunner::CursorCli(_) => Err(Error::msg(
                "Streaming generation is only supported for GGUF and SafeTensors (Candle) local models",
            )),
        }
    }

    /// Runs inference with the given prompt and model.
    pub async fn execute(
        &mut self,
        prompt: &str,
        model: &mut Box<dyn Model>,
        silent: bool,
    ) -> Result<ModelResponse, Error> {
        match self {
            #[cfg(feature = "local-inference")]
            ModelRunner::GG(ref mut gg) => gg.execute(prompt, model, silent).await,
            #[cfg(feature = "local-inference")]
            ModelRunner::SafeTensors(ref mut st) => st.execute(prompt, model, silent).await,
            #[cfg(feature = "burn-backend")]
            ModelRunner::Burn(ref mut burn) => burn.execute(prompt, model, silent).await,
            #[cfg(feature = "llm-api")]
            ModelRunner::Ollama(ref mut ol) => ol.execute(prompt, model, silent).await,
            #[cfg(feature = "llm-api")]
            ModelRunner::VLlm(ref mut vl) => vl.execute(prompt, model, silent).await,
            #[cfg(feature = "llm-api")]
            ModelRunner::SGLang(ref mut sg) => sg.execute(prompt, model, silent).await,
            #[cfg(feature = "llm-api")]
            ModelRunner::Max(ref mut mx) => mx.execute(prompt, model, silent).await,
            #[cfg(feature = "llm-codex-cli")]
            ModelRunner::CodexCli(ref mut cx) => cx.execute(prompt, model, silent).await,
            #[cfg(feature = "llm-claude-cli")]
            ModelRunner::ClaudeCli(ref mut cl) => cl.execute(prompt, model, silent).await,
            #[cfg(feature = "llm-cursor-cli")]
            ModelRunner::CursorCli(ref mut cu) => cu.execute(prompt, model, silent).await,
            #[cfg(not(feature = "local-inference"))]
            ModelRunner::NoLocalInference(_) => Err(Error::msg("No model backend is configured")),
        }
    }

    /// Runs inference with a messages array (chat/conversation mode).
    pub async fn execute_chat(
        &mut self,
        messages: &[ChatMessage],
        tools: Option<&[serde_json::Value]>,
        model: &mut Box<dyn Model>,
        silent: bool,
    ) -> Result<ModelResponse, Error> {
        self.execute_chat_ex(messages, tools, model, silent, ExecuteChatExtras::default())
            .await
    }

    /// Like [`Self::execute_chat`] with optional per-backend request overrides.
    pub async fn execute_chat_ex(
        &mut self,
        messages: &[ChatMessage],
        tools: Option<&[serde_json::Value]>,
        model: &mut Box<dyn Model>,
        silent: bool,
        _extras: ExecuteChatExtras,
    ) -> Result<ModelResponse, Error> {
        match self {
            #[cfg(feature = "local-inference")]
            ModelRunner::GG(ref mut gg) => gg.execute_chat(messages, tools, model, silent).await,
            #[cfg(feature = "local-inference")]
            ModelRunner::SafeTensors(ref mut st) => {
                st.execute_chat(messages, tools, model, silent).await
            }
            #[cfg(feature = "burn-backend")]
            ModelRunner::Burn(ref mut burn) => {
                burn.execute_chat(messages, tools, model, silent).await
            }
            #[cfg(feature = "llm-api")]
            ModelRunner::Ollama(ref mut ol) => {
                ol.execute_chat_with_extras(messages, tools, model, silent, _extras)
                    .await
            }
            #[cfg(feature = "llm-api")]
            ModelRunner::VLlm(ref mut vl) => {
                vl.execute_chat_with_extras(messages, tools, model, silent, _extras)
                    .await
            }
            #[cfg(feature = "llm-api")]
            ModelRunner::SGLang(ref mut sg) => {
                sg.execute_chat_with_extras(messages, tools, model, silent, _extras)
                    .await
            }
            #[cfg(feature = "llm-api")]
            ModelRunner::Max(ref mut mx) => {
                mx.execute_chat_with_extras(messages, tools, model, silent, _extras)
                    .await
            }
            #[cfg(feature = "llm-codex-cli")]
            ModelRunner::CodexCli(ref mut cx) => {
                cx.execute_chat_with_extras(messages, tools, model, silent, &_extras)
                    .await
            }
            #[cfg(feature = "llm-claude-cli")]
            ModelRunner::ClaudeCli(ref mut cl) => {
                cl.execute_chat_with_extras(messages, tools, model, silent, &_extras)
                    .await
            }
            #[cfg(feature = "llm-cursor-cli")]
            ModelRunner::CursorCli(ref mut cu) => {
                cu.execute_chat_with_extras(messages, tools, model, silent, &_extras)
                    .await
            }
            #[cfg(not(feature = "local-inference"))]
            ModelRunner::NoLocalInference(_) => Err(Error::msg("No model backend is configured")),
        }
    }

    /// Counts tokens in the given content using the model's tokenizer.
    #[cfg(any())]
    pub fn count_tokens(&self, content: &str) -> TokenizerResult<usize> {
        let model = match self {
            #[cfg(feature = "local-inference")]
            ModelRunner::GG(gg) => gg.get_parameters().model_definition.name.to_owned(),
            #[cfg(feature = "local-inference")]
            ModelRunner::SafeTensors(st) => st.get_parameters().model_definition.name.to_owned(),
            #[cfg(feature = "burn-backend")]
            ModelRunner::Burn(burn) => burn.get_parameters().model_definition.name.to_owned(),
            #[cfg(feature = "llm-api")]
            ModelRunner::Ollama(o) => o.get_parameters().model_definition.name.to_owned(),
            #[cfg(feature = "llm-api")]
            ModelRunner::VLlm(vl) => vl.get_parameters().model_definition.name.to_owned(),
            #[cfg(feature = "llm-api")]
            ModelRunner::SGLang(sg) => sg.get_parameters().model_definition.name.to_owned(),
            #[cfg(feature = "llm-api")]
            ModelRunner::Max(mx) => mx.get_parameters().model_definition.name.to_owned(),
            #[cfg(feature = "llm-codex-cli")]
            ModelRunner::CodexCli(cx) => cx.get_parameters().model_definition.name.to_owned(),
            #[cfg(feature = "llm-claude-cli")]
            ModelRunner::ClaudeCli(cl) => cl.get_parameters().model_definition.name.to_owned(),
            #[cfg(feature = "llm-cursor-cli")]
            ModelRunner::CursorCli(cu) => cu.get_parameters().model_definition.name.to_owned(),
            #[cfg(not(feature = "local-inference"))]
            ModelRunner::NoLocalInference(_) => String::new(),
        };

        // Initialize tokenizer.
        let tokenizer = Tokenizer::from_pretrained(model, None)?;

        let encoding = tokenizer.encode(content, false)?;
        Ok(encoding.get_tokens().len())
    }
}
