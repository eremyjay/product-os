//! Same 2×2 example as `gemm_f32`, but with [`DeviceBufferF32`] and
//! [`BlasLevel3BuffersF32::gemm_f32_buffers`] so the CPU path reuses a single `Vec`
//! and CUDA/Metal reuse device allocations across calls (see `README.md` “Device buffers”).

use product_os_compute::runtime::BlasTranspose;
use product_os_compute::CpuSimdDevice;
use product_os_compute::{
    BlasLevel3BuffersF32, DeviceMemF32, MatrixLayoutDeviceF32, MatrixLayoutDeviceF32Mut,
};

fn main() {
    let dev = CpuSimdDevice::new();
    let a_buf = dev.device_alloc_f32(4).unwrap();
    let b_buf = dev.device_alloc_f32(4).unwrap();
    let mut c_buf = dev.device_alloc_f32(4).unwrap();

    dev.copy_host_to_device(&a_buf, &[1., 2., 3., 4.], 0).unwrap();
    dev.copy_host_to_device(&b_buf, &[1., 0., 0., 1.], 0).unwrap();
    dev.copy_host_to_device(&c_buf, &[0f32; 4], 0).unwrap();

    for k in 1u32..=2 {
        let scale = k as f32;
        let la = MatrixLayoutDeviceF32::new(&a_buf, 2, 2, 2).unwrap();
        let lb = MatrixLayoutDeviceF32::new(&b_buf, 2, 2, 2).unwrap();
        let lc = MatrixLayoutDeviceF32Mut::new(&mut c_buf, 2, 2, 2).unwrap();
        dev.gemm_f32_buffers(
            BlasTranspose::NoTrans,
            BlasTranspose::NoTrans,
            scale,
            la,
            lb,
            0.0,
            lc,
        )
        .unwrap();
    }

    let mut c = [0f32; 4];
    dev.copy_device_to_host(&c_buf, &mut c, 0).unwrap();
    println!("C after two scaled GEMMs: {c:?}");
}
