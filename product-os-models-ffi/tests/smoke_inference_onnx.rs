//! Host smoke tests for ONNX inference path (requires `ffi` + `inference_onnx`).

use product_os_models_ffi::config::InferenceConfig;
use product_os_models_ffi::inference::{create_inference_session, InferenceInputJson};

#[test]
fn rejects_missing_model_path() {
    let cfg = InferenceConfig {
        model_path: "/this/path/does/not/exist/model.onnx".into(),
        backend: Some("onnx_runtime".into()),
        format: None,
    };
    let err = match create_inference_session(cfg) {
        Err(e) => e,
        Ok(_) => panic!("expected error for missing model path"),
    };
    let msg = err.to_string();
    assert!(
        msg.contains("not found"),
        "expected path error, got: {msg}"
    );
}

#[test]
fn onnx_input_json_serde_roundtrip() {
    let v = InferenceInputJson {
        tabular: Some(vec![1.0f32, 2.0f32, 3.0f32]),
        tensors: None,
    };
    let s = serde_json::to_string(&v).expect("serialize");
    let back: InferenceInputJson = serde_json::from_str(&s).expect("deserialize");
    assert_eq!(back.tabular, Some(vec![1.0, 2.0, 3.0]));
    assert!(back.tensors.is_none());
}
