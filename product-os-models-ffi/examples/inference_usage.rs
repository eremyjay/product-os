//! Host-only smoke example for `InferenceSession` (ONNX path).
//!
//! ```bash
//! cd product-os-models-ffi
//! cargo run --example inference_usage --features ffi,inference_onnx
//! ```
//!
//! Optional: set `MODEL_OS_FFI_ONNX` to a real `.onnx` file to attempt `create_inference_session`
//! (ORT must be available for your platform).

use product_os_models_ffi::config::InferenceConfig;
use product_os_models_ffi::inference::{create_inference_session, InferenceInputJson};

fn main() {
    let v = InferenceInputJson {
        tabular: Some(vec![1.0f32, 2.0f32]),
        tensors: None,
    };
    println!("serde: {}", serde_json::to_string(&v).expect("serde"));

    let cfg = InferenceConfig {
        model_path: "/nonexistent/model.onnx".into(),
        backend: Some("onnx_runtime".into()),
        format: None,
    };
    match create_inference_session(cfg) {
        Ok(_) => eprintln!("unexpected: session created for missing path"),
        Err(e) => println!("expected load error: {e}"),
    }

    if let Ok(path) = std::env::var("MODEL_OS_FFI_ONNX") {
        let cfg = InferenceConfig {
            model_path: path,
            backend: Some("onnx_runtime".into()),
            format: None,
        };
        match create_inference_session(cfg) {
            Ok(_session) => println!("MODEL_OS_FFI_ONNX: session created OK"),
            Err(e) => println!("MODEL_OS_FFI_ONNX: load failed: {e}"),
        }
    } else {
        println!("(Set MODEL_OS_FFI_ONNX to try loading a real .onnx file.)");
    }
}
