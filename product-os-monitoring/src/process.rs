//! Process monitoring functionality.
//!
//! **Note**: Process monitoring requires the `std` feature as it depends on
//! platform-specific process APIs.

#[cfg(feature = "logging")]
use alloc::format;

use crate::sys;
use crate::types::{MonitoringError, ProcessMemoryInfo, ProcessStats};
use crate::utils::format_bytes;
use product_os_log_trace::LogTrace;

/// Gets detailed statistics for a specific process.
///
/// More ergonomic alternative to [`crate::process_statistics()`],
/// returning structured data instead of only logging.
///
/// # Arguments
///
/// * `process_id` - Optional process ID. If `None`, uses the current process.
///
/// # Returns
///
/// Returns `Ok(ProcessStats)` with process information, or `Err(MonitoringError)`
/// if the process cannot be found or its information cannot be read.
///
/// # Examples
///
/// ```
/// use product_os_monitoring::process_statistics_info;
///
/// // Get stats for current process
/// match process_statistics_info(None) {
///     Ok(stats) => {
///         println!("Process {}: CPU {}%, Memory {}",
///             stats.pid, stats.cpu_percent, stats.memory.rss_formatted);
///     }
///     Err(e) => eprintln!("Error: {}", e),
/// }
///
/// // Get stats for specific process
/// match process_statistics_info(Some(1234)) {
///     Ok(stats) => println!("Process found: {:?}", stats),
///     Err(e) => eprintln!("Error: {}", e),
/// }
/// ```
///
/// # Errors
///
/// Returns [`MonitoringError::ProcessNotFound`] if the specified process
/// does not exist, or [`MonitoringError::ProcessReadError`] if process
/// information cannot be read. Returns [`MonitoringError::MemoryReadError`] when
/// total system memory is unavailable; zero memory produces a typed invalid-measurement
/// probe failure. No percentage is fabricated.
pub fn process_statistics_info(process_id: Option<u32>) -> Result<ProcessStats, MonitoringError> {
    process_statistics_info_with_log_trace(process_id, &LogTrace::default())
}

/// Reads process statistics and emits numeric samples to an injected hook.
///
/// The process ID is never included in an event. If the total-memory probe fails,
/// RSS and CPU-time samples remain available, a partial event explains the missing
/// percentage, and the returned result is an error rather than a fabricated ratio.
/// CPU percentage is the average since process start and may exceed 100 for
/// a process using multiple cores.
pub fn process_statistics_info_with_log_trace(
    process_id: Option<u32>,
    log_trace: &LogTrace,
) -> Result<ProcessStats, MonitoringError> {
    sample_process(
        process_id.unwrap_or_else(std::process::id),
        log_trace,
        sys::get_process_info,
        sys::get_total_memory,
    )
}

/// Read process statistics and report available measurements to a host-owned metrics sink.
/// Samples obtained before a later probe failure are still reported.
pub fn process_statistics_info_with_metrics(
    process_id: Option<u32>,
    log_trace: &LogTrace,
    metrics: &product_os_log_trace::metrics::MetricTrace,
) -> Result<ProcessStats, MonitoringError> {
    sample_process_observed(
        process_id.unwrap_or_else(std::process::id),
        log_trace,
        Some(metrics),
        sys::get_process_info,
        sys::get_total_memory,
    )
}

fn sample_process(
    pid: u32,
    log_trace: &LogTrace,
    process_probe: impl FnOnce(u32) -> Result<sys::RawProcessInfo, MonitoringError>,
    memory_probe: impl FnOnce() -> Result<u64, MonitoringError>,
) -> Result<ProcessStats, MonitoringError> {
    sample_process_observed(pid, log_trace, None, process_probe, memory_probe)
}

