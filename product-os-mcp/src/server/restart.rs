//! Opt-in stdio self-restart tool and its process handoff state.

use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, Mutex,
};

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use crate::composition::{McpManifest, McpModule};
use crate::error::{ProductOSMcpError, Result};
use crate::protocol::tools::{ToolAnnotations, ToolCallResult, ToolDefinition};
use crate::registry::{McpRegistry, McpRequestContext, RegisteredTool, ToolHandler};
use crate::response::McpResponseBuilder;

const TOOL_SERVER_RESTART: &str = "server.restart";
const RESTART_CONTEXT_ENV: &str = "PRODUCT_OS_MCP_RESTART_CONTEXT_V1";
const MAX_RESTART_CONTEXT_BYTES: usize = 32 * 1024;

/// Request context needed to continue a legacy initialized stdio session after
/// the process is replaced. Modern stateless requests continue to carry this
/// context in their own metadata.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RestartSessionContext {
    pub protocol_version: String,
    #[serde(default)]
    pub client_capabilities: Option<Value>,
    #[serde(default)]
    pub client_name: Option<String>,
}

/// Shared one-shot restart request plus the small protocol handoff required by
/// the stdio process replacement.
pub(crate) struct ServerRestartControl {
    requested: AtomicBool,
    session_context: Mutex<Option<RestartSessionContext>>,
}

impl ServerRestartControl {
    pub(crate) fn new() -> Self {
        let context = std::env::var(RESTART_CONTEXT_ENV)
            .ok()
            .filter(|value| value.len() <= MAX_RESTART_CONTEXT_BYTES)
            .and_then(|value| serde_json::from_str(&value).ok());
        std::env::remove_var(RESTART_CONTEXT_ENV);
        Self {
            requested: AtomicBool::new(false),
            session_context: Mutex::new(context),
        }
    }

    fn request(&self, ctx: &McpRequestContext) -> Result<bool> {
        let context = RestartSessionContext {
            protocol_version: ctx.protocol_version.clone(),
            client_capabilities: ctx.client_capabilities.clone(),
            client_name: ctx.client_name.clone(),
        };
        let encoded = serde_json::to_vec(&context)
            .map_err(|error| ProductOSMcpError::Other(error.to_string()))?;
        if encoded.len() > MAX_RESTART_CONTEXT_BYTES {
            return Err(ProductOSMcpError::Other(format!(
                "restart handoff context exceeds {MAX_RESTART_CONTEXT_BYTES} bytes"
            )));
        }
        let mut current = self
            .session_context
            .lock()
            .map_err(|_| ProductOSMcpError::Other("restart context lock poisoned".into()))?;
        *current = Some(context);
        Ok(self
            .requested
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_ok())
    }

    pub(crate) fn take_requested(&self) -> bool {
        self.requested.swap(false, Ordering::AcqRel)
    }

    pub(crate) fn session_context(&self) -> Option<RestartSessionContext> {
        self.session_context
            .lock()
            .ok()
            .and_then(|context| context.clone())
    }

    pub(crate) fn serialized_handoff(&self) -> Result<Option<String>> {
        let Some(context) = self.session_context() else {
            return Ok(None);
        };
        let encoded = serde_json::to_string(&context)
            .map_err(|error| ProductOSMcpError::Other(error.to_string()))?;
        if encoded.len() > MAX_RESTART_CONTEXT_BYTES {
            return Err(ProductOSMcpError::Other(format!(
                "restart handoff context exceeds {MAX_RESTART_CONTEXT_BYTES} bytes"
            )));
        }
        Ok(Some(encoded))
    }
}

pub(crate) struct ServerRestartModule {
    control: Arc<ServerRestartControl>,
}

impl ServerRestartModule {
    pub(crate) fn new(control: Arc<ServerRestartControl>) -> Self {
        Self { control }
    }
}

#[async_trait]
impl McpModule for ServerRestartModule {
    fn manifest(&self) -> McpManifest {
        McpManifest {
            module_id: "product-os-server-restart".into(),
            version: "1.0.0".into(),
            dependencies: vec![],
        }
    }

    async fn register(&self, registry: &mut McpRegistry) -> Result<()> {
        registry.register_tool(RegisteredTool {
            definition: ToolDefinition {
                name: TOOL_SERVER_RESTART.into(),
                title: Some("Restart MCP server".into()),
                description: "Gracefully replace this stdio MCP server process after returning this result. The stdio connection stays open, the server reloads its installed executable and configuration, and the client is notified to refresh its tool list. This restarts the MCP server, not the host application. Requires explicit confirmRestart='restart'.".into(),
                input_schema: json!({
                    "type":"object",
                    "properties":{
                        "confirmRestart":{
                            "type":"string",
                            "const":"restart",
                            "description":"Set to 'restart' to confirm restarting this MCP server."
                        }
                    },
                    "required":["confirmRestart"],
                    "additionalProperties":false
                }),
                output_schema: Some(json!({
                    "type":"object",
                    "properties":{
                        "accepted":{"type":"boolean"},
                        "restartAfterResponse":{"type":"boolean"},
                        "toolListRefreshNotified":{"type":"boolean"}
                    },
                    "required":["accepted","restartAfterResponse","toolListRefreshNotified"],
                    "additionalProperties":false
                })),
                annotations: Some(ToolAnnotations {
                    destructive_hint: true,
                    idempotent_hint: false,
                    ..ToolAnnotations::default()
                }),
                meta: None,
            },
            handler: Arc::new(ServerRestartTool {
                control: self.control.clone(),
            }),
        })
    }
}

struct ServerRestartTool {
    control: Arc<ServerRestartControl>,
}

#[async_trait]
impl ToolHandler for ServerRestartTool {
    async fn call(
        &self,
        args: Map<String, Value>,
        ctx: &McpRequestContext,
    ) -> Result<ToolCallResult> {
        if args.get("confirmRestart").and_then(Value::as_str) != Some("restart") {
            return Err(ProductOSMcpError::Other(
                "set confirmRestart to 'restart' to request a server restart".into(),
            ));
        }
        let accepted = self.control.request(ctx)?;
        Ok(McpResponseBuilder::success_json(&json!({
            "accepted": accepted,
            "restartAfterResponse": accepted,
            "toolListRefreshNotified": accepted
        })))
    }
}

/// Replace this Unix process with the executable at the same path, keeping
/// inherited stdio descriptors open for the connected MCP client.
#[cfg(unix)]
pub(crate) fn replace_current_process(context: Option<String>) -> Result<()> {
    use std::os::unix::process::CommandExt;

    let executable = std::env::current_exe()
        .map_err(|error| ProductOSMcpError::Other(format!("resolve MCP executable: {error}")))?;
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let mut command = std::process::Command::new(executable);
    command.args(args);
    if let Some(context) = context {
        command.env(RESTART_CONTEXT_ENV, context);
    }
    let error = command.exec();
    Err(ProductOSMcpError::Other(format!(
        "replace MCP server process failed: {error}"
    )))
}
