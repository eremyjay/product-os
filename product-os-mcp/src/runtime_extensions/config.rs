//! Extension manifest and server config schema.

#![allow(missing_docs)]

use std::collections::HashMap;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::config::ProductOSMcpConfig;
use crate::error::{ProductOSMcpError, Result};

/// Supported extension manifest schema version.
pub const SCHEMA_V1: &str = "product-os-mcp.extension.v1";

/// Server config file loaded by `product-os-mcp-base`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpBaseServerConfig {
    /// MCP server settings (name, instructions, client profile, etc.).
    #[serde(flatten)]
    pub mcp: ProductOSMcpConfig,
    /// Runtime extension discovery settings.
    #[serde(default)]
    pub extensions: RuntimeExtensionsSettings,
}

/// How the base binary discovers extension manifests.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeExtensionsSettings {
    /// Explicit manifest file paths (relative to config file directory).
    #[serde(default)]
    pub manifests: Vec<PathBuf>,
    /// Directories scanned for `manifest.json` or `*.extension.json`.
    #[serde(default)]
    pub dirs: Vec<PathBuf>,
}

/// Declarative extension manifest (v1).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExtensionManifest {
    /// Must be `product-os-mcp.extension.v1`.
    pub schema_version: String,
    /// Stable module identifier used for collision prefixing.
    pub module_id: String,
    /// Extension version string.
    pub version: String,
    /// Allowed filesystem roots for `path` fields (relative to manifest directory).
    #[serde(default)]
    pub mount_roots: Vec<PathBuf>,
    /// Mounted resources.
    #[serde(default)]
    pub resources: Vec<ManifestResource>,
    /// Directory mounts (each file becomes a resource).
    #[serde(default)]
    pub directory_mounts: Vec<ManifestDirectoryMount>,
    /// External tools.
    #[serde(default)]
    pub tools: Vec<ManifestTool>,
    /// Static or file-backed prompts.
    #[serde(default)]
    pub prompts: Vec<ManifestPrompt>,
}

/// Single file resource mount.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ManifestResource {
    pub uri: String,
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
    /// Path relative to manifest directory.
    pub path: PathBuf,
    #[serde(default)]
    pub mime_type: Option<String>,
    /// Forward-compatible MCP resource `_meta` map. MCP Apps use the nested `ui` key.
    #[serde(default, rename = "_meta")]
    pub meta: Option<Map<String, Value>>,
}

/// Directory mount: exposes each file under `uri_prefix/<relative-path>`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ManifestDirectoryMount {
    /// URI prefix, e.g. `docs://my-ext`.
    pub uri_prefix: String,
    /// Directory path relative to manifest directory.
    pub path: PathBuf,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub mime_type: Option<String>,
}

/// Tool declared in a manifest with an external handler.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ManifestTool {
    pub name: String,
    pub description: String,
    #[serde(default)]
    pub title: Option<String>,
    pub input_schema: Value,
    #[serde(default)]
    pub output_schema: Option<Value>,
    /// Forward-compatible MCP tool `_meta` map. MCP Apps use the nested `ui` key.
    #[serde(default, rename = "_meta")]
    pub meta: Option<Map<String, Value>>,
    pub handler: ToolHandlerSpec,
}

/// Static prompt or file-backed template.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ManifestPrompt {
    pub name: String,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub arguments: Vec<ManifestPromptArgument>,
    /// Inline message template with `{arg}` placeholders, or omit when `path` is set.
    #[serde(default)]
    pub message: Option<String>,
    /// Path to a text/markdown template file relative to manifest directory.
    #[serde(default)]
    pub path: Option<PathBuf>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ManifestPromptArgument {
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub required: bool,
    #[serde(default)]
    pub enum_values: Vec<String>,
}

/// External tool handler transport.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum ToolHandlerSpec {
    /// JSON request/response over child process stdin/stdout (one line per message).
    Process {
        command: String,
        #[serde(default)]
        args: Vec<String>,
        #[serde(default)]
        cwd: Option<PathBuf>,
        #[serde(default)]
        env: HashMap<String, String>,
        #[serde(default, rename = "timeoutSecs", alias = "timeout_secs")]
        timeout_secs: Option<u64>,
    },
    /// HTTP POST (default) to invoke the tool.
    Http {
        url: String,
        #[serde(default)]
        method: Option<String>,
        #[serde(default)]
        headers: HashMap<String, String>,
        #[serde(default, rename = "timeoutSecs", alias = "timeout_secs")]
        timeout_secs: Option<u64>,
    },
    /// Federate a child MCP server over stdio; imports tools with `mcp__<server>__<tool>` names.
    McpChild {
        command: String,
        #[serde(default)]
        args: Vec<String>,
        #[serde(default)]
        #[serde(rename = "serverId", alias = "server_id")]
        server_id: Option<String>,
        #[serde(default)]
        cwd: Option<PathBuf>,
        #[serde(default)]
        env: HashMap<String, String>,
    },
}

