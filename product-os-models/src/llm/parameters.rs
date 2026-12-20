#[cfg(feature = "llm-cli")]
use super::cli::CliInvocationMode;
use super::model::{ModelDefinition, ModelFormat, ModelLocation};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Number, Value};
use std::collections::HashMap;
use std::path::PathBuf;

/// Structured output mode for provider-enforced response shaping.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum StructuredOutputMode {
    /// Force the provider to return a JSON object, without a schema contract.
    JsonObject,
    /// Force the provider to return JSON conforming to a schema.
    JsonSchema,
}

/// Provider-agnostic structured output request.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StructuredOutputSpec {
    /// Requested structured output mode.
    pub mode: StructuredOutputMode,
    /// Optional schema name for providers that require one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub schema_name: Option<String>,
    /// Optional JSON schema payload.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub schema: Option<Value>,
    /// Whether the provider should reject non-conforming output strictly.
    #[serde(default)]
    pub strict: bool,
}

/// Structured-output capability flags for a backend.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StructuredOutputSupport {
    /// Whether the backend supports generic JSON-object forcing.
    pub json_object: bool,
    /// Whether the backend supports provider-enforced JSON schema output.
    pub json_schema: bool,
}

impl StructuredOutputSupport {
    /// No structured output support.
    pub const fn none() -> Self {
        Self {
            json_object: false,
            json_schema: false,
        }
    }

    /// JSON-object forcing only.
    pub const fn json_only() -> Self {
        Self {
            json_object: true,
            json_schema: false,
        }
    }

    /// Full JSON-object and JSON-schema support.
    pub const fn json_and_schema() -> Self {
        Self {
            json_object: true,
            json_schema: true,
        }
    }

    /// Whether the advertised support covers the requested spec.
    pub fn supports(&self, spec: &StructuredOutputSpec) -> bool {
        match spec.mode {
            StructuredOutputMode::JsonObject => self.json_object,
            StructuredOutputMode::JsonSchema => self.json_schema,
        }
    }
}

/// Structured-output capability lookup by backend format.
pub fn structured_output_support_for_format(format: &ModelFormat) -> StructuredOutputSupport {
    match format {
        ModelFormat::Ollama | ModelFormat::VLlm | ModelFormat::SGLang | ModelFormat::Max => {
            StructuredOutputSupport::json_and_schema()
        }
        #[cfg(feature = "llm-cli")]
        ModelFormat::CodexCli | ModelFormat::ClaudeCli | ModelFormat::CursorCli => {
            StructuredOutputSupport::json_and_schema()
        }
        _ => StructuredOutputSupport::none(),
    }
}

