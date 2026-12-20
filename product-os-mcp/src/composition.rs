//! Declarative module composition API.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use async_trait::async_trait;
use product_os_log_trace::LogTrace;

use crate::baseline::{attach_registry_docs, BaselineModule};
use crate::build_info::BuildInfo;
use crate::config::ProductOSMcpConfig;
use crate::error::{ProductOSMcpError, Result};
use crate::extensibility::{CollisionPolicy, ExtensibilityRuntime};
use crate::extensions::ExtensionRuntime;
use crate::registry::McpRegistry;

/// Declarative contribution from a service module.
#[derive(Debug, Default, Clone)]
pub struct McpManifest {
    /// Stable identifier for the contributing module.
    pub module_id: String,
    /// Module version string.
    pub version: String,
    /// Module ids that must be registered before this one.
    pub dependencies: Vec<String>,
}

/// Runtime context passed to module lifecycle hooks.
#[derive(Debug, Clone)]
pub struct McpRuntimeContext {
    /// Effective server configuration.
    pub config: ProductOSMcpConfig,
}

impl Default for McpRuntimeContext {
    fn default() -> Self {
        Self {
            config: ProductOSMcpConfig::new("product-os-mcp"),
        }
    }
}

/// Module trait: register capabilities into a registry builder.
#[async_trait]
pub trait McpModule: Send + Sync {
    /// Describe the module (id and version).
    fn manifest(&self) -> McpManifest;
    /// Register the module's capabilities into the registry.
    async fn register(&self, registry: &mut McpRegistry) -> Result<()>;
    /// Optional dynamic completion provider.
    async fn register_completions(&self, _registry: &mut McpRegistry) -> Result<()> {
        Ok(())
    }
    /// Lifecycle hook invoked before registration.
    async fn on_start(&self, _ctx: &McpRuntimeContext) -> Result<()> {
        Ok(())
    }
    /// Lifecycle hook invoked on server shutdown.
    async fn on_shutdown(&self, _ctx: &McpRuntimeContext) -> Result<()> {
        Ok(())
    }
}

/// Overlay operations applied after base module registration.
#[derive(Debug, Clone)]
pub enum OverlayOp {
    /// Hide a tool from discovery and deny calls to it.
    DisableTool(String),
    /// Re-enable a previously disabled tool.
    EnableTool(String),
    /// Expose a tool under a different discovery/call name.
    RenameTool {
        /// Original tool name.
        from: String,
        /// Alias used by clients.
        to: String,
    },
    /// Replace a tool handler while keeping the same name (discovery unchanged).
    ReplaceTool(String),
}

/// Ordered overlay list.
#[derive(Debug, Default, Clone)]
pub struct McpOverlay {
    ops: Vec<OverlayOp>,
}

impl McpOverlay {
    /// Create an empty overlay.
    pub fn new() -> Self {
        Self::default()
    }

    /// Build an overlay from a config's disabled-tool list.
    pub fn from_config(config: &ProductOSMcpConfig) -> Self {
        let mut overlay = Self::new();
        for name in &config.disabled_tools {
            overlay.ops.push(OverlayOp::DisableTool(name.clone()));
        }
        overlay
    }

    /// Add a tool to the disabled set.
    pub fn disable_tool(mut self, name: impl Into<String>) -> Self {
        self.ops.push(OverlayOp::DisableTool(name.into()));
        self
    }

    /// Rename a tool for client discovery and invocation.
    pub fn rename_tool(mut self, from: impl Into<String>, to: impl Into<String>) -> Self {
        self.ops.push(OverlayOp::RenameTool {
            from: from.into(),
            to: to.into(),
        });
        self
    }

    /// Mark a tool as replaced (used with collision override during registration).
    pub fn replace_tool(mut self, name: impl Into<String>) -> Self {
        self.ops.push(OverlayOp::ReplaceTool(name.into()));
        self
    }

    /// Collect the names of all disabled tools (after enable/disable ops).
    pub fn disabled_tools(&self) -> Vec<String> {
        let mut disabled = HashSet::new();
        for op in &self.ops {
            match op {
                OverlayOp::DisableTool(n) => {
                    disabled.insert(n.clone());
                }
                OverlayOp::EnableTool(n) => {
                    disabled.remove(n);
                }
                OverlayOp::RenameTool { .. } | OverlayOp::ReplaceTool(_) => {}
            }
        }
        disabled.into_iter().collect()
    }

    /// Resolve a client-facing tool name to the registered handler name.
    pub fn resolve_tool_name(&self, name: &str) -> String {
        for op in &self.ops {
            if let OverlayOp::RenameTool { from, to } = op {
                if to == name {
                    return from.clone();
                }
            }
        }
        name.to_string()
    }

