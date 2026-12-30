#[cfg(feature = "llm-cli")]
use super::cli::jsonl_stream::CliStdoutStream;
#[cfg(feature = "llm-cli")]
use super::cli::parsers::{parse_cli_value, CliParseState};
#[cfg(any(feature = "llm-api", feature = "llm-cli"))]
use super::response_events::{self, FrameRead, ResponseDiagnostics};
#[cfg(any(feature = "llm-api", feature = "llm-cli"))]
use super::ModelError as Error;
#[cfg(feature = "llm-api")]
use crate::llm::model_io_log::{log_transport_line, transport_stderr_stream_enabled};
#[cfg(feature = "llm-api")]
use product_os_request::{BodyBytes, BodyExt, ProductOSResponse};
#[cfg(feature = "llm-api")]
use serde_json::Value;
#[cfg(feature = "llm-api")]
use std::collections::BTreeMap;

#[cfg(any(feature = "llm-api", feature = "llm-cli"))]
use super::model::ToolCall;
use super::token_estimator;

/// Token usage statistics reported by the LLM backend.
///
/// Populated from API response metadata when available (Ollama reports
/// `prompt_eval_count`/`eval_count`; many HTTP chat APIs report
/// `prompt_tokens`/`completion_tokens`/`total_tokens`). All fields are
/// optional because not every backend or endpoint reports all stats.
#[derive(Debug, Clone, Default)]
pub struct TokenUsage {
    /// Number of tokens in the prompt (input).
    pub prompt_tokens: Option<usize>,
    /// Number of tokens generated (output / completion).
    pub completion_tokens: Option<usize>,
    /// Total tokens (prompt + completion).
    pub total_tokens: Option<usize>,
}

/// Provider failure recognized while consuming a model response.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModelResponseFailure {
    /// The provider rejected the request because the prompt exceeded its context limit.
    ContextOverflow,
}

/// Retry guidance from a provider response. This class describes the failure;
/// callers still own the retry decision and idempotency boundary.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProviderRetryClass {
    /// Repeating the same request is not expected to help.
    Never,
    /// A later attempt may succeed after a backoff.
    Backoff,
    /// Rebuild the request after reducing its context.
    AfterContextCompaction,
    /// Delivery or failure type is uncertain, so automatic retry is unsafe.
    Unknown,
}

/// Whether the model provider is known to have received a request.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RequestDelivery {
    /// An HTTP response was received, so the request reached a provider.
    Confirmed,
    /// The transport failed before delivery could be established.
    Unknown,
}

/// Stable provider failure classification for runner and UX diagnostics.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProviderFailureClass {
    /// The request exceeds the provider's context window.
    ContextOverflow,
    /// The provider throttled the request.
    RateLimited,
    /// The provider returned a transient server or gateway failure.
    Transient,
    /// The provider rejected the request for a non-retryable reason.
    Permanent,
    /// A successful HTTP response ended before its completion marker.
    IncompleteStream,
    /// The provider returned an error in a successful HTTP response.
    ProviderReported,
    /// The request failed before a response established delivery.
    TransportUnknown,
}

/// Provider status and retry metadata that contains no provider response body.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ProviderFailureMetadata {
    /// Stable failure class.
    pub class: ProviderFailureClass,
    /// HTTP response status, when one was received.
    pub status: Option<u16>,
    /// Raw `Retry-After` header value (delta-seconds or HTTP date).
    pub retry_after: Option<String>,
    /// Whether delivery is known, rather than inferred from an error string.
    pub request_delivery: RequestDelivery,
    /// Typed retry guidance; this does not authorize automatic retries.
    pub retry_class: ProviderRetryClass,
}

impl ProviderFailureMetadata {
    /// Metadata for a request error that occurred before a response was received.
    pub fn transport_unknown() -> Self {
        Self {
            class: ProviderFailureClass::TransportUnknown,
            status: None,
            retry_after: None,
            request_delivery: RequestDelivery::Unknown,
            retry_class: ProviderRetryClass::Unknown,
        }
    }

    /// Stable machine-readable code for this provider failure class.
    pub fn code(&self) -> &'static str {
        match self.class {
            ProviderFailureClass::ContextOverflow => "context_overflow",
            ProviderFailureClass::RateLimited => "provider_rate_limited",
            ProviderFailureClass::Transient => "provider_transient",
            ProviderFailureClass::Permanent => "provider_rejected",
            ProviderFailureClass::IncompleteStream => "provider_incomplete_stream",
            ProviderFailureClass::ProviderReported => "provider_reported_error",
            ProviderFailureClass::TransportUnknown => "provider_delivery_unknown",
        }
    }
}

/// Response from a model execution
///
/// Contains the model's output, optional thinking/reasoning content,
/// and streaming capabilities for real-time token generation.
pub struct ModelResponse {
    #[cfg(any(feature = "llm-api", feature = "llm-cli"))]
    stream_diagnostics: ResponseDiagnostics,
    prompt: String,
    response: Option<String>,
    thinking: Option<String>,
    saw_response_content: bool,
    saw_thinking_content: bool,
    /// HTTP status from the provider response, when this is an API stream.
    #[cfg(feature = "llm-api")]
    http_status: Option<u16>,
    /// A typed provider failure discovered while consuming this response.
    failure_kind: Option<ModelResponseFailure>,
    /// Sanitized provider status and retry metadata for user/runner diagnostics.
    provider_failure: Option<ProviderFailureMetadata>,
    /// Whether a streaming backend emitted its explicit completion marker.
    #[cfg(feature = "llm-api")]
    response_complete: bool,
    /// Verbose stderr logging for **streaming** frames (from [`crate::parameters::Parameters::verbose_trace_stream`] or env).
    #[cfg(feature = "llm-api")]
    verbose_trace_stream: bool,
    #[cfg(feature = "llm-api")]
    response_stream: Option<BodyBytes>,
    /// Buffered OpenRouter SSE bytes; None uses the existing transport framing.
    #[cfg(feature = "llm-api")]
    openrouter_sse_pending: Option<Vec<u8>>,
    #[cfg(feature = "llm-api")]
    first_chunk_logged: bool,
    #[cfg(feature = "llm-cli")]
    cli_stream: Option<CliStdoutStream>,
    #[cfg(feature = "llm-cli")]
    cli_parse_state: CliParseState,
    #[cfg(feature = "llm-cli")]
    cli_direct_tool_calls: Vec<ToolCall>,
    #[cfg(feature = "llm-cli")]
    cli_done: bool,
    #[cfg(feature = "llm-cli")]
    cli_tool_lifecycle_pending: Vec<crate::llm::cli::CliToolLifecycleEvent>,
    /// USD cost reported by the provider, when available.
    #[cfg(any(feature = "llm-api", feature = "llm-cli"))]
    provider_cost_usd: Option<f64>,
    /// Model id from CLI terminal `result` frame.
    #[cfg(feature = "llm-cli")]
    cli_model: Option<String>,
    /// Ollama conversation context tokens for session continuation.
    ///
    /// When using Ollama's `/api/chat`, the final response frame includes a
    /// `context` array of token IDs. Passing these back on the next request
    /// avoids re-processing the conversation history.
    pub conversation_context: Option<Vec<i64>>,
    /// Token usage statistics from the backend, populated on stream completion.
    pub token_usage: Option<TokenUsage>,
    /// Incremental streaming `delta.tool_calls` keyed by index.
    #[cfg(feature = "llm-api")]
    streaming_tool_fragments: BTreeMap<u32, StreamingToolCallFragment>,
    /// Fully parsed tool calls (non-stream `message.tool_calls`, or Ollama `message.tool_calls`).
    #[cfg(feature = "llm-api")]
    direct_tool_calls: Vec<ToolCall>,
    /// Ollama `/api/chat` tool calls merged across streaming frames (keyed by `id` or synthetic `__idx:n`).
    #[cfg(feature = "llm-api")]
    ollama_tool_accum: BTreeMap<String, OllamaToolAccum>,
    /// Raw transport text for frames that contained `tool_calls` (Ollama NDJSON record / HTTP SSE JSON body).
    #[cfg(feature = "llm-api")]
    tool_calls_wire_log: Vec<String>,
}

/// One in-flight streaming tool call fragment (`delta.tool_calls[]`).
#[cfg(feature = "llm-api")]
#[derive(Default, Clone)]
struct StreamingToolCallFragment {
    id: Option<String>,
    name: Option<String>,
    arguments: String,
}

/// Accumulated state for one Ollama `/api/chat` tool call across streaming frames.
#[cfg(feature = "llm-api")]
#[derive(Clone)]
struct OllamaToolAccum {
    id: String,
    name: String,
    arguments: String,
}

