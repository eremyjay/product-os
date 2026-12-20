#![allow(missing_docs)] // Internal/serde types; see crate docs or API.md.

use serde_json::Value;

use super::CliProvider;
use crate::llm::model::ToolCall;
use crate::llm::model_response::TokenUsage;

/// Incremental parser state (e.g. last agent_message length for delta extraction).
#[derive(Debug, Default)]
pub struct CliParseState {
    pub last_agent_text_len: usize,
    /// Accumulated assistant text for Cursor `--stream-partial-output` chunks.
    pub cursor_accumulated: String,
    pub session_id: Option<String>,
}

/// Tool lifecycle phase from delegated CLI JSONL.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CliToolLifecyclePhase {
    /// Tool intent observed before or as execution begins.
    Started,
    /// Tool finished with output preview.
    Completed,
}

/// Normalized tool lifecycle event from CLI stdout.
#[derive(Debug, Clone)]
pub struct CliToolLifecycleEvent {
    pub phase: CliToolLifecyclePhase,
    pub tool_id: String,
    pub name: String,
    pub input: String,
    pub output_preview: Option<String>,
}

/// One parsed frame from a CLI JSONL line.
#[derive(Debug, Default)]
pub struct ParsedCliFrame {
    pub text_delta: Option<String>,
    pub thinking_delta: Option<String>,
    pub done: bool,
    pub tool_calls: Vec<ToolCall>,
    pub tool_lifecycle: Vec<CliToolLifecycleEvent>,
    pub usage: Option<TokenUsage>,
    pub error: Option<String>,
    pub session_id: Option<String>,
    pub total_cost_usd: Option<f64>,
    pub model: Option<String>,
}

/// Parse one stdout line for the given CLI provider.
pub fn parse_cli_line(
    provider: CliProvider,
    line: &str,
    state: &mut CliParseState,
) -> ParsedCliFrame {
    let value: Value = match serde_json::from_str(line) {
        Ok(v) => v,
        Err(_) => return ParsedCliFrame::default(),
    };

    parse_cli_value(provider, &value, state)
}

pub(crate) fn parse_cli_value(
    provider: CliProvider,
    value: &Value,
    state: &mut CliParseState,
) -> ParsedCliFrame {
    match provider {
        CliProvider::Codex => parse_codex_line(value, state),
        CliProvider::Claude => parse_claude_line(value, state),
        CliProvider::Cursor => parse_cursor_line(value, state),
    }
}

fn parse_codex_line(value: &Value, state: &mut CliParseState) -> ParsedCliFrame {
    let mut frame = ParsedCliFrame::default();
    let Some(obj) = value.as_object() else {
        return frame;
    };
    let event_type = obj.get("type").and_then(|v| v.as_str()).unwrap_or("");

    match event_type {
        "thread.started" => {
            if let Some(id) = obj.get("thread_id").and_then(|v| v.as_str()) {
                frame.session_id = Some(id.to_string());
                state.session_id = frame.session_id.clone();
            }
        }
        "item.completed" | "item.updated" => {
            if let Some(item) = obj.get("item").and_then(|v| v.as_object()) {
                let item_type = item.get("type").and_then(|v| v.as_str()).unwrap_or("");
                match item_type {
                    "agent_message" => {
                        if let Some(text) = item.get("text").and_then(|v| v.as_str()) {
                            let delta = extract_suffix_delta(&mut state.last_agent_text_len, text);
                            if !delta.is_empty() {
                                frame.text_delta = Some(delta);
                            }
                        }
                    }
                    "reasoning" => {
                        if let Some(text) = item.get("text").and_then(|v| v.as_str()) {
                            if !text.is_empty() {
                                frame.thinking_delta = Some(text.to_string());
                            }
                        }
                    }
                    other => {
                        if let Some(ev) =
                            parse_codex_tool_item(other, item, event_type == "item.completed")
                        {
                            frame.tool_lifecycle.push(ev);
                        }
                    }
                }
            }
        }
        "turn.completed" => {
            frame.done = true;
            if let Some(usage) = obj.get("usage").and_then(|v| v.as_object()) {
                frame.usage = Some(TokenUsage {
                    prompt_tokens: usage
                        .get("input_tokens")
                        .and_then(|v| v.as_i64())
                        .map(|n| n.max(0) as usize),
                    completion_tokens: usage
                        .get("output_tokens")
                        .and_then(|v| v.as_i64())
                        .map(|n| n.max(0) as usize),
                    total_tokens: None,
                });
                if let Some(ref u) = frame.usage {
                    if let (Some(p), Some(c)) = (u.prompt_tokens, u.completion_tokens) {
                        frame.usage.as_mut().unwrap().total_tokens = Some(p + c);
                    }
                }
            }
        }
        "turn.failed" | "error" => {
            frame.done = true;
            frame.error = obj
                .get("error")
                .and_then(|e| e.get("message").and_then(|m| m.as_str()))
                .or_else(|| obj.get("message").and_then(|m| m.as_str()))
                .map(|s| s.to_string());
        }
        _ => {}
    }
    frame
}

