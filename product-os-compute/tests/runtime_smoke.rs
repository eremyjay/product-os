//! Smoke tests for the portable runtime traits on the default CPU SIMD backend.

use product_os_compute::backend::cpu_simd::CpuSimdDevice;
use product_os_compute::runtime::{Capabilities, ComputeDevice, DeviceVendor, VectorAddF32};

#[test]
fn cpu_device_reports_cpu_vendor() {
    let dev = CpuSimdDevice::new();
    let info = dev.info();
    assert_eq!(info.vendor, DeviceVendor::Cpu);
    assert!(info.name.to_ascii_lowercase().contains("cpu"));
    assert!(info.capabilities.contains(Capabilities::SIMD_F32));
    assert!(info.capabilities.contains(Capabilities::ELEMENTWISE_F32));
    assert!(info.capabilities.contains(Capabilities::REDUCTION_F32));
    assert!(info.capabilities.contains(Capabilities::BLAS_F32));
    assert!(info.capabilities.contains(Capabilities::DEVICE_BUFFER_F32));
    assert!(!info.capabilities.contains(Capabilities::GPU_COMPUTE));
}

#[test]
fn cpu_synchronize_is_noop() {
    let dev = CpuSimdDevice::new();
    dev.synchronize().expect("CPU synchronize should succeed");
}

#[test]
fn dyn_dispatch_compile_check() {
    let dev: &dyn ComputeDevice = &CpuSimdDevice::new();
    let _ = dev.info();
    dev.synchronize().unwrap();
}

#[test]
fn vector_add_trait_object() {
    let dev: &dyn VectorAddF32 = &CpuSimdDevice::new();
    let a = [1.0f32, 2.0, 3.0];
    let b = [4.0f32, 5.0, 6.0];
    let mut out = [0.0f32; 3];
    dev.vector_add_f32(&a, &b, &mut out).unwrap();
    assert_eq!(out, [5.0, 7.0, 9.0]);
}
