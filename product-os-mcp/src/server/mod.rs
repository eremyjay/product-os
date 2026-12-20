//! MCP server runtime and JSON-RPC method router.

#[cfg(all(feature = "stdio", unix))]
pub(crate) mod restart;
mod router;

use std::sync::Arc;

#[cfg(feature = "stdio")]
use product_os_jsonrpc::{serve_stdio_with_log_trace_and_lifecycle, StdioServerExit};

use crate::build_info::BuildInfo;
#[cfg(feature = "stdio")]
use crate::composition::McpModule;
use crate::composition::{BuiltMcpServer, ProductOSMcpServerBuilder};
#[cfg(feature = "stdio")]
use crate::error::Result;
use crate::governance::GovernedMcpRuntime;

pub use router::McpRouter;

/// Product OS MCP server entrypoint.
pub struct ProductOSMcpServer {
    inner: Arc<BuiltMcpServer>,
    governance: GovernedMcpRuntime,
    build: BuildInfo,
}

impl ProductOSMcpServer {
    /// Start a builder with config name.
    pub fn builder(name: impl Into<String>) -> ProductOSMcpServerBuilder {
        ProductOSMcpServerBuilder::new(crate::config::ProductOSMcpConfig::new(name))
    }

    /// Wrap an already-built server.
    pub fn from_built(inner: BuiltMcpServer) -> Self {
        let build = BuildInfo::from_env();
        Self {
            inner: Arc::new(inner),
            governance: GovernedMcpRuntime::default(),
            build,
        }
    }

    /// Attach governance runtime.
    pub fn with_governance(mut self, governance: GovernedMcpRuntime) -> Self {
        self.governance = governance;
        self
    }

    /// Attach build metadata override.
    pub fn with_build_info(mut self, build: BuildInfo) -> Self {
        self.build = build;
        self
    }

    /// Built config + registry snapshot.
    pub fn built(&self) -> &BuiltMcpServer {
        &self.inner
    }

    /// Wire proactive notification broadcast for HTTP SSE subscribers.
    pub fn wire_notification_broadcast(&self, tx: tokio::sync::broadcast::Sender<String>) {
        self.inner.extensions.set_notification_broadcast(tx);
    }

    /// Create JSON-RPC router for stdio/HTTP transports.
    pub fn router(&self) -> McpRouter {
        McpRouter::new(
            self.inner.clone(),
            self.governance.clone(),
            self.build.clone(),
        )
    }

    /// Serve on stdio until EOF or shutdown signal.
    #[cfg(feature = "stdio")]
    pub async fn serve_stdio(self) -> Result<()> {
        let router = self.router();
        #[cfg(unix)]
        let router = router.with_stdio_restart_tool(self.inner.restart_control.is_some());
        let exit = serve_stdio_with_log_trace_and_lifecycle(router, self.inner.log_trace.clone())
            .await
            .map_err(crate::error::ProductOSMcpError::JsonRpc)?;
        match exit {
            StdioServerExit::RestartRequested => {
                #[cfg(unix)]
                {
                    let handoff = self
                        .inner
                        .restart_control
                        .as_ref()
                        .ok_or_else(|| {
                            crate::error::ProductOSMcpError::Other(
                                "restart was requested but the stdio restart tool is disabled"
                                    .into(),
                            )
                        })?
                        .serialized_handoff()?;
                    restart::replace_current_process(handoff)
                }
                #[cfg(not(unix))]
                {
                    Err(crate::error::ProductOSMcpError::Other(
                        "in-process MCP restart is supported on Unix stdio servers only".into(),
                    ))
                }
            }
            StdioServerExit::ClientClosed | StdioServerExit::ShutdownSignal => Ok(()),
        }
    }
}

/// Convenience: build from modules and serve stdio.
#[cfg(feature = "stdio")]
pub async fn serve_modules_stdio(
    name: impl Into<String>,
    modules: Vec<Arc<dyn McpModule>>,
) -> Result<()> {
    let mut builder = ProductOSMcpServer::builder(name);
    let build = BuildInfo::from_env();
    for module in modules {
        builder = builder.module(module);
    }
    let built = builder.build().await?;
    ProductOSMcpServer::from_built(built)
        .with_build_info(build)
        .serve_stdio()
        .await
}
