//! MCP method routing on top of JSON-RPC.

use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine as _;
use product_os_jsonrpc::{
    HandlerOutcome, JsonRpcErrorObject, JsonRpcHandler, JsonRpcId, Result as JrResult,
};
use product_os_log_trace::EventContext;
use product_os_log_trace::LogTrace;
use serde_json::{json, Value};
use tokio::runtime::Handle;

use crate::build_info::BuildInfo;
use crate::compat::{McpCapabilityFilter, McpResponseShaper};
use crate::composition::BuiltMcpServer;
use crate::extensions::{CompletionRequest, CompletionResult, CompletionValues, TaskStatus};
use crate::governance::{scopes_satisfied, AuditEvent, GovernedMcpRuntime, PolicyDecision};
use crate::protocol::apps::{
    MCP_CLIENT_CAPABILITIES_META_KEY, MCP_CLIENT_INFO_META_KEY, MCP_MODERN_PROTOCOL_VERSION,
    MCP_PROTOCOL_VERSION_META_KEY, MCP_SERVER_INFO_META_KEY,
};
use crate::protocol::prompts::PromptsListResult;
use crate::protocol::resources::{ResourceReadResult, ResourcesListResult};
use crate::protocol::tools::{ToolCallResult, ToolDefinition, ToolsListResult};
use crate::protocol::{InitializeResult, ServerInfo};
use crate::registry::{McpAuthenticatedContext, McpAuthenticatedPrincipal, McpRequestContext};
use crate::response::McpResponseBuilder;

const LIST_PAGE_SIZE: usize = 100;

fn decode_list_cursor(
    params: &Value,
    collection: &str,
) -> Result<Option<String>, JsonRpcErrorObject> {
    let Some(cursor) = params.get("cursor") else {
        return Ok(None);
    };
    let Some(cursor) = cursor.as_str() else {
        return Err(JsonRpcErrorObject::invalid_params(
            "pagination cursor must be a string",
        ));
    };
    let payload = URL_SAFE_NO_PAD
        .decode(cursor)
        .map_err(|_| JsonRpcErrorObject::invalid_params("pagination cursor is invalid"))?;
    let payload = String::from_utf8(payload)
        .map_err(|_| JsonRpcErrorObject::invalid_params("pagination cursor is invalid"))?;
    let mut fields = payload.splitn(3, '\0');
    if fields.next() != Some("product-os-mcp-list-v1") || fields.next() != Some(collection) {
        return Err(JsonRpcErrorObject::invalid_params(
            "pagination cursor is invalid for this list",
        ));
    }
    fields
        .next()
        .map(|key| Some(key.to_owned()))
        .ok_or_else(|| JsonRpcErrorObject::invalid_params("pagination cursor is invalid"))
}

fn encode_list_cursor(collection: &str, key: &str) -> String {
    URL_SAFE_NO_PAD.encode(format!("product-os-mcp-list-v1\0{collection}\0{key}"))
}

fn paginate<T>(
    items: Vec<T>,
    params: &Value,
    collection: &str,
    key: impl Fn(&T) -> &str,
) -> Result<(Vec<T>, Option<String>), JsonRpcErrorObject>
where
    T: Clone,
{
    let cursor = decode_list_cursor(params, collection)?;
    let mut items = items;
    items.sort_by(|left, right| key(left).cmp(key(right)));
    let start = cursor
        .as_deref()
        .map_or(0, |after| items.partition_point(|item| key(item) <= after));
    let end = start.saturating_add(LIST_PAGE_SIZE).min(items.len());
    let next_cursor =
        (end < items.len()).then(|| encode_list_cursor(collection, key(&items[end - 1])));
    Ok((items[start..end].to_vec(), next_cursor))
}

/// Routes MCP JSON-RPC methods to registries and governance hooks.
pub struct McpRouter {
    server: Arc<BuiltMcpServer>,
    governance: GovernedMcpRuntime,
    build: BuildInfo,
    shaper: McpResponseShaper,
    filter: McpCapabilityFilter,
    initialize_received: AtomicBool,
    client_capabilities: std::sync::Mutex<Option<Value>>,
    client_name: std::sync::Mutex<Option<String>>,
    legacy_protocol_version: std::sync::Mutex<Option<String>>,
    #[cfg(all(feature = "stdio", unix))]
    stdio_restart_enabled: bool,
    trusted_principal: Option<McpAuthenticatedPrincipal>,
    trusted_scopes: Vec<String>,
    trusted_authentication: Option<McpAuthenticatedContext>,
    log_trace: LogTrace,
    event_context: EventContext,
}