/// Configuration parameters for LLM inference (model path, sampling, generation, etc.).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Parameters {
    /// Local file root path
    pub root_path: Option<PathBuf>,

    /// Used for API requests
    pub root_url: Option<String>,

    /// The model size to use.
    pub model_definition: ModelDefinition,

    /// Location of the model
    #[serde(default = "default_location")]
    pub model_location: ModelLocation,

    /// Model file type
    #[serde(default = "default_format")]
    pub model_format: ModelFormat,

    /// The length of the sample to generate (in tokens).  Use 124768
    #[serde(default = "default_sample_length")]
    pub sample_len: usize,

    /// The tokenizer config in json format.
    pub tokenizer: Option<String>,

    /// Path to `tokenizer.json` when it is not under `root_path` (optional; local loading only).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tokenizer_json_path: Option<std::path::PathBuf>,

    /// The temperature used to generate samples, use 0 for greedy sampling.  Typical 1.0
    #[serde(default = "default_temperature")]
    pub temperature: f64,

    /// Nucleus sampling probability cutoff.
    pub top_p: Option<f64>,

    /// Only sample among the top K samples.
    pub top_k: Option<usize>,

    /// Frequency penalty (-2–2). Sent on HTTP chat APIs when set; Ollama `options.frequency_penalty` when set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frequency_penalty: Option<f64>,

    /// Presence penalty (-2–2). Sent on HTTP chat APIs when set; Ollama `options.presence_penalty` when set (also see `custom_parameters` fallback in Ollama backend).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub presence_penalty: Option<f64>,

    /// When true, remote HTTP chat builders omit `temperature` even if `use_custom_options` is true (so only `top_p` / penalties / etc. are sent and the server default temperature applies).
    #[serde(default)]
    pub omit_temperature_in_chat_request: bool,

    /// The seed to use when generating random samples.  Use 299792458
    #[serde(default = "default_seed")]
    pub seed: u64,

    /// Enable tracing (generates a trace-timestamp.json file).
    #[serde(default = "default_tracing")]
    pub tracing: bool,

    /// Process prompt elements separately.
    #[serde(default = "default_split")]
    pub split_prompt: bool,

    /// Run on CPU rather than GPU even if a GPU is available.
    #[serde(default = "default_use_cpu")]
    pub cpu: bool,

    /// Penalty to be applied for repeating tokens, 1. means no penalty.  Use 1.1
    #[serde(default = "default_repeat_penalty")]
    pub repeat_penalty: f32,

    /// The context size to consider for the repeat penalty.  Use 64
    #[serde(default = "default_repeat_last_n")]
    pub repeat_last_n: usize,

    /// Use Flash Attention for faster inference.
    #[serde(default = "default_flash_attn")]
    pub use_flash_attn: bool,

    /// Display the token for the specified prompt.
    #[serde(default = "default_verbose_prompt")]
    pub verbose_prompt: bool,

    /// Group-Query Attention, use 8 for the 70B version of LLaMAv2.
    pub gqa: Option<usize>,

    /// Use the slower dmmv cuda kernel.
    #[serde(default = "default_force_dmmv")]
    pub force_dmmv: bool,

    /// The initial prompt, use 'interactive' for entering multiple prompts in an interactive way
    /// and 'chat' for an interactive model where history of previous prompts and generated tokens
    /// is preserved.
    pub prompt_type: Option<String>,

    /// Maximum sequence length for the model context.
    #[serde(default = "default_max_seq_len")]
    pub max_seq_len: usize,

    /// Use different dtype than f16
    pub dtype: Option<String>,

    /// Stream a respose
    #[serde(default = "default_stream_response")]
    pub stream_response: bool,

    /// Skip chat template formatting; send raw prompt to the model.
    #[serde(default = "default_raw")]
    pub raw_no_formatting: bool,

    /// Disable the key-value cache.
    #[serde(default = "default_no_kv_cache")]
    pub no_kv_cache: bool,

    /// Response format (e.g., "json") for structured output.
    pub response_format: Option<String>,

    /// Typed structured output request for providers that support JSON mode or schemas.
    pub structured_output: Option<StructuredOutputSpec>,

    /// Include temperature, top_p, max_tokens, etc. in API requests.
    pub use_custom_options: bool,

    /// API endpoint path (e.g., "/v1/completions", "/v1/chat/completions", "/generate")
    pub api_endpoint: Option<String>,

    /// Model name for API-based implementations
    pub api_model_name: Option<String>,

    /// Additional custom parameters not covered by the standard fields.
    pub custom_parameters: HashMap<String, String>,

    /// Optional EOS (end-of-sequence) token id when the tokenizer does not contain the model's EOS string.
    /// Used when the tokenizer vocab (e.g. HuggingFace tokenizer.json) lacks the model's EOS token string
    /// (e.g. `</s>` for Llama/TinyLlama). If set, this id is used for stop detection instead of resolving
    /// from the tokenizer. Common value for Llama/TinyLlama is 2.
    pub eos_token_id: Option<u32>,

    /// Deprecated compatibility setting. Raw provider request bodies are no longer logged.
    #[serde(default)]
    pub verbose_trace_requests: bool,
    /// Deprecated compatibility setting. Raw provider response frames are no longer logged.
    #[serde(default)]
    pub verbose_trace_stream: bool,

    /// Override path to the CLI binary (Codex / Claude / Cursor).
    #[cfg(feature = "llm-cli")]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cli_binary: Option<PathBuf>,

    /// Working directory passed to the CLI subprocess (`--cd` / `--workspace`).
    #[cfg(feature = "llm-cli")]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cli_working_dir: Option<PathBuf>,

    /// Extra CLI flags appended before the prompt.
    #[cfg(feature = "llm-cli")]
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub cli_extra_args: Vec<String>,

    /// Extra environment variables for the CLI subprocess.
    #[cfg(feature = "llm-cli")]
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub cli_env: HashMap<String, String>,

    /// Resume an existing CLI session/thread when supported.
    #[cfg(feature = "llm-cli")]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cli_session_id: Option<String>,

    /// Inference-only (chat completion) vs full agent delegation.
    #[cfg(feature = "llm-cli")]
    #[serde(default)]
    pub cli_mode: CliInvocationMode,

    /// Subprocess timeout in seconds (0 = no timeout).
    #[cfg(feature = "llm-cli")]
    #[serde(default = "default_cli_timeout_secs")]
    pub cli_timeout_secs: u64,

    /// Maximum seconds to wait for the first CLI JSONL event (0 = use only total timeout).
    #[cfg(feature = "llm-cli")]
    #[serde(default)]
    pub cli_first_response_timeout_secs: u64,

    /// Reasoning effort for CLI backends (Codex `-c model_reasoning_effort`, Claude `--effort`).
    #[cfg(feature = "llm-cli")]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_effort: Option<crate::llm::cli::ReasoningEffort>,

    /// Codex reasoning summary verbosity (`-c model_reasoning_summary`).
    #[cfg(feature = "llm-cli")]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_summary: Option<crate::llm::cli::ReasoningSummary>,

    /// Claude `--permission-mode` (e.g. `default`, `bypassPermissions`).
    #[cfg(feature = "llm-cli")]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub permission_mode: Option<String>,

    /// Codex `--sandbox` (e.g. `workspace-write`, `read-only`).
    #[cfg(feature = "llm-cli")]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sandbox: Option<String>,
}

