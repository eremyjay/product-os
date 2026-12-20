//! NVIDIA PTX / NVRTC below the stable CUDA module API — Phase 2 stub.

use crate::runtime::{
    Capabilities, ComputeDevice, ComputeError, DeviceInfo, DeviceVendor,
};

/// Placeholder for explicit PTX-level tooling layered on top of the CUDA path.
#[derive(Debug)]
pub struct NvPtxDevice {
    _private: (),
}

impl NvPtxDevice {
    /// Returns `ComputeError::Unsupported` until an explicit NVPTX control surface exists.
    pub fn try_open() -> Result<Self, ComputeError> {
        Err(ComputeError::Unsupported(
            "Dedicated NVPTX control surface is planned for Phase 2",
        ))
    }

    /// Reserved metadata for discovery and logging.
    pub fn advertised_info() -> DeviceInfo {
        DeviceInfo {
            name: "NVIDIA PTX (reserved stub)".into(),
            vendor: DeviceVendor::Nvidia,
            capabilities: Capabilities::empty(),
        }
    }
}

impl ComputeDevice for NvPtxDevice {
    fn info(&self) -> DeviceInfo {
        Self::advertised_info()
    }

    fn synchronize(&self) -> Result<(), ComputeError> {
        Err(ComputeError::Unsupported(
            "NVPTX-specific backend is not implemented",
        ))
    }
}