fn parse_claude_line(value: &Value, state: &mut CliParseState) -> ParsedCliFrame {
    let mut frame = ParsedCliFrame::default();
    let Some(obj) = value.as_object() else {
        return frame;
    };
    let msg_type = obj.get("type").and_then(|v| v.as_str()).unwrap_or("");

    match msg_type {
        "stream_event" => {
            if let Some(event) = obj.get("event").and_then(|v| v.as_object()) {
                let event_type = event.get("type").and_then(|v| v.as_str()).unwrap_or("");
                if event_type == "content_block_delta" {
                    if let Some(delta) = event.get("delta").and_then(|v| v.as_object()) {
                        if delta.get("type").and_then(|v| v.as_str()) == Some("text_delta") {
                            if let Some(text) = delta.get("text").and_then(|v| v.as_str()) {
                                if !text.is_empty() {
                                    frame.text_delta = Some(text.to_string());
                                }
                            }
                        }
                    }
                }
            }
        }
        "assistant" => {
            if let Some(message) = obj.get("message").and_then(|v| v.as_object()) {
                if let Some(content) = message.get("content").and_then(|v| v.as_array()) {
                    for block in content {
                        if block.get("type").and_then(|v| v.as_str()) == Some("text") {
                            if let Some(text) = block.get("text").and_then(|v| v.as_str()) {
                                let delta =
                                    extract_suffix_delta(&mut state.last_agent_text_len, text);
                                if !delta.is_empty() {
                                    frame.text_delta = Some(delta);
                                }
                            }
                        }
                        if block.get("type").and_then(|v| v.as_str()) == Some("tool_use") {
                            if let (Some(id), Some(name)) = (
                                block.get("id").and_then(|v| v.as_str()),
                                block.get("name").and_then(|v| v.as_str()),
                            ) {
                                let input = block
                                    .get("input")
                                    .map(|v| v.to_string())
                                    .unwrap_or_else(|| "{}".to_string());
                                frame.tool_calls.push(ToolCall {
                                    id: id.to_string(),
                                    name: name.to_string(),
                                    arguments: input.clone(),
                                });
                                frame.tool_lifecycle.push(CliToolLifecycleEvent {
                                    phase: CliToolLifecyclePhase::Started,
                                    tool_id: id.to_string(),
                                    name: name.to_string(),
                                    input,
                                    output_preview: None,
                                });
                            }
                        }
                    }
                }
            }
        }
        "user" => {
            if let Some(message) = obj.get("message").and_then(|v| v.as_object()) {
                if let Some(content) = message.get("content").and_then(|v| v.as_array()) {
                    for block in content {
                        if block.get("type").and_then(|v| v.as_str()) == Some("tool_result") {
                            if let (Some(tool_use_id), Some(content)) = (
                                block.get("tool_use_id").and_then(|v| v.as_str()),
                                block.get("content").and_then(|v| v.as_str()),
                            ) {
                                frame.tool_lifecycle.push(CliToolLifecycleEvent {
                                    phase: CliToolLifecyclePhase::Completed,
                                    tool_id: tool_use_id.to_string(),
                                    name: tool_use_id.to_string(),
                                    input: "{}".to_string(),
                                    output_preview: Some(preview_tool_output(content)),
                                });
                            }
                        }
                    }
                }
            }
        }
        "result" => {
            frame.done = true;
            if let Some(text) = obj.get("result").and_then(|v| v.as_str()) {
                let delta = extract_suffix_delta(&mut state.last_agent_text_len, text);
                if !delta.is_empty() {
                    frame.text_delta = Some(delta);
                }
            }
            if let Some(sid) = obj.get("session_id").and_then(|v| v.as_str()) {
                frame.session_id = Some(sid.to_string());
                state.session_id = frame.session_id.clone();
            }
            if let Some(usage) = obj.get("usage").and_then(parse_cli_usage_value) {
                frame.usage = Some(usage);
            }
            if let Some(cost) = obj.get("total_cost_usd").and_then(|v| v.as_f64()) {
                frame.total_cost_usd = Some(cost);
            }
            if let Some(model) = obj.get("model").and_then(|v| v.as_str()) {
                frame.model = Some(model.to_string());
            }
        }
        "error" => {
            frame.done = true;
            frame.error = obj
                .get("error")
                .and_then(|v| v.as_object())
                .and_then(|e| e.get("message").and_then(|m| m.as_str()))
                .or_else(|| obj.get("message").and_then(|m| m.as_str()))
                .map(|s| s.to_string());
        }
        _ => {}
    }

    if frame.usage.is_none() {
        if let Some(usage) = obj.get("usage").and_then(parse_cli_usage_value) {
            frame.usage = Some(usage);
        }
    }

    if let Some(sid) = obj.get("session_id").and_then(|v| v.as_str()) {
        state.session_id = Some(sid.to_string());
    }
    frame
}

