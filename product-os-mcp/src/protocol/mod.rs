//! MCP protocol types (tools, resources, prompts, content).

pub mod apps;
pub mod content;
pub mod prompts;
pub mod resources;
pub mod tools;

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// MCP initialize result shape.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InitializeResult {
    /// Negotiated MCP protocol version.
    pub protocol_version: String,
    /// Advertised server capabilities.
    pub capabilities: Value,
    /// Server identity.
    pub server_info: ServerInfo,
    /// Optional one-time server instructions for the client.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub instructions: Option<String>,
}

/// Server identity block.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerInfo {
    /// Server name.
    pub name: String,
    /// Server version.
    pub version: String,
}
