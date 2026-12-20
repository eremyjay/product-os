//! Built-in server tools, resources, and prompts.

mod docs;

pub use docs::attach_registry_docs;

use std::sync::Arc;

use async_trait::async_trait;
use serde_json::{json, Map, Value};

use crate::build_info::BuildInfo;
use crate::composition::{McpManifest, McpModule};
use crate::error::Result;
use crate::extensions::CompletionRequest;
use crate::protocol::content::ContentBlock;
use crate::protocol::prompts::{PromptDefinition, PromptGetResult, PromptMessage};
use crate::protocol::resources::{ResourceContents, ResourceDefinition};
use crate::protocol::tools::{ToolCallResult, ToolDefinition};
use crate::registry::{
    CompletionHandler, McpRegistry, McpRequestContext, PromptHandler, RegisteredPrompt,
    RegisteredResource, RegisteredTool, ResourceHandler, ToolHandler,
};
use crate::response::McpResponseBuilder;

const TOOL_HEALTH: &str = "server.health";
const TOOL_VERSION: &str = "server.version";

const RES_INFO: &str = "server://info";
const RES_HEALTH: &str = "server://health";
const RES_BUILD: &str = "server://build";

const PROMPT_EXPLAIN_SERVER: &str = "explain_server";
const PROMPT_TROUBLESHOOT: &str = "troubleshoot_tool_error";

/// Baseline Product OS MCP surface (health, version, docs, explain).
#[derive(Clone)]
pub struct BaselineModule {
    build: BuildInfo,
    instructions: Option<String>,
}

impl BaselineModule {
    /// Create the baseline module with build info and optional instructions.
    pub fn new(build: BuildInfo, instructions: Option<String>) -> Self {
        Self {
            build,
            instructions,
        }
    }
}

#[async_trait]
impl McpModule for BaselineModule {
    fn manifest(&self) -> McpManifest {
        McpManifest {
            module_id: "product-os-baseline".into(),
            version: "1.0.0".into(),
            dependencies: vec![],
        }
    }

    async fn register(&self, registry: &mut McpRegistry) -> Result<()> {
        let build = Arc::new(self.build.clone());
        let instructions = self.instructions.clone();

        registry.register_tool(RegisteredTool {
            definition: ToolDefinition {
                name: TOOL_HEALTH.into(),
                title: Some("Server health".into()),
                description: "Protocol-level liveness/readiness check.".into(),
                input_schema: json!({"type":"object","properties":{},"additionalProperties":false}),
                output_schema: None,
                annotations: None,
                meta: None,
            },
            handler: Arc::new(HealthTool),
        })?;

        let build_for_version = build.clone();
        registry.register_tool(RegisteredTool {
            definition: ToolDefinition {
                name: TOOL_VERSION.into(),
                title: Some("Server version".into()),
                description: "Package version, build metadata, and protocol version.".into(),
                input_schema: json!({"type":"object","properties":{},"additionalProperties":false}),
                output_schema: None,
                annotations: None,
                meta: None,
            },
            handler: Arc::new(VersionTool {
                build: build_for_version,
            }),
        })?;

        let build_for_res = build.clone();
        registry.register_resource(RegisteredResource {
            definition: ResourceDefinition {
                uri: RES_INFO.into(),
                name: "Server info".into(),
                description: Some("Server name, version, protocol, instructions.".into()),
                mime_type: Some("application/json".into()),
                meta: None,
            },
            handler: Arc::new(InfoResource {
                build: build_for_res,
                instructions,
            }),
        })?;

        registry.register_resource(RegisteredResource {
            definition: ResourceDefinition {
                uri: RES_HEALTH.into(),
                name: "Server health".into(),
                description: Some("Liveness/readiness snapshot.".into()),
                mime_type: Some("application/json".into()),
                meta: None,
            },
            handler: Arc::new(HealthResource),
        })?;

        registry.register_resource(RegisteredResource {
            definition: ResourceDefinition {
                uri: RES_BUILD.into(),
                name: "Build info".into(),
                description: Some("Version and build metadata.".into()),
                mime_type: Some("application/json".into()),
                meta: None,
            },
            handler: Arc::new(BuildResource {
                build: build.clone(),
            }),
        })?;

        registry.register_prompt(RegisteredPrompt {
            definition: PromptDefinition {
                name: PROMPT_EXPLAIN_SERVER.into(),
                title: Some("Explain server".into()),
                description: Some("Guidance for using this MCP safely.".into()),
                arguments: vec![],
            },
            handler: Arc::new(ExplainServerPrompt),
        })?;

        registry.register_prompt(RegisteredPrompt {
            definition: PromptDefinition {
                name: PROMPT_TROUBLESHOOT.into(),
                title: Some("Troubleshoot tool error".into()),
                description: Some("Structured retry after isError tool results.".into()),
                arguments: vec![crate::protocol::prompts::PromptArgument {
                    name: "error".into(),
                    description: Some("Tool error message.".into()),
                    required: true,
                    enum_values: vec![
                        "timeout".into(),
                        "not_found".into(),
                        "permission_denied".into(),
                        "invalid_args".into(),
                    ],
                }],
            },
            handler: Arc::new(TroubleshootPrompt),
        })?;

        Ok(())
    }

    async fn register_completions(&self, registry: &mut McpRegistry) -> Result<()> {
        registry.register_completion_handler(Arc::new(BaselineCompletion));
        Ok(())
    }
}

