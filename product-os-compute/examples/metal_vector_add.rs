//! `f32` vector add on **Apple Metal** (requires `--features backend_metal`).
//!
//! On macOS with a Metal-capable GPU:
//!
//! ```text
//! cargo run --example metal_vector_add --features backend_metal
//! ```
//!
//! On Linux or Windows this example still builds and exits with a clear message
//! because the public Metal type is an unavailable placeholder there.

use product_os_compute::MetalDevice;
use product_os_compute::runtime::{ComputeDevice, ComputeError, VectorAddF32};

fn main() {
    let dev = match MetalDevice::new_system_default() {
        Ok(d) => d,
        Err(e @ ComputeError::Unsupported(_)) => {
            eprintln!("Metal skipped on this host: {e}");
            eprintln!("Tip: Apple Silicon / macOS + `cargo run --example metal_vector_add --features backend_metal`.");
            return;
        }
        Err(e) => {
            eprintln!("Metal device: {e}");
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
    println!("ok: Metal vector add roundtrip.");
}
