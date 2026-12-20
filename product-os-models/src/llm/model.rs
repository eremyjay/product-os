#[cfg(feature = "local-inference")]
use candle_core::{Error, Tensor};
use serde::{Deserialize, Serialize};
use serde_json::Value as JsonValue;

use super::model_response::ModelResponse;
use super::ModelError;

/// Core trait for model implementations that handle tensor operations.
///
/// This trait defines the interface for models that perform forward passes
/// through neural networks, handling input formatting and token generation.
///
/// # Required Methods
///
/// - `forward`: Performs a forward pass through the model
///
/// # Optional Methods
///
/// - `format_input`: Formats input according to model-specific templates
/// - `end_of_string_token`: Returns the EOS token string
/// - `end_of_string_token_ids`: Returns EOS token IDs
/// - `use_kv_cache`: Indicates whether to use key-value caching
pub trait Model: Send + Sync {
    /// Performs a forward pass through the model.
    ///
    /// # Arguments
    ///
    /// * `xs` - Input tensor containing token IDs
    /// * `index_pos` - Current position in the sequence
    /// * `attn_mask` - Optional attention mask tensor
    ///
    /// # Returns
    ///
    /// Output tensor containing logits for next token prediction
    #[cfg(feature = "local-inference")]
    fn forward(
        &mut self,
        xs: &Tensor,
        index_pos: usize,
        attn_mask: Option<&Tensor>,
    ) -> Result<Tensor, Error>;

    /// Formats input text according to the model's expected format.
    ///
    /// Different models may require specific input templates (e.g., chat templates).
    /// The default implementation returns an empty string.
    fn format_input(&self, _prompt: &str) -> String {
        String::default()
    }

    /// Returns the end-of-string token as a string.
    ///
    /// The default implementation returns an empty string.
    fn end_of_string_token(&self) -> String {
        String::default()
    }

    /// Returns the end-of-string token ID(s).
    ///
    /// Some models may have multiple EOS tokens. The default returns an empty vector.
    fn end_of_string_token_ids(&self) -> Vec<u32> {
        vec![]
    }

    /// Indicates whether this model uses key-value caching for generation.
    ///
    /// KV caching can significantly speed up autoregressive generation.
    /// The default is `false`.
    fn use_kv_cache(&self) -> bool {
        false
    }
}

/// No-op model for API-based backends that don't require local inference.
///
/// API backends (Ollama, vLLM, SGLang, MAX) perform inference remotely and
/// ignore the `model` parameter in `ModelRunner::execute`. This struct
/// satisfies the `Model` trait so callers don't need to import `candle-core`
/// directly just to construct a placeholder.
///
/// # Examples
///
/// ```rust,ignore
/// use product_os_models::model::NoopModel;
/// use product_os_models::model_runner::ModelRunner;
/// use product_os_models::backends::ollama::Ollama;
///
/// let mut model: Box<dyn Model> = Box::new(NoopModel);
/// let mut runner = ModelRunner::Ollama(Ollama::new(params));
/// let response = runner.execute("prompt", &mut model, true).await?;
/// ```
pub struct NoopModel;

/// One native function tool call from the model (`tool_calls[]` item, flattened).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolCall {
    /// `tool_calls[].id` from the API.
    pub id: String,
    /// Function name (`tool_calls[].function.name`).
    pub name: String,
    /// JSON argument string (`tool_calls[].function.arguments`).
    pub arguments: String,
}

impl ToolCall {
    /// Parse `arguments` as JSON, or return empty object on failure.
    pub fn arguments_value(&self) -> JsonValue {
        serde_json::from_str(&self.arguments).unwrap_or(JsonValue::Object(Default::default()))
    }
}

impl Model for NoopModel {
    #[cfg(feature = "local-inference")]
    fn forward(
        &mut self,
        _xs: &Tensor,
        _index_pos: usize,
        _attn_mask: Option<&Tensor>,
    ) -> Result<Tensor, Error> {
        Err(Error::msg(
            "NoopModel does not support local inference; use an API backend",
        ))
    }
}

