//! Pluggable TTS backends (XTTS, Kokoro, Sherpa-ONNX, RHVoice) so the crate is not locked to one model.

use crate::tts::TtsError;
use std::path::Path;

/// Identifier for a TTS backend. Used to select or detect which implementation to use.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BackendId {
    /// Stub (no real inference); always fails synthesis with a message.
    Stub,
    /// XTTS v2 (local/native runtime path).
    Xtts,
    /// Kokoro TTS (ONNX runtime path).
    Kokoro,
    /// Sherpa-ONNX TTS (offline ONNX runtime path).
    Sherpa,
    /// RHVoice local runtime.
    Rhvoice,
}

impl BackendId {
    /// Parse a backend hint from config/user input.
    pub fn from_hint(s: &str) -> Option<Self> {
        match s.trim().to_lowercase().as_str() {
            "xtts" | "xtts2" | "xtts_v2" => Some(Self::Xtts),
            "kokoro" | "kokoro_onnx" => Some(Self::Kokoro),
            "sherpa" | "sherpa_onnx" | "sherpa-onnx" => Some(Self::Sherpa),
            "rhvoice" => Some(Self::Rhvoice),
            "stub" => Some(Self::Stub),
            _ => None,
        }
    }

    /// Stable backend identifier string.
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Stub => "stub",
            Self::Xtts => "xtts",
            Self::Kokoro => "kokoro",
            Self::Sherpa => "sherpa",
            Self::Rhvoice => "rhvoice",
        }
    }
}

/// Voice metadata returned by backend implementations.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TtsVoiceInfo {
    /// Backend-specific voice identifier.
    pub id: String,
    /// Human readable name.
    pub name: String,
    /// Language tag when known.
    pub language: String,
}

/// Capabilities and requirements for a backend implementation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BackendCapabilities {
    /// Identifier for diagnostics/routing.
    pub backend: BackendId,
    /// Whether speaker-reference cloning is supported.
    pub supports_voice_cloning: bool,
    /// Whether multiple languages are supported.
    pub supports_multilingual: bool,
    /// Required files/directories for model_path validation.
    pub required_assets: Vec<&'static str>,
    /// Additional runtime requirement notes (binary/runtime).
    pub runtime_notes: Vec<&'static str>,
}

/// A TTS backend that can synthesize speech from text. Implementations are pluggable
/// so the crate is not locked to a single model family.
pub trait TtsBackend: Send + Sync {
    /// Synthesize speech from text. Returns PCM f32 samples (e.g. in [-1, 1]) and sample rate.
    fn synthesize(&self, text: &str) -> Result<(Vec<f32>, u32), TtsError>;

    /// Sample rate of the audio produced (e.g. 22050, 24000).
    fn sample_rate(&self) -> u32;

    /// Backend identifier (for diagnostics / logging).
    fn backend_id(&self) -> BackendId;

    /// Return backend capabilities and required artifacts.
    fn capabilities(&self) -> BackendCapabilities;

    /// Return known voices for the backend.
    fn list_voices(&self) -> Result<Vec<TtsVoiceInfo>, TtsError>;
}

/// Try to detect which backend to use from a model directory (e.g. from config.json or known assets).
/// Returns None if unknown; caller then applies dispatcher fallback order.
pub fn detect_backend_from_path(root_path: &Path) -> Option<BackendId> {
    // XTTS v2 artifacts.
    if root_path.join("model.pth").exists() && root_path.join("config.json").exists() {
        return Some(BackendId::Xtts);
    }

    // Kokoro ONNX artifacts.
    if root_path.join("kokoro.onnx").exists()
        || root_path.join("voices.bin").exists()
        || root_path.join("voices").is_dir()
    {
        return Some(BackendId::Kokoro);
    }

    // Sherpa ONNX artifacts.
    if root_path.join("tokens.txt").exists()
        && (root_path.join("model.onnx").exists()
            || root_path.join("vits.onnx").exists()
            || root_path.join("acoustic.onnx").exists())
    {
        return Some(BackendId::Sherpa);
    }

    // RHVoice local profile marker.
    if root_path.join("rhvoice").is_dir() || root_path.join("voices").is_dir() {
        return Some(BackendId::Rhvoice);
    }

    let config_path = root_path.join("config.json");
    let config_data = std::fs::read_to_string(&config_path).ok()?;
    let config: serde_json::Value = serde_json::from_str(&config_data).ok()?;
    let model_type = config.get("model_type").or(config.get("arch"))?.as_str()?;
    let model_type_lower = model_type.to_lowercase();
    if model_type_lower.contains("xtts") {
        return Some(BackendId::Xtts);
    }
    if model_type_lower.contains("kokoro") {
        return Some(BackendId::Kokoro);
    }
    if model_type_lower.contains("sherpa") {
        return Some(BackendId::Sherpa);
    }
    if model_type_lower.contains("rhvoice") {
        return Some(BackendId::Rhvoice);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk_temp_dir(name: &str) -> std::path::PathBuf {
        let p = std::env::temp_dir().join(format!(
            "pos-models-tts-{name}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        std::fs::create_dir_all(&p).expect("create temp dir");
        p
    }

    #[test]
    fn backend_hint_parse() {
        assert_eq!(BackendId::from_hint("miotts"), None);
        assert_eq!(BackendId::from_hint("models_tts"), None);
        assert_eq!(BackendId::from_hint("xtts_v2"), Some(BackendId::Xtts));
        assert_eq!(BackendId::from_hint("kokoro"), Some(BackendId::Kokoro));
        assert_eq!(BackendId::from_hint("sherpa-onnx"), Some(BackendId::Sherpa));
        assert_eq!(BackendId::from_hint("rhvoice"), Some(BackendId::Rhvoice));
        assert_eq!(BackendId::from_hint("unknown"), None);
    }

    #[test]
    fn detect_kokoro_by_artifact() {
        let dir = mk_temp_dir("kokoro");
        std::fs::write(dir.join("kokoro.onnx"), b"dummy").expect("write artifact");
        assert_eq!(detect_backend_from_path(&dir), Some(BackendId::Kokoro));
    }

    #[test]
    fn detect_sherpa_by_artifacts() {
        let dir = mk_temp_dir("sherpa");
        std::fs::write(dir.join("tokens.txt"), b"a").expect("write tokens");
        std::fs::write(dir.join("model.onnx"), b"dummy").expect("write model");
        assert_eq!(detect_backend_from_path(&dir), Some(BackendId::Sherpa));
    }
}
