//! Load extension manifests and register capabilities.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use async_trait::async_trait;
use product_os_log_trace::LogTrace;
use serde_json::Value;

use crate::composition::{McpManifest, McpModule};
use crate::error::{ProductOSMcpError, Result};
use crate::protocol::apps::{is_ui_resource_uri, MCP_APPS_HTML_MIME_TYPE};
use crate::protocol::content::ContentBlock;
use crate::protocol::prompts::{PromptDefinition, PromptGetResult, PromptMessage};
use crate::protocol::resources::{ResourceContents, ResourceDefinition};
use crate::protocol::tools::ToolDefinition;
use crate::registry::{
    McpRegistry, McpRequestContext, PromptHandler, RegisteredPrompt, RegisteredResource,
    RegisteredTool, ResourceHandler,
};
use crate::runtime_extensions::config::{
    ExtensionManifest, ManifestPrompt, RuntimeExtensionsSettings, ToolHandlerSpec,
};
use crate::runtime_extensions::handlers::{
    register_mcp_child_tools_with_log_trace, HttpToolHandler, ProcessToolHandler,
};
use crate::runtime_extensions::mounts::{guess_mime, list_directory_files, resolve_mount_path};

/// Load and parse a manifest file.
pub fn load_manifest(path: &Path) -> Result<(ExtensionManifest, PathBuf)> {
    load_manifest_with_log_trace(path, &LogTrace::noop())
}

/// Load a manifest with reviewed stage-specific diagnostics, excluding its path and content.
pub fn load_manifest_with_log_trace(
    path: &Path,
    log_trace: &LogTrace,
) -> Result<(ExtensionManifest, PathBuf)> {
    let started = std::time::Instant::now();
    let report = |reason, explanation, stage, failed| {
        crate::events::emit_operation_detail(
            log_trace,
            if failed {
                &crate::events::OPERATION_FAILED
            } else {
                &crate::events::OPERATION_REJECTED
            },
            "manifest_load",
            if failed { "failed" } else { "rejected" },
            reason,
            explanation,
            stage,
            started.elapsed().as_millis().min(u64::MAX as u128) as u64,
            product_os_log_trace::EventContext::default(),
        );
    };
    let text = std::fs::read_to_string(path).map_err(|error| {
        let reason = match error.kind() {
            std::io::ErrorKind::NotFound => "manifest_missing",
            std::io::ErrorKind::PermissionDenied => "manifest_permission_denied",
            std::io::ErrorKind::InvalidData => "manifest_invalid_encoding",
            _ => "manifest_read_failed",
        };
        report(reason, "The extension manifest could not be read; check its configured location, permissions, and UTF-8 encoding.", "manifest_read", true);
        ProductOSMcpError::Registry(format!("read manifest {}: {error}", path.display()))
    })?;
    let manifest: ExtensionManifest = serde_json::from_str(&text).map_err(|error| {
        let reason = match error.classify() {
            serde_json::error::Category::Data => "manifest_schema_mismatch",
            serde_json::error::Category::Eof => "manifest_truncated_json",
            _ => "manifest_invalid_json",
        };
        report(reason, "The extension manifest could not be decoded; check JSON syntax and required field types.", "manifest_decode", false);
        ProductOSMcpError::Registry(format!("parse manifest {}: {error}", path.display()))
    })?;
    manifest.validate().map_err(|error| {
        report("manifest_validation_failed", "The extension manifest violates registration requirements; check schema version, capability names, duplicates, and handler configuration.", "manifest_validate", false);
        error
    })?;
    let dir = path
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."));
    crate::events::emit_operation_detail(log_trace, &crate::events::OPERATION_COMPLETED,
        "manifest_load", "completed", "none", "The extension manifest was read and validated; capability registration has not yet completed.",
        "manifest_validate", started.elapsed().as_millis().min(u64::MAX as u128) as u64, product_os_log_trace::EventContext::default());
    Ok((manifest, dir))
}

/// Register all capabilities from a parsed manifest.
pub fn register_manifest(
    registry: &mut McpRegistry,
    manifest: &ExtensionManifest,
    manifest_dir: &Path,
) -> Result<Vec<Arc<crate::runtime_extensions::handlers::McpChildState>>> {
    register_manifest_with_log_trace(registry, manifest, manifest_dir, &LogTrace::noop())
}

/// Register manifest capabilities with a hook propagated into federated child sessions.
pub fn register_manifest_with_log_trace(
    registry: &mut McpRegistry,
    manifest: &ExtensionManifest,
    manifest_dir: &Path,
    log_trace: &LogTrace,
) -> Result<Vec<Arc<crate::runtime_extensions::handlers::McpChildState>>> {
    let mut child_states = Vec::new();
    for resource in &manifest.resources {
        register_file_resource(registry, manifest, manifest_dir, resource)?;
    }
    for dir_mount in &manifest.directory_mounts {
        register_directory_mount(registry, manifest, manifest_dir, dir_mount)?;
    }
    for tool in &manifest.tools {
        if let Some(state) = register_manifest_tool(registry, manifest_dir, tool, log_trace)? {
            child_states.push(state);
        }
    }
    for prompt in &manifest.prompts {
        register_manifest_prompt(registry, manifest, manifest_dir, prompt)?;
    }
    Ok(child_states)
}

