//! CUDA is not linked on this platform; enable Linux or Windows builds with an NVIDIA stack.

use std::sync::Arc;

use crate::runtime::{
    Capabilities, ComputeDevice, ComputeError, DeviceInfo, DeviceVendor, VectorAddF32,
};

/// Placeholder when the `backend_cuda` feature is enabled on an unsupported host OS.
#[derive(Debug)]
pub struct CudaDevice {
    _p: (),
}

impl CudaDevice {
    /// Always returns `ComputeError::Unsupported` on non-Linux, non-Windows targets.
    pub fn new(_ordinal: usize) -> Result<Arc<Self>, ComputeError> {
        Err(ComputeError::Unsupported(
            "CUDA backend is only supported on Linux and Windows targets",
        ))
    }

    /// Unavailable-device metadata for discovery and logging.
    pub fn advertised_info() -> DeviceInfo {
        DeviceInfo {
            name: "CUDA (unavailable)".into(),
            vendor: DeviceVendor::Nvidia,
            capabilities: Capabilities::empty(),
        }
    }
}

impl ComputeDevice for CudaDevice {
    fn info(&self) -> DeviceInfo {
        Self::advertised_info()
    }

    fn synchronize(&self) -> Result<(), ComputeError> {
        Err(ComputeError::Unsupported(
            "CUDA backend is not available on this platform",
        ))
    }
}

impl VectorAddF32 for CudaDevice {
    fn vector_add_f32(
        &self,
        _a: &[f32],
        _b: &[f32],
        _out: &mut [f32],
    ) -> Result<(), ComputeError> {
        Err(ComputeError::Unsupported(
            "CUDA backend is not available on this platform",
        ))
    }
}
