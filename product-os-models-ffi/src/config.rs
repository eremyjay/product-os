//! FFI-safe config structs for session creation.

/// Config for creating a TTS session (path-based product-os-models TTS).
#[derive(Clone, Debug, Default)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
pub struct TtsConfig {
    /// Path to the directory containing model weights and config (e.g. model.safetensors, config.json).
    pub model_path: String,
    /// Optional backend hint: `xtts`, `kokoro`, `sherpa`, `rhvoice`.
    pub backend_hint: Option<String>,
    /// Optional Hugging Face repository id.
    pub hf_repo: Option<String>,
    /// Optional default voice id.
    pub voice_id: Option<String>,
    /// Optional speaker reference WAV path (for cloning-capable backends).
    pub speaker_ref_path: Option<String>,
    /// Optional language tag.
    pub language: Option<String>,
}

/// Configuration for a local Parakeet speech-recognition session.
#[derive(Clone, Debug, Default)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
pub struct SpeechRecognitionConfig {
    /// Path to the packaged Parakeet model directory.
    pub model_path: String,
    /// Path to an approved local runner executable. It receives `--model <path>` and an audio path.
    pub runner_path: String,
    /// Optional default BCP-47 language hint.
    pub language: Option<String>,
}

/// Speech recognition output safe to cross an FFI boundary.
#[derive(Clone, Debug)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
pub struct SpeechTranscript {
    /// Recognized, editable text.
    pub text: String,
    /// Stable model identity used to produce the text.
    pub model_id: String,
}

/// Config for creating an LLM session (GGUF or safetensors via product-os-models).
#[derive(Clone, Debug, Default)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
pub struct LlmConfig {
    /// Path to the model directory (contains model file and optionally tokenizer.json).
    pub model_path: String,
    /// Format hint: `gguf` or `safetensors`. Auto-detected from path if not set.
    pub format: Option<String>,
    /// Optional path to tokenizer.json; defaults to model_path/tokenizer.json.
    pub tokenizer_path: Option<String>,
    /// Max tokens to generate (optional; backend default if not set).
    pub max_tokens: Option<u32>,
    /// Temperature for sampling (optional).
    pub temperature: Option<f32>,
    /// Repeat penalty (optional).
    pub repeat_penalty: Option<f32>,
    /// Repeat last N tokens for penalty (optional).
    pub repeat_last_n: Option<u32>,
    /// Optional EOS token id when the tokenizer does not contain the model's EOS string (e.g. TinyLlama: 2).
    pub eos_token_id: Option<u32>,
}

/// Generation parameters override for a single generate() call.
#[derive(Clone, Debug, Default)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
pub struct LlmParams {
    /// Max tokens to generate.
    pub max_tokens: Option<u32>,
    /// Temperature for sampling.
    pub temperature: Option<f32>,
    /// Repeat penalty.
    pub repeat_penalty: Option<f32>,
    /// Repeat last N tokens.
    pub repeat_last_n: Option<u32>,
}

/// Config for creating an ONNX decoder LLM session (directory with `model_fp16.onnx` (+ optional
/// `model_fp16.onnx_data`), `model_int8.onnx`, `model_q4.onnx`, or `model.onnx`, plus `tokenizer.json`).
#[cfg(feature = "onnx_llm")]
#[derive(Clone, Debug, Default)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
pub struct OnnxLlmConfig {
    /// Directory containing the ONNX file, external weights (same folder; names must match protobuf `location`), and `tokenizer.json`.
    pub model_path: String,
    /// Optional path to `tokenizer.json` (defaults to `model_path/tokenizer.json`).
    pub tokenizer_path: Option<String>,
    /// Default max new tokens per request (optional).
    pub max_tokens: Option<u32>,
    /// Default sampling temperature (optional).
    pub temperature: Option<f32>,
    /// EOS token id if not inferable from the tokenizer (optional).
    pub eos_token_id: Option<u32>,
}

/// Config for creating an inference session.
#[derive(Clone, Debug, Default)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
pub struct InferenceConfig {
    /// Path to the model artifact: `.onnx` for `onnx_runtime`, `.mlmodel` / `.mlpackage` /
    /// `.mlmodelc` for `coreml`, `.tflite` for `tflite`, or JSON artifact for classical/Burn.
    pub model_path: String,
    /// Inference backend: `onnx_runtime` (default), `coreml`, `tflite`, `classical_json`, `burn_json`.
    /// Shorthand: `onnx`, `classical`, `burn`, `dl`.
    pub backend: Option<String>,
    /// Deprecated: use `backend`. `onnx` is treated like `onnx_runtime` when `backend` is unset.
    pub format: Option<String>,
}

/// Voice info for FFI (id, name, language).
#[derive(Clone, Debug)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
pub struct VoiceInfo {
    /// Backend-specific voice id.
    pub id: String,
    /// Human-readable name.
    pub name: String,
    /// Language code.
    pub language: String,
}