impl McpRouter {
    /// Construct a router over a built server with governance and build info.
    pub fn new(
        server: Arc<BuiltMcpServer>,
        governance: GovernedMcpRuntime,
        build: BuildInfo,
    ) -> Self {
        #[cfg(all(feature = "stdio", unix))]
        let restart_context = server
            .restart_control
            .as_ref()
            .and_then(|control| control.session_context());
        let filter = McpCapabilityFilter::from_config(
            server.config.client_profile,
            server.overlay.disabled_tools(),
        );
        let shaper = McpResponseShaper::for_profile(server.config.client_profile);
        let log_trace = server.log_trace.clone();
        Self {
            server,
            governance,
            build,
            shaper,
            filter,
            initialize_received: AtomicBool::new({
                #[cfg(all(feature = "stdio", unix))]
                {
                    restart_context.is_some()
                }
                #[cfg(not(all(feature = "stdio", unix)))]
                {
                    false
                }
            }),
            client_capabilities: std::sync::Mutex::new({
                #[cfg(all(feature = "stdio", unix))]
                {
                    restart_context
                        .as_ref()
                        .and_then(|context| context.client_capabilities.clone())
                }
                #[cfg(not(all(feature = "stdio", unix)))]
                {
                    None
                }
            }),
            client_name: std::sync::Mutex::new({
                #[cfg(all(feature = "stdio", unix))]
                {
                    restart_context
                        .as_ref()
                        .and_then(|context| context.client_name.clone())
                }
                #[cfg(not(all(feature = "stdio", unix)))]
                {
                    None
                }
            }),
            legacy_protocol_version: std::sync::Mutex::new({
                #[cfg(all(feature = "stdio", unix))]
                {
                    restart_context
                        .as_ref()
                        .map(|context| context.protocol_version.clone())
                }
                #[cfg(not(all(feature = "stdio", unix)))]
                {
                    None
                }
            }),
            #[cfg(all(feature = "stdio", unix))]
            stdio_restart_enabled: false,
            trusted_principal: None,
            trusted_scopes: Vec::new(),
            trusted_authentication: None,
            log_trace,
            event_context: EventContext::default(),
        }
    }

    #[cfg(all(feature = "stdio", unix))]
    pub(crate) fn with_stdio_restart_tool(mut self, enabled: bool) -> Self {
        self.stdio_restart_enabled = enabled;
        self
    }

    /// Attach the principal verified by the transport layer. This value is
    /// authoritative for tool scopes and ownership checks; request `_meta`
    /// fields cannot replace it.
    pub fn with_authenticated_principal(
        mut self,
        principal: McpAuthenticatedPrincipal,
        scopes: Vec<String>,
        grant_id: Option<String>,
    ) -> Self {
        self.trusted_principal = Some(McpAuthenticatedPrincipal {
            grant_id,
            ..principal
        });
        self.trusted_scopes = scopes;
        self.trusted_authentication = Some(McpAuthenticatedContext {
            principal: self.trusted_principal.clone(),
            scopes: self.trusted_scopes.clone(),
            ..McpAuthenticatedContext::default()
        });
        self
    }

    /// Attach validated host request correlation to producer events.
    pub fn with_event_context(mut self, context: EventContext) -> Self {
        self.event_context = context;
        self
    }

    /// Attach all claims validated by the transport authenticator.
    pub fn with_authentication_context(mut self, context: McpAuthenticatedContext) -> Self {
        self.trusted_principal = context.principal.clone();
        self.trusted_scopes = context.scopes.clone();
        self.trusted_authentication = Some(context);
        self
    }

    fn ctx(&self, params: &Value) -> McpRequestContext {
        let request_meta = params.get("_meta");
        let client_info = request_meta
            .and_then(|meta| meta.get(MCP_CLIENT_INFO_META_KEY))
            .or_else(|| params.get("clientInfo"));
        let client_name = client_info
            .and_then(|c| c.get("name"))
            .and_then(|n| n.as_str())
            .map(str::to_string)
            .or_else(|| self.client_name.lock().ok().and_then(|name| name.clone()));
        let client_capabilities = request_meta
            .and_then(|meta| meta.get(MCP_CLIENT_CAPABILITIES_META_KEY))
            .cloned()
            .or_else(|| params.get("capabilities").cloned())
            .or_else(|| {
                self.client_capabilities
                    .lock()
                    .ok()
                    .and_then(|capabilities| capabilities.clone())
            });
        let protocol_version = request_meta
            .and_then(|meta| meta.get(MCP_PROTOCOL_VERSION_META_KEY))
            .and_then(Value::as_str)
            .map(str::to_string)
            .or_else(|| {
                self.legacy_protocol_version
                    .lock()
                    .ok()
                    .and_then(|version| version.clone())
            })
            .unwrap_or_else(|| self.server.config.protocol_version.clone());
        let scopes = self.trusted_scopes.clone();
        McpRequestContext {
            protocol_version,
            client_capabilities,
            client_name,
            tenant_id: self
                .trusted_principal
                .as_ref()
                .map(|principal| principal.subject_id.clone()),
            scopes,
            principal: self.trusted_principal.clone(),
            authentication: self.trusted_authentication.clone(),
        }
    }

    fn block_on<F: std::future::Future>(&self, fut: F) -> F::Output {
        if let Ok(handle) = Handle::try_current() {
            tokio::task::block_in_place(|| handle.block_on(fut))
        } else {
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .expect("tokio runtime")
                .block_on(fut)
        }
    }

