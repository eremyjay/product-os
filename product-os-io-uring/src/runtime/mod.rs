//! Runtime backend selection and worker entry points.

#[cfg(all(feature = "rt", feature = "net", feature = "portable"))]
pub(crate) mod portable;

#[cfg(all(feature = "rt", feature = "net", target_os = "linux"))]
pub(crate) mod uring;

#[cfg(all(feature = "net", any(feature = "portable", target_os = "linux")))]
mod connections;

#[cfg(feature = "net")]
mod metrics;

#[cfg(feature = "net")]
mod supervisor;

#[cfg(feature = "net")]
pub use supervisor::{shutdown_channel, ShutdownHandle, ShutdownReceiver};

use crate::config::{BackendKind, RuntimeConfig};
use crate::error::Result;

#[cfg(feature = "net")]
use crate::net::ConnectionHandler;

use std::net::SocketAddr;

/// Run the accept loop with the resolved backend.
#[cfg(feature = "net")]
pub(crate) fn run_accept<H: ConnectionHandler>(
    config: &RuntimeConfig,
    addr: SocketAddr,
    handler: H,
    shutdown: Option<ShutdownReceiver>,
) -> Result<()> {
    let kind = config.resolve_backend()?;
    config.validate_advanced_for_platform(kind)?;

    crate::events::emit_state(
        config.log_trace(),
        match kind {
            BackendKind::Portable => "portable",
            BackendKind::IoUring => "io_uring",
        },
        false,
    );
    match kind {
        BackendKind::Portable => {
            #[cfg(feature = "portable")]
            {
                portable::run(config, addr, handler, shutdown)
            }
            #[cfg(not(feature = "portable"))]
            {
                crate::events::emit_worker_failed(
                    config.log_trace(),
                    "runtime",
                    "backend_initialize",
                    "feature_disabled",
                );
                let _ = (addr, handler, shutdown);
                Err(crate::error::Error::UnsupportedFeature {
                    feature: "portable",
                    reason: "enable the `portable` feature",
                })
            }
        }
        BackendKind::IoUring => {
            #[cfg(target_os = "linux")]
            {
                uring::run(config, addr, handler, shutdown)
            }
            #[cfg(not(target_os = "linux"))]
            {
                crate::events::emit_worker_failed(
                    config.log_trace(),
                    "runtime",
                    "backend_initialize",
                    "feature_disabled",
                );
                let _ = (addr, handler, shutdown);
                Err(crate::error::Error::UnsupportedFeature {
                    feature: "io_uring",
                    reason: "io_uring backend requires Linux",
                })
            }
        }
    }
}

/// Build a tokio-uring builder from config (Linux).
///
/// Applies SQPOLL / IOPOLL from [`RuntimeConfig`] via `io_uring::Builder`.
#[cfg(all(target_os = "linux", feature = "rt"))]
pub fn apply_uring_builder(config: &RuntimeConfig) -> tokio_uring::Builder {
    let mut b = tokio_uring::uring_builder();
    if let Some(idle) = config.sqpoll_idle_ms {
        b.setup_sqpoll(idle);
        if let Some(cpu) = config.sqpoll_cpu {
            b.setup_sqpoll_cpu(cpu);
        }
    }
    if config.iopoll {
        b.setup_iopoll();
    }

    let mut tb = tokio_uring::builder();
    tb.entries(config.ring_entries);
    tb.uring_builder(&b);
    tb
}
