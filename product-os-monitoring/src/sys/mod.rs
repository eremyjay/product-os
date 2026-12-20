//! Platform-specific system monitoring implementations.
//!
//! Provides direct OS-level access to memory and process statistics
//! without requiring heavyweight third-party crates.

#[cfg(target_os = "macos")]
mod macos;

#[cfg(target_os = "linux")]
mod linux;

#[cfg(any(all(target_os = "linux", feature = "std"), test))]
mod linux_parse;

pub(crate) struct RawMemoryInfo {
    pub used: u64,
    pub percent: f32,
}

#[cfg(feature = "std")]
pub(crate) struct RawProcessInfo {
    pub rss: u64,
    pub vms: u64,
    pub total_user: u64,
    pub total_system: u64,
    /// Elapsed wall time since process start, in nanoseconds.
    pub elapsed_ns: u64,
}

// Memory info (available without std)
#[cfg(target_os = "macos")]
pub(crate) use macos::get_memory_info;

#[cfg(target_os = "linux")]
pub(crate) use linux::get_memory_info;

// Process info and total memory (requires std)
#[cfg(all(target_os = "macos", feature = "std"))]
pub(crate) use macos::get_process_info;
#[cfg(all(target_os = "macos", feature = "std"))]
pub(crate) use macos::get_total_memory;

#[cfg(all(target_os = "linux", feature = "std"))]
pub(crate) use linux::get_process_info;
#[cfg(all(target_os = "linux", feature = "std"))]
pub(crate) use linux::get_total_memory;

// Unsupported platform fallbacks
#[cfg(not(any(target_os = "macos", target_os = "linux")))]
pub(crate) fn get_memory_info() -> Result<RawMemoryInfo, crate::types::MonitoringError> {
    Err(crate::types::MonitoringError::ProbeFailure(
        crate::types::ProbeFailureKind::UnsupportedPlatform,
    ))
}

#[cfg(all(not(any(target_os = "macos", target_os = "linux")), feature = "std"))]
pub(crate) fn get_process_info(_pid: u32) -> Result<RawProcessInfo, crate::types::MonitoringError> {
    Err(crate::types::MonitoringError::ProbeFailure(
        crate::types::ProbeFailureKind::UnsupportedPlatform,
    ))
}

#[cfg(all(not(any(target_os = "macos", target_os = "linux")), feature = "std"))]
pub(crate) fn get_total_memory() -> Result<u64, crate::types::MonitoringError> {
    Err(crate::types::MonitoringError::ProbeFailure(
        crate::types::ProbeFailureKind::UnsupportedPlatform,
    ))
}

#[cfg(feature = "std")]
pub(crate) fn classify_io_error(
    error: &std::io::Error,
    process_id: Option<u32>,
) -> crate::types::MonitoringError {
    use crate::types::{MonitoringError, ProbeFailureKind};
    use std::io::ErrorKind;
    match error.kind() {
        ErrorKind::PermissionDenied => {
            MonitoringError::ProbeFailure(ProbeFailureKind::PermissionDenied)
        }
        ErrorKind::NotFound => match process_id {
            Some(pid) => MonitoringError::ProcessNotFound(pid),
            None => MonitoringError::ProbeFailure(ProbeFailureKind::Unavailable),
        },
        ErrorKind::InvalidData => MonitoringError::ProbeFailure(ProbeFailureKind::MalformedData),
        ErrorKind::Unsupported => {
            MonitoringError::ProbeFailure(ProbeFailureKind::UnsupportedPlatform)
        }
        _ => MonitoringError::ProbeFailure(ProbeFailureKind::ReadFailed),
    }
}

#[cfg(test)]
mod tests {
    #[cfg(feature = "std")]
    #[test]
    fn io_failures_preserve_cause_without_retaining_payloads() {
        use super::classify_io_error;
        use std::io::{Error, ErrorKind};
        for (kind, process, expected) in [
            (ErrorKind::PermissionDenied, Some(123), "permission_denied"),
            (ErrorKind::NotFound, Some(123), "not_found"),
            (ErrorKind::NotFound, None, "probe_unavailable"),
            (ErrorKind::InvalidData, None, "malformed_probe_data"),
            (ErrorKind::Unsupported, None, "unsupported_platform"),
            (ErrorKind::Other, None, "probe_read_failed"),
        ] {
            let error = classify_io_error(&Error::new(kind, "PRIVATE_OS_ERROR"), process);
            assert_eq!(error.diagnostic_detail().0, expected);
            assert!(!alloc::format!("{error:?}").contains("PRIVATE_OS_ERROR"));
        }
    }
}
