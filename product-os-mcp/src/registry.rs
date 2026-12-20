//! Capability registries.

use std::collections::HashMap;
use std::sync::Arc;

use async_trait::async_trait;
use serde_json::{Map, Value};

use crate::error::{ProductOSMcpError, Result};
use crate::extensibility::CollisionPolicy;
use crate::extensions::CompletionRequest;
use crate::protocol::apps::{
    client_supports_mcp_apps, is_ui_resource_uri, tool_ui_resource_uri, McpAppsResource,
    McpAppsToolUiMetadata, MCP_APPS_HTML_MIME_TYPE,
};
use crate::protocol::prompts::{PromptDefinition, PromptGetResult};
use crate::protocol::resources::{ResourceContents, ResourceDefinition};
use crate::protocol::tools::{ToolCallResult, ToolDefinition};

/// Per-request MCP context.
#[derive(Debug, Clone, Default)]
pub struct McpRequestContext {
    /// Negotiated protocol version.
    pub protocol_version: String,
    /// Capabilities advertised for this request, or from `initialize` for legacy sessions.
    pub client_capabilities: Option<Value>,
    /// Client name if known.
    pub client_name: Option<String>,
    /// Optional tenant id.
    pub tenant_id: Option<String>,
    /// Caller OAuth-style scopes, when known.
    pub scopes: Vec<String>,
    /// Trusted OAuth principal injected by the authenticated HTTP boundary.
    /// MCP `_meta` values are never used to populate this field.
    pub principal: Option<McpAuthenticatedPrincipal>,
    /// Verified authentication context when the transport has authenticated
    /// this request. Claims in this value come from the configured verifier,
    /// never from MCP request metadata.
    pub authentication: Option<McpAuthenticatedContext>,
}

impl McpRequestContext {
    /// Whether the client advertised the MCP Apps HTML UI extension.
    pub fn supports_mcp_apps(&self) -> bool {
        client_supports_mcp_apps(self.client_capabilities.as_ref())
    }
}

/// Authenticated OAuth principal carried to a tool handler by the host server.
#[derive(Debug, Clone)]
pub struct McpAuthenticatedPrincipal {
    /// Stable platform user subject.
    pub subject_id: String,
    /// OAuth client identifier.
    pub client_id: String,
    /// Persisted delegated grant identifier, when the host tracks grants.
    pub grant_id: Option<String>,
}

/// Trusted token details propagated from a transport authenticator.
#[derive(Debug, Clone, Default)]
pub struct McpAuthenticatedContext {
    /// Principal identity, when the token carries a usable subject/client.
    pub principal: Option<McpAuthenticatedPrincipal>,
    /// Validated token issuer.
    pub issuer: Option<String>,
    /// Validated token audiences.
    pub audience: Vec<String>,
    /// Granted OAuth scopes.
    pub scopes: Vec<String>,
    /// Token expiry as a Unix timestamp.
    pub expires_at: Option<u64>,
    /// Validated token claims. Do not put raw bearer tokens here.
    pub claims: Map<String, Value>,
}

/// Tool handler trait.
#[async_trait]
pub trait ToolHandler: Send + Sync {
    /// Execute the tool with the given arguments and request context.
    async fn call(
        &self,
        args: Map<String, Value>,
        ctx: &McpRequestContext,
    ) -> Result<ToolCallResult>;
}

/// A tool definition paired with its handler.
pub struct RegisteredTool {
    /// Tool descriptor surfaced via `tools/list`.
    pub definition: ToolDefinition,
    /// Handler invoked on `tools/call`.
    pub handler: Arc<dyn ToolHandler>,
}

/// Resource handler trait.
#[async_trait]
pub trait ResourceHandler: Send + Sync {
    /// Read the resource contents for the given URI.
    async fn read(&self, uri: &str, ctx: &McpRequestContext) -> Result<Vec<ResourceContents>>;
}

/// A resource definition paired with its handler.
pub struct RegisteredResource {
    /// Resource descriptor surfaced via `resources/list`.
    pub definition: ResourceDefinition,
    /// Handler invoked on `resources/read`.
    pub handler: Arc<dyn ResourceHandler>,
}

/// Prompt handler trait.
#[async_trait]
pub trait PromptHandler: Send + Sync {
    /// Render the prompt with the given arguments and request context.
    async fn get(
        &self,
        args: Map<String, Value>,
        ctx: &McpRequestContext,
    ) -> Result<PromptGetResult>;
}

