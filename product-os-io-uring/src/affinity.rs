//! CPU affinity helpers.

use crate::error::{Error, Result};
use product_os_log_trace::LogTrace;

/// Opaque core identifier.
#[derive(Debug, Clone, Copy)]
pub struct CoreId {
    #[cfg(feature = "affinity")]
    pub(crate) inner: core_affinity::CoreId,
    #[cfg(not(feature = "affinity"))]
    pub(crate) index: usize,
}

impl CoreId {
    /// Numeric core index when available.
    #[must_use]
    pub fn id(&self) -> usize {
        #[cfg(feature = "affinity")]
        {
            self.inner.id
        }
        #[cfg(not(feature = "affinity"))]
        {
            self.index
        }
    }
}

/// List available CPU cores, or an empty vector if affinity is disabled / unavailable.
#[must_use]
pub fn get_core_ids() -> Vec<CoreId> {
    #[cfg(feature = "affinity")]
    {
        core_affinity::get_core_ids()
            .unwrap_or_default()
            .into_iter()
            .map(|inner| CoreId { inner })
            .collect()
    }
    #[cfg(not(feature = "affinity"))]
    {
        Vec::new()
    }
}

/// Pin the current thread to `core`.
pub fn pin_current_thread(core: CoreId) -> Result<()> {
    #[cfg(feature = "affinity")]
    {
        if core_affinity::set_for_current(core.inner) {
            Ok(())
        } else {
            Err(Error::Affinity(format!(
                "failed to pin thread to core {}",
                core.inner.id
            )))
        }
    }
    #[cfg(not(feature = "affinity"))]
    {
        let _ = core;
        Err(Error::UnsupportedFeature {
            feature: "affinity",
            reason: "enable the `affinity` feature",
        })
    }
}

/// Pin if requested; soft-fail unless the caller needs hard errors.
pub fn try_pin_current_thread(core: CoreId) -> bool {
    try_pin_current_thread_with_log_trace(core, &LogTrace::noop())
}

/// Pin the current worker when possible and report failure through an injected hook.
pub fn try_pin_current_thread_with_log_trace(core: CoreId, log_trace: &LogTrace) -> bool {
    match pin_current_thread(core) {
        Ok(()) => true,
        Err(err) => {
            crate::events::emit_configuration_warning(
                log_trace,
                "worker",
                "cpu_affinity",
                "pin_failed",
            );
            let _ = err;
            false
        }
    }
}