    /// Aliases exposed in tools/list (from -> to).
    pub fn tool_aliases(&self) -> HashMap<String, String> {
        let mut aliases = HashMap::new();
        for op in &self.ops {
            if let OverlayOp::RenameTool { from, to } = op {
                aliases.insert(from.clone(), to.clone());
            }
        }
        aliases
    }
}

/// Builder compiling modules + overlays into a registry.
pub struct ProductOSMcpServerBuilder {
    config: ProductOSMcpConfig,
    modules: Vec<Arc<dyn McpModule>>,
    overlay: McpOverlay,
    include_baseline: bool,
    collision_policy: CollisionPolicy,
    persist_dir: Option<std::path::PathBuf>,
    runtime_extensions: Option<crate::runtime_extensions::RuntimeExtensionsSettings>,
    #[cfg(all(feature = "stdio", unix))]
    enable_stdio_restart_tool: bool,
    log_trace: LogTrace,
    #[cfg(feature = "persist-store")]
    persist_store_path: Option<String>,
}

impl ProductOSMcpServerBuilder {
    /// Create a builder seeded from the given config.
    pub fn new(config: ProductOSMcpConfig) -> Self {
        Self {
            overlay: McpOverlay::from_config(&config),
            config,
            modules: Vec::new(),
            include_baseline: true,
            collision_policy: CollisionPolicy::default(),
            persist_dir: None,
            runtime_extensions: None,
            #[cfg(all(feature = "stdio", unix))]
            enable_stdio_restart_tool: false,
            log_trace: LogTrace::noop(),
            #[cfg(feature = "persist-store")]
            persist_store_path: None,
        }
    }

    /// Add a module to the composition.
    pub fn module(mut self, module: Arc<dyn McpModule>) -> Self {
        self.modules.push(module);
        self
    }

    /// Replace the overlay applied after registration.
    pub fn overlay(mut self, overlay: McpOverlay) -> Self {
        self.overlay = overlay;
        self
    }

    /// Whether to auto-register the baseline module (default: true).
    pub fn include_baseline(mut self, include: bool) -> Self {
        self.include_baseline = include;
        self
    }

    /// Namespace collision policy when merging modules.
    pub fn collision_policy(mut self, policy: CollisionPolicy) -> Self {
        self.collision_policy = policy;
        self
    }

    /// Persist extension state (tasks, idempotency, subscriptions) under `dir`.
    pub fn persist_dir(mut self, dir: impl Into<std::path::PathBuf>) -> Self {
        self.persist_dir = Some(dir.into());
        self
    }

    /// Persist extension state via product-os-store (file KV backend at `db_path`).
    #[cfg(feature = "persist-store")]
    pub fn persist_store(mut self, db_path: impl Into<String>) -> Self {
        self.persist_store_path = Some(db_path.into());
        self
    }

    /// Load runtime extensions from manifest files at build time (startup-only).
    pub fn runtime_extensions(
        mut self,
        settings: crate::runtime_extensions::RuntimeExtensionsSettings,
    ) -> Self {
        self.runtime_extensions = Some(settings);
        self
    }

    /// Add `server.restart` to stdio servers built with this builder.
    ///
    /// The tool is hidden from non-stdio routers. On Unix, calling it flushes
    /// the result and tool-list refresh notification, then replaces the
    /// current process with its installed executable.
    #[cfg(feature = "stdio")]
    pub fn enable_stdio_restart_tool(mut self) -> Self {
        #[cfg(unix)]
        {
            self.enable_stdio_restart_tool = true;
        }
        self
    }

    /// Inject the consuming application's structured operation event hook.
    pub fn log_trace(mut self, log_trace: LogTrace) -> Self {
        self.log_trace = log_trace;
        self
    }

    /// Set the one-time initialize instructions.
    pub fn instructions(mut self, text: impl Into<String>) -> Self {
        self.config.instructions = Some(text.into());
        self
    }

    /// Set the server version advertised in MCP initialize responses.
    pub fn version(mut self, version: impl Into<String>) -> Self {
        self.config.version = Some(version.into());
        self
    }

    /// Set the client compatibility profile.
    pub fn client_profile(mut self, profile: crate::config::ClientProfile) -> Self {
        self.config.client_profile = profile;
        self
    }

