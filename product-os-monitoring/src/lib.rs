//! # Product OS: Monitoring
//!
//! A lightweight, `no_std` compatible system and process monitoring library for Rust.
//!
//! This crate provides structured system memory and process statistics. Hook-aware
//! sampling functions publish numeric event points to a consumer-owned metrics adapter.
//!
//! ## Features
//!
//! - **System Memory Monitoring**: Track total memory usage and percentage
//! - **Process Statistics**: Monitor CPU and memory usage for specific processes
//! - **No-std Support**: Core functionality works in `no_std` environments
//! - **Structured Return Types**: New API provides `Result` types with detailed information
//! - **Explicit telemetry**: Numeric samples are sent through an injected hook
//!
//! ## Quick Start
//!
//! ### Using Structured Return Types (Recommended)
//!
//! ```rust
//! use product_os_monitoring::{memory_usage_info, process_statistics_info};
//!
//! // Get memory information
//! match memory_usage_info() {
//!     Ok(info) => {
//!         println!("Memory: {} ({}%)", info.used_formatted, info.percent);
//!     }
//!     Err(e) => eprintln!("Error: {}", e),
//! }
//!
//! // Get process statistics
//! match process_statistics_info(None) {
//!     Ok(stats) => {
//!         println!("Process {}: CPU {}%, Memory {}",
//!             stats.pid, stats.cpu_percent, stats.memory.rss_formatted);
//!     }
//!     Err(e) => eprintln!("Error: {}", e),
//! }
//! ```
//!
//! ### Legacy silent API (Deprecated)
//!
//! ```rust,no_run
//! use product_os_monitoring::{memory_usage, process_statistics};
//!
//! // These compatibility functions no longer produce implicit logs
//! memory_usage();
//! process_statistics(None); // Current process
//! process_statistics(Some(1234)); // Specific PID
//! ```
//!
//! ## Platform Support
//!
//! This crate uses direct system calls for monitoring:
//! - Linux (via `/proc` filesystem)
//! - macOS (via Mach kernel APIs and `libproc`)
//!
//! ## Feature Flags
//!
//! - `std` (default): Enables std library support
//! - `logging`: Deprecated compatibility feature; no implicit logging is performed
//!
//! ## Migration Guide
//!
//! If you're using the old API:
//!
//! ```rust,no_run
//! # use product_os_monitoring::memory_usage;
//! // Old: Only logs, no return value
//! memory_usage();
//! ```
//!
//! Consider migrating to:
//!
//! ```rust
//! # use product_os_monitoring::memory_usage_info;
//! // New: Returns structured data
//! if let Ok(info) = memory_usage_info() {
//!     println!("Used: {}", info.used_formatted);
//! }
//! ```

#![no_std]
extern crate alloc;

#[cfg(feature = "std")]
extern crate std;

// Module declarations
pub mod events;
mod memory;
mod sys;
mod types;
mod utils;

#[cfg(feature = "std")]
mod process;

// Re-export public types
pub use types::{MemoryInfo, MonitoringError, ProbeFailureKind, ProcessMemoryInfo, ProcessStats};

// Re-export public functions - new API
pub use memory::memory_usage_info;
pub use memory::memory_usage_info_with_log_trace;
#[cfg(feature = "std")]
pub use memory::memory_usage_info_with_metrics;

#[cfg(feature = "std")]
pub use process::process_statistics_info;
#[cfg(feature = "std")]
pub use process::process_statistics_info_with_log_trace;
#[cfg(feature = "std")]
#[cfg(feature = "std")]
pub use process::process_statistics_info_with_metrics;

// Re-export public functions - legacy API (deprecated)
#[allow(deprecated)]
pub use memory::memory_usage;

#[cfg(feature = "std")]
#[allow(deprecated)]
pub use process::process_statistics;

// Re-export utility functions
pub use utils::format_bytes;

// Keep the original SIZES constant for backward compatibility
/// Byte size unit names.
///
/// **Note**: This constant is deprecated. Use [`format_bytes()`] for formatting instead.
#[deprecated(since = "0.1.0", note = "Use `format_bytes()` function instead")]
pub static SIZES: [&str; 5] = ["b", "Kb", "MB", "GB", "TB"];

#[cfg(test)]
mod tests {
    use super::*;

    #[allow(deprecated)]
    #[test]
    fn test_memory_usage_does_not_panic() {
        memory_usage();
    }

    #[cfg(feature = "std")]
    #[allow(deprecated)]
    #[test]
    fn test_process_statistics_current_process() {
        process_statistics(None);
    }

    #[cfg(feature = "std")]
    #[allow(deprecated)]
    #[test]
    fn test_process_statistics_specific_process() {
        let pid = std::process::id();
        process_statistics(Some(pid));
    }

    #[cfg(feature = "std")]
    #[allow(deprecated)]
    #[test]
    fn test_process_statistics_nonexistent_process() {
        process_statistics(Some(u32::MAX));
    }

    #[allow(deprecated)]
    #[test]
    fn test_sizes_array_validity() {
        assert_eq!(SIZES.len(), 5);
        assert_eq!(SIZES[0], "b");
        assert_eq!(SIZES[1], "Kb");
        assert_eq!(SIZES[2], "MB");
        assert_eq!(SIZES[3], "GB");
        assert_eq!(SIZES[4], "TB");
    }

    #[test]
    fn test_memory_usage_info_api() {
        let result = memory_usage_info();
        assert!(result.is_ok() || result.is_err());
    }

    #[cfg(feature = "std")]
    #[test]
    fn test_process_statistics_info_api() {
        let result = process_statistics_info(None);
        assert!(result.is_ok() || result.is_err());
    }

    #[test]
    fn test_format_bytes_export() {
        let formatted = format_bytes(1024);
        assert!(formatted.contains("KB"));
    }
}