struct BaselineCompletion;

#[async_trait]
impl CompletionHandler for BaselineCompletion {
    async fn complete(
        &self,
        req: &CompletionRequest,
        _ctx: &McpRequestContext,
    ) -> Option<Vec<String>> {
        let prefix = req.argument.value.to_ascii_lowercase();
        match req.r#ref.r#type.as_str() {
            "ref/tool" if req.argument.name == "name" => Some(filter_prefix(
                vec![TOOL_HEALTH.into(), TOOL_VERSION.into()],
                &prefix,
            )),
            "ref/prompt"
                if req.r#ref.name.as_deref() == Some(PROMPT_TROUBLESHOOT)
                    && req.argument.name == "error" =>
            {
                Some(filter_prefix(
                    vec![
                        "timeout".into(),
                        "not_found".into(),
                        "permission_denied".into(),
                        "invalid_args".into(),
                    ],
                    &prefix,
                ))
            }
            _ => None,
        }
    }
}

fn filter_prefix(values: Vec<String>, prefix: &str) -> Vec<String> {
    values
        .into_iter()
        .filter(|value| value.to_ascii_lowercase().starts_with(prefix))
        .collect()
}

struct HealthTool;

#[async_trait]
impl ToolHandler for HealthTool {
    async fn call(
        &self,
        _args: Map<String, Value>,
        _ctx: &McpRequestContext,
    ) -> Result<ToolCallResult> {
        Ok(McpResponseBuilder::success_json(&json!({
            "status": "ok",
            "ready": true
        })))
    }
}

struct VersionTool {
    build: Arc<BuildInfo>,
}

#[async_trait]
impl ToolHandler for VersionTool {
    async fn call(
        &self,
        _args: Map<String, Value>,
        ctx: &McpRequestContext,
    ) -> Result<ToolCallResult> {
        Ok(McpResponseBuilder::success_json(&json!({
            "version": self.build.version,
            "buildNumber": self.build.build_number,
            "buildDatetime": self.build.build_datetime,
            "gitSha": self.build.git_sha,
            "protocolVersion": ctx.protocol_version,
        })))
    }
}

struct InfoResource {
    build: Arc<BuildInfo>,
    instructions: Option<String>,
}

#[async_trait]
impl ResourceHandler for InfoResource {
    async fn read(&self, _uri: &str, ctx: &McpRequestContext) -> Result<Vec<ResourceContents>> {
        let body = json!({
            "name": "product-os-mcp",
            "version": self.build.version,
            "protocolVersion": ctx.protocol_version,
            "instructions": self.instructions,
        });
        Ok(vec![ResourceContents {
            uri: RES_INFO.into(),
            mime_type: Some("application/json".into()),
            text: Some(body.to_string()),
            blob: None,
            meta: None,
        }])
    }
}

struct HealthResource;

#[async_trait]
impl ResourceHandler for HealthResource {
    async fn read(&self, _uri: &str, _ctx: &McpRequestContext) -> Result<Vec<ResourceContents>> {
        Ok(vec![ResourceContents {
            uri: RES_HEALTH.into(),
            mime_type: Some("application/json".into()),
            text: Some(json!({"status":"ok","ready":true}).to_string()),
            blob: None,
            meta: None,
        }])
    }
}

struct BuildResource {
    build: Arc<BuildInfo>,
}

#[async_trait]
impl ResourceHandler for BuildResource {
    async fn read(&self, _uri: &str, _ctx: &McpRequestContext) -> Result<Vec<ResourceContents>> {
        Ok(vec![ResourceContents {
            uri: RES_BUILD.into(),
            mime_type: Some("application/json".into()),
            text: Some(serde_json::to_string(&*self.build).unwrap_or_default()),
            blob: None,
            meta: None,
        }])
    }
}

struct ExplainServerPrompt;

#[async_trait]
impl PromptHandler for ExplainServerPrompt {
    async fn get(
        &self,
        _args: Map<String, Value>,
        _ctx: &McpRequestContext,
    ) -> Result<PromptGetResult> {
        Ok(PromptGetResult {
            description: Some("How to use this MCP server.".into()),
            messages: vec![PromptMessage {
                role: "user".into(),
                content: ContentBlock::text(
                    "You are connected to a Product OS MCP server. Prefer read-only tools first.",
                ),
            }],
        })
    }
}

struct TroubleshootPrompt;

#[async_trait]
impl PromptHandler for TroubleshootPrompt {
    async fn get(
        &self,
        args: Map<String, Value>,
        _ctx: &McpRequestContext,
    ) -> Result<PromptGetResult> {
        let err = crate::args::arg_str(&args, &["error"]).unwrap_or_default();
        Ok(PromptGetResult {
            description: Some("Retry guidance after tool errors.".into()),
            messages: vec![PromptMessage {
                role: "user".into(),
                content: ContentBlock::text(format!(
                    "The previous tool call failed with: {err}. Analyze the error, adjust arguments, and retry."
                )),
            }],
        })
    }
}

/// Register baseline module on a builder.
pub fn register_baseline(
    builder: crate::composition::ProductOSMcpServerBuilder,
    build: BuildInfo,
    instructions: Option<String>,
) -> crate::composition::ProductOSMcpServerBuilder {
    builder.module(Arc::new(BaselineModule::new(build, instructions)))
}