    fn cache_meta(&self) -> crate::extensions::CacheMetadata {
        self.server.extensions.cache_metadata()
    }

    fn apply_tool_aliases(&self, mut tools: Vec<ToolDefinition>) -> Vec<ToolDefinition> {
        let aliases = self.server.overlay.tool_aliases();
        for tool in &mut tools {
            if let Some(alias) = aliases.get(&tool.name) {
                tool.name = alias.clone();
            }
        }
        tools
    }

    fn tool_is_app_only(tool: &ToolDefinition) -> bool {
        tool.meta
            .as_ref()
            .and_then(|meta| meta.get("ui"))
            .and_then(|ui| ui.get("visibility"))
            .and_then(Value::as_array)
            .is_some_and(|visibility| {
                !visibility
                    .iter()
                    .any(|audience| audience.as_str() == Some("model"))
            })
    }

    fn idempotency_key(params: &Value) -> Option<String> {
        params
            .get("idempotencyKey")
            .or_else(|| params.get("_meta").and_then(|m| m.get("idempotencyKey")))
            .and_then(|v| v.as_str())
            .map(str::to_string)
    }

    fn completion(&self, req: &CompletionRequest, params: &Value) -> CompletionResult {
        let ctx = self.ctx(params);
        if let Some(values) = self.block_on(self.server.registry.complete_dynamic(req, &ctx)) {
            return Self::completion_result(values);
        }

        let prefix = req.argument.value.to_ascii_lowercase();
        let mut values: Vec<String> = match req.r#ref.r#type.as_str() {
            "ref/prompt" => {
                if req.argument.name == "name" || req.r#ref.name.is_none() {
                    self.server
                        .registry
                        .list_prompts()
                        .into_iter()
                        .map(|p| p.name)
                        .collect()
                } else if let Some(prompt_name) = &req.r#ref.name {
                    if let Some(prompt) = self.server.registry.get_prompt(prompt_name) {
                        if let Some(arg) = prompt
                            .definition
                            .arguments
                            .iter()
                            .find(|a| a.name == req.argument.name)
                        {
                            if !arg.enum_values.is_empty() {
                                arg.enum_values.clone()
                            } else {
                                prompt
                                    .definition
                                    .arguments
                                    .iter()
                                    .map(|a| a.name.clone())
                                    .collect()
                            }
                        } else {
                            Vec::new()
                        }
                    } else {
                        Vec::new()
                    }
                } else {
                    Vec::new()
                }
            }
            "ref/resource" => self
                .server
                .registry
                .list_resources()
                .into_iter()
                .map(|r| r.uri)
                .collect(),
            _ => Vec::new(),
        };
        values.retain(|v| prefix.is_empty() || v.to_ascii_lowercase().starts_with(&prefix));
        Self::completion_result(values)
    }

    fn completion_result(mut values: Vec<String>) -> CompletionResult {
        values.sort();
        values.dedup();
        let total = values.len() as u64;
        CompletionResult {
            completion: CompletionValues {
                values: values.into_iter().take(100).collect(),
                total: Some(total),
                has_more: Some(total > 100),
            },
        }
    }

    fn effective_server_version(&self) -> &str {
        self.server
            .config
            .version
            .as_deref()
            .unwrap_or(&self.build.version)
    }
}

