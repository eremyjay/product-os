//! Tool result builders and response shaping.

use serde_json::{json, Value};

use crate::config::ClientProfile;
use crate::governance::redact_tool_result;
use crate::protocol::content::ContentBlock;
use crate::protocol::tools::ToolCallResult;

/// Build a successful tool result with optional structured content mirrored to text.
pub struct McpResponseBuilder {
    profile: ClientProfile,
}

impl McpResponseBuilder {
    /// Create a builder for the given client profile.
    pub fn new(profile: ClientProfile) -> Self {
        Self { profile }
    }

    /// Build a successful text-only result.
    pub fn success_text(text: impl Into<String>) -> ToolCallResult {
        ToolCallResult {
            content: vec![ContentBlock::text(text)],
            is_error: false,
            structured_content: None,
            meta: None,
        }
    }

    /// Build a successful result carrying both JSON text and structured content.
    pub fn success_json(value: &Value) -> ToolCallResult {
        let text = value.to_string();
        ToolCallResult {
            content: vec![ContentBlock::text(text)],
            is_error: false,
            structured_content: Some(value.clone()),
            meta: None,
        }
    }

    /// Build an error result with a text message.
    pub fn error(message: impl Into<String>) -> ToolCallResult {
        ToolCallResult {
            content: vec![ContentBlock::text(message.into())],
            is_error: true,
            structured_content: None,
            meta: None,
        }
    }

    /// Build an error result with a stable structured payload as well as readable text.
    pub fn error_json(message: impl Into<String>, value: &Value) -> ToolCallResult {
        let message = message.into();
        ToolCallResult {
            content: vec![ContentBlock::text(message)],
            is_error: true,
            structured_content: Some(value.clone()),
            meta: None,
        }
    }

    /// Structured approval-required result for policy gates.
    pub fn approval_required(message: impl Into<String>) -> ToolCallResult {
        let msg = message.into();
        ToolCallResult {
            content: vec![ContentBlock::text(msg.clone())],
            is_error: true,
            structured_content: Some(json!({
                "type": "approval_required",
                "message": msg,
            })),
            meta: None,
        }
    }

    /// Structured rate-limit result with retry hint.
    pub fn rate_limited(message: impl Into<String>, retry_after_secs: u64) -> ToolCallResult {
        let msg = message.into();
        ToolCallResult {
            content: vec![ContentBlock::text(msg.clone())],
            is_error: true,
            structured_content: Some(json!({
                "type": "rate_limited",
                "message": msg,
                "retryAfterSecs": retry_after_secs,
            })),
            meta: None,
        }
    }

    /// Screenshot-style result: metadata text block + image blocks.
    pub fn images_with_meta(meta: &Value, images: Vec<(String, String)>) -> ToolCallResult {
        let mut content = vec![ContentBlock::text(meta.to_string())];
        for (data, mime) in images {
            content.push(ContentBlock::image(data, mime));
        }
        ToolCallResult {
            content,
            is_error: false,
            structured_content: Some(meta.clone()),
            meta: None,
        }
    }

    /// Apply client-profile shaping (Cursor-safe list fields handled elsewhere).
    pub fn shape_tool_result(&self, mut result: ToolCallResult) -> ToolCallResult {
        if matches!(self.profile, ClientProfile::Cursor | ClientProfile::Generic) {
            if let Some(ref structured) = result.structured_content {
                if result.content.is_empty()
                    || !result
                        .content
                        .iter()
                        .any(|c| matches!(c, ContentBlock::Text { .. }))
                {
                    result
                        .content
                        .insert(0, ContentBlock::text(structured.to_string()));
                }
            }
        }
        redact_tool_result(result)
    }
}

/// Omit null nextCursor fields when serializing list results.
pub fn omit_null_next_cursor<T: serde::Serialize>(value: &T) -> Value {
    serde_json::to_value(value).unwrap_or(Value::Null)
}