fn sample_process_observed(
    pid: u32,
    log_trace: &LogTrace,
    metrics: Option<&product_os_log_trace::metrics::MetricTrace>,
    process_probe: impl FnOnce(u32) -> Result<sys::RawProcessInfo, MonitoringError>,
    memory_probe: impl FnOnce() -> Result<u64, MonitoringError>,
) -> Result<ProcessStats, MonitoringError> {
    let raw = process_probe(pid).map_err(|error| {
        let (reason, explanation) = error.diagnostic_detail();
        crate::events::emit_probe_failure(
            log_trace,
            "process",
            "process_read",
            reason,
            explanation,
            0,
        );
        error
    })?;
    crate::events::emit_sample(log_trace, "process", "rss_bytes", raw.rss);
    crate::events::record_metric(metrics, "process.memory.rss", raw.rss as f64);
    let Some(total_ns) = raw.total_user.checked_add(raw.total_system) else {
        let error = MonitoringError::ProbeFailure(crate::ProbeFailureKind::InvalidMeasurement);
        let (reason, explanation) = error.diagnostic_detail();
        crate::events::emit_probe_failure(
            log_trace,
            "process",
            "process_cpu",
            reason,
            explanation,
            1,
        );
        return Err(error);
    };
    crate::events::record_cpu_time(metrics, total_ns);
    crate::events::emit_sample(
        log_trace,
        "process",
        "cpu_seconds_milli",
        total_ns / 1_000_000,
    );
    if raw.elapsed_ns == 0 {
        let error = MonitoringError::ProbeFailure(crate::ProbeFailureKind::InvalidMeasurement);
        let (reason, explanation) = error.diagnostic_detail();
        crate::events::emit_probe_failure(
            log_trace,
            "process",
            "process_elapsed",
            reason,
            explanation,
            2,
        );
        return Err(error);
    }
    let cpu_ratio = total_ns as f64 / raw.elapsed_ns as f64 * 100.0;
    let cpu_percent = cpu_ratio as f32;
    crate::events::record_metric(metrics, "process.cpu.percent", cpu_ratio);
    crate::events::emit_sample(
        log_trace,
        "process",
        "cpu_percent_milli",
        (f64::from(cpu_percent) * 1000.0) as u64,
    );
    let total_memory = memory_probe()
        .and_then(|total| {
            if total == 0 {
                Err(MonitoringError::ProbeFailure(
                    crate::ProbeFailureKind::InvalidMeasurement,
                ))
            } else {
                Ok(total)
            }
        })
        .map_err(|error| {
            let (reason, explanation) = error.diagnostic_detail();
            crate::events::emit_probe_failure(
                log_trace,
                "process",
                "total_memory_read",
                reason,
                explanation,
                3,
            );
            error
        })?;
    let memory_ratio = raw.rss as f64 / total_memory as f64 * 100.0;
    let mem_percent = memory_ratio as f32;
    crate::events::record_metric(metrics, "process.memory.rss_percent", memory_ratio);
    crate::events::emit_sample(
        log_trace,
        "process",
        "rss_percent_milli",
        (mem_percent.max(0.0) * 1000.0) as u64,
    );
    Ok(ProcessStats {
        pid,
        memory: ProcessMemoryInfo {
            vms: raw.vms,
            rss: raw.rss,
            percent: mem_percent,
            rss_formatted: format_bytes(raw.rss),
            vms_formatted: format_bytes(raw.vms),
        },
        cpu_percent,
    })
}

/// Legacy silent process sampling API, retained for source compatibility.
///
/// **Note:** Deprecated in favor of [`process_statistics_info()`]
/// which returns structured data instead of only logging.
///
/// # Arguments
///
/// * `process_id` - Optional process ID. If `None`, uses the current process.
///
/// # Examples
///
/// ```no_run
/// use product_os_monitoring::process_statistics;
///
/// process_statistics(None); // Deprecated and silent; use the structured info API.
/// process_statistics(Some(1234)); // Specific process
/// ```
///
/// # Panics
///
/// Does not panic. If process information cannot be read,
/// Use [`process_statistics_info_with_log_trace`] to emit numeric samples
/// through an explicitly injected consumer hook.
#[deprecated(
    since = "0.1.0",
    note = "Use `process_statistics_info()` instead for structured return values"
)]
pub fn process_statistics(process_id: Option<u32>) {
    let _ = process_statistics_info(process_id);
}

#[cfg(test)]
mod tests {
    use super::*;

    use alloc::{
        boxed::Box,
        string::{String, ToString},
        vec::Vec,
    };
    use product_os_log_trace::{EmitError, Event, EventHook, FieldValue};
    use std::sync::Mutex;

    #[derive(Default)]
    struct Capture(Mutex<Vec<(String, Vec<(String, String)>)>>);
    impl EventHook for Capture {
        fn emit(&self, event: &Event<'_>) -> Result<(), EmitError> {
            event.validate().unwrap();
            let fields = event
                .fields
                .iter()
                .map(|field| {
                    let value = match field.value {
                        FieldValue::Code(value) => value.to_string(),
                        FieldValue::Count(value) => value.to_string(),
                        FieldValue::Explanation(value) => value.as_str().to_string(),
                        _ => panic!("unexpected monitoring field type"),
                    };
                    (field.key.to_string(), value)
                })
                .collect();
            self.0
                .lock()
                .unwrap()
                .push((event.descriptor.code.as_str().to_string(), fields));
            Ok(())
        }
    }

    fn raw_process() -> sys::RawProcessInfo {
        sys::RawProcessInfo {
            rss: 250,
            vms: 500,
            total_user: 1_000_000_000,
            total_system: 500_000_000,
            elapsed_ns: 10_000_000_000,
        }
    }

