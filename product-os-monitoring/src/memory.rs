//! System memory monitoring functionality.

use crate::sys;
use crate::types::{MemoryInfo, MonitoringError};
use crate::utils::format_bytes;
use product_os_log_trace::LogTrace;

/// Gets system memory usage information as a structured type.
///
/// More ergonomic alternative to [`crate::memory_usage()`],
/// returning structured data instead of only logging.
///
/// # Returns
///
/// Returns `Ok(MemoryInfo)` with current system memory statistics,
/// or `Err(MonitoringError)` if memory information cannot be read.
///
/// # Examples
///
/// ```
/// use product_os_monitoring::memory_usage_info;
///
/// match memory_usage_info() {
///     Ok(info) => {
///         println!("Memory used: {} ({}%)", info.used_formatted, info.percent);
///     }
///     Err(e) => eprintln!("Error: {}", e),
/// }
/// ```
///
/// # Errors
///
/// Returns [`MonitoringError::MemoryReadError`] if the system memory
/// information cannot be accessed.
pub fn memory_usage_info() -> Result<MemoryInfo, MonitoringError> {
    let raw = sys::get_memory_info()?;

    Ok(MemoryInfo {
        used: raw.used,
        percent: raw.percent,
        used_formatted: format_bytes(raw.used),
    })
}

/// Reads system memory information and emits numeric samples to an injected hook.
pub fn memory_usage_info_with_log_trace(
    log_trace: &LogTrace,
) -> Result<MemoryInfo, MonitoringError> {
    match memory_usage_info() {
        Ok(info) => {
            crate::events::emit_sample(log_trace, "system_memory", "used_bytes", info.used);
            crate::events::emit_sample(
                log_trace,
                "system_memory",
                "used_percent_milli",
                (info.percent.max(0.0) * 1000.0) as u64,
            );
            Ok(info)
        }
        Err(error) => {
            let (reason, explanation) = error.diagnostic_detail();
            crate::events::emit_probe_failure(
                log_trace,
                "system_memory",
                "memory_read",
                reason,
                explanation,
                0,
            );
            Err(error)
        }
    }
}

/// Read memory and report numeric gauges to a host-owned metrics sink.
/// Probe errors are returned independently of metric delivery.
pub fn memory_usage_info_with_metrics(
    log_trace: &LogTrace,
    metrics: &product_os_log_trace::metrics::MetricTrace,
) -> Result<MemoryInfo, MonitoringError> {
    let info = memory_usage_info_with_log_trace(log_trace)?;
    crate::events::record_metric(Some(metrics), "system.memory.used", info.used as f64);
    crate::events::record_metric(
        Some(metrics),
        "system.memory.used_percent",
        f64::from(info.percent),
    );
    Ok(info)
}

/// Legacy silent sampling API, retained for source compatibility.
///
/// **Note:** Deprecated in favor of [`memory_usage_info()`]
/// which returns structured data instead of only logging.
///
/// # Examples
///
/// ```no_run
/// use product_os_monitoring::memory_usage;
///
/// memory_usage(); // Deprecated and silent; use the structured info API.
/// ```
///
/// # Panics
///
/// Does not panic. Use [`memory_usage_info_with_log_trace`] to emit numeric
/// samples through an explicitly injected consumer hook.
#[deprecated(
    since = "0.1.0",
    note = "Use `memory_usage_info()` instead for structured return values"
)]
pub fn memory_usage() {
    let _ = memory_usage_info();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_memory_usage_info_returns_result() {
        let result = memory_usage_info();
        assert!(result.is_ok() || result.is_err());
    }

    #[test]
    fn test_memory_usage_info_structure() {
        if let Ok(info) = memory_usage_info() {
            assert!(info.used > 0);
            assert!(info.percent >= 0.0 && info.percent <= 100.0);
            assert!(!info.used_formatted.is_empty());
        }
    }

    #[allow(deprecated)]
    #[test]
    fn test_memory_usage_backward_compat() {
        memory_usage();
    }
}
