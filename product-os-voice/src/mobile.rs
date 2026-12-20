//! FFI-friendly facade for mobile (iOS/Android) and binding generation.
//!
//! Exposes a minimal API: create session by name + optional config, synthesize text to bytes,
//! list voices. The engine is held inside [VoiceSession] and never exposed across FFI.

use crate::backends;
use crate::config::EngineConfig;
use crate::engine::{VoiceEngine, VoiceInfo, VoiceOptions};
use std::sync::Arc;

/// Error from the mobile facade (string message for FFI).
#[derive(Debug, thiserror::Error)]
#[cfg_attr(feature = "ffi", derive(uniffi::Error))]
pub enum MobileError {
    /// Operation failed (backend or invalid input).
    #[error("{reason}")]
    Failed {
        /// Human-readable error message for the caller or FFI.
        reason: String,
    },
}

/// Simple config for the mobile facade (strings only, no nested types).
///
/// **Credentials (Polly):** Prefer environment variables or platform keychain over passing
/// `access_key_id` / `secret_access_key` here. Values in this struct are not zeroed on drop and
/// may remain in process memory; avoid logging or including config in error messages.
#[derive(Clone, Debug, Default)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
pub struct MobileConfig {
    /// AWS region (for Polly), e.g. `"us-east-1"`.
    pub region: Option<String>,
    /// AWS access key (for Polly). Prefer env or keychain in production.
    pub access_key_id: Option<String>,
    /// AWS secret key (for Polly). Prefer env or keychain in production.
    pub secret_access_key: Option<String>,
    /// Path to Piper ONNX model (for Piper backend).
    pub model_path: Option<String>,
    /// Optional backend hint for models_tts (`xtts`, `kokoro`, `sherpa`, `rhvoice`).
    pub backend_hint: Option<String>,
    /// Optional Hugging Face repository id for models_tts.
    pub hf_repo: Option<String>,
    /// Optional default voice id.
    pub voice_id: Option<String>,
    /// Optional speaker reference wav path.
    pub speaker_ref_path: Option<String>,
    /// Optional language tag.
    pub language: Option<String>,
}

/// Voice info for FFI (mirrors [VoiceInfo] with owned strings).
#[derive(Clone, Debug)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
pub struct MobileVoiceInfo {
    /// Backend-specific voice id.
    pub id: String,
    /// Human-readable name.
    pub name: String,
    /// Language code.
    pub language: String,
}

impl From<VoiceInfo> for MobileVoiceInfo {
    fn from(v: VoiceInfo) -> Self {
        Self {
            id: v.id,
            name: v.name,
            language: v.language,
        }
    }
}

/// Maximum allowed character count for a single synthesize call (DoS mitigation).
pub const MAX_SYNTHESIZE_TEXT_LEN: usize = 500_000;

/// Opaque session holding a voice engine. Safe to use from FFI.
#[cfg_attr(feature = "ffi", derive(uniffi::Object))]
pub struct VoiceSession {
    engine: Arc<dyn VoiceEngine>,
}

#[cfg_attr(feature = "ffi", uniffi::export)]
impl VoiceSession {
    /// Synthesize speech from text. Returns WAV bytes by default.
    /// Text length is limited to [MAX_SYNTHESIZE_TEXT_LEN] characters to avoid excessive memory and CPU use.
    pub fn synthesize(&self, text: String) -> Result<Vec<u8>, MobileError> {
        if text.len() > MAX_SYNTHESIZE_TEXT_LEN {
            return Err(MobileError::Failed {
                reason: format!(
                    "text length {} exceeds maximum {}",
                    text.len(),
                    MAX_SYNTHESIZE_TEXT_LEN
                ),
            });
        }
        let options = VoiceOptions::default();
        self.engine
            .synthesize(&text, &options)
            .map_err(|e| MobileError::Failed {
                reason: e.to_string(),
            })
    }

    /// List available voices for this engine.
    pub fn list_voices(&self) -> Result<Vec<MobileVoiceInfo>, MobileError> {
        self.engine
            .list_voices()
            .map_err(|e| MobileError::Failed {
                reason: e.to_string(),
            })
            .map(|v| v.into_iter().map(MobileVoiceInfo::from).collect())
    }
}