/// A prompt definition paired with its handler.
pub struct RegisteredPrompt {
    /// Prompt descriptor surfaced via `prompts/list`.
    pub definition: PromptDefinition,
    /// Handler invoked on `prompts/get`.
    pub handler: Arc<dyn PromptHandler>,
}

/// Dynamic completion handler for prompts/resources/tools.
#[async_trait]
pub trait CompletionHandler: Send + Sync {
    /// Return completion candidates when this handler applies.
    async fn complete(
        &self,
        req: &CompletionRequest,
        ctx: &McpRequestContext,
    ) -> Option<Vec<String>>;
}

/// Compiled registry of MCP capabilities.
#[derive(Default)]
pub struct McpRegistry {
    tools: HashMap<String, RegisteredTool>,
    resources: HashMap<String, RegisteredResource>,
    prompts: HashMap<String, RegisteredPrompt>,
    resource_scopes: HashMap<String, Vec<String>>,
    prompt_scopes: HashMap<String, Vec<String>>,
    collision_policy: CollisionPolicy,
    registering_module: Option<String>,
    completion_handlers: Vec<Arc<dyn CompletionHandler>>,
}

impl McpRegistry {
    /// Create an empty registry.
    pub fn new() -> Self {
        Self::default()
    }

    /// Set namespace collision policy for subsequent registrations.
    pub fn with_collision_policy(mut self, policy: CollisionPolicy) -> Self {
        self.collision_policy = policy;
        self
    }

    fn validate_mcp_app_resource_link(&self, tool_name: &str, uri: &str) -> Result<()> {
        if !is_ui_resource_uri(uri) {
            return Err(ProductOSMcpError::Registry(format!(
                "MCP App tool '{tool_name}' must link to a non-empty ui:// resource URI, got '{uri}'"
            )));
        }
        let Some(resource) = self.resources.get(uri) else {
            return Err(ProductOSMcpError::Registry(format!(
                "MCP App tool '{tool_name}' references unregistered UI resource '{uri}'"
            )));
        };
        if resource.definition.mime_type.as_deref() != Some(MCP_APPS_HTML_MIME_TYPE) {
            return Err(ProductOSMcpError::Registry(format!(
                "MCP App tool '{tool_name}' references resource '{uri}' with MIME type {:?}; expected '{MCP_APPS_HTML_MIME_TYPE}'",
                resource.definition.mime_type
            )));
        }
        Ok(())
    }

    fn validate_mcp_app_tool_metadata(
        &self,
        tool_name: &str,
        meta: Option<&Map<String, Value>>,
    ) -> Result<()> {
        let Some(meta) = meta else {
            return Ok(());
        };

        let nested_uri = if let Some(ui) = meta.get("ui") {
            let ui = ui.as_object().ok_or_else(|| {
                ProductOSMcpError::Registry(format!(
                    "MCP App tool '{tool_name}' has a non-object _meta.ui value"
                ))
            })?;
            if let Some(visibility) = ui.get("visibility") {
                let values = visibility.as_array().ok_or_else(|| {
                    ProductOSMcpError::Registry(format!(
                        "MCP App tool '{tool_name}' has a non-array UI visibility value"
                    ))
                })?;
                if values
                    .iter()
                    .any(|value| !matches!(value.as_str(), Some("model") | Some("app")))
                {
                    return Err(ProductOSMcpError::Registry(format!(
                        "MCP App tool '{tool_name}' has an unsupported UI visibility value"
                    )));
                }
            }
            if let Some(uri) = ui.get("resourceUri") {
                let uri = uri.as_str().ok_or_else(|| {
                    ProductOSMcpError::Registry(format!(
                        "MCP App tool '{tool_name}' has a non-string UI resourceUri"
                    ))
                })?;
                self.validate_mcp_app_resource_link(tool_name, uri)?;
                Some(uri)
            } else {
                None
            }
        } else {
            None
        };

        if let Some(legacy_uri) = meta.get("ui/resourceUri") {
            let legacy_uri = legacy_uri.as_str().ok_or_else(|| {
                ProductOSMcpError::Registry(format!(
                    "MCP App tool '{tool_name}' has a non-string legacy UI resource URI"
                ))
            })?;
            if nested_uri.is_some_and(|uri| uri != legacy_uri) {
                return Err(ProductOSMcpError::Registry(format!(
                    "MCP App tool '{tool_name}' has conflicting nested and legacy UI resource URIs"
                )));
            }
            self.validate_mcp_app_resource_link(tool_name, legacy_uri)?;
        }
        Ok(())
    }

