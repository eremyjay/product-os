//! Phase 2 stub backends: `try_open` stays unsupported until real HIP / PJRT / NVPTX work lands.

#[cfg(feature = "backend_amd")]
#[test]
fn amd_stub_try_open() {
    use product_os_compute::AmdDevice;
    use product_os_compute::runtime::{Capabilities, DeviceVendor};
    assert!(AmdDevice::try_open().is_err());
    let info = AmdDevice::advertised_info();
    assert_eq!(info.vendor, DeviceVendor::Amd);
    assert_eq!(info.capabilities, Capabilities::empty());
}

#[cfg(feature = "backend_tpu")]
#[test]
fn tpu_stub_try_open() {
    use product_os_compute::TpuDevice;
    use product_os_compute::runtime::{Capabilities, DeviceVendor};
    assert!(TpuDevice::try_open().is_err());
    let info = TpuDevice::advertised_info();
    assert_eq!(info.vendor, DeviceVendor::Google);
    assert_eq!(info.capabilities, Capabilities::empty());
}

#[cfg(feature = "backend_nvptx")]
#[test]
fn nvptx_stub_try_open() {
    use product_os_compute::NvPtxDevice;
    use product_os_compute::runtime::{Capabilities, DeviceVendor};
    assert!(NvPtxDevice::try_open().is_err());
    let info = NvPtxDevice::advertised_info();
    assert_eq!(info.vendor, DeviceVendor::Nvidia);
    assert_eq!(info.capabilities, Capabilities::empty());
}

#[cfg(all(feature = "backend_cuda", not(any(target_os = "linux", target_os = "windows"))))]
#[test]
fn cuda_platform_stub_reports_unavailable_capabilities() {
    use product_os_compute::CudaDevice;
    use product_os_compute::runtime::{Capabilities, DeviceVendor};
    let info = CudaDevice::advertised_info();
    assert_eq!(info.vendor, DeviceVendor::Nvidia);
    assert_eq!(info.capabilities, Capabilities::empty());
}

#[cfg(all(feature = "backend_metal", not(target_vendor = "apple")))]
#[test]
fn metal_platform_stub_reports_unavailable_capabilities() {
    use product_os_compute::MetalDevice;
    use product_os_compute::runtime::{Capabilities, DeviceVendor};
    let info = MetalDevice::advertised_info();
    assert_eq!(info.vendor, DeviceVendor::Apple);
    assert_eq!(info.capabilities, Capabilities::empty());
}
