//! Type definitions for monitoring data structures.
//!
//! This module provides structured data types for system and process monitoring
//! information, offering a more ergonomic alternative to logging-only functions.

use alloc::string::String;

/// Reviewed, payload-free cause of a platform probe failure.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProbeFailureKind {
    /// The process lacks permission to read the probe.
    PermissionDenied,
    /// A required probe or field is unavailable.
    Unavailable,
    /// Probe data does not match its expected format.
    MalformedData,
    /// Values are zero, overflow, or contradict the measurement's range.
    InvalidMeasurement,
    /// The target platform has no supported probe implementation.
    UnsupportedPlatform,
    /// The build lacks a feature required by the probe.
    MissingFeature,
    /// A system read failed for another reason.
    ReadFailed,
}

/// Error types for monitoring operations.
#[derive(Debug)]
pub enum MonitoringError {
    /// A platform probe failed with a typed, payload-free cause.
    ProbeFailure(ProbeFailureKind),
    /// Failed to read memory information from the system.
    MemoryReadError(String),
    /// Failed to read process information from the system.
    ProcessReadError(String),
    /// The specified process was not found.
    ProcessNotFound(u32),
}

impl MonitoringError {
    /// Stable category and reviewed guidance; never includes OS text or process IDs.
    pub fn diagnostic_detail(&self) -> (&'static str, &'static str) {
        match self {
            Self::ProbeFailure(kind) => match kind {
                ProbeFailureKind::PermissionDenied => ("permission_denied", "The operating system denied access to the probe. Check process ownership, sandbox restrictions, and monitoring permissions."),
                ProbeFailureKind::Unavailable => ("probe_unavailable", "A required probe or field is unavailable. Check platform support, mounted procfs, and whether the sampled process has exited."),
                ProbeFailureKind::MalformedData => ("malformed_probe_data", "The probe returned incomplete or malformed data. Check kernel/probe compatibility; no zero measurement was substituted."),
                ProbeFailureKind::InvalidMeasurement => ("invalid_measurement", "Probe values were zero, overflowed, or violated the measurement range. The invalid measurement was omitted."),
                ProbeFailureKind::UnsupportedPlatform => ("unsupported_platform", "This target platform has no supported monitoring probe. Select a supported platform or disable this sampler."),
                ProbeFailureKind::MissingFeature => ("missing_feature", "This probe requires a build feature that is disabled. Enable the monitoring std feature for procfs access."),
                ProbeFailureKind::ReadFailed => ("probe_read_failed", "The operating system probe failed. Check platform probe health and correlated system diagnostics."),
            },
            Self::ProcessNotFound(_) => ("not_found", "The process was unavailable at sampling time. It may have exited between selection and the probe."),
            Self::ProcessReadError(_) => ("read_error", "Process information could not be read or decoded. Check process access permissions and platform probe support."),
            Self::MemoryReadError(_) => ("memory_read_error", "System memory information could not be read or validated. Check platform probe support and access permissions."),
        }
    }
}

impl core::fmt::Display for MonitoringError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            MonitoringError::ProbeFailure(_) => f.write_str(self.diagnostic_detail().1),
            MonitoringError::MemoryReadError(msg) => {
                write!(f, "Failed to read memory information: {}", msg)
            }
            MonitoringError::ProcessReadError(msg) => {
                write!(f, "Failed to read process information: {}", msg)
            }
            MonitoringError::ProcessNotFound(pid) => {
                write!(f, "Process with PID {} not found", pid)
            }
        }
    }
}

#[cfg(feature = "std")]
impl std::error::Error for MonitoringError {}

/// System memory usage information.
#[derive(Debug, Clone)]
pub struct MemoryInfo {
    /// Total memory used in bytes.
    pub used: u64,
    /// Memory usage as a percentage (0-100).
    pub percent: f32,
    /// Human-readable formatted string of used memory.
    pub used_formatted: String,
}

/// Process-specific memory statistics.
#[derive(Debug, Clone)]
pub struct ProcessMemoryInfo {
    /// Virtual memory size (VMS) in bytes.
    pub vms: u64,
    /// Resident set size (RSS) in bytes.
    pub rss: u64,
    /// Memory usage as a percentage of total system memory.
    pub percent: f32,
    /// Formatted RSS string (e.g., "123.45 MB").
    pub rss_formatted: String,
    /// Formatted VMS string (e.g., "456.78 GB").
    pub vms_formatted: String,
}

/// Complete process statistics including CPU and memory.
#[derive(Debug, Clone)]
pub struct ProcessStats {
    /// Process ID.
    pub pid: u32,
    /// Memory information for the process.
    pub memory: ProcessMemoryInfo,
    /// Average CPU utilization since process start, in percent of one core.
    /// Multithreaded processes can exceed 100%.
    pub cpu_percent: f32,
}