/// A single message in a chat conversation.
///
/// Used by [`ModelImplementation::execute_chat`] for backends that support
/// message-based APIs (Ollama `/api/chat`, HTTP `/v1/chat/completions`, etc.).
/// For vision models, user messages may include base64-encoded images.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChatMessage {
    /// Role of the message author: `"system"`, `"user"`, `"assistant"`, or `"tool"`
    pub role: String,
    /// The message content
    pub content: String,
    /// Optional participant name for providers that support named messages.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Optional tool/function name for tool-role messages.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_name: Option<String>,
    /// Optional base64-encoded images for vision models (e.g. Ollama "images" array).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub images: Option<Vec<String>>,
    /// Safe metadata for user-supplied images, parallel to `images` when present.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image_metadata: Option<Vec<ChatImageMetadata>>,
    /// `tool_call_id` on `role: "tool"` messages (native tool results).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_call_id: Option<String>,
    /// `tool_calls` on `role: "assistant"` messages (replay after native tool turns).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_calls: Option<Vec<ToolCall>>,
}

/// Non-content metadata retained with a user-supplied image in the transcript.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChatImageMetadata {
    /// Validated image media type.
    pub media_type: String,
    /// Decoded image byte length.
    pub byte_length: usize,
    /// Validated intrinsic image width in pixels.
    pub width: u32,
    /// Validated intrinsic image height in pixels.
    pub height: u32,
}

impl ChatMessage {
    /// Create a system message.
    pub fn system(content: impl Into<String>) -> Self {
        Self {
            role: "system".to_string(),
            content: content.into(),
            name: None,
            tool_name: None,
            images: None,
            image_metadata: None,
            tool_call_id: None,
            tool_calls: None,
        }
    }
    /// Create a user message.
    pub fn user(content: impl Into<String>) -> Self {
        Self {
            role: "user".to_string(),
            content: content.into(),
            name: None,
            tool_name: None,
            images: None,
            image_metadata: None,
            tool_call_id: None,
            tool_calls: None,
        }
    }
    /// Create a user message with images (for vision models). Images are base64-encoded strings.
    pub fn user_with_images(content: impl Into<String>, images: Vec<String>) -> Self {
        Self {
            role: "user".to_string(),
            content: content.into(),
            name: None,
            tool_name: None,
            images: Some(images),
            image_metadata: None,
            tool_call_id: None,
            tool_calls: None,
        }
    }
    /// Create a user message with image data and validated attachment metadata.
    pub fn user_with_image_metadata(
        content: impl Into<String>,
        images: Vec<String>,
        metadata: Vec<ChatImageMetadata>,
    ) -> Self {
        Self {
            role: "user".to_string(),
            content: content.into(),
            name: None,
            tool_name: None,
            images: Some(images),
            image_metadata: Some(metadata),
            tool_call_id: None,
            tool_calls: None,
        }
    }
    /// Create an assistant message.
    pub fn assistant(content: impl Into<String>) -> Self {
        Self {
            role: "assistant".to_string(),
            content: content.into(),
            name: None,
            tool_name: None,
            images: None,
            image_metadata: None,
            tool_call_id: None,
            tool_calls: None,
        }
    }
    /// Assistant message after a native tool-calling turn (for API replay).
    pub fn assistant_with_tool_calls(
        content: impl Into<String>,
        tool_calls: Vec<ToolCall>,
    ) -> Self {
        Self {
            role: "assistant".to_string(),
            content: content.into(),
            name: None,
            tool_name: None,
            images: None,
            image_metadata: None,
            tool_call_id: None,
            tool_calls: Some(tool_calls),
        }
    }
    /// Create a tool message (fenced-protocol style; no `tool_call_id`).
    pub fn tool(content: impl Into<String>, tool_name: impl Into<String>) -> Self {
        Self {
            role: "tool".to_string(),
            content: content.into(),
            name: None,
            tool_name: Some(tool_name.into()),
            images: None,
            image_metadata: None,
            tool_call_id: None,
            tool_calls: None,
        }
    }
    /// Tool result for native HTTP tool calling (Ollama and typical HTTP chat APIs).
    pub fn tool_with_call_id(
        content: impl Into<String>,
        tool_call_id: impl Into<String>,
        tool_name: impl Into<String>,
    ) -> Self {
        Self {
            role: "tool".to_string(),
            content: content.into(),
            name: None,
            tool_name: Some(tool_name.into()),
            images: None,
            image_metadata: None,
            tool_call_id: Some(tool_call_id.into()),
            tool_calls: None,
        }
    }
}

