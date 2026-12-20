//! Apple Metal backend (MSL compute).
//!
//! Per crate policy, **GPU** code paths use native / `bindgen` (and shims where
//! Objective-C is required), not SIMD-style pure-Rust stacks.

#[cfg(target_vendor = "apple")]
pub(crate) mod sys;

#[cfg(target_vendor = "apple")]
pub(crate) mod imp;

#[cfg(target_vendor = "apple")]
mod buffers;

#[cfg(target_vendor = "apple")]
pub use imp::MetalDevice;

#[cfg(not(target_vendor = "apple"))]
mod stub;

#[cfg(not(target_vendor = "apple"))]
pub use stub::MetalDevice;