fn config_to_engine_config(name: &str, config: Option<&MobileConfig>) -> Option<EngineConfig> {
    let c = config?;
    match name {
        "piper" => Some(EngineConfig::Piper {
            binary_path: None,
            model_path: c.model_path.as_ref().map(|s| std::path::PathBuf::from(s)),
        }),
        "piper_embedded" => Some(EngineConfig::PiperEmbedded {
            config_path: c.model_path.as_ref().map(|s| std::path::PathBuf::from(s)),
        }),
        "espeak" => Some(EngineConfig::Espeak { binary_path: None }),
        "edge_tts" => Some(EngineConfig::EdgeTts { command_path: None }),
        "polly" => Some(EngineConfig::AwsPolly {
            region: c.region.clone(),
            access_key_id: c.access_key_id.clone(),
            secret_access_key: c.secret_access_key.clone(),
        }),
        #[cfg(feature = "models_tts")]
        "models_tts" | "model_tts" | "tts" => Some(EngineConfig::ModelsTts {
            backend_hint: c.backend_hint.clone(),
            model_path: c.model_path.as_ref().map(|s| std::path::PathBuf::from(s)),
            hf_repo: c.hf_repo.clone(),
            voice_id: c.voice_id.clone(),
            speaker_ref_path: c
                .speaker_ref_path
                .as_ref()
                .map(|s| std::path::PathBuf::from(s)),
            language: c.language.clone(),
        }),
        #[cfg(feature = "kokoro_embedded")]
        "kokoro_embedded" => Some(EngineConfig::KokoroEmbedded {
            model_path: c.model_path.as_ref().map(|s| std::path::PathBuf::from(s)),
            voice_id: c.voice_id.clone(),
            language: c.language.clone(),
        }),
        #[cfg(feature = "sherpa_embedded")]
        "sherpa_embedded" => Some(EngineConfig::SherpaEmbedded {
            model_path: c.model_path.as_ref().map(|s| std::path::PathBuf::from(s)),
            voice_id: c.voice_id.clone(),
            language: c.language.clone(),
        }),
        #[cfg(feature = "qwen_embedded")]
        "qwen_embedded" => Some(EngineConfig::QwenEmbedded {
            model_path: c.model_path.as_ref().map(std::path::PathBuf::from),
            voice_id: c.voice_id.clone(),
            language: c.language.clone(),
        }),
        #[cfg(feature = "vibevoice_embedded")]
        "vibevoice_embedded" => Some(EngineConfig::VibeVoiceEmbedded {
            model_path: c.model_path.as_ref().map(std::path::PathBuf::from),
            voice_id: c.voice_id.clone(),
            language: c.language.clone(),
        }),
        #[cfg(feature = "cosyvoice_embedded")]
        "cosyvoice_embedded" => Some(EngineConfig::CosyVoiceEmbedded {
            model_path: c.model_path.as_ref().map(std::path::PathBuf::from),
            voice_id: c.voice_id.clone(),
            language: c.language.clone(),
        }),
        #[cfg(feature = "chatterbox_embedded")]
        "chatterbox_embedded" => Some(EngineConfig::ChatterboxEmbedded {
            model_path: c.model_path.as_ref().map(std::path::PathBuf::from),
            voice_id: c.voice_id.clone(),
            language: c.language.clone(),
        }),
        _ => None,
    }
}

/// Set the path to the ONNX Runtime shared library before creating sessions.
///
/// When [ort_dynamic] is enabled (e.g. Android with .so), the host must call this with the
/// absolute path to `libonnxruntime.so` so the ort crate can load it. Call once before the first
/// [create_voice_session]. **The first successful call wins;** a later call with a different path
/// is ignored. On iOS (static link) this is a no-op; ort uses the linked symbols.
#[cfg(all(
    feature = "ffi",
    any(
        feature = "piper_embedded",
        feature = "kokoro_embedded",
        feature = "sherpa_embedded"
    )
))]
#[cfg_attr(feature = "ffi", uniffi::export)]
pub fn set_ort_library_path(path: String) -> Result<(), MobileError> {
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
        return r.as_ref().map(|_| ()).map_err(|msg| MobileError::Failed {
            reason: msg.clone(),
        });
    }
    #[cfg(not(feature = "ort_dynamic"))]
    {
        let _ = path;
        Ok(())
    }
}

