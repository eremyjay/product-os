//! Core device traits shared by all backends.

use crate::runtime::{ComputeError, DeviceInfo};

/// A logical compute device (CPU SIMD, GPU, or future TPU/ROCm).
///
/// Implementations are expected to be `Send + Sync` so a device can be shared
/// across threads when the underlying API allows it.
pub trait ComputeDevice: Send + Sync {
    /// Human-readable name and vendor metadata.
    fn info(&self) -> DeviceInfo;

    /// Block until all previously submitted work on the default queue has finished.
    fn synchronize(&self) -> Result<(), ComputeError>;
}

/// Element-wise `out[i] = a[i] + b[i]` implemented by Phase 1 backends.
///
/// Backends that only expose Phase 2 stubs do not implement this trait.
pub trait VectorAddF32: ComputeDevice {
    /// `a`, `b`, and `out` must have the same length.
    fn vector_add_f32(&self, a: &[f32], b: &[f32], out: &mut [f32]) -> Result<(), ComputeError>;
}
