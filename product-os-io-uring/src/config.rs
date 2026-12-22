//! Runtime configuration and builder.
//!
//! Advanced Linux options ([`RuntimeConfigBuilder::sqpoll`], [`RuntimeConfigBuilder::iopoll`],
//! [`RuntimeConfigBuilder::register_buffers`]) apply only to the io_uring backend. On other
//! platforms they are ignored unless [`RuntimeConfigBuilder::strict_uring_features`] is set.

use std::time::Duration;

use crate::error::{Error, Result};
use product_os_log_trace::LogTrace;

/// Preferred accept/runtime backend.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BackendPreference {
    /// io_uring on Linux, portable tokio elsewhere.
    #[default]
    Auto,
    /// Force Linux io_uring (errors on non-Linux).
    IoUring,
    /// Force tokio-based portable backend.
    Portable,
}

/// Resolved backend after applying platform rules.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BackendKind {
    /// Linux io_uring worker runtime.
    IoUring,
    /// Tokio current-thread (or equivalent) workers.
    Portable,
}

/// Configuration for kernel-registered / provided buffers (Linux io_uring).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BufferPoolConfig {
    /// Bytes per buffer.
    pub buf_size: usize,
    /// Number of buffers to register with the ring.
    pub num_buffers: usize,
}

impl BufferPoolConfig {
    /// Create a buffer pool config.
    #[must_use]
    pub const fn new(buf_size: usize, num_buffers: usize) -> Self {
        Self {
            buf_size,
            num_buffers,
        }
    }
}

/// Immutable runtime configuration.
#[derive(Debug, Clone)]
pub struct RuntimeConfig {
    pub(crate) workers: usize,
    pub(crate) ring_entries: u32,
    pub(crate) reuse_port: bool,
    pub(crate) pin_cores: bool,
    pub(crate) backlog: i32,
    pub(crate) thread_name_prefix: String,
    pub(crate) backend: BackendPreference,
    pub(crate) sqpoll_idle_ms: Option<u32>,
    pub(crate) sqpoll_cpu: Option<u32>,
    pub(crate) iopoll: bool,
    pub(crate) register_buffers: Option<BufferPoolConfig>,
    pub(crate) strict_uring_features: bool,
    pub(crate) drain_timeout: Duration,
    pub(crate) log_trace: LogTrace,
    pub(crate) metric_trace: Option<product_os_log_trace::metrics::MetricTrace>,
}

impl RuntimeConfig {
    /// Start a builder with sensible defaults.
    #[must_use]
    pub fn builder() -> RuntimeConfigBuilder {
        RuntimeConfigBuilder::default()
    }

    /// Number of worker threads.
    #[must_use]
    pub fn num_workers(&self) -> usize {
        self.workers
    }

    /// Submission queue entries (io_uring backend).
    #[must_use]
    pub fn ring_entries(&self) -> u32 {
        self.ring_entries
    }

    /// Whether `SO_REUSEPORT` is requested.
    #[must_use]
    pub fn reuse_port(&self) -> bool {
        self.reuse_port
    }

    /// Whether workers should pin to CPU cores.
    #[must_use]
    pub fn pin_cores(&self) -> bool {
        self.pin_cores
    }

    /// Listen backlog.
    #[must_use]
    pub fn backlog(&self) -> i32 {
        self.backlog
    }

    /// Thread name prefix for workers.
    #[must_use]
    pub fn thread_name_prefix(&self) -> &str {
        &self.thread_name_prefix
    }

    /// Backend preference before platform resolution.
    #[must_use]
    pub fn backend_preference(&self) -> BackendPreference {
        self.backend
    }

    /// SQPOLL idle timeout in milliseconds, if enabled.
    #[must_use]
    pub fn sqpoll_idle_ms(&self) -> Option<u32> {
        self.sqpoll_idle_ms
    }

    /// Optional CPU for the SQPOLL kernel thread.
    #[must_use]
    pub fn sqpoll_cpu(&self) -> Option<u32> {
        self.sqpoll_cpu
    }

    /// Whether IOPOLL is requested.
    #[must_use]
    pub fn iopoll(&self) -> bool {
        self.iopoll
    }

    /// Kernel buffer registration config, if any.
    #[must_use]
    pub fn register_buffers(&self) -> Option<BufferPoolConfig> {
        self.register_buffers
    }

    /// Whether unsupported uring features must error off Linux.
    #[must_use]
    pub fn strict_uring_features(&self) -> bool {
        self.strict_uring_features
    }

    /// Maximum time to wait for active connections after accepting stops.
    #[must_use]
    pub fn drain_timeout(&self) -> Duration {
        self.drain_timeout
    }

    /// Consumer-owned event hook for best-effort runtime and worker events.
    #[must_use]
    pub fn log_trace(&self) -> &LogTrace {
        &self.log_trace
    }

    /// Host-owned metric sink for worker and connection gauges.
    pub fn metric_trace(&self) -> Option<&product_os_log_trace::metrics::MetricTrace> {
        self.metric_trace.as_ref()
    }

