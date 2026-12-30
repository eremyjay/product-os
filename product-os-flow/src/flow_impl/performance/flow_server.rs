//! `FlowServer` -- auto-selecting server facade.
//!
//! Picks the best available backend at compile time:
//! - `perf-native` on Linux: `product-os-io-uring` io_uring backend
//! - `perf-portable` (or native on non-Linux): `product-os-io-uring` portable backend
//! - Neither feature: returns an error suggesting which to enable.
//!
//! Flow's `perf-portable` and `perf-native` select the same
//! backends with native Pathway dispatch.

use std::prelude::v1::*;

extern crate std as real_std;

use product_os_log_trace::LogTrace;
use real_std::net::SocketAddr;

/// Auto-selecting server that picks the best available backend.
pub struct FlowServer {
    num_workers: usize,
    log_trace: LogTrace,
}

impl FlowServer {
    pub fn new() -> Self {
        Self {
            log_trace: LogTrace::noop(),
            #[cfg(any(
                any(feature = "tower-perf-native", feature = "perf-native"),
                any(feature = "tower-perf-portable", feature = "perf-portable")
            ))]
            num_workers: num_cpus::get(),
            #[cfg(not(any(
                any(feature = "tower-perf-native", feature = "perf-native"),
                any(feature = "tower-perf-portable", feature = "perf-portable")
            )))]
            num_workers: 1,
        }
    }

    pub fn with_workers(n: usize) -> Self {
        Self {
            num_workers: n,
            log_trace: LogTrace::noop(),
        }
    }

    /// Sets the consumer-owned hook for selected backend lifecycle events.
    pub fn with_log_trace(mut self, log_trace: LogTrace) -> Self {
        self.log_trace = log_trace;
        self
    }

    pub fn num_workers(&self) -> usize {
        self.num_workers
    }

    /// Run the server, auto-selecting the best available backend.
    ///
    /// Priority:
    /// 1. `perf-native` on Linux: uses `IoUringServer` (`product-os-io-uring` io_uring)
    /// 2. `perf-portable` (or native on non-Linux): uses `PortableServer` (`product-os-io-uring` portable)
    /// 3. Neither feature enabled: returns an error
    pub fn run<S>(
        self,
        addr: SocketAddr,
        router: crate::flow_impl::Router<S>,
    ) -> Result<(), Box<dyn real_std::error::Error + Send + Sync>>
    where
        S: Clone + Send + Sync + 'static,
    {
        // Priority 1: io_uring on Linux
        #[cfg(all(
            any(feature = "tower-perf-native", feature = "perf-native"),
            target_os = "linux"
        ))]
        {
            return super::io_uring::IoUringServer::with_workers(self.num_workers)
                .with_log_trace(self.log_trace.clone())
                .run(addr, router);
        }

        // Priority 2: portable backend (also used when native is enabled on non-Linux)
        #[cfg(all(
            any(feature = "tower-perf-portable", feature = "perf-portable"),
            not(all(
                any(feature = "tower-perf-native", feature = "perf-native"),
                target_os = "linux"
            ))
        ))]
        {
            return super::portable_server::PortableServer::with_workers(self.num_workers)
                .with_log_trace(self.log_trace.clone())
                .run(addr, router);
        }

        // Fallback: no usable backend
        #[cfg(not(any(
            all(
                any(feature = "tower-perf-native", feature = "perf-native"),
                target_os = "linux"
            ),
            any(feature = "tower-perf-portable", feature = "perf-portable"),
        )))]
        {
            let _ = (addr, router);
            return Err("No server backend available. Enable one of:\n  \
                 - perf-native   (Linux: product-os-io-uring io_uring)\n  \
                 - perf-portable (cross-platform: product-os-io-uring portable)\n  \
                 - perf-native or perf-portable for Pathway dispatch\n\
                 Note: perf-native on non-Linux requires perf-portable as fallback."
                .into());
        }
    }
}
impl Default for FlowServer {
    fn default() -> Self {
        Self::new()
    }
}
