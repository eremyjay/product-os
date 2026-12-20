//! Burn backend configuration and device selection.
//!
//! Provides [`DeviceConfig`] for selecting which compute backend to use
//! (CPU, Wgpu, CUDA) and type aliases for ergonomic backend usage.
//!
//! # Default Backend
//!
//! The default backend is `Autodiff<NdArray>` (CPU). When the `wgpu` feature
//! of burn is enabled, `Autodiff<Wgpu>` becomes available for GPU acceleration
//! via Metal (macOS), Vulkan (Linux/Windows), or WebGPU.

use burn_autodiff::Autodiff;
use burn_ndarray::NdArray;

/// Type alias for the CPU backend with autodiff.
/// Uses NdArray for CPU computation with automatic differentiation.
pub type CpuBackend = Autodiff<NdArray>;

/// Device configuration for deep learning training.
/// Determines which hardware backend and device index to use.
///
/// # Examples
///
/// ```rust
/// use product_os_models::dl::core::backend::{DeviceConfig, BackendType};
///
/// let config = DeviceConfig::cpu();
/// assert!(matches!(config.backend, BackendType::Cpu));
/// ```
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct DeviceConfig {
    /// Which backend to use.
    pub backend: BackendType,
    /// Device index (for multi-GPU systems).
    pub device_id: usize,
}

/// Available compute backend types.
/// Cpu (NdArray), Wgpu (Metal/Vulkan), or Cuda (NVIDIA).
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum BackendType {
    /// NdArray CPU backend (always available).
    Cpu,
    /// WebGPU backend (Metal on macOS, Vulkan on Linux).
    /// Requires the `wgpu` feature on burn.
    Wgpu,
    /// NVIDIA CUDA backend (requires the `cuda` feature on burn).
    Cuda,
}

impl DeviceConfig {
    /// Create a CPU device configuration.
    pub fn cpu() -> Self {
        Self {
            backend: BackendType::Cpu,
            device_id: 0,
        }
    }

    /// Create a Wgpu device configuration.
    pub fn wgpu(device_id: usize) -> Self {
        Self {
            backend: BackendType::Wgpu,
            device_id,
        }
    }

    /// Auto-detect the best available backend.
    ///
    /// Priority:
    /// 1. CUDA (if compiled with cuda feature)
    /// 2. Wgpu (if compiled with wgpu feature)
    /// 3. CPU (always available)
    pub fn auto_detect() -> Self {
        // CPU is always available and safe
        // In the future, we can probe for GPU availability
        Self::cpu()
    }

    /// Get the NdArray device for CPU backend.
    pub fn ndarray_device(&self) -> <NdArray as burn::tensor::backend::Backend>::Device {
        Default::default()
    }
}

impl Default for DeviceConfig {
    fn default() -> Self {
        Self::auto_detect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_device_config_cpu() {
        let config = DeviceConfig::cpu();
        assert_eq!(config.backend, BackendType::Cpu);
        assert_eq!(config.device_id, 0);
    }

    #[test]
    fn test_device_config_wgpu() {
        let config = DeviceConfig::wgpu(1);
        assert_eq!(config.backend, BackendType::Wgpu);
        assert_eq!(config.device_id, 1);
    }

    #[test]
    fn test_device_config_auto_detect() {
        let config = DeviceConfig::auto_detect();
        // Should always succeed, defaulting to CPU
        assert_eq!(config.backend, BackendType::Cpu);
    }

    #[test]
    fn test_device_config_default() {
        let config = DeviceConfig::default();
        assert_eq!(config.backend, BackendType::Cpu);
    }

    #[test]
    fn test_device_config_serialization() {
        let config = DeviceConfig::cpu();
        let json = serde_json::to_string(&config).unwrap();
        let de: DeviceConfig = serde_json::from_str(&json).unwrap();
        assert_eq!(de.backend, BackendType::Cpu);
        assert_eq!(de.device_id, 0);
    }
}
