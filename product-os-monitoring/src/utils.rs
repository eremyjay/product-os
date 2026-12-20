//! Utility functions for formatting and data processing.

use alloc::format;
use alloc::string::String;

/// Byte size unit names.
pub(crate) const SIZES: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];

/// Formats a byte count into a human-readable string.
///
/// Uses base-1024 (binary) units via iterative division to remain
/// compatible with `no_std` environments (no floating-point math intrinsics required).
///
/// # Arguments
///
/// * `bytes` - The number of bytes to format
///
/// # Returns
///
/// A formatted string like "123.45 MB"
///
/// # Examples
///
/// ```
/// # use product_os_monitoring::format_bytes;
/// let formatted = format_bytes(1_048_576); // 1 MB
/// assert!(formatted.contains("MB"));
/// ```
pub fn format_bytes(bytes: u64) -> String {
    if bytes == 0 {
        return format!("0 {}", SIZES[0]);
    }

    let mut value = bytes as f64;
    let mut unit_index = 0;

    while value >= 1024.0 && unit_index < SIZES.len() - 1 {
        value /= 1024.0;
        unit_index += 1;
    }

    format!("{:.2} {}", value, SIZES[unit_index])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_format_bytes_zero() {
        assert_eq!(format_bytes(0), "0 B");
    }

    #[test]
    fn test_format_bytes_bytes() {
        assert_eq!(format_bytes(512), "512.00 B");
    }

    #[test]
    fn test_format_bytes_kilobytes() {
        let result = format_bytes(1024);
        assert!(result.starts_with("1.00"));
        assert!(result.contains("KB"));
    }

    #[test]
    fn test_format_bytes_megabytes() {
        let result = format_bytes(1_048_576);
        assert!(result.starts_with("1.00"));
        assert!(result.contains("MB"));
    }

    #[test]
    fn test_format_bytes_gigabytes() {
        let result = format_bytes(1_073_741_824);
        assert!(result.starts_with("1.00"));
        assert!(result.contains("GB"));
    }

    #[test]
    fn test_format_bytes_terabytes() {
        let result = format_bytes(1_099_511_627_776);
        assert!(result.starts_with("1.00"));
        assert!(result.contains("TB"));
    }

    #[test]
    fn test_format_bytes_fractional() {
        let result = format_bytes(1536); // 1.5 KB
        assert!(result.starts_with("1.50"));
        assert!(result.contains("KB"));
    }

    #[test]
    fn test_sizes_array() {
        assert_eq!(SIZES.len(), 5);
        assert_eq!(SIZES[0], "B");
        assert_eq!(SIZES[1], "KB");
        assert_eq!(SIZES[2], "MB");
        assert_eq!(SIZES[3], "GB");
        assert_eq!(SIZES[4], "TB");
    }
}