    /// Resolve [`BackendPreference`] to a concrete [`BackendKind`] for this OS.
    pub fn resolve_backend(&self) -> Result<BackendKind> {
        match self.backend {
            BackendPreference::Portable => Ok(BackendKind::Portable),
            BackendPreference::IoUring => {
                if cfg!(target_os = "linux") {
                    Ok(BackendKind::IoUring)
                } else {
                    Err(Error::UnsupportedFeature {
                        feature: "io_uring",
                        reason: "io_uring is only available on Linux",
                    })
                }
            }
            BackendPreference::Auto => {
                if cfg!(target_os = "linux") {
                    Ok(BackendKind::IoUring)
                } else {
                    Ok(BackendKind::Portable)
                }
            }
        }
    }

    /// Validate advanced uring options against the current platform.
    pub(crate) fn validate_advanced_for_platform(&self, kind: BackendKind) -> Result<()> {
        let wants_advanced = self.sqpoll_idle_ms.is_some()
            || self.sqpoll_cpu.is_some()
            || self.iopoll
            || self.register_buffers.is_some();

        if !wants_advanced {
            return Ok(());
        }

        if kind != BackendKind::IoUring {
            if self.strict_uring_features {
                return Err(Error::UnsupportedFeature {
                    feature: "uring_advanced",
                    reason: "SQPOLL/IOPOLL/registered buffers require the io_uring backend",
                });
            }
            crate::events::emit_configuration_warning(
                &self.log_trace,
                "portable",
                "advanced_uring_options",
                "unsupported_backend",
            );
            return Ok(());
        }

        #[cfg(not(target_os = "linux"))]
        {
            if self.strict_uring_features {
                return Err(Error::UnsupportedFeature {
                    feature: "uring_advanced",
                    reason: "advanced io_uring modes are Linux-only",
                });
            }
            crate::events::emit_configuration_warning(
                &self.log_trace,
                "io_uring",
                "advanced_uring_options",
                "unsupported_platform",
            );
        }

        let _ = kind;
        Ok(())
    }
}

impl Default for RuntimeConfig {
    fn default() -> Self {
        Self::builder().build()
    }
}

/// Builder for [`RuntimeConfig`].
#[derive(Debug, Clone)]
pub struct RuntimeConfigBuilder {
    workers: Option<usize>,
    ring_entries: u32,
    reuse_port: bool,
    pin_cores: bool,
    backlog: i32,
    thread_name_prefix: String,
    backend: BackendPreference,
    sqpoll_idle_ms: Option<u32>,
    sqpoll_cpu: Option<u32>,
    iopoll: bool,
    register_buffers: Option<BufferPoolConfig>,
    strict_uring_features: bool,
    drain_timeout: Duration,
    log_trace: LogTrace,
    metric_trace: Option<product_os_log_trace::metrics::MetricTrace>,
}

impl Default for RuntimeConfigBuilder {
    fn default() -> Self {
        Self {
            workers: None,
            ring_entries: 256,
            reuse_port: true,
            pin_cores: true,
            backlog: 1024,
            thread_name_prefix: "pos-io-worker".to_string(),
            backend: BackendPreference::Auto,
            sqpoll_idle_ms: None,
            sqpoll_cpu: None,
            iopoll: false,
            register_buffers: None,
            strict_uring_features: false,
            drain_timeout: Duration::from_secs(5),
            log_trace: LogTrace::noop(),
            metric_trace: None,
        }
    }
}

impl RuntimeConfigBuilder {
    /// Number of worker threads (default: `num_cpus` when the `net` feature is on, else 1).
    #[must_use]
    pub fn workers(mut self, n: usize) -> Self {
        self.workers = Some(n.max(1));
        self
    }

    /// io_uring submission queue entries (power-of-two preferred; kernel may adjust).
    #[must_use]
    pub fn ring_entries(mut self, n: u32) -> Self {
        self.ring_entries = n.max(1).next_power_of_two();
        self
    }

    /// Enable `SO_REUSEPORT` when supported.
    #[must_use]
    pub fn reuse_port(mut self, yes: bool) -> Self {
        self.reuse_port = yes;
        self
    }

    /// Pin each worker to a CPU core when affinity is available.
    #[must_use]
    pub fn pin_cores(mut self, yes: bool) -> Self {
        self.pin_cores = yes;
        self
    }

    /// Listen backlog.
    #[must_use]
    pub fn backlog(mut self, n: i32) -> Self {
        self.backlog = n.max(1);
        self
    }

    /// Prefix for worker thread names (`{prefix}-{index}`).
    #[must_use]
    pub fn thread_name_prefix(mut self, s: impl Into<String>) -> Self {
        self.thread_name_prefix = s.into();
        self
    }

    /// Select backend preference.
    #[must_use]
    pub fn backend(mut self, backend: BackendPreference) -> Self {
        self.backend = backend;
        self
    }

