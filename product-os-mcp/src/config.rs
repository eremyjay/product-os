//! MCP server configuration.

use serde::{Deserialize, Serialize};

/// Client compatibility profile for response shaping.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum ClientProfile {
    /// Cursor-specific quirks.
    Cursor,
    /// Claude Code / Desktop defaults.
    Claude,
    /// Codex defaults.
    Codex,
    /// Generic MCP client.
    #[default]
    Generic,
}

/// Top-level MCP server configuration section.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProductOSMcpConfig {
    /// Server display name.
    pub name: String,
    /// Optional server version override for reusable base/runtime servers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    /// Optional long-form instructions returned on initialize.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instructions: Option<String>,
    /// MCP protocol version to advertise.
    #[serde(default = "default_protocol_version")]
    pub protocol_version: String,
    /// Client compatibility profile.
    #[serde(default)]
    pub client_profile: ClientProfile,
    /// Disabled tool names (overlay).
    #[serde(default)]
    pub disabled_tools: Vec<String>,
}

fn default_protocol_version() -> String {
    crate::protocol::apps::MCP_MODERN_PROTOCOL_VERSION.to_string()
}

impl ProductOSMcpConfig {
    /// Minimal config with name only.
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            version: None,
            instructions: None,
            protocol_version: default_protocol_version(),
            client_profile: ClientProfile::default(),
            disabled_tools: Vec::new(),
        }
    }
}
