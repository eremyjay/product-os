//! Element-wise `f32` vector add on the **CPU SIMD** backend (default feature set).
//!
//! Run from `product-os-compute`:
//!
//! ```text
//! cargo run --example cpu_vector_add
//! ```

use product_os_compute::CpuSimdDevice;
use product_os_compute::runtime::{ComputeDevice, VectorAddF32};

fn main() {
    let dev = CpuSimdDevice::new();
    let info = dev.info();
    println!("device: {} ({:?})", info.name, info.vendor);

    let a = [1.0f32, 2.0, 3.0, 4.0, 5.0];
    let b = [100.0f32, 200.0, 300.0, 400.0, 500.0];
    let mut out = [0.0f32; 5];

    dev.vector_add_f32(&a, &b, &mut out).expect("vector_add_f32");
    dev.synchronize().expect("synchronize");

    println!("a    = {a:?}");
    println!("b    = {b:?}");
    println!("out  = {out:?}");
    assert_eq!(out, [101.0, 202.0, 303.0, 404.0, 505.0]);
    println!("ok: SIMD vector add matches expected scalars.");
}
