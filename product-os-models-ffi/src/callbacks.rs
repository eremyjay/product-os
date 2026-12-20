//! Shared streaming callback for LLM backends (GGUF/Candle and ONNX).

/// Called from native during generation with accumulated output text (for UI streaming).
#[cfg_attr(feature = "ffi", uniffi::export(callback_interface))]
pub trait LlmStreamCallback: Send + Sync {
    /// Full generated text so far (not a delta).
    fn on_chunk(&self, text: String);
}
