//! Stub TTS backend (no real inference). Used when no other backend is enabled or when load fails.

use crate::tts::backend::{BackendCapabilities, BackendId, TtsVoiceInfo};
use crate::tts::{TtsBackend, TtsError};
use std::path::Path;

/// Stub backend that always returns an error on synthesize, with a configurable message.
pub struct StubBackend {
    message: String,
    sample_rate: u32,
}

impl StubBackend {
    /// Create a stub that reports the given message when synthesis is attempted.
    pub fn new(root_path: &Path, message: impl Into<String>) -> Self {
        let _ = root_path;
        Self {
            message: message.into(),
            sample_rate: 22050,
        }
    }
}

impl TtsBackend for StubBackend {
    fn synthesize(&self, _text: &str) -> Result<(Vec<f32>, u32), TtsError> {
        Err(TtsError::Synthesis(self.message.clone()))
    }

    fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    fn backend_id(&self) -> BackendId {
        BackendId::Stub
    }

    fn capabilities(&self) -> BackendCapabilities {
        BackendCapabilities {
            backend: BackendId::Stub,
            supports_voice_cloning: false,
            supports_multilingual: false,
            required_assets: Vec::new(),
            runtime_notes: vec!["No concrete backend loaded"],
        }
    }

    fn list_voices(&self) -> Result<Vec<TtsVoiceInfo>, TtsError> {
        Ok(vec![TtsVoiceInfo {
            id: "stub".into(),
            name: "Stub (no runtime)".into(),
            language: "und".into(),
        }])
    }
}