// espeak-ng C symbol (linked via piper-rs -> espeak-rs -> espeak-rs-sys); call so data path is set before first use.
#[cfg(all(
    feature = "ffi",
    any(
        feature = "piper_embedded",
        feature = "kokoro_embedded",
        feature = "sherpa_embedded"
    )
))]
extern "C" {
    fn espeak_ng_InitializePath(path: *const std::os::raw::c_char);
}

/// Set the directory that contains `espeak-ng-data` for Piper phonemization (piper_embedded).
///
/// On Android/iOS this is not auto-detected. Call before [create_voice_session] when using
/// piper_embedded so the engine can find espeak-ng data. Pass the parent path (e.g. app files
/// dir) such that `path.join("espeak-ng-data")` exists or will be populated.
/// Sets env vars and calls the espeak-ng C library's InitializePath so the data path is
/// set even if the library never reads the environment (e.g. on iOS).
#[cfg(feature = "ffi")]
#[cfg_attr(feature = "ffi", uniffi::export)]
pub fn set_espeak_data_directory(path: String) -> Result<(), MobileError> {
    if path.trim().is_empty() {
        return Err(MobileError::Failed {
            reason: "path must not be empty".into(),
        });
    }
    let cpath = std::ffi::CString::new(path.as_bytes()).map_err(|_| MobileError::Failed {
        reason: "path must not contain null byte".into(),
    })?;
    std::env::set_var(
        "PIPER_ESPEAKNG_DATA_DIRECTORY",
        cpath.to_string_lossy().as_ref(),
    );
    std::env::set_var(
        "PIPER_ESPEAK_DATA_DIRECTORY",
        cpath.to_string_lossy().as_ref(),
    );
    std::env::set_var("ESPEAK_DATA_PATH", cpath.to_string_lossy().as_ref());
    #[cfg(any(
        feature = "piper_embedded",
        feature = "kokoro_embedded",
        feature = "sherpa_embedded"
    ))]
    {
        use std::os::raw::c_char;
        unsafe { espeak_ng_InitializePath(cpath.as_ptr() as *const c_char) };
    }
    Ok(())
}

/// Create a voice session by engine name and optional config.
///
/// Supported names: `"piper"`, `"piper_embedded"`, `"models_tts"` (aliases: `"model_tts"`, `"tts"`), `"kokoro_embedded"`, `"sherpa_embedded"`, `"qwen_embedded"`, `"chatterbox_embedded"`, `"vibevoice_embedded"`, `"cosyvoice_embedded"`, `"espeak"`, `"edge_tts"`, `"polly"` (when the corresponding feature is enabled).
/// Config fields: Piper uses `model_path`; PiperEmbedded uses `model_path` as path to config JSON (.onnx.json); models_tts uses `model_path` plus optional `backend_hint`, `hf_repo`, `voice_id`, `speaker_ref_path`, `language`; kokoro_embedded uses `model_path` (Kokoro asset directory), optional `voice_id`, `language`; sherpa_embedded uses `model_path` (Sherpa VITS asset directory), optional `voice_id` (speaker id), `language`; qwen_embedded uses `model_path` (Qwen CustomVoice directory), optional `voice_id`, `language`; chatterbox_embedded uses `model_path` (completed local Chatterbox bundle), optional `voice_id`, `language`; vibevoice_embedded uses `model_path` (VibeVoice GGUF bundle), optional `voice_id`, `language`; cosyvoice_embedded uses `model_path` (CosyVoice model plus `prompt_speech.gguf`), optional `voice_id`, `language`; Polly uses `region`, `access_key_id`, `secret_access_key`.
#[cfg_attr(feature = "ffi", uniffi::export)]
pub fn create_voice_session(
    name: String,
    config: Option<MobileConfig>,
) -> Result<VoiceSession, MobileError> {
    let engine_config = config_to_engine_config(&name, config.as_ref());
    let engine =
        backends::create_engine(&name, engine_config).map_err(|e| MobileError::Failed {
            reason: e.to_string(),
        })?;
    Ok(VoiceSession { engine })
}
