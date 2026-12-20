//! AMD ROCm / HIP — Phase 2 stub (no HIP linkage in this release).

use crate::runtime::{
    Capabilities, ComputeDevice, ComputeError, DeviceInfo, DeviceVendor,
};

/// Placeholder device for a future HIP backend.
#[derive(Debug)]
pub struct AmdDevice {
    _private: (),
}

impl AmdDevice {
    /// Returns `ComputeError::Unsupported` until the HIP backend is implemented.
    pub fn try_open() -> Result<Self, ComputeError> {
        Err(ComputeError::Unsupported(
            "AMD HIP / ROCm backend is planned for Phase 2",
        ))
    }

    /// Reserved metadata for discovery and logging.
    pub fn advertised_info() -> DeviceInfo {
        DeviceInfo {
            name: "AMD (reserved stub)".into(),
            vendor: DeviceVendor::Amd,
            capabilities: Capabilities::empty(),
        }
    }
}

impl ComputeDevice for AmdDevice {
    fn info(&self) -> DeviceInfo {
        Self::advertised_info()
    }

    fn synchronize(&self) -> Result<(), ComputeError> {
        Err(ComputeError::Unsupported(
            "AMD HIP / ROCm backend is not implemented",
        ))
    }
}
