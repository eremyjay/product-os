//! Device identification and capability flags.

/// Vendor classification for discovery and logging.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DeviceVendor {
    /// Host CPU execution.
    Cpu,
    /// NVIDIA GPU.
    Nvidia,
    /// Apple GPU (Metal).
    Apple,
    /// AMD GPU (ROCm / HIP when implemented).
    Amd,
    /// Google TPU (when implemented).
    Google,
    /// Vendor could not be classified.
    Unknown,
}

bitflags::bitflags! {
    /// Coarse capability flags (extend as backends grow).
    #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
    pub struct Capabilities: u32 {
        /// SIMD `f32` execution on CPU.
        const SIMD_F32 = 1 << 0;
        /// GPU-style compute (kernels, device memory).
        const GPU_COMPUTE = 1 << 1;
        /// Element-wise binary/unary `f32` vector ops.
        const ELEMENTWISE_F32 = 1 << 2;
        /// `f32` reductions (sum, dot, min, max).
        const REDUCTION_F32 = 1 << 3;
        /// BLAS-style `f32` (axpy, gemv, gemm).
        const BLAS_F32 = 1 << 4;
        /// Pre-allocated [`crate::device_buffer::DeviceBufferF32`] and H↔D copy (`DeviceMemF32`).
        const DEVICE_BUFFER_F32 = 1 << 5;
    }
}

/// Static description of a logical compute device.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeviceInfo {
    /// Human-readable device label.
    pub name: String,
    /// Hardware vendor bucket.
    pub vendor: DeviceVendor,
    /// Advertised execution capabilities.
    pub capabilities: Capabilities,
}

impl DeviceInfo {
    /// Minimal metadata for a generic CPU SIMD device.
    pub fn cpu_simd_default() -> Self {
        Self {
            name: "CPU (SIMD)".into(),
            vendor: DeviceVendor::Cpu,
            capabilities: Capabilities::SIMD_F32,
        }
    }
}