fn parse_cursor_line(value: &Value, state: &mut CliParseState) -> ParsedCliFrame {
    let mut frame = ParsedCliFrame::default();
    let Some(obj) = value.as_object() else {
        return frame;
    };
    let event_type = obj.get("type").and_then(|v| v.as_str()).unwrap_or("");

    match event_type {
        "system" => {
            if obj.get("subtype").and_then(|v| v.as_str()) == Some("init") {
                if let Some(sid) = obj.get("session_id").and_then(|v| v.as_str()) {
                    frame.session_id = Some(sid.to_string());
                    state.session_id = frame.session_id.clone();
                }
            }
        }
        "assistant" => {
            if let Some(text) = obj
                .get("message")
                .and_then(|m| m.get("content").and_then(|c| c.as_array()))
                .and_then(|arr| arr.first())
                .and_then(|b| b.get("text").and_then(|t| t.as_str()))
                .or_else(|| obj.get("content").and_then(|c| c.as_str()))
                .or_else(|| obj.get("text").and_then(|t| t.as_str()))
            {
                if let Some(delta) = cursor_assistant_text_delta(state, text) {
                    frame.text_delta = Some(delta);
                }
            }
        }
        "text" | "content" => {
            if let Some(text) = obj.get("content").and_then(|v| v.as_str()) {
                if !text.is_empty() {
                    frame.text_delta = Some(text.to_string());
                }
            }
        }
        "result" => {
            frame.done = true;
            if let Some(sid) = obj.get("session_id").and_then(|v| v.as_str()) {
                frame.session_id = Some(sid.to_string());
                state.session_id = frame.session_id.clone();
            }
            if let Some(text) = obj
                .get("result")
                .and_then(|v| v.as_str())
                .or_else(|| obj.get("content").and_then(|v| v.as_str()))
            {
                if let Some(delta) = cursor_assistant_text_delta(state, text) {
                    frame.text_delta = Some(delta);
                }
            }
            if let Some(usage) = obj.get("usage").and_then(parse_cli_usage_value) {
                frame.usage = Some(usage);
            }
        }
        "error" => {
            frame.done = true;
            frame.error = obj
                .get("message")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string());
        }
        _ => {}
    }
    frame
}

