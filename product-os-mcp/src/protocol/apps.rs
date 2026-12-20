//! Standard MCP Apps metadata and capability helpers.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use super::resources::{ResourceContents, ResourceDefinition};
use super::tools::ToolDefinition;

/// MCP extension identifier for interactive app views.
pub const MCP_APPS_EXTENSION_ID: &str = "io.modelcontextprotocol/ui";

/// Required MIME type for HTML MCP App resources.
pub const MCP_APPS_HTML_MIME_TYPE: &str = "text/html;profile=mcp-app";

/// Standard capability key in modern per-request MCP metadata.
pub const MCP_CLIENT_CAPABILITIES_META_KEY: &str = "io.modelcontextprotocol/clientCapabilities";

/// Standard protocol-version key in modern per-request MCP metadata.
pub const MCP_PROTOCOL_VERSION_META_KEY: &str = "io.modelcontextprotocol/protocolVersion";

/// Standard client identity key in modern per-request MCP metadata.
pub const MCP_CLIENT_INFO_META_KEY: &str = "io.modelcontextprotocol/clientInfo";

/// Standard server identity key in modern MCP result metadata.
pub const MCP_SERVER_INFO_META_KEY: &str = "io.modelcontextprotocol/serverInfo";

/// Latest stable MCP protocol revision supported by this crate.
pub const MCP_MODERN_PROTOCOL_VERSION: &str = "2026-07-28";

/// Whether a client advertises support for HTML MCP App resources.
pub fn client_supports_mcp_apps(capabilities: Option<&Value>) -> bool {
    capabilities
        .and_then(|value| value.get("extensions"))
        .and_then(|value| value.get(MCP_APPS_EXTENSION_ID))
        .and_then(|value| value.get("mimeTypes"))
        .and_then(Value::as_array)
        .is_some_and(|mime_types| {
            mime_types
                .iter()
                .any(|mime| mime.as_str() == Some(MCP_APPS_HTML_MIME_TYPE))
        })
}

/// MCP Apps tool visibility options understood by compatible hosts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum McpAppsToolVisibility {
    /// The model/agent may discover and invoke the tool.
    Model,
    /// The app view may invoke the tool through its host bridge.
    App,
}

/// MCP Apps UI metadata attached to a tool's `_meta.ui` object.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpAppsToolUiMetadata {
    /// URI of the HTML view resource (`ui://...`).
    pub resource_uri: String,
    /// Audiences allowed to see/call the tool. Omitted means both model and app.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub visibility: Option<Vec<McpAppsToolVisibility>>,
}

impl McpAppsToolUiMetadata {
    /// Create a UI association for a tool.
    pub fn new(resource_uri: impl Into<String>) -> Self {
        Self {
            resource_uri: resource_uri.into(),
            visibility: None,
        }
    }

    /// Restrict which parties may discover and invoke this tool.
    pub fn with_visibility(mut self, visibility: Vec<McpAppsToolVisibility>) -> Self {
        self.visibility = Some(visibility);
        self
    }

    /// Attach this UI association to a tool while preserving other `_meta` keys.
    pub fn apply_to_tool(&self, tool: &mut ToolDefinition) {
        let meta = tool.meta.get_or_insert_with(Map::new);
        meta.insert(
            "ui".into(),
            serde_json::to_value(self).expect("MCP Apps tool metadata is serializable"),
        );
    }
}

/// Content Security Policy origins requested by an MCP App resource.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpAppsCsp {
    /// Origins for fetch, XHR, and WebSocket connections.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub connect_domains: Vec<String>,
    /// Origins for scripts, styles, images, fonts, and media.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub resource_domains: Vec<String>,
    /// Origins allowed in nested frames.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub frame_domains: Vec<String>,
    /// Origins permitted in the document's base URI.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub base_uri_domains: Vec<String>,
}

