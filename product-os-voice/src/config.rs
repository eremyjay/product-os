//! Engine configuration for backends that require credentials or paths.
//!
//! Use when creating engines via [crate::backends::create_engine] with the optional config parameter.
//! For production, prefer environment variables or secret managers over hardcoding credentials.
//!
//! # Environment variables (library-handled setup)
//!
//! The library uses these when you pass `config: None` or partial config; no shell scripts required.
//!
//! - **PRODUCT_OS_VOICE_DATA** — Directory for downloaded voice data (Piper and Piper embedded). Default: `<current_dir>/.piper-voices`.
//! - **PIPER_MODEL** — Path to Piper `.onnx` model (subprocess backend). If set, binary can be derived as `<model_parent>/bin/piper/piper`.
//! - **PIPER_BIN** — Path to Piper CLI binary (subprocess backend). Overrides derived path.
//! - **PIPER_EMBEDDED_CONFIG** — Path to Piper embedded config JSON (`.onnx.json`). If set and file exists, used instead of auto-download.
//! - **KOKORO_MODEL_ROOT** — Directory with Kokoro ONNX and voice `.bin` files (embedded backend when `model_path` is omitted).
//! - **SHERPA_MODEL_ROOT** — Directory with Sherpa VITS `model.onnx` + `tokens.txt` when `model_path` is omitted for `sherpa_embedded`.
//! - **EDGE_TTS_CMD** — Path to `edge-tts` executable or Python interpreter (Edge TTS backend). If set, used instead of auto-detecting `edge-tts` or `python3 -m edge_tts`.

use std::path::PathBuf;

/// Returns the directory for voice data (downloaded models, Piper binary, etc.).
///
/// Uses `PRODUCT_OS_VOICE_DATA` if set, otherwise `<current_dir>/.piper-voices`.
/// Used by both Piper (subprocess) and Piper embedded setup.
pub fn voice_data_dir() -> PathBuf {
    std::env::var_os("PRODUCT_OS_VOICE_DATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            std::env::current_dir()
                .unwrap_or_else(|_| PathBuf::from("."))
                .join(".piper-voices")
        })
}

