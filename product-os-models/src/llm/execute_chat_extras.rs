//! Per-request options for remote chat HTTP calls.

#[cfg(feature = "llm-api")]
use product_os_request::{BodyBytes, ProductOSRequest};
#[cfg(feature = "llm-api")]
use serde_json::Value;

#[cfg(feature = "llm-cli")]
use super::cli::{ReasoningEffort, ReasoningSummary};
use super::parameters::StructuredOutputSpec;
#[cfg(feature = "llm-api")]
use super::parameters::{Parameters, StructuredOutputMode};

/// Optional per-request overrides for [`crate::llm::model_runner::ModelRunner::execute_chat_ex`].
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ExecuteChatExtras {
    /// When `Some`, Ollama `/api/chat` JSON gets top-level `think` after other fields (overrides
    /// `custom_parameters` for this request only). Ignored by non-Ollama backends.
    pub ollama_think: Option<bool>,
    /// When `Some`, overrides `Parameters::structured_output` and legacy `response_format` for
    /// this request only (all API backends that support it).
    pub structured_output: Option<StructuredOutputSpec>,
    /// When `Some`, sets Ollama `options.num_predict` for this request (caps total output tokens
    /// — covers reasoning + final response since Ollama does not distinguish). Used as a
    /// runaway guard: if the model loops or spirals, it terminates at this cap rather than
    /// running until the stream limit. Ignored by non-Ollama backends.
    pub num_predict: Option<u32>,
    /// When `Some`, sets Ollama `options.num_ctx` for this request. This keeps the server's
    /// allocated context aligned with the context window selected by the host. Ignored by
    /// non-Ollama backends.
    pub ollama_num_ctx: Option<u32>,
    /// Per-request reasoning effort override for CLI backends (Codex / Claude).
    #[cfg(feature = "llm-cli")]
    pub reasoning_effort: Option<ReasoningEffort>,
    /// Per-request Codex reasoning summary override.
    #[cfg(feature = "llm-cli")]
    pub reasoning_summary: Option<ReasoningSummary>,
    /// Extra transport headers to attach to HTTP/CLI requests when supported.
    pub transport_headers: Vec<(String, String)>,
}

/// Ollama `format` for chat/generate, merging [`Parameters`] with per-request [`ExecuteChatExtras`]
/// (extras take precedence over shared parameters when both are set).
#[cfg(feature = "llm-api")]
pub fn merged_ollama_format_value(
    params: &Parameters,
    extras: &ExecuteChatExtras,
) -> Option<Value> {
    if let Some(spec) = extras
        .structured_output
        .as_ref()
        .or(params.structured_output.as_ref())
    {
        return match spec.mode {
            StructuredOutputMode::JsonObject => Some(Value::String("json".to_string())),
            StructuredOutputMode::JsonSchema => spec.schema.clone(),
        };
    }
    params
        .response_format
        .as_ref()
        .map(|format| Value::String(format.to_owned()))
}

/// HTTP chat `response_format` for vLLM / SGLang / MAX (extras override parameters).
#[cfg(feature = "llm-api")]
pub fn merged_http_chat_response_format_value(
    params: &Parameters,
    extras: &ExecuteChatExtras,
) -> Option<Value> {
    if let Some(spec) = extras
        .structured_output
        .as_ref()
        .or(params.structured_output.as_ref())
    {
        return match spec.mode {
            StructuredOutputMode::JsonObject => Some(serde_json::json!({
                "type": "json_object"
            })),
            StructuredOutputMode::JsonSchema => {
                let schema = spec.schema.clone()?;
                Some(serde_json::json!({
                    "type": "json_schema",
                    "json_schema": {
                        "name": spec.schema_name.clone().unwrap_or_else(|| "structured_output".to_string()),
                        "strict": spec.strict,
                        "schema": schema
                    }
                }))
            }
        };
    }
    params
        .response_format
        .as_ref()
        .map(|format| Value::String(format.to_owned()))
}

/// Apply per-request transport headers when the backend supports them.
#[cfg(feature = "llm-api")]
pub fn apply_transport_headers(
    request: &mut ProductOSRequest<BodyBytes>,
    extras: &ExecuteChatExtras,
) {
    for (name, value) in &extras.transport_headers {
        request.add_header(name, value, false);
    }
}
