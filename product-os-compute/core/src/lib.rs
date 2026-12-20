//! # Product OS Compute Core
//!
//! Shared runtime traits, buffer abstractions, and the default CPU SIMD backend
//! that power the public `product-os-compute` facade crate.
//!
//! Implemented here:
//! - `runtime` traits and types
//! - `DeviceBufferF32` and CPU-backed buffer reuse
//! - `backend_cpu_simd`
//! - reserved stub backends for AMD / TPU / NVPTX

#![allow(clippy::too_many_arguments)]
#![deny(missing_docs)]

pub mod backend;
pub mod device_buffer;
pub mod runtime;

pub use device_buffer::{
    BlasLevel3BuffersF32, DeviceBufferF32, DeviceMemF32, ExternalDeviceBufferF32,
    MatrixLayoutDeviceF32, MatrixLayoutDeviceF32Mut,
};

#[cfg(feature = "backend_cpu_simd")]
pub use backend::cpu_simd::CpuSimdDevice;

#[cfg(feature = "backend_amd")]
pub use backend::amd::AmdDevice;

#[cfg(feature = "backend_tpu")]
pub use backend::tpu::TpuDevice;

#[cfg(feature = "backend_nvptx")]
pub use backend::nvptx::NvPtxDevice;
