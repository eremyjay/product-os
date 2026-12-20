//! Voice engine backends (local and cloud).

use crate::config::EngineConfig;
use crate::engine::VoiceEngine;
use crate::error::VoiceError;
use std::sync::Arc;

#[cfg(feature = "process_tts")]
pub mod process_tts;

#[cfg(feature = "piper")]
pub mod piper;
#[cfg(feature = "piper")]
mod piper_setup;

/// Resolve Piper config from explicit config, environment (PIPER_MODEL, PIPER_BIN), or by running setup (download + install).
#[cfg(feature = "piper")]
fn resolve_piper_config(config: Option<EngineConfig>) -> Result<Option<EngineConfig>, VoiceError> {
    use std::path::PathBuf;

    let (mut binary_path, mut model_path) = match config {
        Some(EngineConfig::Piper {
            binary_path: b,
            model_path: m,
        }) => (b, m),
        _ => (None, None),
    };

    if model_path.is_none() {
        if let Ok(m) = std::env::var("PIPER_MODEL") {
            let p = PathBuf::from(&m);
            if p.exists() {
                model_path = Some(p);
            }
        }
    }
    if binary_path.is_none() {
        if let Ok(b) = std::env::var("PIPER_BIN") {
            let p = PathBuf::from(&b);
            if p.exists() {
                binary_path = Some(p);
            }
        }
    }
    if binary_path.is_none() {
        if let Some(ref model) = model_path {
            let derived = model.parent().map(|d| d.join("bin/piper/piper"));
            if let Some(ref p) = derived.filter(|p| p.is_file()) {
                binary_path = Some(p.clone());
            }
        }
    }

    if model_path.is_none() {
        let (model, binary) = piper_setup::ensure_piper_ready(None)?;
        model_path = Some(model);
        binary_path = Some(binary);
    }

    Ok(model_path.map(|model_path| EngineConfig::Piper {
        binary_path,
        model_path: Some(model_path),
    }))
}

#[cfg(feature = "piper_embedded")]
pub mod piper_embedded;
#[cfg(feature = "piper_embedded")]
mod piper_embedded_setup;

#[cfg(feature = "kokoro_embedded")]
pub mod kokoro_embedded;

#[cfg(feature = "sherpa_embedded")]
pub mod sherpa_embedded;
#[cfg(feature = "sherpa_embedded")]
mod sherpa_onnx_ffi;

#[cfg(feature = "qwen_embedded")]
pub mod qwen_embedded;
#[cfg(feature = "vibevoice_embedded")]
pub mod vibevoice_embedded;
#[cfg(feature = "cosyvoice_embedded")]
pub mod cosyvoice_embedded;
#[cfg(feature = "chatterbox_embedded")]
pub mod chatterbox_embedded;

#[cfg(feature = "models_tts")]
pub mod models_tts;

#[cfg(feature = "espeak")]
pub mod espeak;

#[cfg(feature = "edge_tts")]
pub mod edge_tts;

#[cfg(feature = "aws_polly")]
pub mod aws_polly;

#[cfg(feature = "piper")]
pub use piper::PiperEngine;

#[cfg(feature = "piper_embedded")]
pub use piper_embedded::PiperEmbeddedEngine;

#[cfg(feature = "kokoro_embedded")]
pub use kokoro_embedded::KokoroEmbeddedEngine;

#[cfg(feature = "sherpa_embedded")]
pub use sherpa_embedded::SherpaEmbeddedEngine;

#[cfg(feature = "qwen_embedded")]
pub use qwen_embedded::QwenEmbeddedEngine;
#[cfg(feature = "vibevoice_embedded")]
pub use vibevoice_embedded::VibeVoiceEmbeddedEngine;
#[cfg(feature = "cosyvoice_embedded")]
pub use cosyvoice_embedded::CosyVoiceEmbeddedEngine;
#[cfg(feature = "chatterbox_embedded")]
pub use chatterbox_embedded::ChatterboxEmbeddedEngine;

#[cfg(feature = "models_tts")]
pub use models_tts::ModelsTtsEngine;

#[cfg(feature = "espeak")]
pub use espeak::EspeakEngine;

#[cfg(feature = "aws_polly")]
pub use aws_polly::{PollyConfig, PollyEngine};