impl JsonRpcHandler for McpRouter {
    fn handle(
        &self,
        method: &str,
        params: Option<Value>,
        _id: Option<&JsonRpcId>,
    ) -> JrResult<HandlerOutcome> {
        let started = std::time::Instant::now();
        let operation = product_os_jsonrpc::events::method_category(method);
        let result: JrResult<HandlerOutcome> = (|| {
            let params = params.unwrap_or_else(|| json!({}));
            let modern_version = params
                .get("_meta")
                .and_then(|meta| meta.get(MCP_PROTOCOL_VERSION_META_KEY))
                .and_then(Value::as_str);
            if let Some(version) = modern_version {
                self.initialize_received.store(true, Ordering::Relaxed);
                if version != MCP_MODERN_PROTOCOL_VERSION {
                    return Ok(HandlerOutcome::ProtocolError(JsonRpcErrorObject {
                        code: -32022,
                        message: "Unsupported protocol version".into(),
                        data: Some(json!({
                            "supported": [MCP_MODERN_PROTOCOL_VERSION],
                            "requested": version,
                        })),
                    }));
                }
                if !params
                    .get("_meta")
                    .and_then(|meta| meta.get(MCP_CLIENT_CAPABILITIES_META_KEY))
                    .is_some_and(Value::is_object)
                {
                    return Ok(HandlerOutcome::ProtocolError(
                    JsonRpcErrorObject::invalid_params(format!(
                        "modern MCP requests require object-valued _meta.{MCP_CLIENT_CAPABILITIES_META_KEY}"
                    )),
                ));
                }
                if method == "initialize" {
                    return Ok(HandlerOutcome::ProtocolError(
                        JsonRpcErrorObject::invalid_request(
                            "initialize is not used by the stateless MCP protocol",
                        ),
                    ));
                }
            }
            let modern = modern_version == Some(MCP_MODERN_PROTOCOL_VERSION);
            let cache = if modern {
                None
            } else {
                Some(self.cache_meta())
            };
            let outcome: JrResult<HandlerOutcome> = match method {
                "notifications/initialized" | "notifications/cancelled" => {
                    Ok(HandlerOutcome::Result(Value::Null))
                }
                "server/discover" => Ok(HandlerOutcome::Result(json!({
                    "supportedVersions": [MCP_MODERN_PROTOCOL_VERSION],
                    "capabilities": {
                        "tools": {},
                        "resources": {},
                        "prompts": {},
                        "extensions": {
                            "io.modelcontextprotocol/ui": {
                                "mimeTypes": ["text/html;profile=mcp-app"]
                            }
                        }
                    },
                    "instructions": self.server.config.instructions.clone(),
                    "ttlMs": 3_600_000,
                    "cacheScope": "public"
                }))),
                "initialize" => {
                    self.initialize_received.store(true, Ordering::Relaxed);
                    if let Ok(mut client_capabilities) = self.client_capabilities.lock() {
                        *client_capabilities = params.get("capabilities").cloned();
                    }
                    if let Ok(mut client_name) = self.client_name.lock() {
                        *client_name = params
                            .get("clientInfo")
                            .and_then(|client| client.get("name"))
                            .and_then(Value::as_str)
                            .map(str::to_string);
                    }
                    let negotiated = params
                        .get("protocolVersion")
                        .and_then(|v| v.as_str())
                        .unwrap_or("2025-11-25");
                    if let Ok(mut protocol_version) = self.legacy_protocol_version.lock() {
                        *protocol_version = Some(negotiated.to_string());
                    }
                    let result = InitializeResult {
                        protocol_version: negotiated.to_string(),
                        capabilities: json!({
                            "tools": {"listChanged": true},
                            "resources": {"subscribe": true},
                            "prompts": {},
                            "completions": {}
                        }),
                        server_info: ServerInfo {
                            name: self.server.config.name.clone(),
                            version: self.effective_server_version().to_owned(),
                        },
                        instructions: self.server.config.instructions.clone(),
                    };
                    Ok(HandlerOutcome::Result(
                        serde_json::to_value(result).unwrap_or(Value::Null),
                    ))
                }
                "ping" => Ok(HandlerOutcome::Result(json!({}))),
                "tools/list" => {
                    let ctx = self.ctx(&params);
                    let supports_mcp_apps = ctx.supports_mcp_apps();
                    let mut names: Vec<String> = self
                        .server
                        .registry
                        .list_tools(self.filter.disabled_tools())
                        .into_iter()
                        .filter(|tool| supports_mcp_apps || !Self::tool_is_app_only(tool))
                        .map(|t| t.name)
                        .collect();
                    names = self.governance.policy.filter_tools(&names, &ctx);
                    let mut tools = self.apply_tool_aliases(
                        self.server
                            .registry
                            .list_tools(self.filter.disabled_tools())
                            .into_iter()
                            .filter(|tool| {
                                #[cfg(all(feature = "stdio", unix))]
                                {
                                    self.stdio_restart_enabled || tool.name != "server.restart"
                                }
                                #[cfg(not(all(feature = "stdio", unix)))]
                                {
                                    tool.name != "server.restart"
                                }
                            })
                            .filter(|t| names.contains(&t.name))
                            .collect(),
                    );
                    if !supports_mcp_apps {
                        for tool in &mut tools {
                            if let Some(meta) = tool.meta.as_mut() {
                                meta.remove("ui");
                                meta.remove("ui/resourceUri");
                                if meta.is_empty() {
                                    tool.meta = None;
                                }
                            }
                        }
                    }
                    let (tools, next_cursor) =
                        match paginate(tools, &params, "tools", |tool: &ToolDefinition| {
                            tool.name.as_str()
                        }) {
                            Ok(page) => page,
                            Err(error) => return Ok(HandlerOutcome::ProtocolError(error)),
                        };
                    let result = ToolsListResult { tools, next_cursor };
                    Ok(HandlerOutcome::Result(
                        self.shaper.tools_list(result, cache.as_ref()),
                    ))
                }
                "tools/call" => {
                    let client_name = params
                        .get("name")
                        .and_then(|v| v.as_str())
                        .unwrap_or_default();
                    let resolved = self.server.overlay.resolve_tool_name(client_name);
                    #[cfg(all(feature = "stdio", unix))]
                    if resolved == "server.restart" && !self.stdio_restart_enabled {
                        let result = McpResponseBuilder::error(
                            "server.restart is available only through the managed stdio server loop",
                        );
                        return Ok(HandlerOutcome::Result(self.shaper.tool_call(result)));
                    }
                    let args = params
                        .get("arguments")
                        .and_then(|v| v.as_object())
                        .cloned()
                        .unwrap_or_default();
                    let ctx = self.ctx(&params);

                    if !ctx.supports_mcp_apps()
                        && self
                            .server
                            .registry
                            .get_tool(&resolved)
                            .is_some_and(|tool| Self::tool_is_app_only(&tool.definition))
                    {
                        return Ok(HandlerOutcome::ProtocolError(
                            JsonRpcErrorObject::invalid_params(format!(
                                "tool '{client_name}' requires a client that supports MCP Apps"
                            )),
                        ));
                    }

                    if let Some(key) = Self::idempotency_key(&params) {
                        if let Some(cached) = self.server.extensibility.idempotency.get(&key) {
                            if let Ok(result) = serde_json::from_value::<ToolCallResult>(cached) {
                                return Ok(HandlerOutcome::Result(self.shaper.tool_call(result)));
                            }
                        }
                    }

                    if !self.server.extensibility.backpressure.try_acquire() {
                        let result = McpResponseBuilder::rate_limited(
                            "server at capacity; retry shortly",
                            5,
                        );
                        return Ok(HandlerOutcome::Result(self.shaper.tool_call(result)));
                    }

                    let rate_key = format!("tool:{resolved}");
                    if let Err(e) = self.governance.rate_limiter.check(&rate_key) {
                        self.server.extensibility.backpressure.release();
                        let result = McpResponseBuilder::rate_limited(e.to_string(), 60);
                        return Ok(HandlerOutcome::Result(self.shaper.tool_call(result)));
                    }

                    let required_scopes = self.server.registry.tool_required_scopes(&resolved);
                    if !scopes_satisfied(&required_scopes, &ctx) {
                        self.server.extensibility.backpressure.release();
                        let result = McpResponseBuilder::error(format!(
                            "missing required scope for tool '{client_name}'"
                        ));
                        return Ok(HandlerOutcome::Result(self.shaper.tool_call(result)));
                    }

                    match self.governance.policy.decide_tool_call(&resolved, &ctx) {
                        PolicyDecision::Deny(msg) => {
                            self.server.extensibility.backpressure.release();
                            self.governance.audit.record(AuditEvent {
                                action: "tools/call".into(),
                                target: resolved.clone(),
                                outcome: "denied".into(),
                                tenant_id: ctx.tenant_id.clone(),
                            });
                            let result = McpResponseBuilder::error(msg);
                            return Ok(HandlerOutcome::Result(self.shaper.tool_call(result)));
                        }
                        PolicyDecision::ApprovalRequired(msg) => {
                            self.server.extensibility.backpressure.release();
                            let result = McpResponseBuilder::approval_required(msg);
                            return Ok(HandlerOutcome::Result(self.shaper.tool_call(result)));
                        }
                        PolicyDecision::Allow => {}
                    }

                    let Some(tool) = self.server.registry.get_tool(&resolved) else {
                        self.server.extensibility.backpressure.release();
                        let result =
                            McpResponseBuilder::error(format!("unknown tool '{client_name}'"));
                        return Ok(HandlerOutcome::Result(self.shaper.tool_call(result)));
                    };
                    let call = self.block_on(tool.handler.call(args, &ctx));
                    self.server.extensibility.backpressure.release();

                    let result = match call {
                        Ok(r) => r,
                        Err(e) => McpResponseBuilder::error(e.to_string()),
                    };

                    if let Some(key) = Self::idempotency_key(&params) {
                        if let Ok(value) = serde_json::to_value(&result) {
                            self.server.extensibility.idempotency.put(key, value);
                        }
                    }

                    self.governance.audit.record(AuditEvent {
                        action: "tools/call".into(),
                        target: resolved,
                        outcome: if result.is_error {
                            "error".into()
                        } else {
                            "ok".into()
                        },
                        tenant_id: ctx.tenant_id.clone(),
                    });
                    Ok(HandlerOutcome::Result(self.shaper.tool_call(result)))
                }
                "resources/list" => {
                    let ctx = self.ctx(&params);
                    let resources = self
                        .server
                        .registry
                        .list_resources()
                        .into_iter()
                        .filter(|resource| {
                            let required =
                                self.server.registry.resource_required_scopes(&resource.uri);
                            scopes_satisfied(&required, &ctx)
                        })
                        .collect();
                    let (resources, next_cursor) = match paginate(
                        resources,
                        &params,
                        "resources",
                        |resource: &crate::protocol::resources::ResourceDefinition| {
                            resource.uri.as_str()
                        },
                    ) {
                        Ok(page) => page,
                        Err(error) => return Ok(HandlerOutcome::ProtocolError(error)),
                    };
                    let result = ResourcesListResult {
                        resources,
                        next_cursor,
                    };
                    Ok(HandlerOutcome::Result(
                        self.shaper.resources_list(result, cache.as_ref()),
                    ))
                }
                "resources/read" => {
                    let uri = params
                        .get("uri")
                        .and_then(|v| v.as_str())
                        .unwrap_or_default();
                    let ctx = self.ctx(&params);
                    let Some(resource) = self.server.registry.get_resource(uri) else {
                        return Err(product_os_jsonrpc::JsonRpcError::InvalidMessage(format!(
                            "resource not found: {uri}"
                        )));
                    };
                    let required = self.server.registry.resource_required_scopes(uri);
                    if !scopes_satisfied(&required, &ctx) {
                        return Ok(HandlerOutcome::ProtocolError(
                            JsonRpcErrorObject::invalid_params(format!(
                                "missing required scope to read resource '{uri}'"
                            )),
                        ));
                    }
                    let read = self.block_on(resource.handler.read(uri, &ctx));
                    match read {
                        Ok(contents) => {
                            let result = ResourceReadResult { contents };
                            Ok(HandlerOutcome::Result(
                                serde_json::to_value(result).unwrap_or(Value::Null),
                            ))
                        }
                        Err(e) => {
                            let result = McpResponseBuilder::error(e.to_string());
                            Ok(HandlerOutcome::Result(self.shaper.tool_call(result)))
                        }
                    }
                }
                "resources/templates/list" => {
                    let (resource_templates, next_cursor) =
                        match paginate(Vec::<Value>::new(), &params, "resources/templates", |_| "")
                        {
                            Ok(page) => page,
                            Err(error) => return Ok(HandlerOutcome::ProtocolError(error)),
                        };
                    let mut result = json!({"resourceTemplates": resource_templates});
                    if let Some(next_cursor) = next_cursor {
                        result["nextCursor"] = json!(next_cursor);
                    }
                    Ok(HandlerOutcome::Result(result))
                }
                "resources/subscribe" => {
                    let uri = params
                        .get("uri")
                        .and_then(|v| v.as_str())
                        .unwrap_or_default();
                    let subscription_id = self.server.extensions.subscribe(uri);
                    Ok(HandlerOutcome::Result(
                        json!({"subscriptionId": subscription_id}),
                    ))
                }
                "resources/unsubscribe" => {
                    let sub_id = params
                        .get("subscriptionId")
                        .and_then(|v| v.as_str())
                        .unwrap_or_default();
                    let ok = self.server.extensions.unsubscribe(sub_id);
                    Ok(HandlerOutcome::Result(json!({"ok": ok})))
                }
                "prompts/list" => {
                    let ctx = self.ctx(&params);
                    let prompts = self
                        .server
                        .registry
                        .list_prompts()
                        .into_iter()
                        .filter(|prompt| {
                            let required =
                                self.server.registry.prompt_required_scopes(&prompt.name);
                            scopes_satisfied(&required, &ctx)
                        })
                        .collect();
                    let (prompts, next_cursor) = match paginate(
                        prompts,
                        &params,
                        "prompts",
                        |prompt: &crate::protocol::prompts::PromptDefinition| prompt.name.as_str(),
                    ) {
                        Ok(page) => page,
                        Err(error) => return Ok(HandlerOutcome::ProtocolError(error)),
                    };
                    let result = PromptsListResult {
                        prompts,
                        next_cursor,
                    };
                    Ok(HandlerOutcome::Result(
                        self.shaper.prompts_list(result, cache.as_ref()),
                    ))
                }
                "prompts/get" => {
                    let name = params
                        .get("name")
                        .and_then(|v| v.as_str())
                        .unwrap_or_default();
                    let args = params
                        .get("arguments")
                        .and_then(|v| v.as_object())
                        .cloned()
                        .unwrap_or_default();
                    let ctx = self.ctx(&params);
                    let Some(prompt) = self.server.registry.get_prompt(name) else {
                        return Ok(HandlerOutcome::ProtocolError(
                            JsonRpcErrorObject::invalid_params(format!("unknown prompt '{name}'")),
                        ));
                    };
                    let required = self.server.registry.prompt_required_scopes(name);
                    if !scopes_satisfied(&required, &ctx) {
                        return Ok(HandlerOutcome::ProtocolError(
                            JsonRpcErrorObject::invalid_params(format!(
                                "missing required scope for prompt '{name}'"
                            )),
                        ));
                    }
                    let got = self.block_on(prompt.handler.get(args, &ctx));
                    match got {
                        Ok(result) => Ok(HandlerOutcome::Result(
                            serde_json::to_value(result).unwrap_or(Value::Null),
                        )),
                        Err(e) => Ok(HandlerOutcome::ProtocolError(JsonRpcErrorObject::internal(
                            e.to_string(),
                        ))),
                    }
                }
                "completion/complete" => {
                    let req: CompletionRequest = match serde_json::from_value(params.clone()) {
                        Ok(r) => r,
                        Err(e) => {
                            return Ok(HandlerOutcome::ProtocolError(
                                JsonRpcErrorObject::invalid_params(e.to_string()),
                            ))
                        }
                    };
                    let result = self.completion(&req, &params);
                    Ok(HandlerOutcome::Result(
                        serde_json::to_value(result).unwrap_or(Value::Null),
                    ))
                }
                "notifications/drain" => {
                    let notifications = self.server.extensions.drain_notifications();
                    Ok(HandlerOutcome::Result(
                        json!({ "notifications": notifications }),
                    ))
                }
                "tasks/get" => {
                    let task_id = params
                        .get("taskId")
                        .and_then(|v| v.as_str())
                        .unwrap_or_default();
                    let handle = self.block_on(self.server.extensibility.task_store.get(task_id));
                    match handle {
                        Some(h) => Ok(HandlerOutcome::Result(
                            serde_json::to_value(h).unwrap_or(Value::Null),
                        )),
                        None => Ok(HandlerOutcome::ProtocolError(
                            JsonRpcErrorObject::invalid_params(format!("unknown task '{task_id}'")),
                        )),
                    }
                }
                "tasks/result" => {
                    let task_id = params
                        .get("taskId")
                        .and_then(|v| v.as_str())
                        .unwrap_or_default();
                    let handle = self.block_on(self.server.extensibility.task_store.get(task_id));
                    match handle {
                        Some(h)
                            if matches!(
                                h.status,
                                TaskStatus::Completed | TaskStatus::Failed | TaskStatus::Cancelled
                            ) =>
                        {
                            Ok(HandlerOutcome::Result(json!({
                                "taskId": h.task_id,
                                "status": h.status,
                                "result": h.result,
                                "error": h.error,
                            })))
                        }
                        Some(h) => Ok(HandlerOutcome::Result(json!({
                            "taskId": h.task_id,
                            "status": h.status,
                            "progress": h.progress,
                        }))),
                        None => Ok(HandlerOutcome::ProtocolError(
                            JsonRpcErrorObject::invalid_params(format!("unknown task '{task_id}'")),
                        )),
                    }
                }
                "tasks/progress" => {
                    let task_id = params
                        .get("taskId")
                        .and_then(|v| v.as_str())
                        .unwrap_or_default();
                    let progress = params.get("progress").and_then(|v| v.as_f64());
                    let existing = self.block_on(self.server.extensibility.task_store.get(task_id));
                    if let Some(mut handle) = existing {
                        handle.progress = progress;
                        self.block_on(self.server.extensibility.task_store.put(handle.clone()));
                        self.server.extensions.enqueue_notification(
                            "notifications/progress",
                            Some(json!({
                                "progressToken": task_id,
                                "progress": progress,
                            })),
                        );
                        Ok(HandlerOutcome::Result(
                            serde_json::to_value(handle).unwrap_or(Value::Null),
                        ))
                    } else {
                        Ok(HandlerOutcome::ProtocolError(
                            JsonRpcErrorObject::invalid_params(format!("unknown task '{task_id}'")),
                        ))
                    }
                }
                "tasks/cancel" => {
                    let task_id = params
                        .get("taskId")
                        .and_then(|v| v.as_str())
                        .unwrap_or_default();
                    let existing = self.block_on(self.server.extensibility.task_store.get(task_id));
                    if let Some(mut handle) = existing {
                        handle.status = TaskStatus::Cancelled;
                        handle.error = Some("cancelled".into());
                        self.block_on(self.server.extensibility.task_store.put(handle.clone()));
                        self.server.extensions.enqueue_notification(
                            "notifications/progress",
                            Some(json!({
                                "progressToken": task_id,
                                "progress": handle.progress,
                                "message": "cancelled",
                            })),
                        );
                        Ok(HandlerOutcome::Result(
                            serde_json::to_value(handle).unwrap_or(Value::Null),
                        ))
                    } else {
                        Ok(HandlerOutcome::ProtocolError(
                            JsonRpcErrorObject::invalid_params(format!("unknown task '{task_id}'")),
                        ))
                    }
                }
                other => Ok(HandlerOutcome::ProtocolError(
                    JsonRpcErrorObject::method_not_found(other),
                )),
            };
            let mut outcome = outcome?;
            if modern {
                if let HandlerOutcome::Result(result) = &mut outcome {
                    if !result.is_object() {
                        *result = json!({"value": result.take()});
                    }
                    let object = result.as_object_mut().expect("modern result is an object");
                    object
                        .entry("resultType")
                        .or_insert_with(|| json!("complete"));
                    if matches!(
                        method,
                        "tools/list"
                            | "resources/list"
                            | "resources/read"
                            | "resources/templates/list"
                            | "prompts/list"
                            | "server/discover"
                    ) {
                        object.entry("ttlMs").or_insert_with(|| json!(60_000));
                        object
                            .entry("cacheScope")
                            .or_insert_with(|| json!("private"));
                    }
                    let meta = object
                        .entry("_meta")
                        .or_insert_with(|| json!({}))
                        .as_object_mut()
                        .expect("result metadata must be an object");
                    meta.entry(MCP_SERVER_INFO_META_KEY).or_insert_with(|| {
                        json!({
                            "name": self.server.config.name.clone(),
                            "version": self.effective_server_version(),
                        })
                    });
                }
            }
            Ok(outcome)
        })();
        let duration_ms = started.elapsed().as_millis().min(u64::MAX as u128) as u64;
        match &result {
            Err(product_os_jsonrpc::JsonRpcError::InvalidMessage(_)) => {
                crate::events::emit_operation(
                    &self.log_trace,
                    &crate::events::OPERATION_REJECTED,
                    operation,
                    "rejected",
                    "invalid_request",
                    duration_ms,
                    self.event_context,
                )
            }
            Err(error) => {
                let detail = error.diagnostic_detail();
                crate::events::emit_operation_detail(
                    &self.log_trace,
                    &crate::events::OPERATION_FAILED,
                    operation,
                    "failed",
                    detail.0,
                    detail.1,
                    "handler",
                    duration_ms,
                    self.event_context,
                )
            }
            Ok(HandlerOutcome::ProtocolError(error)) => {
                let detail =
                    product_os_jsonrpc::error::protocol_diagnostic(Some(i64::from(error.code)));
                let failed = error.code == -32603;
                crate::events::emit_operation_detail(
                    &self.log_trace,
                    if failed {
                        &crate::events::OPERATION_FAILED
                    } else {
                        &crate::events::OPERATION_REJECTED
                    },
                    operation,
                    if failed { "failed" } else { "rejected" },
                    detail.0,
                    detail.1,
                    "protocol_dispatch",
                    duration_ms,
                    self.event_context,
                )
            }
            Ok(HandlerOutcome::Result(value)) if value["isError"] == true => {
                crate::events::emit_operation(
                    &self.log_trace,
                    &crate::events::OPERATION_REJECTED,
                    operation,
                    "rejected",
                    "operation_error",
                    duration_ms,
                    self.event_context,
                )
            }
            Ok(HandlerOutcome::Result(_)) => crate::events::emit_operation(
                &self.log_trace,
                &crate::events::OPERATION_COMPLETED,
                operation,
                "completed",
                "none",
                duration_ms,
                self.event_context,
            ),
        }
        result
    }

