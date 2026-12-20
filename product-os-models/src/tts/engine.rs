//! TTS engine: wraps a pluggable backend and exposes a unified API.

use crate::core::types::ModelError;
use crate::tts::backend::{BackendCapabilities, TtsBackend, TtsVoiceInfo};
use std::fmt;

/// Errors from TTS load or synthesis.
#[derive(Debug)]
pub enum TtsError {
    /// Model or config file missing or invalid.
    Model(String),
    /// Inference failed.
    Synthesis(String),
    /// Wrapped core error.
    Core(ModelError),
}

impl fmt::Display for TtsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            TtsError::Model(s) => write!(f, "TTS model error: {}", s),
            TtsError::Synthesis(s) => write!(f, "TTS synthesis error: {}", s),
            TtsError::Core(e) => write!(f, "{}", e),
        }
    }
}

impl std::error::Error for TtsError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            TtsError::Core(e) => Some(e),
            _ => None,
        }
    }
}

impl From<ModelError> for TtsError {
    fn from(e: ModelError) -> Self {
        TtsError::Core(e)
    }
}

/// TTS engine that delegates to a pluggable backend (XTTS, Kokoro, Sherpa, RHVoice, etc.).
///
/// Load via [crate::tts::load_from_path]. Backend is chosen by detection or by
/// trying enabled backends; you are not locked to one model.
pub struct TtsEngine {
    backend: Box<dyn TtsBackend>,
}

impl TtsEngine {
    /// Create an engine from a loaded backend. Prefer [crate::tts::load_from_path].
    pub fn new(backend: Box<dyn TtsBackend>) -> Self {
        Self { backend }
    }

    /// Synthesize speech from text. Returns PCM f32 samples and sample rate.
    pub fn synthesize(&self, text: &str) -> Result<(Vec<f32>, u32), TtsError> {
        self.backend.synthesize(text)
    }

    /// Sample rate of the engine (e.g. 22050).
    pub fn sample_rate(&self) -> u32 {
        self.backend.sample_rate()
    }

    /// Which backend is in use (for diagnostics).
    pub fn backend_id(&self) -> crate::tts::BackendId {
        self.backend.backend_id()
    }

    /// Backend capability metadata.
    pub fn capabilities(&self) -> BackendCapabilities {
        self.backend.capabilities()
    }

    /// List voices known by this backend.
    pub fn list_voices(&self) -> Result<Vec<TtsVoiceInfo>, TtsError> {
        self.backend.list_voices()
    }
}