    #[test]
    fn process_probe_outcomes_preserve_available_measurements() {
        let capture = Box::leak(Box::new(Capture::default()));
        let trace = LogTrace::from_static(capture);
        let stats = sample_process(123, &trace, |_| Ok(raw_process()), || Ok(1000)).unwrap();
        assert_eq!(stats.memory.percent, 25.0);
        let rows = capture.0.lock().unwrap();
        assert_eq!(rows.len(), 4);
        assert_eq!(stats.cpu_percent, 15.0);
        assert!(rows[1].1.contains(&("value".into(), "1500".into())));
        assert!(rows[2]
            .1
            .contains(&("metric".into(), "cpu_percent_milli".into())));
        assert!(rows[2].1.contains(&("value".into(), "15000".into())));
        assert!(rows[3]
            .1
            .contains(&("metric".into(), "rss_percent_milli".into())));
        assert!(rows[3].1.contains(&("value".into(), "25000".into())));
        drop(rows);

        for total in [
            Err(MonitoringError::MemoryReadError("PRIVATE_OS_ERROR".into())),
            Ok(0),
        ] {
            capture.0.lock().unwrap().clear();
            let result = sample_process(123, &trace, |_| Ok(raw_process()), || total);
            assert!(matches!(
                result,
                Err(MonitoringError::MemoryReadError(_))
                    | Err(MonitoringError::ProbeFailure(
                        crate::ProbeFailureKind::InvalidMeasurement
                    ))
            ));
            let rows = capture.0.lock().unwrap();
            assert_eq!(rows.len(), 4);
            assert_eq!(rows[3].0, "product_os.monitoring.sample.partial");
            assert!(rows[3]
                .1
                .contains(&("stage".into(), "total_memory_read".into())));
            assert!(rows[3]
                .1
                .contains(&("available_sample_count".into(), "3".into())));
            assert!(rows[3]
                .1
                .iter()
                .any(|(key, value)| key == "explanation" && !value.is_empty()));
            assert!(
                !rows
                    .iter()
                    .any(|(_, fields)| fields
                        .contains(&("metric".into(), "rss_percent_milli".into())))
            );
            assert!(!alloc::format!("{rows:?}").contains("PRIVATE_OS_ERROR"));
        }

        capture.0.lock().unwrap().clear();
        let result = sample_process(
            123,
            &trace,
            |_| Err(MonitoringError::ProcessNotFound(123)),
            || panic!("memory probe must not run after process failure"),
        );
        assert!(matches!(result, Err(MonitoringError::ProcessNotFound(123))));
        let rows = capture.0.lock().unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].0, "product_os.monitoring.sample.failed");
        assert!(rows[0].1.contains(&("reason".into(), "not_found".into())));
        assert!(rows[0]
            .1
            .contains(&("available_sample_count".into(), "0".into())));
        assert!(!alloc::format!("{rows:?}").contains("123"));
    }

    #[test]
    fn cpu_percentage_uses_elapsed_time_and_rejects_invalid_counters() {
        let capture = Box::leak(Box::new(Capture::default()));
        let trace = LogTrace::from_static(capture);
        let stats = sample_process(
            123,
            &trace,
            |_| {
                Ok(sys::RawProcessInfo {
                    total_user: 3_000_000_000,
                    total_system: 1_000_000_000,
                    elapsed_ns: 2_000_000_000,
                    ..raw_process()
                })
            },
            || Ok(1000),
        )
        .unwrap();
        assert_eq!(stats.cpu_percent, 200.0);
        for raw in [
            sys::RawProcessInfo {
                elapsed_ns: 0,
                ..raw_process()
            },
            sys::RawProcessInfo {
                total_user: u64::MAX,
                total_system: 1,
                ..raw_process()
            },
        ] {
            capture.0.lock().unwrap().clear();
            let result = sample_process(123, &trace, |_| Ok(raw), || panic!("invalid CPU probe"));
            assert!(matches!(
                result,
                Err(MonitoringError::ProbeFailure(
                    crate::ProbeFailureKind::InvalidMeasurement
                ))
            ));
            let rows = capture.0.lock().unwrap();
            let last = rows.last().unwrap();
            assert_eq!(last.0, "product_os.monitoring.sample.partial");
            assert!(last
                .1
                .contains(&("reason".into(), "invalid_measurement".into())));
        }
    }

    #[test]
    fn test_process_statistics_info_current_process() {
        let stats = process_statistics_info(None).expect("read current process statistics");
        assert_eq!(stats.pid, std::process::id());
        assert!(stats.memory.rss > 0);
        assert!(stats.cpu_percent.is_finite() && stats.cpu_percent >= 0.0);
    }

    #[test]
    fn test_process_statistics_info_specific_process() {
        let pid = std::process::id();
        let result = process_statistics_info(Some(pid));
        match result {
            Ok(_) => { /* Success */ }
            Err(e) => {
                std::eprintln!("Note: Process read failed in test: {}", e);
            }
        }
    }

    #[test]
    fn test_process_statistics_info_nonexistent() {
        let result = process_statistics_info(Some(u32::MAX));
        assert!(result.is_err(), "Should fail for nonexistent process");

        if let Err(MonitoringError::ProcessNotFound(pid)) = result {
            assert_eq!(pid, u32::MAX);
        }
    }

    #[allow(deprecated)]
    #[test]
    fn test_process_statistics_backward_compat() {
        process_statistics(None);
        process_statistics(Some(std::process::id()));
    }
}
