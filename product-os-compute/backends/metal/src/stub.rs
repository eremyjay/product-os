//! Metal is only available on Apple platforms.

use std::sync::Arc;

use crate::runtime::{
    Capabilities, ComputeDevice, ComputeError, DeviceInfo, DeviceVendor, VectorAddF32,
};

/// Placeholder when `backend_metal` is enabled on non-Apple targets.
#[derive(Debug)]
pub struct MetalDevice {
    _p: (),
}

impl MetalDevice {
    /// Always returns `ComputeError::Unsupported` on non-Apple targets.
    pub fn new_system_default() -> Result<Arc<Self>, ComputeError> {
        Err(ComputeError::Unsupported(
            "Metal backend is only available on macOS, iOS, tvOS, and visionOS",
        ))
    }

    /// Unavailable-device metadata for discovery and logging.
    pub fn advertised_info() -> DeviceInfo {
        DeviceInfo {
            name: "Metal (unavailable)".into(),
            vendor: DeviceVendor::Apple,
            capabilities: Capabilities::empty(),
        }
    }
}

impl ComputeDevice for MetalDevice {
    fn info(&self) -> DeviceInfo {
        Self::advertised_info()
    }

    fn synchronize(&self) -> Result<(), ComputeError> {
        Err(ComputeError::Unsupported(
            "Metal backend is not available on this platform",
        ))
    }
}

impl VectorAddF32 for MetalDevice {
    fn vector_add_f32(
        &self,
        _a: &[f32],
        _b: &[f32],
        _out: &mut [f32],
    ) -> Result<(), ComputeError> {
        Err(ComputeError::Unsupported(
            "Metal backend is not available on this platform",
        ))
    }
}
