//! `f32` vector add on **NVIDIA CUDA** (requires `--features backend_cuda`).
//!
//! On Linux or Windows with CUDA installed and a visible GPU:
//!
//! ```text
//! cargo run --example cuda_vector_add --features backend_cuda
//! ```
//!
//! On macOS the public CUDA type is an unavailable placeholder: this example prints
//! a clear error and exits early unless you run it on a supported CUDA host.

use product_os_compute::CudaDevice;
use product_os_compute::runtime::{ComputeDevice, ComputeError, VectorAddF32};

fn main() {
    let dev = match CudaDevice::new(0) {
        Ok(d) => d,
        Err(e @ ComputeError::Unsupported(_)) => {
            eprintln!("CUDA skipped on this host: {e}");
            eprintln!("Tip: Linux or Windows + `cargo run --example cuda_vector_add --features backend_cuda`.");
            return;
        }
        Err(e) => {
            eprintln!("CUDA device 0: {e}");
            std::process::exit(1);
        }
    };

    let info = dev.info();
    println!("device: {} ({:?})", info.name, info.vendor);

    let a = [1.0f32, 2.0, 3.0, 4.0];
    let b = [10.0f32, 20.0, 30.0, 40.0];
    let mut out = [0.0f32; 4];

    dev.vector_add_f32(&a, &b, &mut out).expect("vector_add_f32");
    dev.synchronize().expect("synchronize");

    println!("a   = {a:?}");
    println!("b   = {b:?}");
    println!("out = {out:?}");
    assert_eq!(out, [11.0, 22.0, 33.0, 44.0]);
    println!("ok: CUDA vector add roundtrip.");
}
