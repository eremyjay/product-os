//! CPU SIMD backend using the [`wide`](https://docs.rs/wide) portable SIMD types.
//!
//! This module is **Rust-only** (crates + optional `std::arch`). GPU backends use
//! `bindgen` / native shims; SIMD does not.

mod device;

pub use device::CpuSimdDevice;
