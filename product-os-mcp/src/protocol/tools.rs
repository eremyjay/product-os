//! Tool protocol types.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// Tool definition for tools/list.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolDefinition {
    /// Unique tool name.
    pub name: String,
    /// Human-friendly title.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// Description of what the tool does.
    pub description: String,
    /// JSON Schema for the tool's input arguments.
    pub input_schema: Value,
    /// Optional JSON Schema for the tool's structured output.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub output_schema: Option<Value>,
    /// Optional behavior/risk annotations.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub annotations: Option<ToolAnnotations>,
    /// Optional protocol metadata, including MCP Apps UI linkage.
    #[serde(rename = "_meta", default, skip_serializing_if = "Option::is_none")]
    pub meta: Option<Map<String, Value>>,
}

/// Tool risk/behavior annotations.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct ToolAnnotations {
    /// Tool does not modify state.
    #[serde(default)]
    pub read_only_hint: bool,
    /// Tool may perform destructive changes.
    #[serde(default)]
    pub destructive_hint: bool,
    /// Repeated calls with the same args have the same effect.
    #[serde(default)]
    pub idempotent_hint: bool,
    /// Tool may interact with entities outside the local system.
    #[serde(default)]
    pub open_world_hint: bool,
    /// Required OAuth-style scopes to invoke this tool.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub required_scopes: Vec<String>,
}

/// tools/list result — omits nextCursor when absent (Cursor compatibility).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolsListResult {
    /// Available tool descriptors.
    pub tools: Vec<ToolDefinition>,
    /// Pagination cursor for the next page, when present.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_cursor: Option<String>,
}

/// tools/call result.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolCallResult {
    /// Content blocks returned by the tool.
    pub content: Vec<super::content::ContentBlock>,
    /// Whether the call resulted in an error.
    #[serde(default)]
    pub is_error: bool,
    /// Optional structured (JSON) output matching `output_schema`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub structured_content: Option<Value>,
    /// Optional protocol metadata, not intended for model-visible content.
    #[serde(rename = "_meta", default, skip_serializing_if = "Option::is_none")]
    pub meta: Option<Map<String, Value>>,
}