/// MCP Apps UI resource metadata attached to a resource content `_meta.ui`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpAppsResourceUiMetadata {
    /// Explicit network/resource allowlists. Omitted fields use host defaults.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub csp: Option<McpAppsCsp>,
    /// Requested iframe permissions, such as `camera` or `clipboardWrite`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub permissions: Option<Map<String, Value>>,
    /// Optional sandbox origin/domain requested for the view.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub domain: Option<String>,
    /// Whether the host should draw a visible boundary around the view.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prefers_border: Option<bool>,
}

/// Static HTML resource that can be linked to an MCP tool as an MCP App.
#[derive(Debug, Clone)]
pub struct McpAppsResource {
    /// Unique `ui://` resource URI.
    pub uri: String,
    /// Human-readable resource name.
    pub name: String,
    /// Optional description of the view.
    pub description: Option<String>,
    /// HTML document served as the resource text.
    pub html: String,
    /// Rendering and security metadata exposed to the host.
    pub ui: McpAppsResourceUiMetadata,
}

impl McpAppsResource {
    /// Create a static UI resource with the required MCP Apps HTML MIME type.
    pub fn new(uri: impl Into<String>, name: impl Into<String>, html: impl Into<String>) -> Self {
        Self {
            uri: uri.into(),
            name: name.into(),
            description: None,
            html: html.into(),
            ui: McpAppsResourceUiMetadata::default(),
        }
    }

    /// Add a description to the resource.
    pub fn with_description(mut self, description: impl Into<String>) -> Self {
        self.description = Some(description.into());
        self
    }

    /// Set CSP, permissions, or rendering preferences.
    pub fn with_ui_metadata(mut self, ui: McpAppsResourceUiMetadata) -> Self {
        self.ui = ui;
        self
    }

    /// Build the protocol resource descriptor.
    pub fn definition(&self) -> ResourceDefinition {
        ResourceDefinition {
            uri: self.uri.clone(),
            name: self.name.clone(),
            description: self.description.clone(),
            mime_type: Some(MCP_APPS_HTML_MIME_TYPE.into()),
            meta: Some(mcp_apps_resource_meta(self.ui.clone())),
        }
    }

    /// Build the protocol resource contents returned by `resources/read`.
    pub fn contents(&self) -> ResourceContents {
        ResourceContents {
            uri: self.uri.clone(),
            mime_type: Some(MCP_APPS_HTML_MIME_TYPE.into()),
            text: Some(self.html.clone()),
            blob: None,
            meta: Some(mcp_apps_resource_meta(self.ui.clone())),
        }
    }
}

/// Build a protocol `_meta` object containing a tool's MCP Apps association.
pub fn mcp_apps_tool_meta(ui: McpAppsToolUiMetadata) -> Map<String, Value> {
    let mut meta = Map::new();
    meta.insert(
        "ui".into(),
        serde_json::to_value(ui).expect("MCP Apps tool metadata is serializable"),
    );
    meta
}

/// Build a protocol `_meta` object containing an MCP Apps resource's UI settings.
pub fn mcp_apps_resource_meta(ui: McpAppsResourceUiMetadata) -> Map<String, Value> {
    let mut meta = Map::new();
    meta.insert(
        "ui".into(),
        serde_json::to_value(ui).expect("MCP Apps resource metadata is serializable"),
    );
    meta
}

/// Return the linked UI resource URI from a generic tool metadata map.
pub fn tool_ui_resource_uri(meta: Option<&Map<String, Value>>) -> Option<&str> {
    let meta = meta?;
    meta.get("ui")
        .and_then(|ui| ui.get("resourceUri"))
        .and_then(Value::as_str)
        .or_else(|| meta.get("ui/resourceUri").and_then(Value::as_str))
}

/// Whether a resource URI uses the MCP Apps scheme.
pub fn is_ui_resource_uri(uri: &str) -> bool {
    uri.starts_with("ui://") && uri.len() > "ui://".len()
}
