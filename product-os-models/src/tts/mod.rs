//! Text-to-speech (TTS) inference from a path on disk (e.g. after app download).
//! No network in this crate; caller provides the path.
//!
//! **Backends:** enable one or more of:
//! - `tts-kokoro` (Kokoro via ONNX Runtime + eSpeak phonemes, same stack family as Piper-on-ORT)
//! - `tts-sherpa` (Sherpa-ONNX subprocess CLI)
//! - `tts-xtts` (XTTS v2 subprocess CLI)
//! - `tts-rhvoice` (RHVoice subprocess CLI)

mod backend;
mod backends;
mod engine;

pub use backend::{BackendId, TtsBackend};
pub use engine::{TtsEngine, TtsError};

use std::path::{Path, PathBuf};

/// Options used to load and route a backend from the generic TTS dispatcher.
#[derive(Clone, Debug, Default)]
pub struct TtsLoadOptions {
    /// Optional explicit backend hint: `xtts`, `kokoro`, `sherpa`, `rhvoice`.
    pub backend_hint: Option<String>,
    /// Optional explicit Hugging Face repository id.
    pub hf_repo: Option<String>,
    /// Optional voice id default.
    pub voice_id: Option<String>,
    /// Optional speaker reference wav path for cloning-capable engines.
    pub speaker_ref_path: Option<PathBuf>,
    /// Optional language tag default.
    pub language: Option<String>,
}

/// Load a TTS engine from a directory containing model weights and config.
///
/// The directory should contain at least:
/// - `model.safetensors` or `model.safetensors.index.json` + shards
/// - Optional `config.json` for model-specific settings (used to detect backend)
///
/// Backend is selected by load options + detection + fallback order in dispatcher.
pub fn load_from_path(root_path: &Path) -> Result<TtsEngine, TtsError> {
    load_from_path_with_options(root_path, &TtsLoadOptions::default())
}

/// Load a TTS engine from a directory with explicit dispatcher options.
pub fn load_from_path_with_options(
    root_path: &Path,
    options: &TtsLoadOptions,
) -> Result<TtsEngine, TtsError> {
    let backend = backends::load_backend_from_path(root_path, options)?;
    Ok(TtsEngine::new(backend))
}