    fn take_notifications(&self) -> Vec<Value> {
        self.server.extensions.drain_notification_envelopes()
    }

    #[cfg(all(feature = "stdio", unix))]
    fn take_restart_request(&self) -> bool {
        if !self.stdio_restart_enabled {
            return false;
        }
        let requested = self
            .server
            .restart_control
            .as_ref()
            .is_some_and(|control| control.take_requested());
        if requested {
            self.server.extensions.bump_revision();
        }
        requested
    }

    fn on_stdio_eof(&self, messages_processed: usize) {
        if !self.initialize_received.load(Ordering::Relaxed) {
            crate::events::emit_initialization_missing(&self.log_trace, messages_processed as u64);
        }
    }
}

#[cfg(all(test, feature = "stdio", unix))]
mod restart_tool_tests {
    use product_os_jsonrpc::{dispatch_full, JsonRpcMessage};
    use serde_json::json;

    use crate::server::ProductOSMcpServer;

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn stdio_restart_tool_is_opt_in_and_requests_refresh_after_call() {
        let built = ProductOSMcpServer::builder("restart-tool-test")
            .enable_stdio_restart_tool()
            .build()
            .await
            .unwrap();
        let server = ProductOSMcpServer::from_built(built);

        let http_router = server.router();
        let http_list = dispatch_full(
            &http_router,
            JsonRpcMessage::from_value(json!({
                "jsonrpc":"2.0","id":1,"method":"tools/list","params":{}
            }))
            .unwrap(),
        )
        .unwrap();
        let http_response = http_list.response.unwrap();
        let http_tools = http_response["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|tool| tool["name"].as_str().map(str::to_owned))
            .collect::<Vec<_>>();
        assert!(!http_tools.iter().any(|name| name == "server.restart"));

        let stdio_router = server.router().with_stdio_restart_tool(true);
        let list = dispatch_full(
            &stdio_router,
            JsonRpcMessage::from_value(json!({
                "jsonrpc":"2.0","id":2,"method":"tools/list","params":{}
            }))
            .unwrap(),
        )
        .unwrap();
        let list_response = list.response.unwrap();
        let tools = list_response["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|tool| tool["name"].as_str().map(str::to_owned))
            .collect::<Vec<_>>();
        assert!(tools.iter().any(|name| name == "server.restart"));

        let call = dispatch_full(
            &stdio_router,
            JsonRpcMessage::from_value(json!({
                "jsonrpc":"2.0","id":3,"method":"tools/call",
                "params":{"name":"server.restart","arguments":{"confirmRestart":"restart"}}
            }))
            .unwrap(),
        )
        .unwrap();
        let response = call.response.unwrap();
        assert_eq!(response["result"]["structuredContent"]["accepted"], true);
        assert!(call.restart_requested);
        assert_eq!(call.notifications.len(), 1);
        assert_eq!(
            call.notifications[0]["method"],
            "notifications/tools/list_changed"
        );
    }
}