/// Configuration for a specific backend (used with [crate::backends::create_engine]).
#[derive(Clone, Debug)]
pub enum EngineConfig {
    /// A host-provided local TTS runner implementing Product OS's file-based runner protocol.
    ///
    /// The runner receives `--model-id`, `--model-path`, `--input`, and `--output`; it must
    /// write a 16-bit WAV file to `--output`. This keeps model-family-specific Python/C++/ONNX
    /// launch details outside the cross-platform voice API.
    ProcessTts {
        /// Executable path for the local runner.
        command_path: PathBuf,
        /// Stable model identity, e.g. `qwen3-tts-0.6b`.
        model_id: String,
        /// Downloaded model directory or file.
        model_path: PathBuf,
    },
    /// Piper: optional binary path and path to the .onnx model file.
    Piper {
        /// Path to the piper binary (default: "piper" on PATH).
        binary_path: Option<PathBuf>,
        /// Path to the ONNX model file (required for synthesis).
        model_path: Option<PathBuf>,
    },
    /// Piper embedded: in-process ONNX via piper-rs. Path to the Piper config JSON (e.g. *.onnx.json);
    /// the .onnx file must be in the same directory with matching stem.
    PiperEmbedded {
        /// Path to the Piper model config JSON (required for synthesis).
        config_path: Option<PathBuf>,
    },
    /// Kokoro embedded: directory with `kokoro.onnx` or `model.onnx` and `voices/<id>.bin` (or `voice.bin`).
    KokoroEmbedded {
        /// Path to the Kokoro model asset directory.
        model_path: Option<PathBuf>,
        /// Optional default voice id (e.g. `af_sarah`).
        voice_id: Option<String>,
        /// Optional language tag for phonemization (e.g. `en-US`).
        language: Option<String>,
    },
    /// Sherpa-ONNX offline VITS: directory with `model.onnx` (or `vits-ljs.onnx`) and `tokens.txt`.
    SherpaEmbedded {
        /// Path to the Sherpa model asset directory.
        model_path: Option<PathBuf>,
        /// Optional default speaker id (`sid`, integer string).
        voice_id: Option<String>,
        /// Optional language tag for [VoiceInfo] (e.g. `en-US`).
        language: Option<String>,
    },
    /// Qwen3-TTS via a statically linked native C runtime. `model_path` is a downloaded
    /// CustomVoice model directory; `voice_id` is a built-in speaker such as `ryan`.
    QwenEmbedded {
        /// Path to the completed local Qwen CustomVoice model directory.
        model_path: Option<PathBuf>,
        /// Optional built-in Qwen speaker id, such as `ryan`.
        voice_id: Option<String>,
        /// Optional Qwen language name, such as `English` or `French`.
        language: Option<String>,
    },
    /// VibeVoice Realtime via a statically linked C++/ggml runtime. `model_path` is a
    /// directory containing `model.gguf`, `tokenizer.gguf`, and `voice.gguf`.
    VibeVoiceEmbedded {
        /// Path to the completed local VibeVoice Realtime bundle directory.
        model_path: Option<PathBuf>,
        /// Optional voice label used in [crate::engine::VoiceInfo].
        voice_id: Option<String>,
        /// Optional language tag used in [crate::engine::VoiceInfo].
        language: Option<String>,
    },
    /// CosyVoice3 through the static GGML core. `model_path` contains the
    /// converted `model.gguf` and a bundled `prompt_speech.gguf` voice asset.
    CosyVoiceEmbedded {
        /// Path to the completed local CosyVoice GGUF bundle directory.
        model_path: Option<PathBuf>,
        /// Optional display voice identifier.
        voice_id: Option<String>,
        /// Optional BCP-47 language tag.
        language: Option<String>,
    },
    /// Chatterbox Multilingual through a static C++/ONNX runtime. `model_path` is a
    /// completed local Chatterbox bundle; the runtime cannot download models or run commands.
    ChatterboxEmbedded {
        /// Path to the completed local Chatterbox Multilingual bundle directory.
        model_path: Option<PathBuf>,
        /// Optional display voice id; Chatterbox's bundled default conditioning is used.
        voice_id: Option<String>,
        /// Optional BCP-47 language tag such as `en` or `fr`.
        language: Option<String>,
    },
    /// eSpeak NG: optional binary path.
    Espeak {
        /// Path to the espeak-ng binary (default: "espeak-ng" on PATH).
        binary_path: Option<PathBuf>,
    },
    /// AWS Polly: region and optional explicit credentials.
    /// If access_key_id/secret_access_key are None, the default credential chain is used
    /// (e.g. AWS_ACCESS_KEY_ID, AWS_SECRET_ACCESS_KEY, or ~/.aws/credentials).
    AwsPolly {
        /// AWS region (e.g. "us-east-1"). Defaults to AWS_REGION or AWS_DEFAULT_REGION env if not set.
        region: Option<String>,
        /// Optional explicit access key (prefer env AWS_ACCESS_KEY_ID in production).
        access_key_id: Option<String>,
        /// Optional explicit secret key (prefer env AWS_SECRET_ACCESS_KEY in production).
        secret_access_key: Option<String>,
    },
    /// Edge TTS (Microsoft, free; no API key). Requires `edge-tts` CLI on PATH or `python3 -m edge_tts`.
    EdgeTts {
        /// Path to `edge-tts` executable or Python interpreter (default: try "edge-tts", then "python3" with -m edge_tts).
        command_path: Option<PathBuf>,
    },
    /// TTS via product-os-models (safetensors/Candle). Path to directory containing model weights (e.g. after app download on iOS/Android).
    ModelsTts {
        /// Optional backend hint: `xtts`, `kokoro`, `sherpa`, `rhvoice`.
        backend_hint: Option<String>,
        /// Path to the downloaded model directory (model.safetensors or index + config.json). Required for synthesis.
        model_path: Option<PathBuf>,
        /// Optional Hugging Face repository identifier (backend-specific usage).
        hf_repo: Option<String>,
        /// Optional default voice identifier.
        voice_id: Option<String>,
        /// Optional speaker reference wav path for voice cloning capable backends.
        speaker_ref_path: Option<PathBuf>,
        /// Optional default language tag (e.g. `en-US`).
        language: Option<String>,
    },
}
