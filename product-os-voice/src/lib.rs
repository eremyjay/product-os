//! Product OS Voice provides a shared Rust API for speech synthesis with host-provided, local,
//! embedded, and cloud backends.
//!
//! The default `process_tts` feature supports a host-provided local runner. Use
//! `--no-default-features` for builds that should not use process execution, including mobile
//! builds. Optional features enable Piper, eSpeak NG, Edge TTS, AWS Polly, Product OS Models
//! backends, embedded runtimes, and the UniFFI facade. Native runtimes, executables, and model
//! weights are supplied by the host application.
//!
//! # Piper example
//!
//! With the `piper` feature enabled, the library can install its Piper executable and default
//! voice on first use:
//!
//! ```no_run
//! use product_os_voice::{create_engine, VoiceEngine, VoiceOptions};
//!
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! let engine = create_engine("piper", None)?;
//! let audio = engine.synthesize("Hello, world!", &VoiceOptions::default())?;
//! std::fs::write("output.wav", audio)?;
//! # Ok(())
//! # }
//! ```
//!
//! ## Feature selection
//!
//! The crate defaults to `process_tts`; use `--no-default-features` and select a backend feature
//! when building a mobile or static runtime.
//!
//! # Options example
//!
//! ```
//! use product_os_voice::{AudioFormat, VoiceOptions};
//!
//! let opts = VoiceOptions {
//!     sample_rate: Some(16000),
//!     format: AudioFormat::Wav,
//!     ..Default::default()
//! };
//! assert_eq!(opts.sample_rate, Some(16000));
//! ```

#![warn(missing_docs)]
#![warn(clippy::unwrap_used)]

#[cfg(feature = "ffi")]
uniffi::setup_scaffolding!();

pub mod backends;
pub mod config;
pub mod engine;
pub mod error;
pub mod platform;

/// Voice-model catalogue and local speech-to-text support. Enable `models_voice` to use it.
#[cfg(feature = "models_voice")]
pub mod transcription {
    pub use product_os_models::speech::{
        ParakeetCommandTranscriber, SpeechTranscriber, TranscriptionError, TranscriptionRequest,
        TranscriptionResult, VoiceModelId, VoiceModelSpec, VoiceModelTask, VoiceModelRuntime, VOICE_MODEL_CATALOG,
        voice_model_spec,
    };
}

#[cfg(feature = "ffi")]
pub mod mobile;

pub use config::EngineConfig;
pub use engine::{AudioFormat, VoiceEngine, VoiceInfo, VoiceOptions};
pub use error::VoiceError;
#[cfg(feature = "process_tts")]
pub use backends::ProcessTtsEngine;
#[cfg(feature = "cosyvoice_embedded")]
pub use backends::CosyVoiceEmbeddedEngine;

/// Re-export voice-model and local speech-to-text contracts when `models_voice` is enabled.
#[cfg(feature = "models_voice")]
pub use transcription::{
    ParakeetCommandTranscriber, SpeechTranscriber, TranscriptionError, TranscriptionRequest,
    TranscriptionResult, VoiceModelId, VoiceModelSpec, VoiceModelTask, VoiceModelRuntime, VOICE_MODEL_CATALOG,
    voice_model_spec,
};

#[cfg(feature = "piper")]
pub use backends::piper::is_piper_available;
#[cfg(feature = "piper")]
pub use backends::PiperEngine;

#[cfg(feature = "piper_embedded")]
pub use backends::piper_embedded::{is_piper_embedded_config_usable, is_piper_embedded_supported};
#[cfg(feature = "piper_embedded")]
pub use backends::PiperEmbeddedEngine;

#[cfg(feature = "kokoro_embedded")]
pub use backends::KokoroEmbeddedEngine;

#[cfg(feature = "sherpa_embedded")]
pub use backends::SherpaEmbeddedEngine;

#[cfg(feature = "espeak")]
pub use backends::espeak::is_espeak_available;
#[cfg(feature = "espeak")]
pub use backends::EspeakEngine;

#[cfg(feature = "aws_polly")]
pub use backends::{PollyConfig, PollyEngine};

#[cfg(feature = "edge_tts")]
pub use backends::edge_tts::is_edge_tts_available;
#[cfg(feature = "edge_tts")]
pub use backends::EdgeTtsEngine;

/// Create a voice engine by name, with optional backend-specific config.
///
/// Supported names depend on enabled features: `"piper"`, `"piper_embedded"`, `"kokoro_embedded"`, `"sherpa_embedded"`, `"models_tts"` (aliases: `"model_tts"`, `"tts"`; generic local dispatcher), `"espeak"`, `"edge_tts"`, `"polly"`.
/// Returns [VoiceError::UnknownEngine] if the name is unknown or the backend is not enabled.
///
/// # Example
///
/// ```no_run
/// # #[allow(clippy::unwrap_used)]
/// # #[cfg(feature = "espeak")]
/// # {
/// use product_os_voice::{create_engine, VoiceEngine, VoiceOptions};
///
/// let engine = create_engine("espeak", None).expect("espeak feature enabled");
/// let audio = engine.synthesize("Hello!", &VoiceOptions::default()).unwrap();
/// # }
/// ```
pub fn create_engine(
    name: &str,
    config: Option<EngineConfig>,
) -> Result<std::sync::Arc<dyn VoiceEngine>, VoiceError> {
    backends::create_engine(name, config)
}
#[cfg(feature = "observability")]
mod observability;
#[cfg(feature = "observability")]
pub use observability::{create_engine_with_log_trace, ObservedVoiceEngine};
