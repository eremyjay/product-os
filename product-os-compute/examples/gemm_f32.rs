//! Small `f32` GEMM on **CPU SIMD** (default) or GPU when combined with features.
//! Uses host slices and [`BlasLevel3F32::gemm_f32`] (allocates per call on GPU backends);
//! for pre-allocated device buffers and [`BlasLevel3BuffersF32::gemm_f32_buffers`], see
//! the `gemm_reuse` example and the “Device buffers” section in `README.md`.
//!
//! ```text
//! cargo run --example gemm_f32
//! cargo run --example gemm_f32 --features backend_metal
//! ```

use product_os_compute::CpuSimdDevice;
#[cfg(all(feature = "backend_metal", target_vendor = "apple"))]
use product_os_compute::MetalDevice;
use product_os_compute::runtime::{BlasLevel3F32, BlasTranspose, MatrixLayoutF32, MatrixLayoutF32Mut};
#[cfg(all(feature = "backend_metal", target_vendor = "apple"))]
use product_os_compute::runtime::ComputeDevice;

fn main() {
    // C = A * B with A 2x3, B 3x2 (row-major contiguous).
    let a_flat = vec![1f32, 2.0, 3.0, 4.0, 5.0, 6.0];
    let b_flat = vec![1f32, 0.0, 0.0, 1.0, 1.0, 1.0];
    let mut c_flat = vec![0f32; 4];

    let cpu = CpuSimdDevice::new();
    {
        let a = MatrixLayoutF32::contiguous(&a_flat, 2, 3).expect("A layout");
        let b = MatrixLayoutF32::contiguous(&b_flat, 3, 2).expect("B layout");
        let c_cpu = MatrixLayoutF32Mut::contiguous(&mut c_flat, 2, 2).expect("C layout");
        cpu
            .gemm_f32(
                BlasTranspose::NoTrans,
                BlasTranspose::NoTrans,
                1.0,
                a,
                b,
                0.0,
                c_cpu,
            )
            .expect("cpu gemm");
    }
    println!("CPU C (row-major) = {:?}", c_flat);

    #[cfg(all(feature = "backend_metal", target_vendor = "apple"))]
    {
        if let Ok(dev) = MetalDevice::new_system_default() {
            let mut c2 = vec![0f32; 4];
            let aa = MatrixLayoutF32::contiguous(&a_flat, 2, 3).unwrap();
            let bb = MatrixLayoutF32::contiguous(&b_flat, 3, 2).unwrap();
            let cm = MatrixLayoutF32Mut::contiguous(&mut c2, 2, 2).unwrap();
            dev.gemm_f32(
                BlasTranspose::NoTrans,
                BlasTranspose::NoTrans,
                1.0,
                aa,
                bb,
                0.0,
                cm,
            )
            .expect("metal gemm");
            println!("Metal C = {:?}", c2);
            dev.synchronize().ok();
        }
    }
}