/// Trait for backend implementations that handle model execution.
///
/// This trait is implemented by backends (Ollama, vLLM, etc.) and local
/// model runners to provide a unified interface for model execution.
pub trait ModelImplementation {
    /// Executes inference on the given input and returns the model's response.
    ///
    /// # Arguments
    ///
    /// * `prompt` - The input text to process
    /// * `model` - Reference to the model (may be unused for API backends)
    /// * `silent` - Whether to suppress output logging
    ///
    /// # Returns
    ///
    /// A `ModelResponse` containing the generated text or stream
    fn execute(
        &mut self,
        prompt: &str,
        model: &mut Box<dyn Model>,
        silent: bool,
    ) -> impl std::future::Future<Output = Result<ModelResponse, ModelError>>;

    /// Executes inference using a messages array (chat/conversation mode).
    ///
    /// Backends that support native chat APIs (Ollama `/api/chat`, HTTP
    /// `/v1/chat/completions`, etc.) should override this for efficient conversation
    /// handling. The default implementation concatenates messages into a single
    /// prompt string and delegates to [`execute`].
    fn execute_chat(
        &mut self,
        messages: &[ChatMessage],
        tools: Option<&[JsonValue]>,
        model: &mut Box<dyn Model>,
        silent: bool,
    ) -> impl std::future::Future<Output = Result<ModelResponse, ModelError>>;
}

/// Concatenates chat messages into a single prompt string.
///
/// Useful as a fallback for backends that only support prompt-based APIs.
pub fn chat_messages_to_prompt(messages: &[ChatMessage]) -> String {
    messages
        .iter()
        .map(|m| format!("{}: {}", m.role, m.content))
        .collect::<Vec<_>>()
        .join("\n")
}

/// Specifies whether a model is stored locally or accessed remotely.
///
/// # Variants
///
/// * `Local` - Model files are stored on the local filesystem
/// * `Remote` - Model is accessed via Hugging Face Hub or similar service
#[derive(Clone, Debug, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ModelLocation {
    /// Model files are stored locally
    Local,
    /// Model is accessed remotely (e.g., from Hugging Face Hub)
    Remote,
}

/// Specifies the format and serving method for a model.
///
/// # Variants
///
/// * `GGUF` - Quantized format (most common for local execution)
/// * `GGML` - Legacy quantized format (also includes .bin files)
/// * `SafeTensors` - Full precision format with memory-safe loading
/// * `Burn` - Burn framework with Candle backend (requires `burn-backend` feature)
/// * `Ollama` - Served via Ollama API
/// * `VLlm` - Served via vLLM HTTP chat API
/// * `SGLang` - Served via SGLang HTTP chat API
/// * `Max` - Served via MAX/Module Max HTTP chat API
#[derive(Clone, Debug, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ModelFormat {
    /// GGUF quantized format
    GGUF,
    /// GGML/legacy format (also .bin files)
    GGML,
    /// SafeTensors format
    SafeTensors,
    /// Burn framework with Candle backend
    Burn,
    /// Ollama API backend
    Ollama,
    /// vLLM HTTP chat API
    VLlm,
    /// SGLang HTTP chat API
    SGLang,
    /// MAX/Module Max HTTP chat API
    Max,
    /// OpenAI Codex CLI subprocess (`codex exec --json`)
    #[cfg(feature = "llm-cli")]
    CodexCli,
    /// Anthropic Claude Code CLI subprocess
    #[cfg(feature = "llm-cli")]
    ClaudeCli,
    /// Cursor agent CLI subprocess
    #[cfg(feature = "llm-cli")]
    CursorCli,
}