#[cfg(feature = "llm-cli")]
fn default_cli_timeout_secs() -> u64 {
    600
}

impl Parameters {
    /// Create a new `Parameters` with the given model definition and defaults.
    pub fn new(definition: ModelDefinition) -> Self {
        Self {
            model_definition: definition,
            ..Self::default()
        }
    }

    /// Structured-output capability flags for the configured backend format.
    pub fn structured_output_support(&self) -> StructuredOutputSupport {
        structured_output_support_for_format(&self.model_format)
    }

    /// When [`Self::use_custom_options`] is true, append HTTP chat sampling fields for vLLM / SGLang / MAX
    /// chat and completions bodies (`temperature` omitted when [`Self::omit_temperature_in_chat_request`] is true).
    pub fn append_http_chat_sampling_to_body(&self, body: &mut Map<String, Value>) {
        if !self.use_custom_options {
            return;
        }
        if !self.omit_temperature_in_chat_request {
            if let Some(n) = Number::from_f64(self.temperature) {
                body.insert("temperature".to_string(), Value::Number(n));
            }
        }
        body.insert(
            "max_tokens".to_string(),
            Value::Number(Number::from(self.sample_len)),
        );
        if let Some(top_p) = self.top_p.and_then(Number::from_f64) {
            body.insert("top_p".to_string(), Value::Number(top_p));
        }
        if let Some(top_k) = self.top_k {
            body.insert(
                "top_k".to_string(),
                Value::Number(Number::from(top_k as u64)),
            );
        }
        if let Some(n) = self
            .frequency_penalty
            .filter(|x| x.is_finite())
            .and_then(Number::from_f64)
        {
            body.insert("frequency_penalty".to_string(), Value::Number(n));
        }
        if let Some(n) = self
            .presence_penalty
            .filter(|x| x.is_finite())
            .and_then(Number::from_f64)
        {
            body.insert("presence_penalty".to_string(), Value::Number(n));
        }
    }

    /// Ollama `/api/chat` and `/api/generate` **`options`** map. Penalties fall back to string values in
    /// [`Self::custom_parameters`] (`presence_penalty` / `frequency_penalty`) when the typed fields are unset.
    pub fn append_ollama_sampling_options(&self, options: &mut Map<String, Value>) {
        if !self.use_custom_options {
            return;
        }
        if !self.omit_temperature_in_chat_request {
            if let Some(n) = Number::from_f64(self.temperature) {
                options.insert("temperature".to_string(), Value::Number(n));
            }
        }
        if let Some(top_p) = self.top_p.and_then(Number::from_f64) {
            options.insert("top_p".to_string(), Value::Number(top_p));
        }
        if let Some(top_k) = self.top_k {
            options.insert(
                "top_k".to_string(),
                Value::Number(Number::from(top_k as u64)),
            );
        }
        let presence = self
            .presence_penalty
            .filter(|x| x.is_finite())
            .and_then(Number::from_f64)
            .or_else(|| {
                self.custom_parameters
                    .get("presence_penalty")
                    .and_then(|value| value.parse::<f64>().ok())
                    .filter(|x| x.is_finite())
                    .and_then(Number::from_f64)
            });
        if let Some(n) = presence {
            options.insert("presence_penalty".to_string(), Value::Number(n));
        }
        let frequency = self
            .frequency_penalty
            .filter(|x| x.is_finite())
            .and_then(Number::from_f64)
            .or_else(|| {
                self.custom_parameters
                    .get("frequency_penalty")
                    .and_then(|value| value.parse::<f64>().ok())
                    .filter(|x| x.is_finite())
                    .and_then(Number::from_f64)
            });
        if let Some(n) = frequency {
            options.insert("frequency_penalty".to_string(), Value::Number(n));
        }
    }
}

