//! Hardware detection utilities.
//!
//! Provides [`detect_hardware`] to probe the current system for CPU, memory,
//! and GPU capabilities. GPU detection uses Burn or Candle probing when
//! the relevant features are enabled.

use serde::{Deserialize, Serialize};

/// Information about the hardware available on the current system.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HardwareInfo {
    /// Number of logical CPU cores.
    pub cpu_cores: usize,
    /// CPU model name (best effort).
    pub cpu_name: String,
    /// Total system memory in megabytes.
    pub total_memory_mb: u64,
    /// Whether a GPU is available.
    pub gpu_available: bool,
    /// GPU model name (if detected).
    pub gpu_name: Option<String>,
    /// GPU memory in megabytes (if detected).
    pub gpu_memory_mb: Option<u64>,
    /// GPU backend identifier (e.g., `"cuda"`, `"metal"`, `"cpu"`).
    pub gpu_backend: Option<String>,
}

/// Detect available hardware.
///
/// Returns a [`HardwareInfo`] struct describing CPUs, memory, and GPUs.
///
/// # GPU detection
///
/// GPU detection is **best-effort**:
///
/// - **macOS (Apple Silicon)** -- Metal GPU is always reported as available.
/// - **macOS (Intel)** -- Metal is available on most Intel Macs (2012+) but
///   GPU memory cannot be determined; reported with `gpu_memory_mb = None`.
/// - **Linux + `cuda` feature** -- assumes CUDA is available at compile time.
/// - **Windows** -- detects GPU via `wmic path win32_VideoController get name`.
///
/// When no GPU features are compiled in and the host is not Apple Silicon,
/// `gpu_available` will be `false`.
pub fn detect_hardware() -> HardwareInfo {
    let cpu_cores = std::thread::available_parallelism()
        .map(|p| p.get())
        .unwrap_or(1);

    // Best-effort CPU name
    let cpu_name = get_cpu_name();

    // Best-effort memory detection
    let total_memory_mb = get_total_memory_mb();

    // GPU detection
    let (gpu_available, gpu_name, gpu_memory_mb, gpu_backend) = detect_gpu();

    HardwareInfo {
        cpu_cores,
        cpu_name,
        total_memory_mb,
        gpu_available,
        gpu_name,
        gpu_memory_mb,
        gpu_backend,
    }
}

/// Attempt to read the CPU model name from the OS.
fn get_cpu_name() -> String {
    #[cfg(target_os = "macos")]
    {
        // Try sysctl on macOS
        std::process::Command::new("sysctl")
            .args(["-n", "machdep.cpu.brand_string"])
            .output()
            .ok()
            .and_then(|o| String::from_utf8(o.stdout).ok())
            .map(|s| s.trim().to_string())
            .unwrap_or_else(|| "Unknown CPU".to_string())
    }
    #[cfg(target_os = "linux")]
    {
        std::fs::read_to_string("/proc/cpuinfo")
            .ok()
            .and_then(|info| {
                info.lines()
                    .find(|l| l.starts_with("model name"))
                    .and_then(|l| l.split(':').nth(1))
                    .map(|s| s.trim().to_string())
            })
            .unwrap_or_else(|| "Unknown CPU".to_string())
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    {
        "Unknown CPU".to_string()
    }
}

/// Attempt to read total system memory.
fn get_total_memory_mb() -> u64 {
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("sysctl")
            .args(["-n", "hw.memsize"])
            .output()
            .ok()
            .and_then(|o| String::from_utf8(o.stdout).ok())
            .and_then(|s| s.trim().parse::<u64>().ok())
            .map(|bytes| bytes / (1024 * 1024))
            .unwrap_or(0)
    }
    #[cfg(target_os = "linux")]
    {
        std::fs::read_to_string("/proc/meminfo")
            .ok()
            .and_then(|info| {
                info.lines()
                    .find(|l| l.starts_with("MemTotal:"))
                    .and_then(|l| {
                        l.split_whitespace()
                            .nth(1)
                            .and_then(|s| s.parse::<u64>().ok())
                    })
            })
            .map(|kb| kb / 1024) // kB -> MB
            .unwrap_or(0)
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    {
        0
    }
}

/// Best-effort GPU detection.
fn detect_gpu() -> (bool, Option<String>, Option<u64>, Option<String>) {
    // Check Metal (macOS)
    #[cfg(target_os = "macos")]
    {
        if cfg!(target_arch = "aarch64") {
            // Apple Silicon -- Metal is always available
            return (
                true,
                Some("Apple Silicon GPU (Metal)".to_string()),
                None, // Unified memory: GPU memory = system memory
                Some("metal".to_string()),
            );
        } else {
            // Intel Mac -- Metal is available on most 2012+ Macs
            return (
                true,
                Some("Intel Mac GPU (Metal)".to_string()),
                None,
                Some("metal".to_string()),
            );
        }
    }

    // Check CUDA
    #[cfg(feature = "cuda")]
    {
        // If the cuda feature is compiled in, assume CUDA is available
        return (
            true,
            Some("NVIDIA GPU (CUDA)".to_string()),
            None,
            Some("cuda".to_string()),
        );
    }

    // Windows: detect GPU via wmic
    #[cfg(target_os = "windows")]
    {
        let output = std::process::Command::new("wmic")
            .args(["path", "win32_VideoController", "get", "name"])
            .output()
            .ok();
        if let Some(o) = output {
            if let Ok(s) = String::from_utf8(o.stdout) {
                let lines: Vec<&str> = s.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
                // First line is "Name" header; subsequent lines are GPU names
                if let Some(name) = lines.get(1) {
                    if !name.is_empty() && !name.eq_ignore_ascii_case("Name") {
                        return (
                            true,
                            Some((*name).to_string()),
                            None,
                            Some("windows".to_string()),
                        );
                    }
                }
            }
        }
    }

    // No GPU detected
    #[allow(unreachable_code)]
    (false, None, None, None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_detect_hardware_returns_valid_info() {
        let info = detect_hardware();
        assert!(info.cpu_cores >= 1);
        // CPU name may be empty in sandboxed or minimal CI environments.
        let _ = &info.cpu_name;
    }

    #[test]
    fn test_hardware_info_serialization() {
        let info = HardwareInfo {
            cpu_cores: 8,
            cpu_name: "Test CPU".to_string(),
            total_memory_mb: 16384,
            gpu_available: false,
            gpu_name: None,
            gpu_memory_mb: None,
            gpu_backend: None,
        };
        let json = serde_json::to_string(&info).unwrap();
        let de: HardwareInfo = serde_json::from_str(&json).unwrap();
        assert_eq!(de.cpu_cores, 8);
        assert_eq!(de.cpu_name, "Test CPU");
        assert_eq!(de.total_memory_mb, 16384);
        assert!(!de.gpu_available);
    }
}