/// Complete definition of a model including its location, format, and metadata.
///
/// This struct contains all information needed to load and configure a model,
/// whether it's stored locally or accessed via an API.
///
/// # Examples
///
/// ```rust
/// use product_os_models::model::ModelDefinition;
///
/// let definition = ModelDefinition {
///     name: "my-llama-model".to_string(),
///     base_repo: Some("meta-llama/Llama-2-7b".to_string()),
///     model_repo: "TheBloke/Llama-2-7B-GGUF".to_string(),
///     revision: Some("main".to_string()),
///     gg_filename: "llama-2-7b.Q4_K_M.gguf".to_string(),
///     kind: "llama".to_string(),
///     external_model_name: "llama2:7b".to_string(),
/// };
/// ```
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelDefinition {
    /// User-friendly name for the model
    pub name: String,

    /// Optional base repository (typically for tokenizer)
    pub base_repo: Option<String>,

    /// Model repository (Hugging Face format: "user/repo")
    pub model_repo: String,

    /// Git revision/branch (defaults to "main")
    pub revision: Option<String>,

    /// Filename for GGUF/GGML models
    pub gg_filename: String,

    /// Model kind/architecture (e.g., "llama", "qwen", "phi")
    pub kind: String,

    /// External name used by API backends (Ollama, vLLM, SGLang, MAX)
    pub external_model_name: String,
}

impl ModelDefinition {
    /// Returns the model's name.
    ///
    /// # Examples
    ///
    /// ```rust
    /// use product_os_models::model::ModelDefinition;
    ///
    /// let def = ModelDefinition {
    ///     name: "my-model".to_string(),
    ///     ..Default::default()
    /// };
    ///
    /// assert_eq!(def.name(), "my-model");
    /// ```
    pub fn name(&self) -> &str {
        self.name.as_str()
    }

    /// Returns the Hugging Face repository name for the tokenizer.
    ///
    /// If `base_repo` is set, returns that; otherwise falls back to `model_repo`.
    /// This is useful when the tokenizer is in a different repository than the model weights.
    ///
    /// # Examples
    ///
    /// ```rust
    /// use product_os_models::model::ModelDefinition;
    ///
    /// let def = ModelDefinition {
    ///     base_repo: Some("original/tokenizer".to_string()),
    ///     model_repo: "quantized/model".to_string(),
    ///     ..Default::default()
    /// };
    ///
    /// assert_eq!(def.tokenizer_hf_repo_name(), "original/tokenizer");
    /// ```
    pub fn tokenizer_hf_repo_name(&self) -> &str {
        match self.base_repo {
            Some(ref base_name) => base_name.as_str(),
            None => &self.model_repo,
        }
    }

    /// Returns the Hugging Face repository name for the model weights.
    ///
    /// # Examples
    ///
    /// ```rust
    /// use product_os_models::model::ModelDefinition;
    ///
    /// let def = ModelDefinition {
    ///     model_repo: "user/model-repo".to_string(),
    ///     ..Default::default()
    /// };
    ///
    /// assert_eq!(def.model_hf_repo_name(), "user/model-repo");
    /// ```
    pub fn model_hf_repo_name(&self) -> &str {
        self.model_repo.as_str()
    }

    /// Returns the git revision for the model repository.
    ///
    /// Defaults to "main" if no revision is specified.
    ///
    /// # Examples
    ///
    /// ```rust
    /// use product_os_models::model::ModelDefinition;
    ///
    /// let def = ModelDefinition {
    ///     revision: Some("v1.0".to_string()),
    ///     ..Default::default()
    /// };
    ///
    /// assert_eq!(def.model_hf_revision(), "v1.0");
    /// ```
    pub fn model_hf_revision(&self) -> &str {
        match self.revision {
            Some(ref revision) => revision.as_str(),
            None => "main",
        }
    }