fn register_file_resource(
    registry: &mut McpRegistry,
    manifest: &ExtensionManifest,
    manifest_dir: &Path,
    resource: &crate::runtime_extensions::config::ManifestResource,
) -> Result<()> {
    let path = resolve_mount_path(manifest_dir, &manifest.mount_roots, &resource.path)?;
    let mime = resource.mime_type.clone().unwrap_or_else(|| {
        if is_ui_resource_uri(&resource.uri) {
            MCP_APPS_HTML_MIME_TYPE.to_string()
        } else {
            guess_mime(&path).to_string()
        }
    });
    if is_ui_resource_uri(&resource.uri) && mime != MCP_APPS_HTML_MIME_TYPE {
        return Err(ProductOSMcpError::Registry(format!(
            "MCP App resource '{}' must use MIME type '{}'",
            resource.uri, MCP_APPS_HTML_MIME_TYPE
        )));
    }
    let uri = resource.uri.clone();
    registry.register_resource(RegisteredResource {
        definition: ResourceDefinition {
            uri: uri.clone(),
            name: resource.name.clone(),
            description: resource.description.clone(),
            mime_type: Some(mime.clone()),
            meta: resource.meta.clone(),
        },
        handler: Arc::new(FileResourceHandler {
            path,
            mime,
            meta: resource.meta.clone(),
        }),
    })
}

fn register_directory_mount(
    registry: &mut McpRegistry,
    manifest: &ExtensionManifest,
    manifest_dir: &Path,
    mount: &crate::runtime_extensions::config::ManifestDirectoryMount,
) -> Result<()> {
    let dir = resolve_mount_path(manifest_dir, &manifest.mount_roots, &mount.path)?;
    let prefix = mount.uri_prefix.trim_end_matches('/');
    for file in list_directory_files(&dir)? {
        let rel = file
            .strip_prefix(&dir)
            .map_err(|_| ProductOSMcpError::Registry("strip prefix failed".into()))?;
        let uri = format!("{prefix}/{}", rel.to_string_lossy().replace('\\', "/"));
        let name = mount
            .name
            .clone()
            .unwrap_or_else(|| file.file_name().unwrap().to_string_lossy().into_owned());
        let mime = mount
            .mime_type
            .clone()
            .unwrap_or_else(|| guess_mime(&file).to_string());
        registry.register_resource(RegisteredResource {
            definition: ResourceDefinition {
                uri: uri.clone(),
                name,
                description: None,
                mime_type: Some(mime.clone()),
                meta: None,
            },
            handler: Arc::new(FileResourceHandler {
                path: file,
                mime,
                meta: None,
            }),
        })?;
    }
    Ok(())
}

fn register_manifest_tool(
    registry: &mut McpRegistry,
    manifest_dir: &Path,
    tool: &crate::runtime_extensions::config::ManifestTool,
    log_trace: &LogTrace,
) -> Result<Option<Arc<crate::runtime_extensions::handlers::McpChildState>>> {
    match &tool.handler {
        ToolHandlerSpec::McpChild {
            command,
            args,
            server_id,
            cwd,
            env,
        } => {
            let sid = server_id
                .clone()
                .unwrap_or_else(|| tool.name.replace('.', "_"));
            let state = register_mcp_child_tools_with_log_trace(
                registry,
                &sid,
                command,
                args,
                cwd.clone().map(|p| manifest_dir.join(p)),
                env,
                log_trace.clone(),
            )?;
            return Ok(Some(state));
        }
        _ => {}
    }

    let handler: Arc<dyn crate::registry::ToolHandler> = match &tool.handler {
        ToolHandlerSpec::Process {
            command,
            args,
            cwd,
            env,
            timeout_secs,
        } => Arc::new(ProcessToolHandler::new(
            tool.name.clone(),
            command.clone(),
            args.clone(),
            cwd.clone().map(|p| manifest_dir.join(p)),
            env.clone(),
            *timeout_secs,
            manifest_dir.to_path_buf(),
        )),
        ToolHandlerSpec::Http {
            url,
            method,
            headers,
            timeout_secs,
        } => Arc::new(HttpToolHandler::new(
            tool.name.clone(),
            url.clone(),
            method.clone(),
            headers.clone(),
            *timeout_secs,
        )?),
        ToolHandlerSpec::McpChild { .. } => unreachable!(),
    };

    registry.register_tool(RegisteredTool {
        definition: ToolDefinition {
            name: tool.name.clone(),
            title: tool.title.clone(),
            description: tool.description.clone(),
            input_schema: tool.input_schema.clone(),
            output_schema: tool.output_schema.clone(),
            annotations: None,
            meta: tool.meta.clone(),
        },
        handler,
    })?;
    Ok(None)
}

