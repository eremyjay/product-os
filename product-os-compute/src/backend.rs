//! Concrete compute backend implementations.

#[cfg(feature = "backend_cpu_simd")]
#[path = "../core/src/backend/cpu_simd/mod.rs"]
pub mod cpu_simd;

#[cfg(feature = "backend_amd")]
#[path = "../core/src/backend/amd.rs"]
pub mod amd;

#[cfg(feature = "backend_tpu")]
#[path = "../core/src/backend/tpu.rs"]
pub mod tpu;

#[cfg(feature = "backend_nvptx")]
#[path = "../core/src/backend/nvptx.rs"]
pub mod nvptx;

/// CUDA backend.
#[cfg(feature = "backend_cuda")]
pub mod cuda {
    pub use crate::cuda_backend::CudaDevice;
}

/// Metal backend.
#[cfg(feature = "backend_metal")]
pub mod metal {
    pub use crate::metal_backend::MetalDevice;
}