    /// Returns the filename for GGUF/GGML format models.
    ///
    /// # Examples
    ///
    /// ```rust
    /// use product_os_models::model::ModelDefinition;
    ///
    /// let def = ModelDefinition {
    ///     gg_filename: "model-q4.gguf".to_string(),
    ///     ..Default::default()
    /// };
    ///
    /// assert_eq!(def.model_gg_name(), "model-q4.gguf");
    /// ```
    pub fn model_gg_name(&self) -> &str {
        self.gg_filename.as_str()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_model_definition_default() {
        let def = ModelDefinition::default();

        assert_eq!(def.name, "");
        assert_eq!(def.base_repo, None);
        assert_eq!(def.model_repo, "");
        assert_eq!(def.revision, None);
        assert_eq!(def.gg_filename, "");
        assert_eq!(def.kind, "");
        assert_eq!(def.external_model_name, "");
    }

    #[test]
    fn test_model_definition_name() {
        let def = ModelDefinition {
            name: "test-model".to_string(),
            base_repo: None,
            model_repo: "repo".to_string(),
            revision: None,
            gg_filename: "file.gguf".to_string(),
            kind: "llama".to_string(),
            external_model_name: "llama3".to_string(),
        };

        assert_eq!(def.name(), "test-model");
    }

    #[test]
    fn test_tokenizer_hf_repo_name_with_base() {
        let def = ModelDefinition {
            name: "test".to_string(),
            base_repo: Some("base/repo".to_string()),
            model_repo: "model/repo".to_string(),
            revision: None,
            gg_filename: "file.gguf".to_string(),
            kind: "llama".to_string(),
            external_model_name: "llama3".to_string(),
        };

        assert_eq!(def.tokenizer_hf_repo_name(), "base/repo");
    }

    #[test]
    fn test_tokenizer_hf_repo_name_without_base() {
        let def = ModelDefinition {
            name: "test".to_string(),
            base_repo: None,
            model_repo: "model/repo".to_string(),
            revision: None,
            gg_filename: "file.gguf".to_string(),
            kind: "llama".to_string(),
            external_model_name: "llama3".to_string(),
        };

        assert_eq!(def.tokenizer_hf_repo_name(), "model/repo");
    }

    #[test]
    fn test_model_hf_repo_name() {
        let def = ModelDefinition {
            name: "test".to_string(),
            base_repo: Some("base/repo".to_string()),
            model_repo: "model/repo".to_string(),
            revision: None,
            gg_filename: "file.gguf".to_string(),
            kind: "llama".to_string(),
            external_model_name: "llama3".to_string(),
        };

        assert_eq!(def.model_hf_repo_name(), "model/repo");
    }

    #[test]
    fn test_model_hf_revision_with_revision() {
        let def = ModelDefinition {
            name: "test".to_string(),
            base_repo: None,
            model_repo: "model/repo".to_string(),
            revision: Some("v1.0.0".to_string()),
            gg_filename: "file.gguf".to_string(),
            kind: "llama".to_string(),
            external_model_name: "llama3".to_string(),
        };

        assert_eq!(def.model_hf_revision(), "v1.0.0");
    }

    #[test]
    fn test_model_hf_revision_default() {
        let def = ModelDefinition {
            name: "test".to_string(),
            base_repo: None,
            model_repo: "model/repo".to_string(),
            revision: None,
            gg_filename: "file.gguf".to_string(),
            kind: "llama".to_string(),
            external_model_name: "llama3".to_string(),
        };

        assert_eq!(def.model_hf_revision(), "main");
    }

    #[test]
    fn test_model_gg_name() {
        let def = ModelDefinition {
            name: "test".to_string(),
            base_repo: None,
            model_repo: "model/repo".to_string(),
            revision: None,
            gg_filename: "my-model.gguf".to_string(),
            kind: "llama".to_string(),
            external_model_name: "llama3".to_string(),
        };

        assert_eq!(def.model_gg_name(), "my-model.gguf");
    }

    #[test]
    fn test_model_location_enum() {
        assert_eq!(ModelLocation::Local, ModelLocation::Local);
        assert_eq!(ModelLocation::Remote, ModelLocation::Remote);
        assert_ne!(ModelLocation::Local, ModelLocation::Remote);
    }

    #[test]
    fn test_model_format_enum() {
        assert_eq!(ModelFormat::GGUF, ModelFormat::GGUF);
        assert_eq!(ModelFormat::GGML, ModelFormat::GGML);
        assert_eq!(ModelFormat::SafeTensors, ModelFormat::SafeTensors);
        assert_eq!(ModelFormat::Burn, ModelFormat::Burn);
        assert_eq!(ModelFormat::Ollama, ModelFormat::Ollama);
        assert_eq!(ModelFormat::VLlm, ModelFormat::VLlm);
        assert_eq!(ModelFormat::SGLang, ModelFormat::SGLang);
        assert_eq!(ModelFormat::Max, ModelFormat::Max);
    }

    #[test]
    fn test_model_location_serialization() {
        let local = ModelLocation::Local;
        let json = serde_json::to_string(&local).unwrap();
        let deserialized: ModelLocation = serde_json::from_str(&json).unwrap();
        assert_eq!(local, deserialized);

        let remote = ModelLocation::Remote;
        let json = serde_json::to_string(&remote).unwrap();
        let deserialized: ModelLocation = serde_json::from_str(&json).unwrap();
        assert_eq!(remote, deserialized);
    }

    #[test]
    fn test_model_format_serialization() {
        let formats = vec![
            ModelFormat::GGUF,
            ModelFormat::GGML,
            ModelFormat::SafeTensors,
            ModelFormat::Burn,
            ModelFormat::Ollama,
            ModelFormat::VLlm,
            ModelFormat::SGLang,
            ModelFormat::Max,
        ];

        for format in formats {
            let json = serde_json::to_string(&format).unwrap();
            let deserialized: ModelFormat = serde_json::from_str(&json).unwrap();
            assert_eq!(format, deserialized);
        }
    }

    #[test]
    fn test_model_definition_serialization() {
        let def = ModelDefinition {
            name: "test-model".to_string(),
            base_repo: Some("base/repo".to_string()),
            model_repo: "model/repo".to_string(),
            revision: Some("v1.0".to_string()),
            gg_filename: "model.gguf".to_string(),
            kind: "llama".to_string(),
            external_model_name: "gpt-4".to_string(),
        };

        let json = serde_json::to_string(&def).unwrap();
        let deserialized: ModelDefinition = serde_json::from_str(&json).unwrap();

        assert_eq!(def.name, deserialized.name);
        assert_eq!(def.base_repo, deserialized.base_repo);
        assert_eq!(def.model_repo, deserialized.model_repo);
        assert_eq!(def.revision, deserialized.revision);
        assert_eq!(def.gg_filename, deserialized.gg_filename);
        assert_eq!(def.kind, deserialized.kind);
        assert_eq!(def.external_model_name, deserialized.external_model_name);
    }

    #[test]
    #[cfg(feature = "local-inference")]
    fn test_noop_model_forward_returns_error() {
        use candle_core::Device;
        let mut model = NoopModel;
        let xs = Tensor::zeros(&[1, 1], candle_core::DType::F32, &Device::Cpu).unwrap();
        let result = model.forward(&xs, 0, None);
        assert!(result.is_err());
    }

    #[test]
    fn test_noop_model_default_methods() {
        let model = NoopModel;
        assert_eq!(model.format_input("test"), "");
        assert_eq!(model.end_of_string_token(), "");
        assert!(model.end_of_string_token_ids().is_empty());
        assert!(!model.use_kv_cache());
    }

    #[test]
    fn test_chat_message_constructors() {
        let sys = ChatMessage::system("You are helpful");
        assert_eq!(sys.role, "system");
        assert_eq!(sys.content, "You are helpful");

        let user = ChatMessage::user("Hello");
        assert_eq!(user.role, "user");

        let asst = ChatMessage::assistant("Hi there");
        assert_eq!(asst.role, "assistant");
    }

    #[test]
    fn test_chat_message_serialization() {
        let msg = ChatMessage::user("test message");
        let json = serde_json::to_string(&msg).unwrap();
        let deserialized: ChatMessage = serde_json::from_str(&json).unwrap();
        assert_eq!(msg.role, deserialized.role);
        assert_eq!(msg.content, deserialized.content);
    }
}