    /// Set the module id used for prefix collision resolution.
    pub fn with_registering_module(mut self, module_id: impl Into<String>) -> Self {
        self.registering_module = Some(module_id.into());
        self
    }

    /// Number of registered tools.
    pub fn tool_count(&self) -> usize {
        self.tools.len()
    }

    /// Register a tool using the registry collision policy.
    pub fn register_tool(&mut self, mut tool: RegisteredTool) -> Result<()> {
        let name = tool.definition.name.clone();
        self.validate_mcp_app_tool_metadata(&name, tool.definition.meta.as_ref())?;
        if self.tools.contains_key(&name) {
            match self.collision_policy {
                CollisionPolicy::Reject => {
                    return Err(ProductOSMcpError::Registry(format!(
                        "duplicate tool '{name}'"
                    )));
                }
                CollisionPolicy::Prefix => {
                    let module = self.registering_module.as_deref().unwrap_or("module");
                    tool.definition.name = format!("{module}__{name}");
                }
                CollisionPolicy::Override => {
                    self.tools.remove(&name);
                }
            }
        }
        self.tools.insert(tool.definition.name.clone(), tool);
        Ok(())
    }

    /// Register a tool with a validated MCP Apps UI resource association.
    pub fn register_tool_with_mcp_app_ui(
        &mut self,
        mut tool: RegisteredTool,
        ui: McpAppsToolUiMetadata,
    ) -> Result<()> {
        self.validate_mcp_app_resource_link(&tool.definition.name, &ui.resource_uri)?;
        ui.apply_to_tool(&mut tool.definition);
        self.register_tool(tool)
    }

    /// Replace an existing tool or insert if absent.
    pub fn register_or_replace_tool(&mut self, tool: RegisteredTool) -> Result<()> {
        self.validate_mcp_app_tool_metadata(&tool.definition.name, tool.definition.meta.as_ref())?;
        self.tools.remove(&tool.definition.name);
        self.tools.insert(tool.definition.name.clone(), tool);
        Ok(())
    }

    /// Register a resource, rejecting duplicate URIs.
    pub fn register_resource(&mut self, resource: RegisteredResource) -> Result<()> {
        if self.resources.contains_key(&resource.definition.uri) {
            return Err(ProductOSMcpError::Registry(format!(
                "duplicate resource '{}'",
                resource.definition.uri
            )));
        }
        self.resources
            .insert(resource.definition.uri.clone(), resource);
        Ok(())
    }

    /// Register a static HTML MCP App resource with validated URI and MIME type.
    pub fn register_mcp_app_resource(&mut self, app: McpAppsResource) -> Result<()> {
        if !app.uri.starts_with("ui://") || app.uri.len() <= "ui://".len() {
            return Err(ProductOSMcpError::Registry(format!(
                "MCP App resource URI must use the non-empty ui:// scheme, got '{}'",
                app.uri
            )));
        }
        if app.html.trim().is_empty() {
            return Err(ProductOSMcpError::Registry(format!(
                "MCP App resource '{}' must contain an HTML document",
                app.uri
            )));
        }

        let uri = app.uri.clone();
        let definition = app.definition();
        let contents = app.contents();
        self.register_resource(RegisteredResource {
            definition,
            handler: Arc::new(StaticMcpAppsResourceHandler { uri, contents }),
        })
    }

    /// Replace an existing resource or insert if absent.
    pub fn register_or_replace_resource(&mut self, resource: RegisteredResource) -> Result<()> {
        if resource.definition.mime_type.as_deref() != Some(MCP_APPS_HTML_MIME_TYPE)
            && self.tools.values().any(|tool| {
                tool_ui_resource_uri(tool.definition.meta.as_ref())
                    == Some(resource.definition.uri.as_str())
            })
        {
            return Err(ProductOSMcpError::Registry(format!(
                "cannot replace MCP App resource '{}' with MIME type {:?}; linked tools require '{MCP_APPS_HTML_MIME_TYPE}'",
                resource.definition.uri, resource.definition.mime_type
            )));
        }
        self.resources.remove(&resource.definition.uri);
        self.resources
            .insert(resource.definition.uri.clone(), resource);
        Ok(())
    }