fn register_manifest_prompt(
    registry: &mut McpRegistry,
    manifest: &ExtensionManifest,
    manifest_dir: &Path,
    prompt: &ManifestPrompt,
) -> Result<()> {
    let template = if let Some(path) = &prompt.path {
        let resolved = resolve_mount_path(manifest_dir, &manifest.mount_roots, path)?;
        std::fs::read_to_string(&resolved).map_err(|e| {
            ProductOSMcpError::Registry(format!("read prompt template {}: {e}", resolved.display()))
        })?
    } else {
        prompt.message.clone().unwrap_or_default()
    };

    registry.register_prompt(RegisteredPrompt {
        definition: PromptDefinition {
            name: prompt.name.clone(),
            title: prompt.title.clone(),
            description: prompt.description.clone(),
            arguments: prompt
                .arguments
                .iter()
                .map(|a| crate::protocol::prompts::PromptArgument {
                    name: a.name.clone(),
                    description: a.description.clone(),
                    required: a.required,
                    enum_values: a.enum_values.clone(),
                })
                .collect(),
        },
        handler: Arc::new(TemplatePromptHandler { template }),
    })
}

struct FileResourceHandler {
    path: PathBuf,
    mime: String,
    meta: Option<serde_json::Map<String, Value>>,
}

#[async_trait]
impl ResourceHandler for FileResourceHandler {
    async fn read(&self, uri: &str, _ctx: &McpRequestContext) -> Result<Vec<ResourceContents>> {
        let bytes = std::fs::read(&self.path).map_err(|e| {
            ProductOSMcpError::Registry(format!("read resource {}: {e}", self.path.display()))
        })?;
        let is_text = self.mime.starts_with("text/")
            || self.mime.contains("json")
            || self.mime.contains("yaml")
            || self.mime.contains("xml")
            || self.mime.contains("markdown");
        if is_text {
            Ok(vec![ResourceContents {
                uri: uri.to_string(),
                mime_type: Some(self.mime.clone()),
                text: Some(String::from_utf8_lossy(&bytes).into_owned()),
                blob: None,
                meta: self.meta.clone(),
            }])
        } else {
            Err(ProductOSMcpError::Registry(format!(
                "binary resource not supported in v1: {}",
                self.path.display()
            )))
        }
    }
}

struct TemplatePromptHandler {
    template: String,
}

#[async_trait]
impl PromptHandler for TemplatePromptHandler {
    async fn get(
        &self,
        args: serde_json::Map<String, Value>,
        _ctx: &McpRequestContext,
    ) -> Result<PromptGetResult> {
        let mut text = self.template.clone();
        for (key, value) in &args {
            let replacement = value
                .as_str()
                .map(str::to_string)
                .unwrap_or_else(|| value.to_string());
            text = text.replace(&format!("{{{key}}}"), &replacement);
        }
        Ok(PromptGetResult {
            description: None,
            messages: vec![PromptMessage {
                role: "user".into(),
                content: ContentBlock::text(text),
            }],
        })
    }
}

/// `McpModule` that loads manifests from settings at registration time.
pub struct RuntimeExtensionsModule {
    log_trace: LogTrace,
    settings: RuntimeExtensionsSettings,
    child_states: std::sync::Mutex<Vec<Arc<crate::runtime_extensions::handlers::McpChildState>>>,
}

impl RuntimeExtensionsModule {
    /// Create a module that loads manifests from the given settings.
    pub fn new(settings: RuntimeExtensionsSettings) -> Self {
        Self::with_log_trace(settings, LogTrace::noop())
    }

    /// Create a module whose child sessions share the host logging hook.
    pub fn with_log_trace(settings: RuntimeExtensionsSettings, log_trace: LogTrace) -> Self {
        Self {
            log_trace,
            settings,
            child_states: std::sync::Mutex::new(Vec::new()),
        }
    }
}

#[async_trait]
impl McpModule for RuntimeExtensionsModule {
    fn manifest(&self) -> McpManifest {
        McpManifest {
            module_id: "product-os-runtime-extensions".into(),
            version: env!("CARGO_PKG_VERSION").into(),
            dependencies: vec![],
        }
    }

    async fn register(&self, registry: &mut McpRegistry) -> Result<()> {
        let paths = self.settings.discover_manifests()?;
        let mut states = self
            .child_states
            .lock()
            .map_err(|_| ProductOSMcpError::Registry("child state lock poisoned".into()))?;
        for path in paths {
            let (manifest, dir) = load_manifest_with_log_trace(&path, &self.log_trace)?;
            let new_states =
                register_manifest_with_log_trace(registry, &manifest, &dir, &self.log_trace)?;
            states.extend(new_states);
        }
        Ok(())
    }
}
