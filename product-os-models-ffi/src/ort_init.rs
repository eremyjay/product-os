//! ONNX Runtime library path setup for Android (dynamic load). No-op on iOS (static link).

use crate::error::ModelsFfiError;

/// Set the path to the ONNX Runtime shared library before creating inference sessions.
///
/// When `ort_dynamic` is enabled (e.g. Android with .so), the host must call this with the
/// absolute path to `libonnxruntime.so` so the ort crate can load it. Call once before the first
/// `create_inference_session`. The first successful call wins; a later call with a different path
/// is ignored. On iOS (static link) this is a no-op; ort uses the linked symbols.
#[cfg(all(feature = "ffi", feature = "inference_onnx"))]
#[cfg_attr(feature = "ffi", uniffi::export)]
pub fn set_ort_library_path(path: String) -> Result<(), ModelsFfiError> {
    #[cfg(feature = "ort_dynamic")]
    {
        use std::sync::OnceLock;
        static ORT_INIT: OnceLock<Result<(), String>> = OnceLock::new();
        let r = ORT_INIT.get_or_init(|| {
            ort::init_from(path)
                .commit()
                .map(|_| ())
                .map_err(|e| e.to_string())
        });
        r.as_ref()
            .map(|_| ())
            .map_err(|msg| ModelsFfiError::Failed {
                message: msg.clone(),
            })
    }
    #[cfg(not(feature = "ort_dynamic"))]
    {
        let _ = path;
        Ok(())
    }
}