    /// Register a prompt, rejecting duplicate names.
    pub fn register_prompt(&mut self, prompt: RegisteredPrompt) -> Result<()> {
        if self.prompts.contains_key(&prompt.definition.name) {
            return Err(ProductOSMcpError::Registry(format!(
                "duplicate prompt '{}'",
                prompt.definition.name
            )));
        }
        self.prompts.insert(prompt.definition.name.clone(), prompt);
        Ok(())
    }

    /// List tool definitions, excluding any disabled by name.
    pub fn list_tools(&self, disabled: &[String]) -> Vec<ToolDefinition> {
        self.tools
            .values()
            .filter(|t| !disabled.contains(&t.definition.name))
            .map(|t| t.definition.clone())
            .collect()
    }

    /// List all resource definitions.
    pub fn list_resources(&self) -> Vec<ResourceDefinition> {
        self.resources
            .values()
            .map(|r| r.definition.clone())
            .collect()
    }

    /// List all prompt definitions.
    pub fn list_prompts(&self) -> Vec<PromptDefinition> {
        self.prompts
            .values()
            .map(|p| p.definition.clone())
            .collect()
    }

    /// Look up a registered tool by name.
    pub fn get_tool(&self, name: &str) -> Option<&RegisteredTool> {
        self.tools.get(name)
    }

    /// Required scopes for a tool, if any.
    pub fn tool_required_scopes(&self, name: &str) -> Vec<String> {
        self.get_tool(name)
            .and_then(|t| t.definition.annotations.as_ref())
            .map(|a| a.required_scopes.clone())
            .unwrap_or_default()
    }

    /// Look up a registered resource by URI.
    pub fn get_resource(&self, uri: &str) -> Option<&RegisteredResource> {
        self.resources.get(uri)
    }

    /// Require every listed scope before a resource can be read.
    pub fn require_resource_scopes<I, S>(&mut self, uri: &str, scopes: I) -> Result<()>
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        if !self.resources.contains_key(uri) {
            return Err(ProductOSMcpError::Registry(format!(
                "cannot assign scopes to unknown resource '{uri}'"
            )));
        }
        self.resource_scopes.insert(
            uri.to_string(),
            scopes.into_iter().map(Into::into).collect(),
        );
        Ok(())
    }

    /// Return scopes required to read a resource.
    pub fn resource_required_scopes(&self, uri: &str) -> Vec<String> {
        self.resource_scopes.get(uri).cloned().unwrap_or_default()
    }

    /// Register a dynamic completion handler (consulted before registry defaults).
    pub fn register_completion_handler(&mut self, handler: Arc<dyn CompletionHandler>) {
        self.completion_handlers.push(handler);
    }

    /// Invoke registered completion handlers.
    pub async fn complete_dynamic(
        &self,
        req: &CompletionRequest,
        ctx: &McpRequestContext,
    ) -> Option<Vec<String>> {
        for handler in &self.completion_handlers {
            if let Some(values) = handler.complete(req, ctx).await {
                return Some(values);
            }
        }
        None
    }

    /// Look up a registered prompt by name.
    pub fn get_prompt(&self, name: &str) -> Option<&RegisteredPrompt> {
        self.prompts.get(name)
    }

    /// Require every listed scope before a prompt can be rendered.
    pub fn require_prompt_scopes<I, S>(&mut self, name: &str, scopes: I) -> Result<()>
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        if !self.prompts.contains_key(name) {
            return Err(ProductOSMcpError::Registry(format!(
                "cannot assign scopes to unknown prompt '{name}'"
            )));
        }
        self.prompt_scopes.insert(
            name.to_string(),
            scopes.into_iter().map(Into::into).collect(),
        );
        Ok(())
    }

    /// Return scopes required to render a prompt.
    pub fn prompt_required_scopes(&self, name: &str) -> Vec<String> {
        self.prompt_scopes.get(name).cloned().unwrap_or_default()
    }
}

struct StaticMcpAppsResourceHandler {
    uri: String,
    contents: ResourceContents,
}

#[async_trait]
impl ResourceHandler for StaticMcpAppsResourceHandler {
    async fn read(&self, uri: &str, _ctx: &McpRequestContext) -> Result<Vec<ResourceContents>> {
        if uri != self.uri {
            return Err(ProductOSMcpError::Registry(format!(
                "MCP App resource not found: {uri}"
            )));
        }
        if self.contents.mime_type.as_deref() != Some(MCP_APPS_HTML_MIME_TYPE) {
            return Err(ProductOSMcpError::Registry(format!(
                "MCP App resource '{}' has an invalid MIME type",
                self.uri
            )));
        }
        Ok(vec![self.contents.clone()])
    }
}