impl ExtensionManifest {
    /// Validate schema version and required fields.
    pub fn validate(&self) -> Result<()> {
        if self.schema_version != SCHEMA_V1 {
            return Err(ProductOSMcpError::Registry(format!(
                "unsupported schemaVersion '{}', expected '{SCHEMA_V1}'",
                self.schema_version
            )));
        }
        if self.module_id.trim().is_empty() {
            return Err(ProductOSMcpError::Registry(
                "moduleId must not be empty".into(),
            ));
        }
        let mut tool_names = std::collections::HashSet::new();
        for tool in &self.tools {
            // Tool names must not contain '.': some clients (e.g. Cursor) map dots to
            // underscores when exposing tools, which makes the dotted name uncallable.
            // Use underscores instead, e.g. `my_tool` rather than `my.tool`.
            if tool.name.contains('.') {
                return Err(ProductOSMcpError::Registry(format!(
                    "tool name '{}' in manifest '{}' must not contain '.' \
                     (clients such as Cursor map dots to underscores, breaking calls); \
                     use underscores instead, e.g. '{}'",
                    tool.name,
                    self.module_id,
                    tool.name.replace('.', "_"),
                )));
            }
            if !tool_names.insert(tool.name.clone()) {
                return Err(ProductOSMcpError::Registry(format!(
                    "duplicate tool '{}' in manifest '{}'",
                    tool.name, self.module_id
                )));
            }
            if let Some(uri) = crate::protocol::apps::tool_ui_resource_uri(tool.meta.as_ref()) {
                if !uri.starts_with("ui://")
                    || !self.resources.iter().any(|resource| resource.uri == uri)
                {
                    return Err(ProductOSMcpError::Registry(format!(
                        "tool '{}' in manifest '{}' links to MCP App resource '{uri}', but that ui:// resource is not mounted by this manifest",
                        tool.name, self.module_id
                    )));
                }
            }
        }
        for resource in &self.resources {
            let is_ui_uri = crate::protocol::apps::is_ui_resource_uri(&resource.uri);
            let invalid_app_mime = resource.mime_type.as_deref().is_some_and(|mime| {
                mime == crate::protocol::apps::MCP_APPS_HTML_MIME_TYPE && !is_ui_uri
            });
            let invalid_ui_mime = is_ui_uri
                && resource
                    .mime_type
                    .as_deref()
                    .is_some_and(|mime| mime != crate::protocol::apps::MCP_APPS_HTML_MIME_TYPE);
            if invalid_app_mime || invalid_ui_mime {
                return Err(ProductOSMcpError::Registry(format!(
                    "resource '{}' in manifest '{}' must pair a ui:// URI with MIME type '{}'",
                    resource.uri,
                    self.module_id,
                    crate::protocol::apps::MCP_APPS_HTML_MIME_TYPE
                )));
            }
        }
        Ok(())
    }
}

impl McpBaseServerConfig {
    /// Load config from a JSON file; paths in `extensions` resolve relative to the config parent.
    pub fn load_from_file(path: &std::path::Path) -> Result<(Self, PathBuf)> {
        let text = std::fs::read_to_string(path).map_err(|e| {
            ProductOSMcpError::Registry(format!("read config {}: {e}", path.display()))
        })?;
        let mut config: Self = serde_json::from_str(&text)?;
        let base = path
            .parent()
            .map(std::path::Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from("."));
        config.extensions.resolve_relative(&base);
        Ok((config, base))
    }
}

impl RuntimeExtensionsSettings {
    /// Resolve manifest and directory paths relative to `base`.
    pub fn resolve_relative(&mut self, base: &std::path::Path) {
        self.manifests = self
            .manifests
            .drain(..)
            .map(|p| resolve_path(base, &p))
            .collect();
        self.dirs = self
            .dirs
            .drain(..)
            .map(|p| resolve_path(base, &p))
            .collect();
    }

    /// Collect all manifest paths (explicit + discovered in dirs).
    pub fn discover_manifests(&self) -> Result<Vec<PathBuf>> {
        let mut paths = self.manifests.clone();
        for dir in &self.dirs {
            if !dir.is_dir() {
                return Err(ProductOSMcpError::Registry(format!(
                    "extension dir not found: {}",
                    dir.display()
                )));
            }
            for entry in std::fs::read_dir(dir).map_err(|e| {
                ProductOSMcpError::Registry(format!("read dir {}: {e}", dir.display()))
            })? {
                let entry = entry.map_err(|e| ProductOSMcpError::Registry(e.to_string()))?;
                let path = entry.path();
                if path.is_file() {
                    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
                    if name == "manifest.json" || name.ends_with(".extension.json") {
                        paths.push(path);
                    }
                } else if path.is_dir() {
                    let nested = path.join("manifest.json");
                    if nested.is_file() {
                        paths.push(nested);
                    }
                }
            }
        }
        paths.sort();
        paths.dedup();
        Ok(paths)
    }
}

fn resolve_path(base: &std::path::Path, path: &std::path::Path) -> PathBuf {
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        base.join(path)
    }
}