    /// Enable SQPOLL with the given idle timeout in milliseconds.
    ///
    /// High CPU; use for busy Linux servers. Prefer kernel ≥ 5.11 for unprivileged SQPOLL.
    #[must_use]
    pub fn sqpoll(mut self, idle_ms: u32) -> Self {
        self.sqpoll_idle_ms = Some(idle_ms);
        self
    }

    /// Bind the SQPOLL kernel thread to a CPU (only meaningful with [`Self::sqpoll`]).
    #[must_use]
    pub fn sqpoll_cpu(mut self, cpu: u32) -> Self {
        self.sqpoll_cpu = Some(cpu);
        self
    }

    /// Enable IOPOLL (busy-wait completions).
    ///
    /// Typically for `O_DIRECT` block/file IO — leave off for general TCP accept servers.
    #[must_use]
    pub fn iopoll(mut self, enabled: bool) -> Self {
        self.iopoll = enabled;
        self
    }

    /// Register a fixed buffer pool with each io_uring worker at start.
    #[must_use]
    pub fn register_buffers(mut self, config: BufferPoolConfig) -> Self {
        self.register_buffers = Some(config);
        self
    }

    /// Set the maximum time to drain active connections after accepting stops.
    /// A zero duration interrupts remaining connections immediately.
    #[must_use]
    pub fn drain_timeout(mut self, timeout: Duration) -> Self {
        self.drain_timeout = timeout;
        self
    }

    /// Error if advanced uring options are set but cannot be applied.
    #[must_use]
    pub fn strict_uring_features(mut self, yes: bool) -> Self {
        self.strict_uring_features = yes;
        self
    }

    /// Injects the consumer-owned event hook for runtime diagnostics.
    #[must_use]
    pub fn log_trace(mut self, log_trace: LogTrace) -> Self {
        self.log_trace = log_trace;
        self
    }

    /// Export runtime worker and connection gauges to a host-owned sink.
    pub fn metric_trace(mut self, trace: product_os_log_trace::metrics::MetricTrace) -> Self {
        self.metric_trace = Some(trace);
        self
    }

    /// Build an immutable [`RuntimeConfig`].
    #[must_use]
    pub fn build(self) -> RuntimeConfig {
        let workers = self.workers.unwrap_or_else(|| {
            #[cfg(feature = "net")]
            {
                num_cpus::get().max(1)
            }
            #[cfg(not(feature = "net"))]
            {
                1
            }
        });

        RuntimeConfig {
            workers,
            ring_entries: self.ring_entries,
            reuse_port: self.reuse_port,
            pin_cores: self.pin_cores,
            backlog: self.backlog,
            thread_name_prefix: self.thread_name_prefix,
            backend: self.backend,
            sqpoll_idle_ms: self.sqpoll_idle_ms,
            sqpoll_cpu: self.sqpoll_cpu,
            iopoll: self.iopoll,
            register_buffers: self.register_buffers,
            strict_uring_features: self.strict_uring_features,
            drain_timeout: self.drain_timeout,
            log_trace: self.log_trace,
            metric_trace: self.metric_trace,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_sensible() {
        let cfg = RuntimeConfig::builder().build();
        assert!(cfg.num_workers() >= 1);
        assert_eq!(cfg.ring_entries(), 256);
        assert!(cfg.reuse_port());
        assert!(cfg.pin_cores());
        assert_eq!(cfg.backlog(), 1024);
        assert!(!cfg.iopoll());
        assert!(cfg.sqpoll_idle_ms().is_none());
    }

    #[test]
    fn ring_entries_rounded_to_power_of_two() {
        let cfg = RuntimeConfig::builder().ring_entries(100).build();
        assert_eq!(cfg.ring_entries(), 128);
    }

    #[test]
    fn workers_clamped_to_at_least_one() {
        let cfg = RuntimeConfig::builder().workers(0).build();
        assert_eq!(cfg.num_workers(), 1);
    }

    #[test]
    fn resolve_auto_matches_platform() {
        let cfg = RuntimeConfig::builder()
            .backend(BackendPreference::Auto)
            .build();
        let kind = cfg.resolve_backend().unwrap();
        if cfg!(target_os = "linux") {
            assert_eq!(kind, BackendKind::IoUring);
        } else {
            assert_eq!(kind, BackendKind::Portable);
        }
    }

    #[test]
    fn iouring_preference_fails_off_linux() {
        let cfg = RuntimeConfig::builder()
            .backend(BackendPreference::IoUring)
            .build();
        let result = cfg.resolve_backend();
        if cfg!(target_os = "linux") {
            assert!(result.is_ok());
        } else {
            assert!(matches!(result, Err(Error::UnsupportedFeature { .. })));
        }
    }

    #[test]
    fn strict_advanced_on_portable_errors() {
        let cfg = RuntimeConfig::builder()
            .backend(BackendPreference::Portable)
            .sqpoll(100)
            .strict_uring_features(true)
            .build();
        let kind = cfg.resolve_backend().unwrap();
        assert!(cfg.validate_advanced_for_platform(kind).is_err());
    }
}
