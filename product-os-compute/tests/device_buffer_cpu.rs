//! [`DeviceMemF32`] / [`BlasLevel3BuffersF32`] on the CPU SIMD device (host-backed buffers).

use product_os_compute::runtime::{BlasTranspose, ComputeError};
use product_os_compute::{
    BlasLevel3BuffersF32, CpuSimdDevice, DeviceMemF32, MatrixLayoutDeviceF32,
    MatrixLayoutDeviceF32Mut,
};

#[test]
fn gemm_reuse_cpu_buffers() {
    let dev = CpuSimdDevice::new();
    let buf_a = dev.device_alloc_f32(6).unwrap();
    let buf_b = dev.device_alloc_f32(4).unwrap();
    let mut buf_c = dev.device_alloc_f32(6).unwrap();

    let a_host = [1f32, 2., 3., 4., 5., 6.];
    let b_host = [1f32, 0., 0., 1.];
    dev.copy_host_to_device(&buf_a, &a_host, 0).unwrap();
    dev.copy_host_to_device(&buf_b, &b_host, 0).unwrap();
    dev.copy_host_to_device(&buf_c, &[0f32; 6], 0).unwrap();

    let la = MatrixLayoutDeviceF32::new(&buf_a, 3, 2, 2).unwrap();
    let lb = MatrixLayoutDeviceF32::new(&buf_b, 2, 2, 2).unwrap();
    let lc = MatrixLayoutDeviceF32Mut::new(&mut buf_c, 3, 2, 2).unwrap();

    dev.gemm_f32_buffers(
        BlasTranspose::NoTrans,
        BlasTranspose::NoTrans,
        1.0,
        la,
        lb,
        0.0,
        lc,
    )
    .unwrap();

    let mut out = [0f32; 6];
    dev.copy_device_to_host(&buf_c, &mut out, 0).unwrap();
    assert_eq!(out, a_host);
}

#[test]
fn gemm_reuse_rejects_c_same_buffer_as_a() {
    let dev = CpuSimdDevice::new();
    let buf_a = dev.device_alloc_f32(16).unwrap();
    let buf_b = dev.device_alloc_f32(16).unwrap();
    dev.copy_host_to_device(&buf_a, &[1f32; 16], 0).unwrap();
    dev.copy_host_to_device(&buf_b, &[1f32; 16], 0).unwrap();

    let la = MatrixLayoutDeviceF32::new(&buf_a, 2, 2, 2).unwrap();
    let lb = MatrixLayoutDeviceF32::new(&buf_b, 2, 2, 2).unwrap();
    let mut buf_c = buf_a.clone();
    let lc = MatrixLayoutDeviceF32Mut::new(&mut buf_c, 2, 2, 2).unwrap();

    let err = dev
        .gemm_f32_buffers(
            BlasTranspose::NoTrans,
            BlasTranspose::NoTrans,
            1.0,
            la,
            lb,
            0.0,
            lc,
        )
        .unwrap_err();
    assert!(matches!(err, ComputeError::InvalidArgument(_)));
}

#[test]
fn gemm_reuse_cpu_float_offset() {
    let dev = CpuSimdDevice::new();
    let buf_a = dev.device_alloc_f32(7).unwrap();
    dev.copy_host_to_device(&buf_a, &[0f32, 1., 2., 3., 4., 5., 6.], 0)
        .unwrap();
    let buf_b = dev.device_alloc_f32(4).unwrap();
    dev.copy_host_to_device(&buf_b, &[1f32, 0., 0., 1.], 0).unwrap();
    let mut buf_c = dev.device_alloc_f32(9).unwrap();
    dev.copy_host_to_device(&buf_c, &[0f32; 9], 0).unwrap();

    let la = MatrixLayoutDeviceF32::with_float_offset(&buf_a, 1, 3, 2, 2).unwrap();
    let lb = MatrixLayoutDeviceF32::new(&buf_b, 2, 2, 2).unwrap();
    let lc = MatrixLayoutDeviceF32Mut::with_float_offset(&mut buf_c, 3, 3, 2, 2).unwrap();

    dev.gemm_f32_buffers(
        BlasTranspose::NoTrans,
        BlasTranspose::NoTrans,
        1.0,
        la,
        lb,
        0.0,
        lc,
    )
    .unwrap();

    let mut out = [0f32; 6];
    dev.copy_device_to_host(&buf_c, &mut out, 3).unwrap();
    assert_eq!(out, [1f32, 2., 3., 4., 5., 6.]);
}

#[test]
fn layout_rejects_with_float_offset_past_capacity() {
    let dev = CpuSimdDevice::new();
    let buf = dev.device_alloc_f32(3).unwrap();
    let err = MatrixLayoutDeviceF32::with_float_offset(&buf, 0, 2, 2, 2).unwrap_err();
    assert!(matches!(err, ComputeError::InvalidArgument(_)));
}

#[test]
fn copy_rejects_out_of_range() {
    let dev = CpuSimdDevice::new();
    let buf = dev.device_alloc_f32(4).unwrap();
    let err = dev
        .copy_host_to_device(&buf, &[1f32, 2., 3., 4., 5.], 0)
        .unwrap_err();
    assert!(matches!(err, ComputeError::InvalidArgument(_)));
    let err = dev
        .copy_host_to_device(&buf, &[1f32, 2.], 3)
        .unwrap_err();
    assert!(matches!(err, ComputeError::InvalidArgument(_)));
    dev.copy_host_to_device(&buf, &[0f32; 4], 0).unwrap();
    let mut dst = [0f32; 2];
    let err = dev
        .copy_device_to_host(&buf, &mut dst, 3)
        .unwrap_err();
    assert!(matches!(err, ComputeError::InvalidArgument(_)));
}
