//! Concrete compute backends implemented in the core crate.

#[cfg(feature = "backend_cpu_simd")]
pub mod cpu_simd;

#[cfg(feature = "backend_amd")]
pub mod amd;

#[cfg(feature = "backend_tpu")]
pub mod tpu;

#[cfg(feature = "backend_nvptx")]
pub mod nvptx;
