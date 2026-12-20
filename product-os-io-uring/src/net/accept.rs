//! Multi-backend TCP accept server.

use std::net::SocketAddr;

use crate::config::{BackendKind, RuntimeConfig};
use crate::error::Result;
use crate::net::ConnectionHandler;
use crate::runtime::run_accept;

/// TCP accept server with platform-specific backends.
///
/// - **Linux + Auto/IoUring**: per-core `SO_REUSEPORT` workers on `tokio-uring`
/// - **macOS/Windows or Portable**: per-core (optional) tokio `current_thread` workers
///
/// HTTP and application protocols stay in the [`ConnectionHandler`].
pub struct AcceptServer {
    config: RuntimeConfig,
    resolved: BackendKind,
}

impl AcceptServer {
    /// Create a server from `config`, resolving the backend for this platform.
    pub fn new(config: RuntimeConfig) -> Result<Self> {
        let resolved = match config.resolve_backend() {
            Ok(resolved) => resolved,
            Err(error) => {
                crate::events::emit_worker_failed(
                    config.log_trace(),
                    "runtime",
                    "backend_resolution",
                    "unsupported_backend",
                );
                return Err(error);
            }
        };
        if let Err(error) = config.validate_advanced_for_platform(resolved) {
            crate::events::emit_worker_failed(
                config.log_trace(),
                "runtime",
                "configuration_validation",
                "unsupported_option",
            );
            return Err(error);
        }
        Ok(Self { config, resolved })
    }

    /// Configuration used by this server.
    #[must_use]
    pub fn config(&self) -> &RuntimeConfig {
        &self.config
    }

    /// Backend that will be used when [`Self::run`] is called.
    #[must_use]
    pub fn backend_used(&self) -> BackendKind {
        self.resolved
    }

    /// Bind and accept forever, dispatching connections to `handler`.
    ///
    /// This blocks the calling thread until workers exit (normally never).
    pub fn run<H: ConnectionHandler>(&self, addr: SocketAddr, handler: H) -> Result<()> {
        run_accept(&self.config, addr, handler, None)
    }

    /// Accept connections until shutdown is requested or a worker fails.
    ///
    /// Workers stop accepting and drain active handlers up to the configured
    /// timeout. Remaining handlers are canceled when the deadline expires.
    pub fn run_with_shutdown<H: ConnectionHandler>(
        &self,
        addr: SocketAddr,
        handler: H,
        shutdown: crate::ShutdownReceiver,
    ) -> Result<()> {
        run_accept(&self.config, addr, handler, Some(shutdown))
    }
}
