//! Federate a child MCP server over stdio.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use serde_json::{Map, Value};

use crate::client::{merge_tool_name, McpClientSession};
use crate::error::{ProductOSMcpError, Result};
use crate::protocol::apps::{tool_ui_resource_uri, MCP_APPS_HTML_MIME_TYPE};
use crate::protocol::resources::{ResourceContents, ResourceReadResult};
use crate::protocol::tools::{ToolCallResult, ToolDefinition};
use crate::registry::{
    McpRegistry, McpRequestContext, RegisteredResource, RegisteredTool, ResourceHandler,
    ToolHandler,
};
use crate::response::McpResponseBuilder;

/// Shared child MCP session state (keeps the child process alive).
pub struct McpChildState {
    session: Arc<Mutex<McpClientSession>>,
    pub server_id: String,
}

struct FederatedResourceHandler {
    state: Arc<McpChildState>,
    upstream_uri: String,
    public_uri: String,
}

#[async_trait]
impl ResourceHandler for FederatedResourceHandler {
    async fn read(&self, uri: &str, _ctx: &McpRequestContext) -> Result<Vec<ResourceContents>> {
        if uri != self.public_uri {
            return Err(ProductOSMcpError::Registry(format!(
                "federated MCP resource not found: {uri}"
            )));
        }

        let state = self.state.clone();
        let upstream_uri = self.upstream_uri.clone();
        let value = tokio::task::spawn_blocking(move || {
            let session = state
                .session
                .lock()
                .map_err(|_| ProductOSMcpError::Other("mcp-child session mutex poisoned".into()))?;
            session.read_resource(&upstream_uri)
        })
        .await
        .map_err(|e| ProductOSMcpError::Other(format!("mcp-child task: {e}")))??;
        let mut result: ResourceReadResult = serde_json::from_value(value).map_err(|e| {
            ProductOSMcpError::Registry(format!(
                "mcp-child '{}' resources/read parse failed: {e}",
                self.state.server_id
            ))
        })?;
        for contents in &mut result.contents {
            contents.uri = self.public_uri.clone();
            if contents.mime_type.as_deref() != Some(MCP_APPS_HTML_MIME_TYPE) {
                return Err(ProductOSMcpError::Registry(format!(
                    "mcp-child '{}' MCP App resource '{}' has unexpected MIME type {:?}",
                    self.state.server_id, self.upstream_uri, contents.mime_type
                )));
            }
        }
        Ok(result.contents)
    }
}

struct FederatedToolHandler {
    state: Arc<McpChildState>,
    upstream_name: String,
}

#[async_trait]
impl ToolHandler for FederatedToolHandler {
    async fn call(
        &self,
        args: Map<String, Value>,
        _ctx: &McpRequestContext,
    ) -> Result<ToolCallResult> {
        let state = self.state.clone();
        let upstream = self.upstream_name.clone();
        let value = tokio::task::spawn_blocking(move || {
            let session = state.session.lock().map_err(|_| {
                crate::error::ProductOSMcpError::Other("mcp-child session mutex poisoned".into())
            })?;
            session.call_tool(&upstream, Value::Object(args))
        })
        .await
        .map_err(|e| crate::error::ProductOSMcpError::Other(format!("mcp-child task: {e}")))??;

        if let Ok(result) = serde_json::from_value::<ToolCallResult>(value.clone()) {
            return Ok(result);
        }
        Ok(McpResponseBuilder::success_json(&value))
    }
}

/// Register a federated child with the host's operational hook.
pub fn register_mcp_child_tools_with_log_trace(
    registry: &mut McpRegistry,
    server_id: &str,
    command: &str,
    args: &[String],
    cwd: Option<PathBuf>,
    env: &HashMap<String, String>,
    log_trace: product_os_log_trace::LogTrace,
) -> Result<Arc<McpChildState>> {
    let session = McpClientSession::spawn_with_options_and_log_trace(
        command,
        args,
        cwd.as_deref(),
        env,
        log_trace,
    )?;

    let list = session.list_tools()?;
    let tools_value = list.get("tools").cloned().ok_or_else(|| {
        ProductOSMcpError::Registry(format!(
            "mcp-child '{server_id}' tools/list missing tools array"
        ))
    })?;
    let mut tools: Vec<ToolDefinition> = serde_json::from_value(tools_value).map_err(|e| {
        ProductOSMcpError::Registry(format!(
            "mcp-child '{server_id}' tools/list parse failed: {e}"
        ))
    })?;

    let state = Arc::new(McpChildState {
        session: Arc::new(Mutex::new(session)),
        server_id: server_id.to_string(),
    });

    let mut resources = HashMap::new();
    for tool in &mut tools {
        if let Some(upstream_uri) = tool_ui_resource_uri(tool.meta.as_ref()).map(str::to_owned) {
            if !upstream_uri.starts_with("ui://") {
                return Err(ProductOSMcpError::Registry(format!(
                    "mcp-child '{server_id}' tool '{}' links to non-ui resource URI '{upstream_uri}'",
                    tool.name
                )));
            }
            let public_uri = namespace_ui_uri(server_id, &upstream_uri);
            rewrite_tool_ui_resource_uri(tool, &public_uri);
            resources.entry(upstream_uri).or_insert(public_uri);
        }
    }

    for (upstream_uri, public_uri) in resources {
        registry.register_resource(RegisteredResource {
            definition: crate::protocol::resources::ResourceDefinition {
                uri: public_uri.clone(),
                name: format!("{} MCP App", server_id),
                description: Some(format!("Federated MCP App resource from '{server_id}'.")),
                mime_type: Some(MCP_APPS_HTML_MIME_TYPE.into()),
                meta: None,
            },
            handler: Arc::new(FederatedResourceHandler {
                state: state.clone(),
                upstream_uri,
                public_uri,
            }),
        })?;
    }

    for mut tool in tools {
        let upstream = tool.name.clone();
        tool.name = merge_tool_name(server_id, &upstream);
        registry.register_tool(RegisteredTool {
            definition: tool,
            handler: Arc::new(FederatedToolHandler {
                state: state.clone(),
                upstream_name: upstream,
            }),
        })?;
    }

    Ok(state)
}

fn namespace_ui_uri(server_id: &str, upstream_uri: &str) -> String {
    fn hex(value: &str) -> String {
        value
            .as_bytes()
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect()
    }
    format!(
        "ui://product-os-mcp/{}/{}",
        hex(server_id),
        hex(upstream_uri)
    )
}

fn rewrite_tool_ui_resource_uri(tool: &mut ToolDefinition, public_uri: &str) {
    if let Some(meta) = tool.meta.as_mut() {
        if let Some(uri) = meta
            .get_mut("ui")
            .and_then(Value::as_object_mut)
            .and_then(|ui| ui.get_mut("resourceUri"))
        {
            *uri = Value::String(public_uri.to_string());
            return;
        }
        if let Some(uri) = meta.get_mut("ui/resourceUri") {
            *uri = Value::String(public_uri.to_string());
        }
    }
}