fn cursor_assistant_text_delta(state: &mut CliParseState, text: &str) -> Option<String> {
    if text.is_empty() {
        return None;
    }
    // `--stream-partial-output` emits discrete chunks ("P", "ONG") and sometimes a
    // final cumulative message ("PONG"). Treat prefix extension as cumulative.
    if text.starts_with(&state.cursor_accumulated) {
        let delta = text[state.cursor_accumulated.len()..].to_string();
        state.cursor_accumulated = text.to_string();
        if delta.is_empty() {
            None
        } else {
            Some(delta)
        }
    } else {
        state.cursor_accumulated.push_str(text);
        Some(text.to_string())
    }
}

fn parse_codex_tool_item(
    item_type: &str,
    item: &serde_json::Map<String, Value>,
    completed: bool,
) -> Option<CliToolLifecycleEvent> {
    const TOOL_TYPES: &[&str] = &[
        "command_execution",
        "shell",
        "function_call",
        "tool_call",
        "tool",
    ];
    if !TOOL_TYPES.contains(&item_type) {
        return None;
    }
    let id = item
        .get("id")
        .and_then(|v| v.as_str())
        .unwrap_or("codex-tool")
        .to_string();
    let name = item
        .get("name")
        .or_else(|| item.get("tool"))
        .or_else(|| item.get("command"))
        .and_then(|v| v.as_str())
        .unwrap_or(item_type)
        .to_string();
    let input = item
        .get("input")
        .or_else(|| item.get("arguments"))
        .or_else(|| item.get("command"))
        .map(|v| {
            if v.is_string() {
                format!(
                    r#"{{"command":{}}}"#,
                    serde_json::to_string(v.as_str().unwrap_or(""))
                        .unwrap_or_else(|_| "\"\"".into())
                )
            } else {
                v.to_string()
            }
        })
        .unwrap_or_else(|| "{}".to_string());
    let output = item
        .get("aggregated_output")
        .or_else(|| item.get("output"))
        .or_else(|| item.get("result"))
        .and_then(|v| v.as_str())
        .map(preview_tool_output);
    let phase = if completed || output.is_some() {
        CliToolLifecyclePhase::Completed
    } else {
        CliToolLifecyclePhase::Started
    };
    Some(CliToolLifecycleEvent {
        phase,
        tool_id: id,
        name,
        input,
        output_preview: output,
    })
}

fn parse_cli_usage_value(value: &Value) -> Option<TokenUsage> {
    let map = value.as_object()?;
    let prompt_tokens = map
        .get("input_tokens")
        .or_else(|| map.get("prompt_tokens"))
        .and_then(|v| v.as_i64())
        .map(|n| n.max(0) as usize);
    let completion_tokens = map
        .get("output_tokens")
        .or_else(|| map.get("completion_tokens"))
        .and_then(|v| v.as_i64())
        .map(|n| n.max(0) as usize);
    let total_tokens = map
        .get("total_tokens")
        .and_then(|v| v.as_i64())
        .map(|n| n.max(0) as usize)
        .or_else(|| match (prompt_tokens, completion_tokens) {
            (Some(p), Some(c)) => Some(p + c),
            _ => None,
        });
    if prompt_tokens.is_none() && completion_tokens.is_none() && total_tokens.is_none() {
        return None;
    }
    Some(TokenUsage {
        prompt_tokens,
        completion_tokens,
        total_tokens,
    })
}

fn preview_tool_output(s: &str) -> String {
    const MAX: usize = 2000;
    if s.chars().count() <= MAX {
        s.to_string()
    } else {
        let mut end = MAX;
        while end > 0 && !s.is_char_boundary(end) {
            end -= 1;
        }
        format!("{}…", &s[..end])
    }
}

fn extract_suffix_delta(last_len: &mut usize, full_text: &str) -> String {
    if full_text.len() < *last_len {
        *last_len = 0;
    }
    let delta = if full_text.len() > *last_len {
        full_text[*last_len..].to_string()
    } else {
        String::new()
    };
    *last_len = full_text.len();
    delta
}
