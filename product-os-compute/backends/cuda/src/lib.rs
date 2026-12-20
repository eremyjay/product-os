//! NVIDIA CUDA backend (driver API + NVRTC).
//!
//! Per crate policy, **GPU** code paths use native / `bindgen` FFI, not SIMD-style
//! pure-Rust stacks. The wired implementation may use helper crates internally; the
//! stable contract is the Rust façade in this module.

#[cfg(any(target_os = "linux", target_os = "windows"))]
pub(crate) mod sys;

#[cfg(any(target_os = "linux", target_os = "windows"))]
mod imp;

#[cfg(any(target_os = "linux", target_os = "windows"))]
mod buffers;

#[cfg(any(target_os = "linux", target_os = "windows"))]
pub use imp::CudaDevice;

#[cfg(not(any(target_os = "linux", target_os = "windows")))]
mod stub;

#[cfg(not(any(target_os = "linux", target_os = "windows")))]
pub use stub::CudaDevice;