    /// Build compiled server from modules.
    pub async fn build(self) -> Result<BuiltMcpServer> {
        let mut modules = self.modules;
        if self.include_baseline
            && !modules
                .iter()
                .any(|m| m.manifest().module_id == "product-os-baseline")
        {
            let build = BuildInfo::from_env();
            modules.insert(
                0,
                Arc::new(BaselineModule::new(build, self.config.instructions.clone())),
            );
        }

        validate_module_dependencies(&modules)?;

        if let Some(ext_settings) = self.runtime_extensions.clone() {
            modules.push(Arc::new(
                crate::runtime_extensions::RuntimeExtensionsModule::with_log_trace(ext_settings, self.log_trace.clone()),
            ));
        }

        #[cfg(all(feature = "stdio", unix))]
        let restart_control = self
            .enable_stdio_restart_tool
            .then(|| Arc::new(crate::server::restart::ServerRestartControl::new()));
        #[cfg(all(feature = "stdio", unix))]
        if let Some(control) = restart_control.as_ref() {
            modules.push(Arc::new(crate::server::restart::ServerRestartModule::new(
                control.clone(),
            )));
        }

        let mut registry = McpRegistry::new().with_collision_policy(self.collision_policy);
        let ctx = McpRuntimeContext {
            config: self.config.clone(),
        };
        for module in &modules {
            module.on_start(&ctx).await?;
            let module_id = module.manifest().module_id.clone();
            registry = registry.with_registering_module(module_id);
            module.register(&mut registry).await?;
            module.register_completions(&mut registry).await?;
        }

        attach_registry_docs(&mut registry, self.config.instructions.clone())?;

        #[cfg(feature = "persist-store")]
        let persist_store = self
            .persist_store_path
            .as_deref()
            .map(crate::extensibility::PersistStore::open_file)
            .transpose()?;

        let extensions = build_extensions_runtime(
            #[cfg(feature = "persist-store")]
            persist_store.as_ref(),
            self.persist_dir.as_deref(),
        )?;
        let extensibility = build_extensibility_runtime(
            self.collision_policy,
            #[cfg(feature = "persist-store")]
            persist_store.as_ref(),
            self.persist_dir.as_deref(),
        )?;

        Ok(BuiltMcpServer {
            config: self.config,
            registry,
            overlay: self.overlay,
            extensibility,
            extensions,
            log_trace: self.log_trace,
            #[cfg(all(feature = "stdio", unix))]
            restart_control,
        })
    }
}

fn build_extensions_runtime(
    #[cfg(feature = "persist-store")] persist_store: Option<
        &std::sync::Arc<crate::extensibility::PersistStore>,
    >,
    persist_dir: Option<&std::path::Path>,
) -> Result<ExtensionRuntime> {
    #[cfg(feature = "persist-store")]
    if let Some(store) = persist_store {
        return ExtensionRuntime::with_persist_store(store.clone());
    }
    if let Some(dir) = persist_dir {
        let dir = crate::extensibility::PersistDir::open(dir)?;
        return ExtensionRuntime::with_persist_dir(&dir);
    }
    let extensions = ExtensionRuntime::new();
    extensions.initialize_revision(1);
    Ok(extensions)
}

fn build_extensibility_runtime(
    collision_policy: CollisionPolicy,
    #[cfg(feature = "persist-store")] persist_store: Option<
        &std::sync::Arc<crate::extensibility::PersistStore>,
    >,
    persist_dir: Option<&std::path::Path>,
) -> Result<ExtensibilityRuntime> {
    #[cfg(feature = "persist-store")]
    if let Some(store) = persist_store {
        return ExtensibilityRuntime::with_persist_store(collision_policy, store.clone());
    }
    if let Some(dir) = persist_dir {
        let dir = crate::extensibility::PersistDir::open(dir)?;
        return ExtensibilityRuntime::with_persist_dir(collision_policy, &dir);
    }
    Ok(ExtensibilityRuntime::new(collision_policy))
}

fn validate_module_dependencies(modules: &[Arc<dyn McpModule>]) -> Result<()> {
    let ids: HashSet<String> = modules
        .iter()
        .map(|m| m.manifest().module_id.clone())
        .collect();
    for module in modules {
        let manifest = module.manifest();
        for dep in &manifest.dependencies {
            if !ids.contains(dep) {
                return Err(ProductOSMcpError::Registry(format!(
                    "module '{}' depends on missing module '{dep}'",
                    manifest.module_id
                )));
            }
        }
    }
    Ok(())
}

/// Compiled MCP server ready to serve.
pub struct BuiltMcpServer {
    /// Effective server configuration.
    pub config: ProductOSMcpConfig,
    /// Compiled capability registry.
    pub registry: McpRegistry,
    /// Overlay applied to discovery and dispatch.
    pub overlay: McpOverlay,
    /// Extensibility primitives (tasks, idempotency, backpressure).
    pub extensibility: ExtensibilityRuntime,
    /// Protocol extension runtime (subscriptions, cache revision).
    pub extensions: ExtensionRuntime,
    /// Consumer event hook propagated to MCP routers and transports.
    pub log_trace: LogTrace,
    /// Optional stdio process-restart control and session handoff state.
    #[cfg(all(feature = "stdio", unix))]
    pub(crate) restart_control: Option<Arc<crate::server::restart::ServerRestartControl>>,
}