#[cfg(feature = "llm-api")]
fn arguments_value_to_string(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

/// Merge two JSON argument payloads: deep-merge objects when both parse as objects;
/// otherwise concatenate like common streaming string fragments for tool arguments.
#[cfg(feature = "llm-api")]
fn merge_tool_arguments_strings(prev: &str, incoming: &str) -> String {
    let prev = prev.trim();
    let incoming = incoming.trim();
    if prev.is_empty() {
        return incoming.to_string();
    }
    if incoming.is_empty() {
        return prev.to_string();
    }
    match (
        serde_json::from_str::<Value>(prev),
        serde_json::from_str::<Value>(incoming),
    ) {
        (Ok(Value::Object(mut a)), Ok(Value::Object(b))) => {
            for (k, v) in b {
                a.insert(k, v);
            }
            Value::Object(a).to_string()
        }
        _ => [prev, incoming].concat(),
    }
}

#[cfg(feature = "llm-api")]
fn merge_streaming_tool_delta(
    fragments: &mut BTreeMap<u32, StreamingToolCallFragment>,
    tc_arr: &[Value],
) {
    for item in tc_arr {
        let index = item.get("index").and_then(|v| v.as_u64()).unwrap_or(0) as u32;
        let entry = fragments.entry(index).or_default();
        if let Some(id) = item.get("id").and_then(|v| v.as_str()) {
            if !id.is_empty() {
                entry.id = Some(id.to_string());
            }
        }
        if let Some(func) = item.get("function").and_then(|f| f.as_object()) {
            if let Some(n) = func.get("name").and_then(|v| v.as_str()) {
                if !n.is_empty() {
                    entry.name = Some(n.to_string());
                }
            }
            if entry.name.as_ref().map(|s| s.is_empty()).unwrap_or(true) {
                if let Some(n) = func.get("tool_name").and_then(|v| v.as_str()) {
                    if !n.is_empty() {
                        entry.name = Some(n.to_string());
                    }
                }
            }
            if let Some(a) = func.get("arguments") {
                match a {
                    Value::String(s) => entry.arguments.push_str(s),
                    other => entry.arguments.push_str(&other.to_string()),
                }
            }
        }
        if let Some(n) = item.get("name").and_then(|v| v.as_str()) {
            if !n.is_empty() {
                entry.name = Some(n.to_string());
            }
        }
        if entry.name.as_ref().map(|s| s.is_empty()).unwrap_or(true) {
            if let Some(n) = item.get("tool_name").and_then(|v| v.as_str()) {
                if !n.is_empty() {
                    entry.name = Some(n.to_string());
                }
            }
        }
    }
}

#[cfg(feature = "llm-api")]
fn parse_tool_calls_array(arr: &[Value]) -> Vec<ToolCall> {
    let mut out = Vec::new();
    for t in arr {
        let id = t
            .get("id")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let mut name = String::new();
        let mut args = String::new();
        if let Some(func) = t.get("function").and_then(|f| f.as_object()) {
            name = func
                .get("name")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            if name.trim().is_empty() {
                if let Some(n) = func.get("tool_name").and_then(|v| v.as_str()) {
                    if !n.trim().is_empty() {
                        name = n.to_string();
                    }
                }
            }
            args = func
                .get("arguments")
                .map(arguments_value_to_string)
                .unwrap_or_default();
        }
        if name.is_empty() {
            if let Some(n) = t.get("name").and_then(|v| v.as_str()) {
                name = n.to_string();
            }
        }
        if name.trim().is_empty() {
            if let Some(n) = t.get("tool_name").and_then(|v| v.as_str()) {
                if !n.trim().is_empty() {
                    name = n.to_string();
                }
            }
        }
        if args.is_empty() {
            if let Some(v) = t.get("arguments") {
                args = arguments_value_to_string(v);
            }
        }
        if id.is_empty() && name.is_empty() && (args.is_empty() || args == "{}") {
            continue;
        }
        if args.is_empty() {
            args = "{}".to_string();
        }
        out.push(ToolCall {
            id,
            name,
            arguments: args,
        });
    }
    out
}

#[cfg(feature = "llm-api")]
const TOOL_CALLS_WIRE_MAX_FRAMES: usize = 16;
#[cfg(feature = "llm-api")]
const TOOL_CALLS_WIRE_MAX_CHARS: usize = 6000;

#[cfg(feature = "llm-api")]
fn ollama_chat_frame_has_message_tool_calls(v: &Value) -> bool {
    v.get("message")
        .and_then(|m| m.as_object())
        .and_then(|m| m.get("tool_calls"))
        .is_some()
}

#[cfg(feature = "llm-api")]
fn sse_choice_has_tool_calls_in_payload(v: &Value) -> bool {
    let Some(choices) = v.get("choices").and_then(|c| c.as_array()) else {
        return false;
    };
    let Some(choice) = choices.first().and_then(|c| c.as_object()) else {
        return false;
    };
    choice
        .get("message")
        .and_then(|m| m.get("tool_calls"))
        .is_some()
        || choice
            .get("delta")
            .and_then(|d| d.get("tool_calls"))
            .is_some()
}

/// Raw transport text (Ollama: one NDJSON record bytes as UTF-8; HTTP SSE: JSON body of one `data:` frame) when that frame includes `tool_calls`.
#[cfg(feature = "llm-api")]
fn append_raw_tool_calls_transport_line(log: &mut Vec<String>, mut line: String) {
    if line.len() > TOOL_CALLS_WIRE_MAX_CHARS {
        line.truncate(TOOL_CALLS_WIRE_MAX_CHARS);
        line.push('…');
    }
    if log.last().map(|x| x.as_str()) == Some(line.as_str()) {
        return;
    }
    if log.len() >= TOOL_CALLS_WIRE_MAX_FRAMES {
        log.remove(0);
    }
    log.push(line);
}

#[cfg(feature = "llm-api")]
fn merge_ollama_parsed_into_accum(
    accum: &mut BTreeMap<String, OllamaToolAccum>,
    parsed: Vec<ToolCall>,
) {
    use std::collections::btree_map::Entry;
    for (i, tc) in parsed.into_iter().enumerate() {
        let key = if !tc.id.is_empty() {
            tc.id.clone()
        } else {
            format!("__idx:{i}")
        };
        match accum.entry(key.clone()) {
            Entry::Vacant(e) => {
                let id = if tc.id.is_empty() { key } else { tc.id.clone() };
                let mut arguments = tc.arguments;
                if arguments.trim().is_empty() {
                    arguments = "{}".to_string();
                }
                e.insert(OllamaToolAccum {
                    id,
                    name: tc.name,
                    arguments,
                });
            }
            Entry::Occupied(mut e) => {
                let acc = e.get_mut();
                if !tc.id.is_empty() {
                    acc.id = tc.id;
                }
                if !tc.name.trim().is_empty() {
                    acc.name = tc.name;
                }
                acc.arguments = merge_tool_arguments_strings(&acc.arguments, &tc.arguments);
            }
        }
    }
}

/// When a provider replays the full completion twice, return a single copy.
pub fn dedupe_repeated_text(s: &str) -> String {
    let t = s.trim();
    if t.is_empty() {
        return String::new();
    }
    let chars: Vec<char> = t.chars().collect();
    let n = chars.len();
    if n >= 2 && n % 2 == 0 {
        let mid = n / 2;
        if chars[..mid] == chars[mid..] {
            return chars[..mid].iter().collect();
        }
    }
    s.to_string()
}

/// Merge a streaming visible-text chunk into accumulated response.
///
/// Returns the substring to emit to observers (usually `chunk`, sometimes only
/// the new suffix when the provider sends cumulative text). Returns `None` when
/// the chunk is redundant (full replay or suffix already present).
#[cfg(any(feature = "llm-api", feature = "llm-cli"))]
fn merge_streaming_response_chunk(response: &mut Option<String>, chunk: &str) -> Option<String> {
    if chunk.is_empty() {
        return None;
    }
    match response {
        None => {
            *response = Some(chunk.to_owned());
            Some(chunk.to_owned())
        }
        Some(existing) if existing.as_str() == chunk => None,
        Some(existing) if chunk.starts_with(existing.as_str()) => {
            let delta = &chunk[existing.len()..];
            if delta.is_empty() {
                return None;
            }
            *existing = chunk.to_owned();
            Some(delta.to_owned())
        }
        Some(existing) if existing.ends_with(chunk) => None,
        Some(existing) => {
            existing.push_str(chunk);
            Some(chunk.to_owned())
        }
    }
}

#[cfg(all(feature = "llm-api", test))]
fn parse_buffered_json_payload(byte_data: &[u8]) -> Result<Option<Value>, Error> {
    parse_buffered_json_payload_diagnostic(byte_data, None, false)
}

#[cfg(feature = "llm-api")]
fn parse_buffered_json_payload_diagnostic(
    byte_data: &[u8],
    diagnostics: Option<&ResponseDiagnostics>,
    final_buffer: bool,
) -> Result<Option<Value>, Error> {
    if byte_data.is_empty() {
        return Ok(None);
    }
    match String::from_utf8(byte_data.to_vec()) {
        Ok(json_string) => match serde_json::from_str(json_string.as_str()) {
            Ok(value) => Ok(Some(value)),
            Err(error) => {
                if final_buffer || !error.is_eof() {
                    if let Some(diagnostics) = diagnostics {
                        diagnostics.emit(
                            &response_events::DEGRADED,
                            "json_not_decoded",
                            "ndjson_decode",
                            Some(response_events::json_error_reason(&error)),
                        );
                    }
                }
                Ok(None)
            }
        },
        Err(error) => {
            if let Some(diagnostics) = diagnostics {
                diagnostics.emit(
                    &response_events::FAILED,
                    "invalid_utf8",
                    "ndjson_decode",
                    None,
                );
            }
            Err(Error::msg(format!(
                "Error processing string: {:?}",
                error.to_string()
            )))
        }
    }
}

#[cfg(feature = "llm-api")]
fn context_overflow_message(status: u16, message: &str) -> bool {
    if status == 413 {
        return true;
    }
    let message = message.to_ascii_lowercase();
    [
        "context_length_exceeded",
        "context length exceeded",
        "context window exceeded",
        "maximum context length",
        "maximum context window",
        "prompt is too long",
        "prompt too long",
        "input is too long",
        "input too large",
        "too many tokens",
        "token limit exceeded",
        "requested tokens exceed",
        "exceeds the model's context",
        "exceeds the model context",
        "exceeds the context length",
        "exceeds context length",
    ]
    .iter()
    .any(|needle| message.contains(needle))
}

#[cfg(feature = "llm-api")]
fn provider_http_failure(status: u16, retry_after: Option<String>) -> ProviderFailureMetadata {
    let (class, retry_class) = if status == 413 {
        (
            ProviderFailureClass::ContextOverflow,
            ProviderRetryClass::AfterContextCompaction,
        )
    } else if status == 429 {
        (
            ProviderFailureClass::RateLimited,
            ProviderRetryClass::Backoff,
        )
    } else if status == 408 || (500..=599).contains(&status) {
        (ProviderFailureClass::Transient, ProviderRetryClass::Backoff)
    } else {
        (ProviderFailureClass::Permanent, ProviderRetryClass::Never)
    };
    ProviderFailureMetadata {
        class,
        status: Some(status),
        retry_after,
        request_delivery: RequestDelivery::Confirmed,
        retry_class,
    }
}

impl ModelResponse {
    /// Create a `ModelResponse` from a prompt and a non-streaming string response.
    pub fn from_string(prompt: String, response: String) -> Self {
        Self {
            #[cfg(any(feature = "llm-api", feature = "llm-cli"))]
            stream_diagnostics: ResponseDiagnostics::default(),
            prompt,
            response: Some(response),
            thinking: None,
            saw_response_content: true,
            saw_thinking_content: false,
            #[cfg(feature = "llm-api")]
            http_status: None,
            failure_kind: None,
            provider_failure: None,
            #[cfg(feature = "llm-api")]
            response_complete: true,
            #[cfg(feature = "llm-api")]
            verbose_trace_stream: false,
            #[cfg(feature = "llm-api")]
            response_stream: None,
            #[cfg(feature = "llm-api")]
            openrouter_sse_pending: None,
            #[cfg(feature = "llm-api")]
            first_chunk_logged: false,
            #[cfg(feature = "llm-cli")]
            cli_stream: None,
            #[cfg(feature = "llm-cli")]
            cli_parse_state: CliParseState::default(),
            #[cfg(feature = "llm-cli")]
            cli_direct_tool_calls: Vec::new(),
            #[cfg(feature = "llm-cli")]
            cli_done: false,
            #[cfg(feature = "llm-cli")]
            cli_tool_lifecycle_pending: Vec::new(),
            #[cfg(any(feature = "llm-api", feature = "llm-cli"))]
            provider_cost_usd: None,
            #[cfg(feature = "llm-cli")]
            cli_model: None,
            conversation_context: None,
            token_usage: None,
            #[cfg(feature = "llm-api")]
            streaming_tool_fragments: BTreeMap::new(),
            #[cfg(feature = "llm-api")]
            direct_tool_calls: Vec::new(),
            #[cfg(feature = "llm-api")]
            ollama_tool_accum: BTreeMap::new(),
            #[cfg(feature = "llm-api")]
            tool_calls_wire_log: Vec::new(),
        }
    }

    /// Create a ModelResponse with both response and thinking content
    pub fn from_string_with_thinking(prompt: String, response: String, thinking: String) -> Self {
        Self {
            #[cfg(any(feature = "llm-api", feature = "llm-cli"))]
            stream_diagnostics: ResponseDiagnostics::default(),
            prompt,
            response: Some(response),
            thinking: Some(thinking),
            saw_response_content: true,
            saw_thinking_content: true,
            #[cfg(feature = "llm-api")]
            http_status: None,
            failure_kind: None,
            provider_failure: None,
            #[cfg(feature = "llm-api")]
            response_complete: true,
            #[cfg(feature = "llm-api")]
            verbose_trace_stream: false,
            #[cfg(feature = "llm-api")]
            response_stream: None,
            #[cfg(feature = "llm-api")]
            openrouter_sse_pending: None,
            #[cfg(feature = "llm-api")]
            first_chunk_logged: false,
            #[cfg(feature = "llm-cli")]
            cli_stream: None,
            #[cfg(feature = "llm-cli")]
            cli_parse_state: CliParseState::default(),
            #[cfg(feature = "llm-cli")]
            cli_direct_tool_calls: Vec::new(),
            #[cfg(feature = "llm-cli")]
            cli_done: false,
            #[cfg(feature = "llm-cli")]
            cli_tool_lifecycle_pending: Vec::new(),
            #[cfg(any(feature = "llm-api", feature = "llm-cli"))]
            provider_cost_usd: None,
            #[cfg(feature = "llm-cli")]
            cli_model: None,
            conversation_context: None,
            token_usage: None,
            #[cfg(feature = "llm-api")]
            streaming_tool_fragments: BTreeMap::new(),
            #[cfg(feature = "llm-api")]
            direct_tool_calls: Vec::new(),
            #[cfg(feature = "llm-api")]
            ollama_tool_accum: BTreeMap::new(),
            #[cfg(feature = "llm-api")]
            tool_calls_wire_log: Vec::new(),
        }
    }

    /// Create a `ModelResponse` backed by a CLI subprocess JSONL stdout stream.
    #[cfg(feature = "llm-cli")]
    pub fn from_cli_stream(prompt: String, stream: CliStdoutStream) -> Self {
        Self {
            #[cfg(any(feature = "llm-api", feature = "llm-cli"))]
            stream_diagnostics: ResponseDiagnostics::default(),
            prompt,
            response: None,
            thinking: None,
            saw_response_content: false,
            saw_thinking_content: false,
            #[cfg(feature = "llm-api")]
            http_status: None,
            failure_kind: None,
            provider_failure: None,
            #[cfg(feature = "llm-api")]
            response_complete: false,
            #[cfg(feature = "llm-api")]
            verbose_trace_stream: false,
            #[cfg(feature = "llm-api")]
            response_stream: None,
            #[cfg(feature = "llm-api")]
            openrouter_sse_pending: None,
            #[cfg(feature = "llm-api")]
            first_chunk_logged: false,
            cli_stream: Some(stream),
            cli_parse_state: CliParseState::default(),
            cli_direct_tool_calls: Vec::new(),
            cli_done: false,
            cli_tool_lifecycle_pending: Vec::new(),
            provider_cost_usd: None,
            cli_model: None,
            conversation_context: None,
            token_usage: None,
            #[cfg(feature = "llm-api")]
            streaming_tool_fragments: BTreeMap::new(),
            #[cfg(feature = "llm-api")]
            direct_tool_calls: Vec::new(),
            #[cfg(feature = "llm-api")]
            ollama_tool_accum: BTreeMap::new(),
            #[cfg(feature = "llm-api")]
            tool_calls_wire_log: Vec::new(),
        }
    }

    /// Drain pending CLI tool lifecycle events from the stream parser.
    #[cfg(feature = "llm-cli")]
    pub fn take_cli_tool_lifecycle_events(
        &mut self,
    ) -> Vec<crate::llm::cli::CliToolLifecycleEvent> {
        std::mem::take(&mut self.cli_tool_lifecycle_pending)
    }

    /// Kill the backing CLI subprocess when hooks block delegated tool execution.
    #[cfg(feature = "llm-cli")]
    pub async fn kill_cli_subprocess(&mut self) {
        self.cli_done = true;
        if let Some(stream) = self.cli_stream.as_mut() {
            stream.kill_child().await;
        }
    }

    /// Create a `ModelResponse` from a prompt and a streaming response body.
    #[cfg(feature = "llm-api")]
    pub fn from_stream(
        prompt: String,
        response_stream: ProductOSResponse<BodyBytes>,
        verbose_trace_stream: bool,
    ) -> Self {
        let status = response_stream.status_code();
        let http_status = Some(status);
        let retry_after = response_stream
            .try_get_headers()
            .and_then(|headers| headers.get("retry-after").cloned());
        let provider_failure = (status >= 400).then(|| provider_http_failure(status, retry_after));
        let failure_kind = (status == 413).then_some(ModelResponseFailure::ContextOverflow);
        match response_stream.into_body() {
            None => Self {
                #[cfg(any(feature = "llm-api", feature = "llm-cli"))]
                stream_diagnostics: ResponseDiagnostics::default(),
                prompt,
                response: None,
                thinking: None,
                saw_response_content: false,
                saw_thinking_content: false,
                http_status,
                failure_kind,
                provider_failure,
                response_complete: false,
                verbose_trace_stream,
                response_stream: None,
            #[cfg(feature = "llm-api")]
            openrouter_sse_pending: None,
                first_chunk_logged: false,
                #[cfg(feature = "llm-cli")]
                cli_stream: None,
                #[cfg(feature = "llm-cli")]
                cli_parse_state: CliParseState::default(),
                #[cfg(feature = "llm-cli")]
                cli_direct_tool_calls: Vec::new(),
                #[cfg(feature = "llm-cli")]
                cli_done: false,
                #[cfg(feature = "llm-cli")]
                cli_tool_lifecycle_pending: Vec::new(),
                #[cfg(any(feature = "llm-api", feature = "llm-cli"))]
                provider_cost_usd: None,
                #[cfg(feature = "llm-cli")]
                cli_model: None,
                conversation_context: None,
                token_usage: None,
                streaming_tool_fragments: BTreeMap::new(),
                direct_tool_calls: Vec::new(),
                ollama_tool_accum: BTreeMap::new(),
                tool_calls_wire_log: Vec::new(),
            },
            Some(response) => Self {
                #[cfg(any(feature = "llm-api", feature = "llm-cli"))]
                stream_diagnostics: ResponseDiagnostics::default(),
                prompt,
                response: None,
                thinking: None,
                saw_response_content: false,
                saw_thinking_content: false,
                http_status,
                failure_kind,
                provider_failure,
                response_complete: false,
                verbose_trace_stream,
                response_stream: Some(response),
            #[cfg(feature = "llm-api")]
            openrouter_sse_pending: None,
                first_chunk_logged: false,
                #[cfg(feature = "llm-cli")]
                cli_stream: None,
                #[cfg(feature = "llm-cli")]
                cli_parse_state: CliParseState::default(),
                #[cfg(feature = "llm-cli")]
                cli_direct_tool_calls: Vec::new(),
                #[cfg(feature = "llm-cli")]
                cli_done: false,
                #[cfg(feature = "llm-cli")]
                cli_tool_lifecycle_pending: Vec::new(),
                #[cfg(any(feature = "llm-api", feature = "llm-cli"))]
                provider_cost_usd: None,
                #[cfg(feature = "llm-cli")]
                cli_model: None,
                conversation_context: None,
                token_usage: None,
                streaming_tool_fragments: BTreeMap::new(),
                direct_tool_calls: Vec::new(),
                ollama_tool_accum: BTreeMap::new(),
                tool_calls_wire_log: Vec::new(),
            },
        }
    }

    /// Attaches the consuming host's payload-free response diagnostics hook.
    #[cfg(any(feature = "llm-api", feature = "llm-cli"))]
    pub fn with_log_trace(mut self, log_trace: product_os_log_trace::LogTrace) -> Self {
        self.stream_diagnostics.log_trace = log_trace;
        #[cfg(feature = "llm-api")]
        {
            self.stream_diagnostics.status = self.http_status;
        }
        self
    }

    #[cfg(feature = "llm-api")]
    pub(crate) fn with_request_origin(mut self, provider: &'static str, operation: &'static str, started: std::time::Instant) -> Self {
        if provider == "openrouter" {
            self.openrouter_sse_pending = Some(Vec::new());
        }
        self.stream_diagnostics.set_request_origin(provider, operation, started);
        self
    }

    /// Supplies approved request/trace identifiers for response diagnostics.
    #[cfg(any(feature = "llm-api", feature = "llm-cli"))]
    pub fn with_event_context(mut self, context: product_os_log_trace::EventContext) -> Self {
        self.stream_diagnostics.context = context;
        self
    }

    /// Returns the prompt that was sent to the model.
    pub fn prompt(&self) -> &str {
        &self.prompt
    }

    /// Typed provider failure recognized while consuming the response stream.
    pub fn failure_kind(&self) -> Option<ModelResponseFailure> {
        self.failure_kind
    }

    /// Sanitized provider failure metadata. Response bodies are never included.
    pub fn provider_failure_metadata(&self) -> Option<&ProviderFailureMetadata> {
        self.provider_failure.as_ref()
    }

    #[cfg(feature = "llm-api")]
    fn mark_context_overflow(&mut self) {
        self.stream_diagnostics.emit(
            &response_events::DEGRADED,
            "context_overflow",
            "token_decode",
            None,
        );
        self.failure_kind = Some(ModelResponseFailure::ContextOverflow);
        let (status, retry_after, request_delivery) = self
            .provider_failure
            .as_ref()
            .map(|failure| {
                (
                    failure.status,
                    failure.retry_after.clone(),
                    failure.request_delivery,
                )
            })
            .unwrap_or((
                self.http_status.filter(|status| *status > 0),
                None,
                if self.http_status.is_some() {
                    RequestDelivery::Confirmed
                } else {
                    RequestDelivery::Unknown
                },
            ));
        self.provider_failure = Some(ProviderFailureMetadata {
            class: ProviderFailureClass::ContextOverflow,
            status,
            retry_after,
            request_delivery,
            retry_class: ProviderRetryClass::AfterContextCompaction,
        });
    }

    #[cfg(feature = "llm-api")]
    fn mark_incomplete_stream(&mut self) {
        self.stream_diagnostics.emit(
            &response_events::FAILED,
            "incomplete_stream",
            "token_decode",
            None,
        );
        self.provider_failure = Some(ProviderFailureMetadata {
            class: ProviderFailureClass::IncompleteStream,
            status: self.http_status.filter(|status| *status > 0),
            retry_after: None,
            request_delivery: if self.http_status.is_some() {
                RequestDelivery::Confirmed
            } else {
                RequestDelivery::Unknown
            },
            retry_class: ProviderRetryClass::Backoff,
        });
    }

    #[cfg(feature = "llm-api")]
    fn mark_provider_error_payload(&mut self, message: &str) -> bool {
        if context_overflow_message(400, message) {
            self.mark_context_overflow();
            true
        } else {
            self.stream_diagnostics.emit(
                &response_events::FAILED,
                "provider_reported_error",
                "token_decode",
                None,
            );
            self.provider_failure = Some(ProviderFailureMetadata {
                class: ProviderFailureClass::ProviderReported,
                status: self.http_status.filter(|status| *status > 0),
                retry_after: None,
                request_delivery: if self.http_status.is_some() {
                    RequestDelivery::Confirmed
                } else {
                    RequestDelivery::Unknown
                },
                retry_class: ProviderRetryClass::Unknown,
            });
            false
        }
    }

    /// Returns the accumulated response text, if available.
    pub fn get_response(&self) -> Option<&str> {
        match self.response {
            Some(ref r) => Some(r.as_str()),
            None => None,
        }
    }

    /// Get the thinking/reasoning content if available
    ///
    /// Models that expose a separate reasoning stream can return thinking/reasoning
    /// separately from the main response.
    pub fn get_thinking(&self) -> Option<&str> {
        self.thinking.as_deref()
    }

    /// Whether the response stream contained any non-empty visible output.
    pub fn saw_response_content(&self) -> bool {
        self.saw_response_content
    }

    /// Whether the response stream contained any non-empty thinking output.
    pub fn saw_thinking_content(&self) -> bool {
        self.saw_thinking_content
    }

    /// Append a streaming visible-text chunk, skipping redundant replays.
    #[cfg(feature = "llm-api")]
    fn append_response_chunk(&mut self, chunk: &str) -> Option<String> {
        let emitted = merge_streaming_response_chunk(&mut self.response, chunk)?;
        self.saw_response_content = true;
        Some(emitted)
    }

    /// Returns token usage statistics reported by the backend, if available.
    pub fn get_token_usage(&self) -> Option<&TokenUsage> {
        self.token_usage.as_ref()
    }

    /// CLI thread/session id captured from JSONL events (Codex `thread_id`, etc.).
    #[cfg(feature = "llm-cli")]
    pub fn cli_session_id(&self) -> Option<&str> {
        self.cli_parse_state.session_id.as_deref()
    }

    /// Upstream-reported USD from HTTP usage or a CLI terminal result.
    #[cfg(any(feature = "llm-api", feature = "llm-cli"))]
    pub fn reported_cost_usd(&self) -> Option<f64> {
        self.provider_cost_usd
    }

    /// Model id from a CLI terminal `result` frame.
    #[cfg(feature = "llm-cli")]
    pub fn cli_reported_model(&self) -> Option<&str> {
        self.cli_model.as_deref()
    }

    /// CLI provider when this response was produced by a subprocess backend.
    #[cfg(feature = "llm-cli")]
    pub fn cli_provider(&self) -> Option<crate::llm::cli::CliProvider> {
        self.cli_stream.as_ref().map(|s| s.provider)
    }

    /// Accumulated CLI stderr (after stream finished).
    #[cfg(feature = "llm-cli")]
    pub fn cli_stderr_snapshot(&self) -> Option<String> {
        self.cli_stream
            .as_ref()
            .map(|s| s.stderr_snapshot())
            .filter(|s| !s.trim().is_empty())
    }

    /// Classify CLI stderr as an authentication failure when present.
    #[cfg(feature = "llm-cli")]
    pub fn cli_auth_failure_kind(&self) -> Option<crate::llm::cli::CliAuthFailureKind> {
        self.cli_stream
            .as_ref()
            .and_then(|s| s.cli_auth_failure_kind())
    }

    /// Returns token usage, falling back to character-based estimation when
    /// the backend did not report counts.
    pub fn get_token_usage_or_estimate(&self) -> TokenUsage {
        if let Some(ref usage) = self.token_usage {
            usage.clone()
        } else {
            let prompt_est = token_estimator::estimate_tokens(&self.prompt);
            let completion_est = self
                .response
                .as_ref()
                .map(|r| token_estimator::estimate_tokens(r));
            TokenUsage {
                prompt_tokens: Some(prompt_est),
                completion_tokens: completion_est,
                total_tokens: completion_est.map(|c| prompt_est + c),
            }
        }
    }

    /// True while HTTP SSE streaming has accumulated tool-call fragments or parsed `message.tool_calls`.
    ///
    /// Used by chat drains that would otherwise treat many consecutive no-content frames as a dead stream.
    #[cfg(any(feature = "llm-api", feature = "llm-cli"))]
    pub fn has_tool_call_payload(&self) -> bool {
        #[cfg(feature = "llm-api")]
        {
            if !self.streaming_tool_fragments.is_empty()
                || !self.direct_tool_calls.is_empty()
                || !self.ollama_tool_accum.is_empty()
            {
                return true;
            }
        }
        #[cfg(feature = "llm-cli")]
        {
            if !self.cli_direct_tool_calls.is_empty() {
                return true;
            }
        }
        false
    }

    /// True when the accumulated response contains at least one named native tool call.
    ///
    /// Partial streaming fragments still count for [`Self::has_tool_call_payload`] so drains do
    /// not mistake an in-progress tool response for an empty stream, but they are not usable tool
    /// calls once the response has finished. Chat recovery may safely retry those incomplete
    /// fragments because they have not been dispatched and cannot have caused side effects.
    #[cfg(any(feature = "llm-api", feature = "llm-cli"))]
    pub fn has_usable_tool_call_payload(&self) -> bool {
        let mut usable = false;
        #[cfg(feature = "llm-api")]
        {
            usable |= self
                .direct_tool_calls
                .iter()
                .any(|call| !call.name.trim().is_empty());
            usable |= self
                .ollama_tool_accum
                .values()
                .any(|call| !call.name.trim().is_empty());
            usable |= self.streaming_tool_fragments.values().any(|call| {
                call.name
                    .as_deref()
                    .is_some_and(|name| !name.trim().is_empty())
            });
        }
        #[cfg(feature = "llm-cli")]
        {
            usable |= self
                .cli_direct_tool_calls
                .iter()
                .any(|call| !call.name.trim().is_empty());
        }
        usable
    }

    /// Raw transport lines when a frame included `tool_calls` (Ollama: UTF-8 of the NDJSON record that parsed; HTTP SSE: JSON body of the `data:` line).
    #[cfg(feature = "llm-api")]
    pub fn take_tool_calls_wire_log(&mut self) -> Vec<String> {
        std::mem::take(&mut self.tool_calls_wire_log)
    }

    /// Drain native [`ToolCall`]s accumulated from HTTP SSE streams, Ollama chat frames, or CLI JSONL.
    #[cfg(any(feature = "llm-api", feature = "llm-cli"))]
    pub fn take_tool_calls(&mut self) -> Vec<ToolCall> {
        #[cfg(feature = "llm-cli")]
        {
            let cli = std::mem::take(&mut self.cli_direct_tool_calls);
            if !cli.is_empty() {
                return cli;
            }
        }
        #[cfg(not(feature = "llm-api"))]
        {
            return Vec::new();
        }
        #[cfg(feature = "llm-api")]
        {
            let mut from_fragments: Vec<ToolCall> = Vec::new();
            for (k, frag) in std::mem::take(&mut self.streaming_tool_fragments) {
                let args = if frag.arguments.trim().is_empty() {
                    "{}".to_string()
                } else {
                    frag.arguments
                };
                let args_nonempty = args != "{}";
                let name = frag.name.unwrap_or_default();
                let id = frag
                    .id
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| format!("stream_tc_{k}"));
                if name.trim().is_empty() && !args_nonempty {
                    continue;
                }
                from_fragments.push(ToolCall {
                    id,
                    name,
                    arguments: args,
                });
            }
            let mut ollama_out: Vec<ToolCall> = std::mem::take(&mut self.ollama_tool_accum)
                .into_values()
                .map(|acc| {
                    let arguments = if acc.arguments.trim().is_empty() {
                        "{}".to_string()
                    } else {
                        acc.arguments
                    };
                    ToolCall {
                        id: acc.id,
                        name: acc.name,
                        arguments,
                    }
                })
                .collect();
            let mut direct = std::mem::take(&mut self.direct_tool_calls);
            if !from_fragments.is_empty() {
                from_fragments.append(&mut ollama_out);
                from_fragments.append(&mut direct);
                from_fragments
            } else if !ollama_out.is_empty() {
                ollama_out.append(&mut direct);
                ollama_out
            } else {
                direct
            }
        }
    }

    /// Reads the next frame from the response stream.
    #[cfg(feature = "llm-api")]
    pub async fn next_frame(&mut self) -> Result<Option<Vec<u8>>, Error> {
        self.stream_diagnostics.status = self.http_status;
        let Some(response) = self.response_stream.as_mut() else {
            self.stream_diagnostics.emit(
                &response_events::FAILED,
                "missing_stream",
                "frame_read",
                None,
            );
            return Err(Error::msg("No response stream available"));
        };
        let mut read = FrameRead {
            diagnostics: &mut self.stream_diagnostics,
            returned: false,
            stage: "frame_read",
        };
        loop {
            match response.frame().await {
                None => {
                    read.returned = true;
                    read.diagnostics.emit(
                        &response_events::PROGRESS,
                        "body_eof",
                        "frame_read",
                        None,
                    );
                    return Ok(None);
                }
                Some(Ok(frame)) => match frame.into_data() {
                    Ok(bytes) => {
                        read.diagnostics.data_frames =
                            read.diagnostics.data_frames.saturating_add(1);
                        read.diagnostics.body_bytes = read
                            .diagnostics
                            .body_bytes
                            .saturating_add(bytes.len() as u64);
                        read.returned = true;
                        return Ok(Some(bytes.to_vec()));
                    }
                    Err(_) => {
                        read.returned = true;
                        read.diagnostics.emit(
                            &response_events::DEGRADED,
                            "non_data_frame",
                            "frame_read",
                            None,
                        );
                        return Err(Error::Msg("Encountered error processing frame".to_string()));
                    }
                },
                Some(Err(error)) => {
                    read.diagnostics.body_errors = read.diagnostics.body_errors.saturating_add(1);
                    read.diagnostics.emit(
                        &response_events::DEGRADED,
                        "body_error_ignored",
                        "frame_read",
                        Some(response_events::body_error_reason(&error)),
                    );
                    // Preserve the existing continue-on-body-error behavior.
                }
            }
        }
    }

    /// Parses and returns the next JSON payload from the stream.
    #[cfg(feature = "llm-api")]
    pub async fn next_json_payload(&mut self) -> Result<Option<Value>, Error> {
        let mut byte_data = vec![];

        loop {
            match self.next_frame().await {
                Ok(next_frame) => match next_frame {
                    None => {
                        return parse_buffered_json_payload_diagnostic(
                            &byte_data,
                            Some(&self.stream_diagnostics),
                            true,
                        )
                    }
                    Some(bytes) => {
                        for byte in bytes {
                            byte_data.push(byte);
                        }

                        match parse_buffered_json_payload_diagnostic(
                            &byte_data,
                            Some(&self.stream_diagnostics),
                            false,
                        )? {
                            Some(value) => {
                                let is_error_payload = value
                                    .as_object()
                                    .map_or(false, |object| object.contains_key("error"));
                                if ollama_chat_frame_has_message_tool_calls(&value) {
                                    let raw = String::from_utf8_lossy(&byte_data).into_owned();
                                    append_raw_tool_calls_transport_line(
                                        &mut self.tool_calls_wire_log,
                                        raw,
                                    );
                                }
                                if !is_error_payload {
                                    log_transport_line(
                                        self.verbose_trace_stream,
                                        "ollama http response ndjson",
                                        &String::from_utf8_lossy(&byte_data),
                                    );
                                }
                                return Ok(Some(value));
                            }
                            None => continue,
                        }
                    }
                },
                Err(e) => return Err(e),
            }
        }
    }

    /// Returns the next response token and whether generation is done.
    ///
    /// Thinking tokens are accumulated internally but not returned.
    /// Use [`next_token_full`] to also receive thinking tokens for display.
    #[cfg(feature = "llm-api")]
    pub async fn next_token(&mut self) -> Result<(Option<String>, bool), Error> {
        let (response_token, _thinking_token, done) = self.next_token_full().await?;
        Ok((response_token, done))
    }

    #[cfg(feature = "llm-api")]
    async fn http_status_failure(&mut self, status: u16) -> Error {
        self.stream_diagnostics.status = Some(status);
        self.stream_diagnostics.emit(
            if status >= 500 {
                &response_events::FAILED
            } else {
                &response_events::DEGRADED
            },
            "http_error",
            "provider_status",
            None,
        );
        let mut body = String::new();
        while body.len() < 8_192 {
            let Some(frame) = self.next_frame().await.ok().flatten() else {
                break;
            };
            let remaining = 8_192usize.saturating_sub(body.len());
            body.extend(String::from_utf8_lossy(&frame).chars().take(remaining));
        }
        if context_overflow_message(status, &body) {
            self.mark_context_overflow();
        }
        Error::msg(format!("model provider returned HTTP {status}"))
    }

    /// Returns both response and thinking tokens from an Ollama-style stream.
    ///
    /// Returns `(response_token, thinking_token, done)`. Handles both formats:
    /// - `/api/generate`: `{"response": "...", "thinking": "...", "done": false}`
    /// - `/api/chat`: `{"message": {"content": "...", "thinking": "..."}, "done": false}`
    /// - CLI JSONL streams when [`Self::from_cli_stream`] was used.
    #[cfg(any(feature = "llm-api", feature = "llm-cli"))]
    pub async fn next_token_full(
        &mut self,
    ) -> Result<(Option<String>, Option<String>, bool), Error> {
        let result = self.next_token_full_inner().await;
        if let Ok((response, thinking, done)) = &result {
            self.stream_diagnostics.observe_output(response.as_deref(), thinking.as_deref(), *done, self.token_usage.as_ref());
        }
        result
    }

    #[cfg(any(feature = "llm-api", feature = "llm-cli"))]
    async fn next_token_full_inner(
        &mut self,
    ) -> Result<(Option<String>, Option<String>, bool), Error> {
        #[cfg(feature = "llm-cli")]
        if self.cli_stream.is_some() {
            return self.next_token_full_cli().await;
        }
        #[cfg(feature = "llm-api")]
        if let Some(status) = self.http_status.filter(|status| *status >= 400) {
            return Err(self.http_status_failure(status).await);
        }
        #[cfg(feature = "llm-api")]
        match self.next_json_payload().await {
            Err(_error) => {
                self.mark_incomplete_stream();
                Err(Error::msg("model provider response stream was interrupted"))
            }
            Ok(None) if self.http_status.is_some() && !self.response_complete => {
                self.mark_incomplete_stream();
                Err(Error::msg(
                    "model provider response ended before its completion marker",
                ))
            }
            Ok(None) => Ok((None, None, true)),
            Ok(Some(value)) => {
                if !self.first_chunk_logged {
                    if transport_stderr_stream_enabled(self.verbose_trace_stream) {
                        eprintln!("[ollama first chunk received]");
                    }
                    self.first_chunk_logged = true;
                }
                match value {
                    Value::Object(map) => {
                        if let Some(error) = map.get("error") {
                            let message = error
                                .as_str()
                                .map(str::to_string)
                                .unwrap_or_else(|| error.to_string());
                            return Err(if self.mark_provider_error_payload(&message) {
                                Error::msg(
                                    "model provider rejected the request because its context limit was exceeded",
                                )
                            } else {
                                Error::msg("model provider returned an error")
                            });
                        }
                        // Try /api/generate format first: {"response": "..."}
                        let token = if let Some(Value::String(text)) = map.get("response") {
                            self.append_response_chunk(text.as_str())
                        // Then try /api/chat format: {"message": {"content": "..."}}
                        } else if let Some(Value::Object(msg)) = map.get("message") {
                            if let Some(Value::Array(tc_arr)) = msg.get("tool_calls") {
                                let parsed = parse_tool_calls_array(tc_arr);
                                if !parsed.is_empty() {
                                    merge_ollama_parsed_into_accum(
                                        &mut self.ollama_tool_accum,
                                        parsed,
                                    );
                                }
                            }
                            if let Some(Value::String(text)) = msg.get("content") {
                                self.append_response_chunk(text.as_str())
                            } else {
                                None
                            }
                        } else {
                            None
                        };

                        // Parse thinking from either format
                        let thinking_token = map
                            .get("thinking")
                            .and_then(|v| v.as_str())
                            .or_else(|| {
                                map.get("message")
                                    .and_then(|m| m.as_object())
                                    .and_then(|msg| msg.get("thinking"))
                                    .and_then(|v| v.as_str())
                            })
                            .and_then(|text| {
                                if text.is_empty() {
                                    None
                                } else {
                                    Some(text.to_owned())
                                }
                            });

                        if let Some(ref text) = thinking_token {
                            match self.thinking {
                                Some(ref mut thinking) => thinking.push_str(text),
                                None => {
                                    self.thinking = Some(text.to_owned());
                                }
                            }
                            self.saw_thinking_content = true;
                        }

                        // Extract conversation context from final frame
                        if let Some(Value::Array(ctx)) = map.get("context") {
                            let tokens: Vec<i64> = ctx.iter().filter_map(|v| v.as_i64()).collect();
                            if !tokens.is_empty() {
                                self.conversation_context = Some(tokens);
                            }
                        }

                        let done = map.get("done").and_then(|v| v.as_bool()).unwrap_or(false);

                        if done {
                            self.response_complete = true;
                            self.stream_diagnostics.emit(
                                &response_events::PROGRESS,
                                "completion_marker",
                                "token_decode",
                                None,
                            );
                            let prompt_tokens = map
                                .get("prompt_eval_count")
                                .and_then(|v| v.as_u64())
                                .map(|v| v as usize);
                            let completion_tokens = map
                                .get("eval_count")
                                .and_then(|v| v.as_u64())
                                .map(|v| v as usize);
                            if prompt_tokens.is_some() || completion_tokens.is_some() {
                                self.token_usage = Some(TokenUsage {
                                    prompt_tokens,
                                    completion_tokens,
                                    total_tokens: match (prompt_tokens, completion_tokens) {
                                        (Some(p), Some(c)) => Some(p + c),
                                        _ => None,
                                    },
                                });
                            }
                        }

                        Ok((token, thinking_token, done))
                    }
                    _ => Err(Error::msg("Invalid type for JSON".to_string())),
                }
            }
        }
        #[cfg(all(feature = "llm-cli", not(feature = "llm-api")))]
        {
            Err(Error::msg("No response stream available"))
        }
    }

    /// Drain the next token from a CLI subprocess JSONL stdout stream.
    #[cfg(feature = "llm-cli")]
    async fn next_token_full_cli(
        &mut self,
    ) -> Result<(Option<String>, Option<String>, bool), Error> {
        if self.cli_done {
            return Ok((None, None, true));
        }
        let stream = match self.cli_stream.as_mut() {
            Some(s) => s,
            None => return Ok((None, None, true)),
        };
        let provider = stream.provider;
        loop {
            let mut read = FrameRead {
                diagnostics: &mut self.stream_diagnostics,
                returned: false,
                stage: "cli_frame_read",
            };
            let next = stream.next_line().await;
            read.returned = true;
            drop(read);
            let line = match next {
                Some(Ok(l)) => l,
                Some(Err(e)) if e.kind() == std::io::ErrorKind::UnexpectedEof => {
                    self.cli_done = true;
                    self.cli_raise_if_empty_with_stderr().await?;
                    return Ok((None, None, true));
                }
                Some(Err(e)) => {
                    self.stream_diagnostics.body_errors =
                        self.stream_diagnostics.body_errors.saturating_add(1);
                    let cause = match e.kind() {
                        std::io::ErrorKind::TimedOut => "io_timeout",
                        std::io::ErrorKind::PermissionDenied => "io_permission_denied",
                        _ => "io_error",
                    };
                    self.stream_diagnostics.emit(
                        &response_events::FAILED,
                        if e.kind() == std::io::ErrorKind::TimedOut {
                            "cli_read_timeout"
                        } else {
                            "cli_read_failed"
                        },
                        "cli_frame_read",
                        Some(cause),
                    );
                    return Err(Error::msg(format!("CLI stream error: {e}")));
                }
                None => {
                    self.cli_done = true;
                    self.stream_diagnostics.emit(
                        &response_events::PROGRESS,
                        "cli_stdout_closed",
                        "cli_frame_read",
                        None,
                    );
                    self.cli_raise_if_empty_with_stderr().await?;
                    return Ok((None, None, true));
                }
            };

            self.stream_diagnostics.data_frames =
                self.stream_diagnostics.data_frames.saturating_add(1);
            self.stream_diagnostics.body_bytes = self
                .stream_diagnostics
                .body_bytes
                .saturating_add(line.len() as u64);
            if stream.verbose_trace_stream {
                self.stream_diagnostics.emit(
                    &response_events::PROGRESS,
                    "cli_frame",
                    "cli_frame_read",
                    None,
                );
            }

            let value = match serde_json::from_str::<serde_json::Value>(&line) {
                Ok(value) if value.is_object() => value,
                Ok(_) => {
                    self.stream_diagnostics.emit(
                        &response_events::DEGRADED,
                        "cli_frame_shape",
                        "cli_parse",
                        None,
                    );
                    continue;
                }
                Err(error) => {
                    self.stream_diagnostics.emit(
                        &response_events::DEGRADED,
                        "json_not_decoded",
                        "cli_parse",
                        Some(response_events::json_error_reason(&error)),
                    );
                    continue;
                }
            };
            let frame = parse_cli_value(provider, &value, &mut self.cli_parse_state);
            if let Some(err) = frame.error {
                self.stream_diagnostics.emit(
                    &response_events::FAILED,
                    "cli_provider_error",
                    "cli_parse",
                    None,
                );
                return Err(Error::msg(err));
            }
            if !frame.tool_calls.is_empty() {
                self.cli_direct_tool_calls.extend(frame.tool_calls);
            }
            if !frame.tool_lifecycle.is_empty() {
                self.cli_tool_lifecycle_pending.extend(frame.tool_lifecycle);
            }
            if let Some(usage) = frame.usage {
                self.token_usage = Some(usage);
            }
            if let Some(cost) = frame.total_cost_usd {
                self.provider_cost_usd = Some(cost);
            }
            if let Some(model) = frame.model {
                self.cli_model = Some(model);
            }

            let text_token = frame.text_delta.as_deref().and_then(|delta| {
                let emitted = merge_streaming_response_chunk(&mut self.response, delta)?;
                self.saw_response_content = true;
                Some(emitted)
            });

            let mut thinking_token = None;
            if let Some(delta) = frame.thinking_delta {
                if !delta.is_empty() {
                    match self.thinking {
                        Some(ref mut t) => t.push_str(&delta),
                        None => self.thinking = Some(delta.clone()),
                    }
                    self.saw_thinking_content = true;
                    thinking_token = Some(delta);
                }
            }

            if frame.done {
                self.cli_done = true;
                self.stream_diagnostics.emit(
                    &response_events::PROGRESS,
                    "cli_completion_marker",
                    "cli_parse",
                    None,
                );
                self.cli_raise_if_empty_with_stderr().await?;
                return Ok((text_token, thinking_token, true));
            }

            if text_token.is_some()
                || thinking_token.is_some()
                || !self.cli_direct_tool_calls.is_empty()
                || !self.cli_tool_lifecycle_pending.is_empty()
            {
                return Ok((text_token, thinking_token, false));
            }
        }
    }

    #[cfg(feature = "llm-cli")]
    fn cli_visible_output_seen(&self) -> bool {
        self.saw_response_content || !self.cli_direct_tool_calls.is_empty()
    }

    #[cfg(feature = "llm-cli")]
    async fn cli_raise_if_empty_with_stderr(&mut self) -> Result<(), Error> {
        if self.cli_visible_output_seen() {
            return Ok(());
        }
        if let Some(stream) = self.cli_stream.as_mut() {
            stream.ensure_finished().await;
            if let Some(msg) = stream.cli_failure_message() {
                self.stream_diagnostics.emit(
                    &response_events::FAILED,
                    "cli_process_failed",
                    "cli_process_exit",
                    None,
                );
                return Err(Error::msg(msg));
            }
        }
        Ok(())
    }

    /// Parse HTTP SSE (Server-Sent Events) chat stream format.
    /// Used by vLLM, SGLang, and MAX.
    #[cfg(feature = "llm-api")]
    pub async fn next_token_http_sse(&mut self) -> Result<(Option<String>, bool), Error> {
        let result = self.next_token_http_sse_inner().await;
        if let Ok((response, done)) = &result {
            self.stream_diagnostics.observe_output(
                response.as_deref(),
                None,
                *done,
                self.token_usage.as_ref(),
            );
        }
        result
    }

    /// Decode OpenRouter events across arbitrary HTTP body frame boundaries.
    #[cfg(feature = "llm-api")]
    async fn next_openrouter_frame(&mut self) -> Result<Option<Vec<u8>>, Error> {
        loop {
            let pending = self.openrouter_sse_pending.as_mut().expect("OpenRouter buffer");
            let separator = [
                pending.windows(2).position(|w| w == b"\n\n").map(|i| (i, 2)),
                pending.windows(4).position(|w| w == b"\r\n\r\n").map(|i| (i, 4)),
            ].into_iter().flatten().min_by_key(|(i, _)| *i);
            if let Some((end, size)) = separator {
                let event: Vec<u8> = pending.drain(..end + size).collect();
                let mut data = Vec::new();
                for line in event[..end].split(|b| *b == b'\n') {
                    let line = line.strip_suffix(b"\r").unwrap_or(line);
                    if let Some(value) = line.strip_prefix(b"data:") {
                        let value = value.strip_prefix(b" ").unwrap_or(value);
                        if !data.is_empty() { data.push(b'\n'); }
                        data.extend_from_slice(value);
                    }
                }
                if data.is_empty() { continue; } // Comments and keepalives.
                return Ok(Some(data));
            }
            if pending.len() > 16 * 1024 * 1024 {
                return Err(Error::msg("OpenRouter response event exceeds size limit"));
            }
            match self.next_frame().await? {
                Some(bytes) => self.openrouter_sse_pending.as_mut().unwrap().extend_from_slice(&bytes),
                None => {
                    let pending = self.openrouter_sse_pending.as_mut().unwrap();
                    if pending.is_empty() { return Ok(None); }
                    // Nonstreaming responses are a single JSON body without SSE delimiters.
                    return Ok(Some(std::mem::take(pending)));
                }
            }
        }
    }

    #[cfg(feature = "llm-api")]
    async fn next_token_http_sse_inner(&mut self) -> Result<(Option<String>, bool), Error> {
        if let Some(status) = self.http_status.filter(|status| *status >= 400) {
            return Err(self.http_status_failure(status).await);
        }
        let frame = if self.openrouter_sse_pending.is_some() {
            self.next_openrouter_frame().await
        } else {
            self.next_frame().await
        };
        match frame {
            Err(_error) => {
                self.mark_incomplete_stream();
                Err(Error::msg("model provider response stream was interrupted"))
            }
            Ok(None) if self.http_status.is_some() && !self.response_complete => {
                self.mark_incomplete_stream();
                Err(Error::msg(
                    "model provider response ended before its completion marker",
                ))
            }
            Ok(None) => Ok((None, true)),
            Ok(Some(bytes)) => {
                // Parse SSE format: "data: {...}\n\n" or "data: [DONE]\n\n"
                match String::from_utf8(bytes) {
                    Err(e) => {
                        self.stream_diagnostics.emit(
                            &response_events::FAILED,
                            "invalid_utf8",
                            "sse_decode",
                            None,
                        );
                        Err(Error::msg(format!(
                            "Error parsing UTF-8: {:?}",
                            e.to_string()
                        )))
                    }
                    Ok(text) => {
                        // Handle SSE format
                        let text = text.trim();

                        // Check for [DONE] signal
                        if text.strip_prefix("data: ").unwrap_or(text).trim() == "[DONE]" {
                            self.response_complete = true;
                            self.stream_diagnostics.emit(
                                &response_events::PROGRESS,
                                "completion_marker",
                                "token_decode",
                                None,
                            );
                            return Ok((None, true));
                        }

                        // Remove "data: " prefix if present
                        let json_text = text.strip_prefix("data: ").unwrap_or(text);

                        if json_text.is_empty() {
                            return Ok((None, false));
                        }

                        // Parse JSON
                        match serde_json::from_str::<Value>(json_text) {
                            Err(error) => {
                                self.stream_diagnostics.emit(
                                    &response_events::DEGRADED,
                                    "json_not_decoded",
                                    "sse_decode",
                                    Some(response_events::json_error_reason(&error)),
                                );
                                // Preserve the existing skip-on-invalid/incomplete-chunk behavior.
                                Ok((None, false))
                            }
                            Ok(value) => {
                                let error_message = value.as_object().and_then(|map| {
                                    map.get("error").map(|error| {
                                        error
                                            .as_str()
                                            .map(str::to_string)
                                            .unwrap_or_else(|| error.to_string())
                                    })
                                });
                                if let Some(message) = error_message {
                                    return Err(if self.mark_provider_error_payload(&message) {
                                        Error::msg(
                                            "model provider rejected the request because its context limit was exceeded",
                                        )
                                    } else {
                                        Error::msg("model provider returned an error")
                                    });
                                }
                                log_transport_line(
                                    self.verbose_trace_stream,
                                    "http_chat_sse data",
                                    json_text,
                                );
                                if sse_choice_has_tool_calls_in_payload(&value) {
                                    append_raw_tool_calls_transport_line(
                                        &mut self.tool_calls_wire_log,
                                        json_text.to_string(),
                                    );
                                }
                                match value {
                                    Value::Object(map) => {
                                        // Common chat/completions shape: {"choices": [{"text": "...", "finish_reason": null}]}
                                        let mut token = None;
                                        let mut done = false;

                                        if let Some(Value::Array(choices)) = map.get("choices") {
                                            if let Some(Value::Object(choice)) = choices.first() {
                                                // For completions endpoint
                                                if let Some(Value::String(text)) =
                                                    choice.get("text")
                                                {
                                                    token =
                                                        self.append_response_chunk(text.as_str());
                                                }

                                                // For chat completions endpoint (delta format)
                                                if let Some(Value::Object(delta)) =
                                                    choice.get("delta")
                                                {
                                                    if let Some(Value::String(content)) =
                                                        delta.get("content")
                                                    {
                                                        token = self.append_response_chunk(
                                                            content.as_str(),
                                                        );
                                                    }

                                                    // Parse thinking if present (extended format)
                                                    if let Some(Value::String(thinking_text)) =
                                                        delta.get("thinking").or_else(|| delta.get("reasoning")).or_else(|| delta.get("reasoning_content"))
                                                    {
                                                        match self.thinking {
                                                            Some(ref mut thinking) => thinking
                                                                .push_str(thinking_text.as_str()),
                                                            None => {
                                                                self.thinking =
                                                                    Some(thinking_text.to_owned());
                                                            }
                                                        }
                                                        self.saw_thinking_content = true;
                                                    }

                                                    if let Some(Value::Array(tc_arr)) =
                                                        delta.get("tool_calls")
                                                    {
                                                        merge_streaming_tool_delta(
                                                            &mut self.streaming_tool_fragments,
                                                            tc_arr,
                                                        );
                                                    }
                                                }

                                                // Non-stream (or final) chat completion: `message` object
                                                if let Some(Value::Object(message)) =
                                                    choice.get("message")
                                                {
                                                    if let Some(Value::String(text)) =
                                                        message.get("content")
                                                    {
                                                        if let Some(emitted) = self
                                                            .append_response_chunk(text.as_str())
                                                        {
                                                            token = Some(emitted);
                                                        }
                                                    }
                                                    if let Some(Value::Array(tc_arr)) =
                                                        message.get("tool_calls")
                                                    {
                                                        let parsed = parse_tool_calls_array(tc_arr);
                                                        if !parsed.is_empty() {
                                                            self.direct_tool_calls = parsed;
                                                        }
                                                    }
                                                }

                                                if let Some(reasoning) = choice.get("message")
                                                    .and_then(|m| m.get("reasoning").or_else(|| m.get("reasoning_content")))
                                                    .and_then(Value::as_str)
                                                {
                                                    if !reasoning.is_empty() {
                                                        self.thinking.get_or_insert_with(String::new).push_str(reasoning);
                                                        self.saw_thinking_content = true;
                                                    }
                                                }

                                                // Check finish_reason
                                                if let Some(finish_reason) =
                                                    choice.get("finish_reason")
                                                {
                                                    done = !finish_reason.is_null();
                                                    if let Value::String(s) = finish_reason {
                                                        if s == "tool_calls" {
                                                            done = true;
                                                        }
                                                    }
                                                }
                                            }
                                        }

                                        if let Some(Value::Object(usage)) = map.get("usage") {
                                            if let Some(cost) = usage.get("cost").and_then(|v| v.as_f64()) {
                                                self.provider_cost_usd = Some(cost);
                                            }
                                            let prompt_tokens = usage
                                                .get("prompt_tokens")
                                                .and_then(|v| v.as_u64())
                                                .map(|v| v as usize);
                                            let completion_tokens = usage
                                                .get("completion_tokens")
                                                .and_then(|v| v.as_u64())
                                                .map(|v| v as usize);
                                            let total_tokens = usage
                                                .get("total_tokens")
                                                .and_then(|v| v.as_u64())
                                                .map(|v| v as usize);
                                            self.token_usage = Some(TokenUsage {
                                                prompt_tokens,
                                                completion_tokens,
                                                total_tokens,
                                            });
                                        }

                                        if done {
                                            self.response_complete = true;
                                            self.stream_diagnostics.emit(
                                                &response_events::PROGRESS,
                                                "completion_marker",
                                                "token_decode",
                                                None,
                                            );
                                        }
                                        // OpenRouter sends a separate usage chunk after the finish reason.
                                        let wait_for_usage = self.openrouter_sse_pending.is_some() && map.get("usage").is_none();
                                        Ok((token, done && !wait_for_usage))
                                    }
                                    _ => Ok((None, false)),
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    /// Consumes the stream and returns the full accumulated response when done.
    #[cfg(feature = "llm-api")]
    pub async fn get_stream_response(&mut self) -> Option<&str> {
        let mut empty_count = 0;

        loop {
            let next = self.next_token().await;

            match next {
                Ok((token, done)) => {
                    match token {
                        None => {
                            empty_count += 1;
                        }
                        Some(_token) => {
                            empty_count = 0;
                        }
                    }

                    if done {
                        self.stream_diagnostics.emit(
                            &response_events::PROGRESS,
                            "drain_completed",
                            "drain",
                            None,
                        );
                        break;
                    }
                    if empty_count > 5 {
                        self.stream_diagnostics.emit(
                            &response_events::DEGRADED,
                            "empty_token_limit",
                            "drain",
                            None,
                        );
                        break;
                    }
                }
                Err(e) => {
                    let _ = e;
                    self.stream_diagnostics.emit(
                        &response_events::FAILED,
                        "drain_failed",
                        "drain",
                        None,
                    );
                    break;
                }
            }
        }

        self.get_response()
    }

    /// Returns the accumulated response without streaming.
    ///
    /// Without `llm-api`, there is no stream body. This returns the stored response text.
    #[cfg(not(feature = "llm-api"))]
    pub async fn get_stream_response(&mut self) -> Option<&str> {
        self.get_response()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_from_string() {
        let prompt = "What is the capital of France?".to_string();
        let response = "Paris".to_string();

        let model_response = ModelResponse::from_string(prompt.clone(), response.clone());

        assert_eq!(model_response.prompt, prompt);
        assert_eq!(model_response.get_response(), Some("Paris"));
    }

    #[test]
    fn test_get_response_some() {
        let prompt = "Test prompt".to_string();
        let response = "Test response".to_string();

        let model_response = ModelResponse::from_string(prompt, response);

        assert_eq!(model_response.get_response(), Some("Test response"));
    }

    #[test]
    fn test_get_response_none() {
        let model_response = ModelResponse {
            #[cfg(any(feature = "llm-api", feature = "llm-cli"))]
            stream_diagnostics: ResponseDiagnostics::default(),
            prompt: "Test".to_string(),
            response: None,
            thinking: None,
            saw_response_content: false,
            saw_thinking_content: false,
            #[cfg(feature = "llm-api")]
            http_status: None,
            failure_kind: None,
            provider_failure: None,
            #[cfg(feature = "llm-api")]
            response_complete: false,
            #[cfg(feature = "llm-api")]
            verbose_trace_stream: false,
            #[cfg(feature = "llm-api")]
            response_stream: None,
            #[cfg(feature = "llm-api")]
            openrouter_sse_pending: None,
            #[cfg(feature = "llm-api")]
            first_chunk_logged: false,
            conversation_context: None,
            token_usage: None,
            #[cfg(feature = "llm-api")]
            streaming_tool_fragments: BTreeMap::new(),
            #[cfg(feature = "llm-api")]
            direct_tool_calls: Vec::new(),
            #[cfg(feature = "llm-api")]
            ollama_tool_accum: BTreeMap::new(),
            #[cfg(feature = "llm-api")]
            tool_calls_wire_log: Vec::new(),
            #[cfg(feature = "llm-cli")]
            cli_stream: None,
            #[cfg(feature = "llm-cli")]
            cli_parse_state: CliParseState::default(),
            #[cfg(feature = "llm-cli")]
            cli_direct_tool_calls: Vec::new(),
            #[cfg(feature = "llm-cli")]
            cli_done: false,
            #[cfg(feature = "llm-cli")]
            cli_tool_lifecycle_pending: Vec::new(),
            #[cfg(any(feature = "llm-api", feature = "llm-cli"))]
            provider_cost_usd: None,
            #[cfg(feature = "llm-cli")]
            cli_model: None,
        };

        assert_eq!(model_response.get_response(), None);
    }

    #[test]
    fn test_model_response_structure() {
        let prompt = "Hello".to_string();
        let response = "World".to_string();

        let pr = ModelResponse::from_string(prompt.clone(), response.clone());

        // Verify internal structure
        assert_eq!(pr.prompt, "Hello");
        assert!(pr.response.is_some());
        assert_eq!(pr.response.unwrap(), "World");
        assert!(pr.thinking.is_none());
    }

    #[test]
    fn test_model_response_with_thinking() {
        let prompt = "Solve: 2+2".to_string();
        let response = "4".to_string();
        let thinking = "Let me break this down: 2 plus 2 equals 4".to_string();

        let pr = ModelResponse::from_string_with_thinking(prompt, response, thinking);

        assert_eq!(pr.get_response(), Some("4"));
        assert_eq!(
            pr.get_thinking(),
            Some("Let me break this down: 2 plus 2 equals 4")
        );
    }

    #[test]
    fn test_get_thinking_none() {
        let pr = ModelResponse::from_string("Test".to_string(), "Response".to_string());
        assert_eq!(pr.get_thinking(), None);
    }

    #[test]
    fn dedupe_repeated_text_halves_identical_content() {
        let doubled = "Pi to 17 decimal places is 3.14159265358979323.Pi to 17 decimal places is 3.14159265358979323.";
        assert_eq!(
            dedupe_repeated_text(doubled),
            "Pi to 17 decimal places is 3.14159265358979323."
        );
    }

    #[cfg(any(feature = "llm-api", feature = "llm-cli"))]
    #[test]
    fn merge_streaming_response_chunk_skips_full_replay() {
        let mut response = Some("Hello world".to_string());
        assert!(merge_streaming_response_chunk(&mut response, "Hello world").is_none());
        assert_eq!(response.as_deref(), Some("Hello world"));
    }

    #[cfg(any(feature = "llm-api", feature = "llm-cli"))]
    #[test]
    fn merge_streaming_response_chunk_appends_incremental() {
        let mut response = Some("Hello ".to_string());
        assert_eq!(
            merge_streaming_response_chunk(&mut response, "world"),
            Some("world".into())
        );
        assert_eq!(response.as_deref(), Some("Hello world"));
    }

    #[cfg(any(feature = "llm-api", feature = "llm-cli"))]
    #[test]
    fn merge_streaming_response_chunk_handles_cumulative() {
        let mut response = Some("The word".to_string());
        assert_eq!(
            merge_streaming_response_chunk(&mut response, "The word google"),
            Some(" google".into())
        );
        assert_eq!(response.as_deref(), Some("The word google"));
    }

    #[cfg(any(feature = "llm-api", feature = "llm-cli"))]
    #[test]
    fn merge_streaming_response_chunk_skips_redundant_suffix() {
        let mut response = Some("Hello world".to_string());
        assert!(merge_streaming_response_chunk(&mut response, " world").is_none());
    }

    #[cfg(feature = "llm-api")]
    #[test]
    fn test_parse_buffered_json_payload_parses_complete_json() {
        let payload = br#"{"message":{"content":"OK","thinking":"step"},"done":true}"#;
        let parsed = parse_buffered_json_payload(payload).unwrap();
        assert!(parsed.is_some());
        let value = parsed.unwrap();
        assert_eq!(value["message"]["content"], "OK");
        assert_eq!(value["message"]["thinking"], "step");
    }

    #[cfg(feature = "llm-api")]
    #[test]
    fn test_parse_buffered_json_payload_returns_none_for_partial_json() {
        let payload = br#"{"message":{"content":"OK""#;
        let parsed = parse_buffered_json_payload(payload).unwrap();
        assert!(parsed.is_none());
    }

    // Note: Testing next_token(), next_token_http_sse(), and stream-related methods
    // would require mocking the BodyBytes stream, which is complex.
    // These are better tested with integration tests or manual testing.
    // However, we can test the logic of parsing different formats with unit tests
    // if we refactor the parsing logic into separate pure functions.

    #[test]
    fn test_model_response_empty_string() {
        let prompt = String::new();
        let response = String::new();

        let pr = ModelResponse::from_string(prompt, response);

        assert_eq!(pr.get_response(), Some(""));
    }

    #[test]
    fn test_model_response_with_special_characters() {
        let prompt = "Test with\nnewlines\tand\ttabs".to_string();
        let response = "Response with \"quotes\" and 'apostrophes'".to_string();

        let pr = ModelResponse::from_string(prompt.clone(), response.clone());

        assert_eq!(pr.prompt, prompt);
        assert_eq!(
            pr.get_response(),
            Some("Response with \"quotes\" and 'apostrophes'")
        );
    }

    #[test]
    fn test_model_response_unicode() {
        let prompt = "日本語のテスト".to_string();
        let response = "こんにちは世界 🌍".to_string();

        let pr = ModelResponse::from_string(prompt.clone(), response.clone());

        assert_eq!(pr.prompt, prompt);
        assert_eq!(pr.get_response(), Some("こんにちは世界 🌍"));
    }

    #[test]
    fn test_model_response_large_text() {
        let prompt = "A".repeat(10000);
        let response = "B".repeat(50000);

        let pr = ModelResponse::from_string(prompt.clone(), response.clone());

        assert_eq!(pr.prompt.len(), 10000);
        assert_eq!(pr.get_response().unwrap().len(), 50000);
    }

    #[test]
    fn test_token_usage_default() {
        let usage = TokenUsage::default();
        assert!(usage.prompt_tokens.is_none());
        assert!(usage.completion_tokens.is_none());
        assert!(usage.total_tokens.is_none());
    }

    #[test]
    fn test_token_usage_clone() {
        let usage = TokenUsage {
            prompt_tokens: Some(100),
            completion_tokens: Some(50),
            total_tokens: Some(150),
        };
        let cloned = usage.clone();
        assert_eq!(cloned.prompt_tokens, Some(100));
        assert_eq!(cloned.completion_tokens, Some(50));
        assert_eq!(cloned.total_tokens, Some(150));
    }

    #[test]
    fn test_get_token_usage_none_when_not_set() {
        let pr = ModelResponse::from_string("prompt".into(), "response".into());
        assert!(pr.get_token_usage().is_none());
    }

    #[test]
    fn test_get_token_usage_when_set() {
        let mut pr = ModelResponse::from_string("prompt".into(), "response".into());
        pr.token_usage = Some(TokenUsage {
            prompt_tokens: Some(10),
            completion_tokens: Some(5),
            total_tokens: Some(15),
        });
        let usage = pr.get_token_usage().unwrap();
        assert_eq!(usage.prompt_tokens, Some(10));
        assert_eq!(usage.completion_tokens, Some(5));
    }

    #[test]
    fn test_get_token_usage_or_estimate_returns_real_when_available() {
        let mut pr = ModelResponse::from_string("prompt".into(), "response".into());
        pr.token_usage = Some(TokenUsage {
            prompt_tokens: Some(42),
            completion_tokens: Some(10),
            total_tokens: Some(52),
        });
        let usage = pr.get_token_usage_or_estimate();
        assert_eq!(usage.prompt_tokens, Some(42));
        assert_eq!(usage.completion_tokens, Some(10));
        assert_eq!(usage.total_tokens, Some(52));
    }

    #[test]
    fn test_get_token_usage_or_estimate_falls_back_to_estimation() {
        let pr = ModelResponse::from_string("hello world".into(), "goodbye".into());
        assert!(pr.token_usage.is_none());
        let usage = pr.get_token_usage_or_estimate();
        assert!(usage.prompt_tokens.is_some());
        assert!(usage.completion_tokens.is_some());
        assert!(usage.total_tokens.is_some());
        assert!(usage.prompt_tokens.unwrap() > 0);
    }

    #[test]
    fn test_from_string_has_no_token_usage() {
        let pr = ModelResponse::from_string("p".into(), "r".into());
        assert!(pr.token_usage.is_none());
    }

    #[test]
    fn test_from_string_with_thinking_has_no_token_usage() {
        let pr = ModelResponse::from_string_with_thinking("p".into(), "r".into(), "t".into());
        assert!(pr.token_usage.is_none());
    }

    #[cfg(feature = "llm-api")]
    #[test]
    fn parse_tool_calls_top_level_name_and_object_arguments() {
        let v = serde_json::json!([{
            "id": "call_a",
            "type": "function",
            "name": "memory_search",
            "arguments": {"query": "session-state", "scope": "all"}
        }]);
        let out = parse_tool_calls_array(v.as_array().unwrap());
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].name, "memory_search");
        let args: Value = serde_json::from_str(&out[0].arguments).unwrap();
        assert_eq!(args["query"], "session-state");
        assert_eq!(args["scope"], "all");
    }

    #[cfg(feature = "llm-api")]
    #[test]
    fn parse_tool_calls_function_name_empty_uses_top_level_name() {
        let v = serde_json::json!([{
            "id": "x",
            "type": "function",
            "name": "echo_fixture",
            "function": {"name": "", "arguments": "{\"msg\":\"hi\"}"}
        }]);
        let out = parse_tool_calls_array(v.as_array().unwrap());
        assert_eq!(out[0].name, "echo_fixture");
    }

    #[cfg(feature = "llm-api")]
    #[test]
    fn parse_tool_calls_function_tool_name_when_name_missing() {
        let v = serde_json::json!([{
            "id": "c1",
            "type": "function",
            "function": {"tool_name": "read_file", "arguments": "{\"path\":\"a\"}"}
        }]);
        let out = parse_tool_calls_array(v.as_array().unwrap());
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].name, "read_file");
    }

    #[cfg(feature = "llm-api")]
    #[test]
    fn parse_tool_calls_top_level_tool_name_when_function_name_empty() {
        let v = serde_json::json!([{
            "id": "c1",
            "type": "function",
            "tool_name": "list_tools",
            "function": {"name": "", "arguments": "{}"}
        }]);
        let out = parse_tool_calls_array(v.as_array().unwrap());
        assert_eq!(out[0].name, "list_tools");
    }

    #[cfg(feature = "llm-api")]
    #[test]
    fn merge_tool_arguments_strings_merges_objects() {
        let m = merge_tool_arguments_strings(r#"{"a":1}"#, r#"{"b":2}"#);
        let o: Value = serde_json::from_str(&m).unwrap();
        assert_eq!(o["a"], 1);
        assert_eq!(o["b"], 2);
    }

    #[cfg(feature = "llm-api")]
    #[test]
    fn merge_ollama_accum_preserves_name_across_frames() {
        let mut accum = BTreeMap::new();
        merge_ollama_parsed_into_accum(
            &mut accum,
            vec![ToolCall {
                id: "c1".into(),
                name: "memory_search".into(),
                arguments: "{}".into(),
            }],
        );
        merge_ollama_parsed_into_accum(
            &mut accum,
            vec![ToolCall {
                id: "c1".into(),
                name: String::new(),
                arguments: r#"{"query":"path"}"#.into(),
            }],
        );
        let acc = accum.get("c1").expect("merged");
        assert_eq!(acc.name, "memory_search");
        let args: Value = serde_json::from_str(&acc.arguments).unwrap();
        assert_eq!(args["query"], "path");
    }

    #[cfg(feature = "llm-api")]
    #[test]
    fn merge_streaming_tool_delta_accepts_object_arguments() {
        let mut fr = BTreeMap::new();
        let delta = serde_json::json!([{
            "index": 0,
            "id": "call_z",
            "function": {"name": "t", "arguments": {"k": 1}}
        }]);
        merge_streaming_tool_delta(&mut fr, delta.as_array().unwrap());
        let f = fr.get(&0).unwrap();
        assert_eq!(f.name.as_deref(), Some("t"));
        assert!(f.arguments.contains("\"k\":1"));
    }

    #[cfg(feature = "llm-api")]
    #[test]
    fn merge_streaming_tool_delta_accepts_function_tool_name() {
        let mut fr = BTreeMap::new();
        let delta = serde_json::json!([{
            "index": 0,
            "id": "call_z",
            "function": {"tool_name": "grep_files", "arguments": "{\"q\":\"x\"}"}
        }]);
        merge_streaming_tool_delta(&mut fr, delta.as_array().unwrap());
        let f = fr.get(&0).unwrap();
        assert_eq!(f.name.as_deref(), Some("grep_files"));
    }

    #[cfg(feature = "llm-api")]
    #[test]
    fn take_tool_calls_emits_stream_fragment_with_id_and_args_but_no_name() {
        let mut mr = ModelResponse::from_string("p".into(), "r".into());
        mr.streaming_tool_fragments.insert(
            0,
            StreamingToolCallFragment {
                id: Some("id1".into()),
                name: None,
                arguments: r#"{"msg":"x"}"#.into(),
            },
        );
        let tc = mr.take_tool_calls();
        assert_eq!(tc.len(), 1);
        assert_eq!(tc[0].id, "id1");
        assert!(tc[0].name.is_empty());
        assert_eq!(tc[0].arguments, r#"{"msg":"x"}"#);
    }

    #[cfg(feature = "llm-api")]
    #[test]
    fn provider_http_status_maps_to_bounded_retry_metadata() {
        let cases = [
            (
                413,
                ProviderFailureClass::ContextOverflow,
                ProviderRetryClass::AfterContextCompaction,
            ),
            (
                429,
                ProviderFailureClass::RateLimited,
                ProviderRetryClass::Backoff,
            ),
            (
                503,
                ProviderFailureClass::Transient,
                ProviderRetryClass::Backoff,
            ),
            (
                400,
                ProviderFailureClass::Permanent,
                ProviderRetryClass::Never,
            ),
        ];

        for (status, expected_class, expected_retry) in cases {
            let retry_after = (status == 429).then(|| "2".to_string());
            let metadata = provider_http_failure(status, retry_after.clone());
            assert_eq!(metadata.status, Some(status));
            assert_eq!(metadata.class, expected_class);
            assert_eq!(metadata.retry_class, expected_retry);
            assert_eq!(metadata.request_delivery, RequestDelivery::Confirmed);
            assert_eq!(metadata.retry_after, retry_after);
        }

        let unknown = ProviderFailureMetadata::transport_unknown();
        assert_eq!(unknown.class, ProviderFailureClass::TransportUnknown);
        assert_eq!(unknown.request_delivery, RequestDelivery::Unknown);
        assert_eq!(unknown.retry_class, ProviderRetryClass::Unknown);
    }

    #[cfg(feature = "llm-api")]
    #[tokio::test]
    async fn ollama_ndjson_error_envelope_classifies_context_overflow_without_leaking_body() {
        let body = concat!(
            r#"{"error":"model context window exceeded: requested prompt is too long"}"#,
            "\n"
        );
        let mut response = ModelResponse::from_stream(
            "prompt".into(),
            ProductOSResponse::from_body(BodyBytes::from(body), "fixture://ollama".into()),
            false,
        );

        let error = response
            .next_token_full()
            .await
            .expect_err("Ollama error frame should fail the response");

        assert_eq!(
            error.to_string(),
            "model provider rejected the request because its context limit was exceeded"
        );
        let failure = response
            .provider_failure_metadata()
            .expect("provider error metadata");
        assert_eq!(failure.class, ProviderFailureClass::ContextOverflow);
        assert_eq!(failure.status, Some(200));
        assert_eq!(failure.request_delivery, RequestDelivery::Confirmed);
        assert_eq!(
            failure.retry_class,
            ProviderRetryClass::AfterContextCompaction
        );
    }

    #[cfg(feature = "llm-api")]
    #[tokio::test]
    async fn openai_compatible_sse_error_envelope_classifies_context_overflow_without_leaking_body()
    {
        let body = concat!(
            "data: ",
            r#"{"error":{"type":"invalid_request_error","code":"context_length_exceeded","message":"private prompt detail: exceeds the model context"}}"#,
            "\n\n"
        );
        let mut response = ModelResponse::from_stream(
            "prompt".into(),
            ProductOSResponse::from_body(
                BodyBytes::from(body),
                "fixture://openai-compatible".into(),
            ),
            false,
        );

        let error = response
            .next_token_http_sse()
            .await
            .expect_err("OpenAI-compatible error event should fail the response");

        assert_eq!(
            error.to_string(),
            "model provider rejected the request because its context limit was exceeded"
        );
        assert!(!error.to_string().contains("private prompt detail"));
        let failure = response
            .provider_failure_metadata()
            .expect("provider error metadata");
        assert_eq!(failure.class, ProviderFailureClass::ContextOverflow);
        assert_eq!(failure.status, Some(200));
        assert_eq!(failure.request_delivery, RequestDelivery::Confirmed);
        assert_eq!(
            failure.retry_class,
            ProviderRetryClass::AfterContextCompaction
        );
    }

    #[cfg(feature = "llm-api")]
    #[test]
    fn context_overflow_detection_recognizes_provider_envelope_text() {
        assert!(context_overflow_message(
            400,
            r#"{"error":{"type":"context_length_exceeded"}}"#
        ));
        assert!(context_overflow_message(413, "request entity too large"));
        assert!(!context_overflow_message(400, "invalid API key"));
    }
}

#[cfg(all(test, feature = "llm-cli", unix))]
mod cli_diagnostic_tests {
    use super::*;
    use crate::llm::cli::CliProvider;
    use product_os_log_trace::{
        EmitError, Event, EventContext, EventHook, FieldValue, Identifier, LogTrace,
    };
    use std::sync::{Arc, Mutex};

    #[derive(Clone, Default)]
    struct Capture(Arc<Mutex<Vec<(String, String, Option<Identifier>, String)>>>);

    impl EventHook for Capture {
        fn emit(&self, event: &Event<'_>) -> Result<(), EmitError> {
            event.validate().unwrap();
            let reason = event
                .fields
                .iter()
                .find_map(|field| match (field.key, field.value) {
                    ("reason", FieldValue::Code(value)) => Some(value.to_owned()),
                    _ => None,
                })
                .unwrap();
            let fields = format!("{:?}", event.fields);
            assert!(!fields.contains("PRIVATE_PAYLOAD"));
            self.0.lock().unwrap().push((
                event.descriptor.code.as_str().to_owned(),
                reason,
                event.context.trace_id,
                fields,
            ));
            Ok(())
        }
    }

    fn response(
        receiver: tokio::sync::mpsc::Receiver<std::io::Result<String>>,
        child: tokio::process::Child,
        capture: Capture,
    ) -> ModelResponse {
        let stream = CliStdoutStream::new(
            receiver,
            child,
            CliProvider::Codex,
            true,
            0,
            0,
            Arc::new(Mutex::new("PRIVATE_PAYLOAD".into())),
        );
        ModelResponse::from_cli_stream("PRIVATE_PAYLOAD".into(), stream)
            .with_log_trace(LogTrace::new(capture))
            .with_event_context(EventContext {
                request_id: None,
                trace_id: Some(Identifier([7; 16])),
                span_id: None,
                operation_id: None,
            })
    }

    #[tokio::test]
    async fn cli_frames_report_safe_parse_and_completion_outcomes() {
        let capture = Capture::default();
        let (sender, receiver) = tokio::sync::mpsc::channel(4);
        for line in [
            "PRIVATE_PAYLOAD",
            "42",
            r#"{"type":"item.completed","item":{"type":"agent_message","text":"PRIVATE_PAYLOAD"}}"#,
            r#"{"type":"turn.completed"}"#,
        ] {
            sender.send(Ok(line.into())).await.unwrap();
        }
        drop(sender);
        let child = tokio::process::Command::new("sh")
            .args(["-c", "exit 0"])
            .spawn()
            .unwrap();
        let mut response = response(receiver, child, capture.clone());
        assert_eq!(
            response.next_token_full().await.unwrap().0.as_deref(),
            Some("PRIVATE_PAYLOAD")
        );
        assert!(response.next_token_full().await.unwrap().2);
        let rows = capture.0.lock().unwrap();
        assert!(rows.iter().all(|row| row.2 == Some(Identifier([7; 16]))));
        for reason in [
            "json_not_decoded",
            "cli_frame_shape",
            "cli_frame",
            "cli_completion_marker",
        ] {
            assert!(rows.iter().any(|row| row.1 == reason), "missing {reason}");
        }
    }

    #[tokio::test]
    #[cfg(feature = "llm-codex-cli")]
    async fn cli_runner_reports_setup_failures_through_its_host_hook() {
        use crate::llm::backends::codex_cli::CodexCli;
        use crate::llm::model::{ChatMessage, Model, NoopModel};
        use crate::llm::model_runner::ModelRunner;
        use crate::llm::parameters::Parameters;

        let directory = tempfile::tempdir().unwrap();
        for (binary, expected) in [
            (
                directory.path().join("PRIVATE_PAYLOAD"),
                "cli_binary_unavailable",
            ),
            (directory.path().to_owned(), "cli_spawn_failed"),
        ] {
            let capture = Capture::default();
            let mut params = Parameters::new(Default::default());
            params.cli_binary = Some(binary);
            let mut runner = ModelRunner::CodexCli(CodexCli::new(params));
            runner.set_log_trace(LogTrace::new(capture.clone()).with_context(EventContext {
                request_id: None,
                trace_id: Some(Identifier([7; 16])),
                span_id: None,
                operation_id: None,
            }));
            let mut model: Box<dyn Model> = Box::new(NoopModel);
            assert!(runner
                .execute_chat(
                    &[ChatMessage::user("PRIVATE_PAYLOAD")],
                    None,
                    &mut model,
                    true
                )
                .await
                .is_err());
            let rows = capture.0.lock().unwrap();
            assert!(rows
                .iter()
                .any(|row| row.1 == expected && row.2 == Some(Identifier([7; 16]))));
        }
    }

    #[tokio::test]
    async fn cli_errors_report_categories_without_provider_content() {
        for (line, expected) in [
            (
                Err(std::io::Error::new(
                    std::io::ErrorKind::PermissionDenied,
                    "PRIVATE_PAYLOAD",
                )),
                "cli_read_failed",
            ),
            (
                Ok(r#"{"type":"turn.failed","error":{"message":"PRIVATE_PAYLOAD"}}"#.to_owned()),
                "cli_provider_error",
            ),
        ] {
            let capture = Capture::default();
            let (sender, receiver) = tokio::sync::mpsc::channel(1);
            sender.send(line).await.unwrap();
            drop(sender);
            let child = tokio::process::Command::new("sh")
                .args(["-c", "exit 0"])
                .spawn()
                .unwrap();
            let mut response = response(receiver, child, capture.clone());
            assert!(response.next_token_full().await.is_err());
            assert!(capture
                .0
                .lock()
                .unwrap()
                .iter()
                .any(|row| row.1 == expected));
        }
        let capture = Capture::default();
        let (sender, receiver) = tokio::sync::mpsc::channel(1);
        drop(sender);
        let child = tokio::process::Command::new("sh")
            .args(["-c", "exit 1"])
            .spawn()
            .unwrap();
        let mut response = response(receiver, child, capture.clone());
        assert!(response.next_token_full().await.is_err());
        assert!(capture
            .0
            .lock()
            .unwrap()
            .iter()
            .any(|row| row.1 == "cli_process_failed"));
    }

    #[tokio::test]
    async fn dropping_pending_cli_read_reports_interruption() {
        let capture = Capture::default();
        let (_sender, receiver) = tokio::sync::mpsc::channel(1);
        let child = tokio::process::Command::new("sh")
            .args(["-c", "exec sleep 30"])
            .spawn()
            .unwrap();
        let mut response = response(receiver, child, capture.clone());
        assert!(tokio::time::timeout(
            std::time::Duration::from_millis(10),
            response.next_token_full()
        )
        .await
        .is_err());
        let rows = capture.0.lock().unwrap();
        assert!(rows
            .iter()
            .any(|row| row.0 == "product_os.models.response.interrupted"
                && row.1 == "read_interrupted"));
    }
}
