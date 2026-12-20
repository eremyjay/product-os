//! Google TPU via PJRT / XLA — Phase 2 stub (no PJRT linkage in this release).

use crate::runtime::{
    Capabilities, ComputeDevice, ComputeError, DeviceInfo, DeviceVendor,
};

/// Placeholder for a future PJRT-backed device.
#[derive(Debug)]
pub struct TpuDevice {
    _private: (),
}

impl TpuDevice {
    /// Returns `ComputeError::Unsupported` until a PJRT / XLA path exists.
    pub fn try_open() -> Result<Self, ComputeError> {
        Err(ComputeError::Unsupported(
            "TPU / PJRT backend is planned for Phase 2",
        ))
    }

    /// Reserved metadata for discovery and logging.
    pub fn advertised_info() -> DeviceInfo {
        DeviceInfo {
            name: "TPU (reserved stub)".into(),
            vendor: DeviceVendor::Google,
            capabilities: Capabilities::empty(),
        }
    }
}

impl ComputeDevice for TpuDevice {
    fn info(&self) -> DeviceInfo {
        Self::advertised_info()
    }

    fn synchronize(&self) -> Result<(), ComputeError> {
        Err(ComputeError::Unsupported(
            "TPU / PJRT backend is not implemented",
        ))
    }
}
