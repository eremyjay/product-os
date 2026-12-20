//! CUDA backend smoke tests (`--features backend_cuda`).
//!
//! On Linux/Windows with a GPU, set `PRODUCT_OS_COMPUTE_RUN_CUDA=1` to assert a full
//! `vector_add_f32` roundtrip in `cuda_device_new_does_not_panic`. Without that env var,
//! that test only checks that the crate does not panic when CUDA is absent or the device
//! cannot be opened.
//!
//! Ignored tests (run with `cargo test … --test cuda_smoke -- --ignored`) do not require
//! any env var; they need a real CUDA device.

#[cfg(any(target_os = "linux", target_os = "windows"))]
#[path = "support/gemm_fixture.rs"]
mod gemm_fixture;

#[cfg(any(target_os = "linux", target_os = "windows"))]
use gemm_fixture::{assert_c00_close_to_ref, tiny_gemm_host_a, tiny_gemm_host_b, TINY_VEC_SUM_TOL};

use product_os_compute::CudaDevice;

#[test]
fn cuda_device_new_does_not_panic() {
    #[cfg(not(any(target_os = "linux", target_os = "windows")))]
    {
        assert!(CudaDevice::new(0).is_err());
        return;
    }

    #[cfg(any(target_os = "linux", target_os = "windows"))]
    {
        use product_os_compute::runtime::{ComputeDevice, VectorAddF32};

        match CudaDevice::new(0) {
            Ok(dev) => {
                dev.synchronize().expect("synchronize after open");
                if std::env::var("PRODUCT_OS_COMPUTE_RUN_CUDA").as_deref() == Ok("1") {
                    let a = [1.0f32, 2.0, 3.0, 4.0];
                    let b = [10.0f32, 20.0, 30.0, 40.0];
                    let mut out = [0.0f32; 4];
                    dev.vector_add_f32(&a, &b, &mut out).expect("CUDA vec_add");
                    assert_eq!(out, [11.0, 22.0, 33.0, 44.0]);
                }
            }
            Err(_) => {
                // No driver / no GPU — expected in CI.
            }
        }
    }
}

#[test]
#[ignore = "CUDA GPU: cargo test -p product-os-compute --features backend_cuda --test cuda_smoke -- --ignored"]
fn cuda_gpu_ops_ignored() {
    #[cfg(not(any(target_os = "linux", target_os = "windows")))]
    {
        return;
    }
    #[cfg(any(target_os = "linux", target_os = "windows"))]
    {
        use product_os_compute::runtime::{
            BlasLevel3F32, BlasTranspose, ComputeDevice, ElementwiseBinaryF32, MatrixLayoutF32,
            MatrixLayoutF32Mut, ReductionF32, VectorAddF32,
        };

        let dev = CudaDevice::new(0).expect("CUDA device 0");
        dev.synchronize().expect("CUDA synchronize");
        let a = [1.0f32, 2.0, 3.0, 4.0];
        let b = [10.0f32, 20.0, 30.0, 40.0];
        let mut out = [0.0f32; 4];
        dev.vector_add_f32(&a, &b, &mut out).unwrap();
        assert_eq!(out, [11.0, 22.0, 33.0, 44.0]);
        dev.vector_mul_f32(&a, &b, &mut out).unwrap();
        assert_eq!(out, [10.0, 40.0, 90.0, 160.0]);
        let s = dev.vector_sum_f32(&a).unwrap();
        assert!((s - 10.0).abs() < TINY_VEC_SUM_TOL);
        let a_flat = tiny_gemm_host_a();
        let b_flat = tiny_gemm_host_b();
        let aa = MatrixLayoutF32::contiguous(&a_flat, 2, 3).unwrap();
        let bb = MatrixLayoutF32::contiguous(&b_flat, 3, 2).unwrap();
        let mut c_flat = [0f32; 4];
        let c = MatrixLayoutF32Mut::contiguous(&mut c_flat, 2, 2).unwrap();
        dev.gemm_f32(
            BlasTranspose::NoTrans,
            BlasTranspose::NoTrans,
            1.0,
            aa,
            bb,
            0.0,
            c,
        )
        .unwrap();
        assert_c00_close_to_ref(c_flat[0]);
    }
}

#[test]
#[ignore = "CUDA buffer GEMM: cargo test -p product-os-compute --features backend_cuda --test cuda_smoke -- --ignored cuda_buffer_gemm_ignored"]
fn cuda_buffer_gemm_ignored() {
    #[cfg(not(any(target_os = "linux", target_os = "windows")))]
    {
        return;
    }
    #[cfg(any(target_os = "linux", target_os = "windows"))]
    {
        use product_os_compute::runtime::{BlasTranspose, ComputeDevice};
        use product_os_compute::{
            BlasLevel3BuffersF32, DeviceMemF32, MatrixLayoutDeviceF32, MatrixLayoutDeviceF32Mut,
        };

        let dev = CudaDevice::new(0).expect("CUDA device 0");
        dev.synchronize().expect("CUDA synchronize");

        let buf_a = dev.device_alloc_f32(6).expect("alloc A");
        let buf_b = dev.device_alloc_f32(6).expect("alloc B");
        let mut buf_c = dev.device_alloc_f32(4).expect("alloc C");

        let a_host = tiny_gemm_host_a();
        let b_host = tiny_gemm_host_b();
        dev.copy_host_to_device(&buf_a, &a_host, 0).unwrap();
        dev.copy_host_to_device(&buf_b, &b_host, 0).unwrap();
        dev.copy_host_to_device(&buf_c, &[0f32; 4], 0).unwrap();

        let la = MatrixLayoutDeviceF32::new(&buf_a, 2, 3, 3).unwrap();
        let lb = MatrixLayoutDeviceF32::new(&buf_b, 3, 2, 2).unwrap();
        let lc = MatrixLayoutDeviceF32Mut::new(&mut buf_c, 2, 2, 2).unwrap();

        dev.gemm_f32_buffers(
            BlasTranspose::NoTrans,
            BlasTranspose::NoTrans,
            1.0,
            la,
            lb,
            0.0,
            lc,
        )
        .expect("buffer GEMM");

        let mut c_host = [0f32; 4];
        dev.copy_device_to_host(&buf_c, &mut c_host, 0).unwrap();
        assert_c00_close_to_ref(c_host[0]);
    }
}