impl Default for Parameters {
    fn default() -> Self {
        Self {
            root_path: None,
            root_url: None,
            model_definition: ModelDefinition::default(),
            model_location: default_location(),
            model_format: default_format(),
            sample_len: default_sample_length(),
            tokenizer: None,
            tokenizer_json_path: None,
            temperature: default_temperature(),
            top_p: None,
            top_k: None,
            frequency_penalty: None,
            presence_penalty: None,
            omit_temperature_in_chat_request: false,
            seed: default_seed(),
            tracing: default_tracing(),
            split_prompt: default_split(),
            cpu: default_use_cpu(),
            repeat_penalty: default_repeat_penalty(),
            repeat_last_n: default_repeat_last_n(),
            use_flash_attn: default_flash_attn(),
            verbose_prompt: default_verbose_prompt(),
            gqa: None,
            force_dmmv: default_force_dmmv(),
            prompt_type: None,
            max_seq_len: default_max_seq_len(),
            dtype: None,
            stream_response: default_stream_response(),
            raw_no_formatting: default_raw(),
            no_kv_cache: default_no_kv_cache(),
            response_format: None,
            structured_output: None,
            use_custom_options: default_use_custom_options(),
            api_endpoint: None,
            api_model_name: None,
            custom_parameters: Default::default(),
            eos_token_id: None,
            verbose_trace_requests: false,
            verbose_trace_stream: false,
            #[cfg(feature = "llm-cli")]
            cli_binary: None,
            #[cfg(feature = "llm-cli")]
            cli_working_dir: None,
            #[cfg(feature = "llm-cli")]
            cli_extra_args: Vec::new(),
            #[cfg(feature = "llm-cli")]
            cli_env: HashMap::new(),
            #[cfg(feature = "llm-cli")]
            cli_session_id: None,
            #[cfg(feature = "llm-cli")]
            cli_mode: CliInvocationMode::default(),
            #[cfg(feature = "llm-cli")]
            cli_timeout_secs: default_cli_timeout_secs(),
            #[cfg(feature = "llm-cli")]
            cli_first_response_timeout_secs: 0,
            #[cfg(feature = "llm-cli")]
            reasoning_effort: None,
            #[cfg(feature = "llm-cli")]
            reasoning_summary: None,
            #[cfg(feature = "llm-cli")]
            permission_mode: None,
            #[cfg(feature = "llm-cli")]
            sandbox: None,
        }
    }
}

fn default_location() -> ModelLocation {
    ModelLocation::Local
}

fn default_format() -> ModelFormat {
    ModelFormat::GGUF
}

fn default_temperature() -> f64 {
    0.8
}

fn default_seed() -> u64 {
    299_792_458
}

fn default_tracing() -> bool {
    false
}

fn default_split() -> bool {
    false
}

fn default_use_cpu() -> bool {
    false
}

fn default_repeat_penalty() -> f32 {
    1.1
}

fn default_repeat_last_n() -> usize {
    64
}

fn default_flash_attn() -> bool {
    false
}

fn default_sample_length() -> usize {
    124_768
}

fn default_force_dmmv() -> bool {
    false
}

fn default_verbose_prompt() -> bool {
    false
}

fn default_max_seq_len() -> usize {
    4096
}

fn default_no_kv_cache() -> bool {
    true
}

fn default_stream_response() -> bool {
    true
}

fn default_raw() -> bool {
    false
}

