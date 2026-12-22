//! # Product OS Compute
//!
//! Portable compute runtime for Product OS with a stable facade over:
//! - shared runtime traits and `DeviceBufferF32`
//! - the implemented CPU SIMD backend
//! - optional CUDA and Metal backend crates
//! - reserved Phase 2 stub backends for AMD, TPU, and NVPTX
//!
//! Implemented backends:
//! - `backend_cpu_simd`
//! - `backend_cuda`
//! - `backend_metal`
//!
//! Reserved stub feature flags:
//! - `backend_amd`
//! - `backend_tpu`
//! - `backend_nvptx`
//!
//! CPU-only builds do not compile GPU `bindgen` / native shim build dependencies.

#![deny(missing_docs)]

#[cfg(feature = "observability")]
pub mod observability;

#[path = "../core/src/runtime/mod.rs"]
pub mod runtime;

#[path = "../core/src/device_buffer.rs"]
pub mod device_buffer;

/// Backend namespaces.
pub mod backend;

pub use device_buffer::{
    BlasLevel3BuffersF32, DeviceBufferF32, DeviceMemF32, MatrixLayoutDeviceF32,
    MatrixLayoutDeviceF32Mut,
};

#[cfg(feature = "backend_cpu_simd")]
pub use backend::cpu_simd::CpuSimdDevice;

#[cfg(feature = "backend_cuda")]
pub use cuda_backend::CudaDevice;

#[cfg(feature = "backend_metal")]
pub use metal_backend::MetalDevice;

#[cfg(feature = "backend_amd")]
pub use backend::amd::AmdDevice;

#[cfg(feature = "backend_tpu")]
pub use backend::tpu::TpuDevice;

#[cfg(feature = "backend_nvptx")]
pub use backend::nvptx::NvPtxDevice;

#[cfg(feature = "backend_cuda")]
#[path = "../backends/cuda/src/lib.rs"]
mod cuda_backend;

#[cfg(feature = "backend_metal")]
#[path = "../backends/metal/src/lib.rs"]
mod metal_backend;