#[cfg(feature = "edge_tts")]
pub use edge_tts::EdgeTtsEngine;

#[cfg(feature = "process_tts")]
pub use process_tts::ProcessTtsEngine;

/// Create a voice engine by name, with optional backend-specific config.
///
/// Supported names (when the corresponding feature is enabled):
/// - `"piper"` — Piper TTS (optional config: binary path, model path).
/// - `"piper_embedded"` — Piper TTS in-process (config: config_path to .onnx.json).
/// - `"models_tts"` / `"model_tts"` / `"tts"` — Generic local TTS dispatcher via product-os-models
///   (config: `backend_hint`, `model_path`, optional `hf_repo`, `voice_id`, `speaker_ref_path`, `language`).
/// - `"kokoro_embedded"` — Kokoro ONNX in-process (`model_path` = asset directory, optional `voice_id`, `language`).
/// - `"sherpa_embedded"` — Sherpa-ONNX offline VITS (`model_path` = asset directory with `model.onnx` + `tokens.txt`).
/// - `"qwen_embedded"` — Qwen3-TTS CustomVoice in-process (`model_path` = downloaded model directory, optional `voice_id`, `language`).
/// - `"vibevoice_embedded"` — VibeVoice Realtime in-process (`model_path` = bundle directory with model/tokenizer/voice GGUF files).
/// - `"cosyvoice_embedded"` — CosyVoice3 in-process (`model_path` = bundle directory with model.gguf and prompt_speech.gguf).
/// - `"chatterbox_embedded"` — Chatterbox Multilingual in-process (`model_path` = completed local model bundle).
/// - `"espeak"` — eSpeak NG (optional config: binary path).
/// - `"edge_tts"` — Edge TTS (optional config: command path; or set EDGE_TTS_CMD).
/// - `"polly"` — AWS Polly (config required for region/credentials, or use env vars).
/// - `"process_tts"` — any host-packaged local model runner following the file-based protocol (desktop feature only).
///
/// For local backends, config can be `None` to use defaults. For cloud backends (e.g. Polly),
/// pass config or set environment variables (e.g. `AWS_REGION`, `AWS_ACCESS_KEY_ID`).
pub fn create_engine(
    name: &str,
    config: Option<EngineConfig>,
) -> Result<Arc<dyn VoiceEngine>, VoiceError> {
    match name {
        #[cfg(feature = "process_tts")]
        "process_tts" => {
            let Some(EngineConfig::ProcessTts { command_path, model_id, model_path }) = config else {
                return Err(VoiceError::InvalidOption("process_tts requires command_path, model_id, and model_path".into()));
            };
            Ok(Arc::new(ProcessTtsEngine::new(command_path, model_id, model_path)))
        }
        #[cfg(feature = "piper")]
        "piper" => {
            let resolved = resolve_piper_config(config)?;
            let mut engine = PiperEngine::new();
            if let Some(EngineConfig::Piper {
                binary_path,
                model_path,
            }) = resolved
            {
                if let Some(p) = binary_path {
                    engine = engine.with_binary(p);
                }
                if let Some(p) = model_path {
                    engine = engine.with_model(p);
                }
            }
            Ok(Arc::new(engine))
        }
        #[cfg(feature = "piper_embedded")]
        "piper_embedded" => {
            // espeak-ng data dir: only auto-detect on desktop (mobile apps set it if needed)
            #[cfg(not(any(target_os = "ios", target_os = "android")))]
            if std::env::var("PIPER_ESPEAKNG_DATA_DIRECTORY").is_err() {
                for dir in ["/opt/homebrew/share", "/usr/local/share"] {
                    let data = std::path::Path::new(dir).join("espeak-ng-data");
                    if data.is_dir() {
                        std::env::set_var("PIPER_ESPEAKNG_DATA_DIRECTORY", dir);
                        break;
                    }
                }
            }
            let config_path = match config {
                Some(EngineConfig::PiperEmbedded {
                    config_path: Some(p),
                }) if p.exists() => p,
                _ => {
                    if let Ok(p) =
                        std::env::var("PIPER_EMBEDDED_CONFIG").map(std::path::PathBuf::from)
                    {
                        if p.exists() {
                            p
                        } else {
                            #[cfg(any(target_os = "ios", target_os = "android"))]
                            return Err(VoiceError::InvalidOption(
                                "piper_embedded on iOS/Android requires config_path (path to .onnx.json). \
                                 Pass model_path in MobileConfig.".into()
                            ));
                            #[cfg(not(any(target_os = "ios", target_os = "android")))]
                            piper_embedded_setup::ensure_piper_embedded_ready(None)?
                        }
                    } else {
                        #[cfg(any(target_os = "ios", target_os = "android"))]
                        return Err(VoiceError::InvalidOption(
                            "piper_embedded on iOS/Android requires config_path (path to .onnx.json). \
                             Pass model_path in MobileConfig.".into()
                        ));
                        #[cfg(not(any(target_os = "ios", target_os = "android")))]
                        piper_embedded_setup::ensure_piper_embedded_ready(None)?
                    }
                }
            };
            let engine = PiperEmbeddedEngine::new().with_config_path(config_path);
            Ok(Arc::new(engine))
        }
        #[cfg(feature = "espeak")]
        "espeak" => {
            let mut engine = EspeakEngine::new();
            if let Some(EngineConfig::Espeak {
                binary_path: Some(p),
            }) = config
            {
                engine = engine.with_binary(p);
            }
            Ok(Arc::new(engine))
        }
        #[cfg(feature = "aws_polly")]
        "polly" => {
            let polly_config = match config {
                Some(EngineConfig::AwsPolly {
                    region,
                    access_key_id,
                    secret_access_key,
                }) => PollyConfig {
                    region,
                    access_key_id,
                    secret_access_key,
                },
                _ => PollyConfig::default(),
            };
            Ok(Arc::new(PollyEngine::with_config(polly_config)))
        }
        #[cfg(feature = "edge_tts")]
        "edge_tts" => {
            let (command_path, use_python_module) =
                edge_tts::resolve_edge_tts_command(config.as_ref())?;
            Ok(Arc::new(EdgeTtsEngine::new(
                command_path,
                use_python_module,
            )))
        }
        #[cfg(feature = "models_tts")]
        "models_tts" | "model_tts" | "tts" => {
            let engine = match config {
                Some(EngineConfig::ModelsTts {
                    backend_hint,
                    model_path,
                    hf_repo,
                    voice_id,
                    speaker_ref_path,
                    language,
                }) => ModelsTtsEngine::new()
                    .with_backend_hint(backend_hint)
                    .with_model_path_opt(model_path)
                    .with_hf_repo(hf_repo)
                    .with_voice_id(voice_id)
                    .with_speaker_ref_path(speaker_ref_path)
                    .with_language(language),
                _ => ModelsTtsEngine::new(),
            };
            Ok(Arc::new(engine))
        }
        #[cfg(feature = "sherpa_embedded")]
        "sherpa_embedded" => {
            let (model_path, voice_id, language) = match config {
                Some(EngineConfig::SherpaEmbedded {
                    model_path,
                    voice_id,
                    language,
                }) => (model_path, voice_id, language),
                #[cfg(feature = "models_tts")]
                Some(EngineConfig::ModelsTts {
                    model_path,
                    voice_id,
                    language,
                    ..
                }) => (model_path, voice_id, language),
                _ => (None, None, None),
            };
            let model_dir = model_path.or_else(|| {
                std::env::var("SHERPA_MODEL_ROOT")
                    .ok()
                    .map(std::path::PathBuf::from)
                    .filter(|p| p.is_dir())
            });
            let Some(model_dir) = model_dir else {
                return Err(VoiceError::InvalidOption(
                    "sherpa_embedded requires model_path (directory with model.onnx and tokens.txt) \
                     or SHERPA_MODEL_ROOT. On mobile, pass model_path in MobileConfig."
                        .into(),
                ));
            };
            let engine = sherpa_embedded::SherpaEmbeddedEngine::new()
                .with_model_dir(model_dir)
                .with_voice_id(voice_id)
                .with_language(language);
            Ok(Arc::new(engine))
        }
        #[cfg(feature = "kokoro_embedded")]
        "kokoro_embedded" => {
            let (model_path, voice_id, language) = match config {
                Some(EngineConfig::KokoroEmbedded {
                    model_path,
                    voice_id,
                    language,
                }) => (model_path, voice_id, language),
                #[cfg(feature = "models_tts")]
                Some(EngineConfig::ModelsTts {
                    model_path,
                    voice_id,
                    language,
                    ..
                }) => (model_path, voice_id, language),
                _ => (None, None, None),
            };
            let model_dir = model_path.or_else(|| {
                std::env::var("KOKORO_MODEL_ROOT")
                    .ok()
                    .map(std::path::PathBuf::from)
                    .filter(|p| p.is_dir())
            });
            let Some(model_dir) = model_dir else {
                return Err(VoiceError::InvalidOption(
                    "kokoro_embedded requires model_path (directory with kokoro.onnx and voices/) \
                     or KOKORO_MODEL_ROOT. On mobile, pass model_path in MobileConfig."
                        .into(),
                ));
            };
            let engine = kokoro_embedded::KokoroEmbeddedEngine::new()
                .with_model_dir(model_dir)
                .with_voice_id(voice_id)
                .with_language(language);
            Ok(Arc::new(engine))
        }
        #[cfg(feature = "qwen_embedded")]
        "qwen_embedded" => {
            let (model_path, voice_id, language) = match config {
                Some(EngineConfig::QwenEmbedded { model_path, voice_id, language }) => (model_path, voice_id, language),
                _ => (None, None, None),
            };
            let model_dir = model_path.ok_or_else(|| VoiceError::InvalidOption(
                "qwen_embedded requires model_path (the downloaded Qwen3-TTS CustomVoice directory).".into(),
            ))?;
            Ok(Arc::new(qwen_embedded::QwenEmbeddedEngine::new()
                .with_model_dir(model_dir)
                .with_voice_id(voice_id)
                .with_language(language)))
        }
        #[cfg(feature = "vibevoice_embedded")]
        "vibevoice_embedded" => {
            let (model_path, voice_id, language) = match config {
                Some(EngineConfig::VibeVoiceEmbedded { model_path, voice_id, language }) => (model_path, voice_id, language),
                _ => (None, None, None),
            };
            let model_dir = model_path.ok_or_else(|| VoiceError::InvalidOption(
                "vibevoice_embedded requires model_path (the downloaded VibeVoice bundle directory).".into(),
            ))?;
            Ok(Arc::new(vibevoice_embedded::VibeVoiceEmbeddedEngine::new()
                .with_model_dir(model_dir)
                .with_voice_id(voice_id)
                .with_language(language)))
        }
        #[cfg(feature = "cosyvoice_embedded")]
        "cosyvoice_embedded" => {
            let (model_path, voice_id, language) = match config {
                Some(EngineConfig::CosyVoiceEmbedded { model_path, voice_id, language }) => (model_path, voice_id, language),
                _ => (None, None, None),
            };
            let model_dir = model_path.ok_or_else(|| VoiceError::InvalidOption("cosyvoice_embedded requires model_path (the downloaded CosyVoice bundle directory).".into()))?;
            Ok(Arc::new(cosyvoice_embedded::CosyVoiceEmbeddedEngine::new().with_model_dir(model_dir).with_voice_id(voice_id).with_language(language)))
        }
        #[cfg(feature = "chatterbox_embedded")]
        "chatterbox_embedded" => {
            let (model_path, voice_id, language) = match config {
                Some(EngineConfig::ChatterboxEmbedded { model_path, voice_id, language }) => (model_path, voice_id, language),
                _ => (None, None, None),
            };
            let model_dir = model_path.ok_or_else(|| VoiceError::InvalidOption(
                "chatterbox_embedded requires model_path (the completed local Chatterbox Multilingual bundle).".into(),
            ))?;
            Ok(Arc::new(chatterbox_embedded::ChatterboxEmbeddedEngine::new()
                .with_model_dir(model_dir)
                .with_voice_id(voice_id)
                .with_language(language)))
        }
        _ => {
            let _ = config;
            Err(VoiceError::UnknownEngine(format!(
                "unknown or disabled engine: '{}'. Enable a backend feature (e.g. piper, piper_embedded, models_tts, kokoro_embedded, sherpa_embedded, qwen_embedded, chatterbox_embedded, vibevoice_embedded, cosyvoice_embedded, espeak, edge_tts, aws_polly) and use a supported name.",
                name
            )))
        }
    }
}