fn default_use_custom_options() -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::llm::model::{ModelDefinition, ModelFormat, ModelLocation};

    #[test]
    fn test_default_parameters() {
        let params = Parameters::default();

        assert_eq!(params.root_path, None);
        assert_eq!(params.root_url, None);
        assert_eq!(params.model_location, ModelLocation::Local);
        assert_eq!(params.model_format, ModelFormat::GGUF);
        assert_eq!(params.sample_len, 124768);
        assert_eq!(params.tokenizer, None);
        assert_eq!(params.tokenizer_json_path, None);
        assert_eq!(params.temperature, 0.8);
        assert_eq!(params.top_p, None);
        assert_eq!(params.top_k, None);
        assert_eq!(params.frequency_penalty, None);
        assert_eq!(params.presence_penalty, None);
        assert!(!params.omit_temperature_in_chat_request);
        assert_eq!(params.seed, 299792458);
        assert!(!params.tracing);
        assert!(!params.split_prompt);
        assert!(!params.cpu);
        assert_eq!(params.repeat_penalty, 1.1);
        assert_eq!(params.repeat_last_n, 64);
        assert!(!params.use_flash_attn);
        assert!(!params.verbose_prompt);
        assert_eq!(params.gqa, None);
        assert!(!params.force_dmmv);
        assert_eq!(params.prompt_type, None);
        assert_eq!(params.max_seq_len, 4096);
        assert_eq!(params.dtype, None);
        assert!(params.stream_response);
        assert!(!params.raw_no_formatting);
        assert!(params.no_kv_cache);
        assert_eq!(params.response_format, None);
        assert_eq!(params.structured_output, None);
        assert!(!params.use_custom_options);
        assert_eq!(params.api_endpoint, None);
        assert_eq!(params.api_model_name, None);
        assert!(params.custom_parameters.is_empty());
    }

    #[test]
    fn test_parameters_new_with_model_definition() {
        let definition = ModelDefinition {
            name: "test-model".to_string(),
            base_repo: Some("test/base".to_string()),
            model_repo: "test/repo".to_string(),
            revision: Some("v1.0".to_string()),
            gg_filename: "model.gguf".to_string(),
            kind: "test".to_string(),
            external_model_name: "test-external".to_string(),
        };

        let params = Parameters::new(definition.clone());

        assert_eq!(params.model_definition.name, "test-model");
        assert_eq!(params.model_definition.model_repo, "test/repo");
        assert_eq!(params.model_definition.external_model_name, "test-external");

        // Verify defaults are still set
        assert_eq!(params.temperature, 0.8);
        assert_eq!(params.seed, 299792458);
    }

    #[test]
    fn test_parameters_serialization() {
        let definition = ModelDefinition {
            name: "test".to_string(),
            base_repo: None,
            model_repo: "repo".to_string(),
            revision: None,
            gg_filename: "file.gguf".to_string(),
            kind: "kind".to_string(),
            external_model_name: "external".to_string(),
        };

        let mut params = Parameters::new(definition);
        params.temperature = 1.0;
        params.sample_len = 1000;
        params.stream_response = false;

        // Serialize to JSON
        let json = serde_json::to_string(&params).unwrap();

        // Deserialize back
        let deserialized: Parameters = serde_json::from_str(&json).unwrap();

        assert_eq!(deserialized.temperature, 1.0);
        assert_eq!(deserialized.sample_len, 1000);
        assert!(!deserialized.stream_response);
        assert_eq!(deserialized.model_definition.name, "test");
    }

    #[test]
    fn test_structured_output_support_for_remote_backends() {
        assert_eq!(
            structured_output_support_for_format(&ModelFormat::Ollama),
            StructuredOutputSupport::json_and_schema()
        );
        assert_eq!(
            structured_output_support_for_format(&ModelFormat::VLlm),
            StructuredOutputSupport::json_and_schema()
        );
    }

    #[test]
    fn test_default_functions() {
        assert_eq!(default_location(), ModelLocation::Local);
        assert_eq!(default_format(), ModelFormat::GGUF);
        assert_eq!(default_temperature(), 0.8);
        assert_eq!(default_seed(), 299792458);
        assert!(!default_tracing());
        assert!(!default_split());
        assert!(!default_use_cpu());
        assert_eq!(default_repeat_penalty(), 1.1);
        assert_eq!(default_repeat_last_n(), 64);
        assert!(!default_flash_attn());
        assert_eq!(default_sample_length(), 124768);
        assert!(!default_force_dmmv());
        assert!(!default_verbose_prompt());
        assert_eq!(default_max_seq_len(), 4096);
        assert!(default_no_kv_cache());
        assert!(default_stream_response());
        assert!(!default_raw());
        assert!(!default_use_custom_options());
    }

    #[test]
    fn test_parameters_with_custom_values() {
        let definition = ModelDefinition::default();
        let mut params = Parameters::new(definition);

        params.temperature = 0.5;
        params.top_p = Some(0.9);
        params.top_k = Some(50);
        params.use_custom_options = true;
        params.response_format = Some("json".to_string());
        params.api_endpoint = Some("/v1/chat/completions".to_string());
        params.api_model_name = Some("custom-model".to_string());

        assert_eq!(params.temperature, 0.5);
        assert_eq!(params.top_p, Some(0.9));
        assert_eq!(params.top_k, Some(50));
        assert!(params.use_custom_options);
        assert_eq!(params.response_format, Some("json".to_string()));
        assert_eq!(
            params.api_endpoint,
            Some("/v1/chat/completions".to_string())
        );
        assert_eq!(params.api_model_name, Some("custom-model".to_string()));
    }
}
