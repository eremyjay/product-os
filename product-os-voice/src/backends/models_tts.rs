//! TTS backend via product-os-models (path-based Kokoro, Sherpa, XTTS, RHVoice, etc.).
//!
//! Loads model from a directory path (e.g. after app download on iOS/Android).
//! No download in this crate; caller provides the path.

use crate::engine::{AudioFormat, VoiceEngine, VoiceInfo, VoiceOptions};
use crate::error::VoiceError;
use product_os_models::tts::{load_from_path_with_options, TtsEngine, TtsLoadOptions};
use std::path::PathBuf;
use std::sync::OnceLock;

/// TTS engine that uses product-os-models for inference.
///
/// Model weights are loaded from `model_path` (directory containing model.safetensors
/// or index + config). Intended for embedded use: app downloads the model, then passes path.
pub struct ModelsTtsEngine {
    /// Optional backend hint.
    backend_hint: Option<String>,
    /// Path to the model directory (required for synthesis).
    model_path: Option<PathBuf>,
    /// Optional explicit Hugging Face repo identifier.
    hf_repo: Option<String>,
    /// Optional default voice id.
    voice_id: Option<String>,
    /// Optional speaker reference wav path.
    speaker_ref_path: Option<PathBuf>,
    /// Optional default language tag.
    language: Option<String>,
    /// Cached engine (lazy-loaded on first synthesize).
    engine: OnceLock<Result<TtsEngine, String>>,
}

impl ModelsTtsEngine {
    /// Create a new models_tts engine with no path. Set with [Self::with_model_path].
    pub fn new() -> Self {
        Self {
            backend_hint: None,
            model_path: None,
            hf_repo: None,
            voice_id: None,
            speaker_ref_path: None,
            language: None,
            engine: OnceLock::new(),
        }
    }

    /// Set backend hint for generic dispatcher.
    pub fn with_backend_hint(mut self, backend_hint: Option<String>) -> Self {
        self.backend_hint = backend_hint;
        self
    }

    /// Set the path to the downloaded model directory (contains model.safetensors etc.).
    pub fn with_model_path(mut self, path: PathBuf) -> Self {
        self.model_path = Some(path);
        self
    }

    /// Set optional model path.
    pub fn with_model_path_opt(mut self, path: Option<PathBuf>) -> Self {
        self.model_path = path;
        self
    }

    /// Set optional Hugging Face repo id.
    pub fn with_hf_repo(mut self, hf_repo: Option<String>) -> Self {
        self.hf_repo = hf_repo;
        self
    }

    /// Set optional default voice id.
    pub fn with_voice_id(mut self, voice_id: Option<String>) -> Self {
        self.voice_id = voice_id;
        self
    }

    /// Set optional speaker reference path.
    pub fn with_speaker_ref_path(mut self, speaker_ref_path: Option<PathBuf>) -> Self {
        self.speaker_ref_path = speaker_ref_path;
        self
    }

    /// Set optional default language.
    pub fn with_language(mut self, language: Option<String>) -> Self {
        self.language = language;
        self
    }

    fn get_engine(&self) -> Result<&TtsEngine, VoiceError> {
        // When no path is set, use temp dir (callers should set `model_path` for real synthesis).
        let path: PathBuf = self.model_path.clone().unwrap_or_else(std::env::temp_dir);
        let opts = TtsLoadOptions {
            backend_hint: self.backend_hint.clone(),
            hf_repo: self.hf_repo.clone(),
            voice_id: self.voice_id.clone(),
            speaker_ref_path: self.speaker_ref_path.clone(),
            language: self.language.clone(),
        };

        let result = self.engine.get_or_init(|| {
            load_from_path_with_options(path.as_path(), &opts).map_err(|e| e.to_string())
        });

        result
            .as_ref()
            .map_err(|e| VoiceError::BackendError(e.clone()))
    }

    /// Convert f32 samples in [-1, 1] to 16-bit LE PCM bytes.
    fn f32_to_pcm(samples: &[f32]) -> Vec<u8> {
        samples
            .iter()
            .map(|&s| {
                let clamped = s.clamp(-1.0, 1.0);
                let i = (clamped * 32767.0).round() as i16;
                i.to_le_bytes()
            })
            .flat_map(|b: [u8; 2]| b.into_iter())
            .collect()
    }
}

impl Default for ModelsTtsEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl VoiceEngine for ModelsTtsEngine {
    fn synthesize(&self, text: &str, options: &VoiceOptions) -> Result<Vec<u8>, VoiceError> {
        if text.trim().is_empty() {
            return Err(VoiceError::InvalidOption("text must not be empty".into()));
        }

        let engine = self.get_engine()?;
        let (samples_f32, sample_rate) = engine
            .synthesize(text)
            .map_err(|e| VoiceError::SynthesisFailed(e.to_string()))?;

        if samples_f32.is_empty() {
            return Err(VoiceError::SynthesisFailed(
                "models_tts produced no audio output".into(),
            ));
        }

        let pcm = Self::f32_to_pcm(&samples_f32);
        let rate = options.sample_rate.unwrap_or(sample_rate);

        match &options.format {
            AudioFormat::Wav => Ok(crate::engine::pcm_to_wav(&pcm, rate)),
            AudioFormat::Pcm { .. } => Ok(pcm),
        }
    }

    fn list_voices(&self) -> Result<Vec<VoiceInfo>, VoiceError> {
        if let Some(Ok(engine)) = self.engine.get() {
            let voices = engine
                .list_voices()
                .map_err(|e| VoiceError::BackendError(e.to_string()))?;
            return Ok(voices
                .into_iter()
                .map(|v| VoiceInfo {
                    id: v.id,
                    name: v.name,
                    language: v.language,
                })
                .collect());
        }

        // Do not force expensive backend initialization for list_voices.
        let backend = self
            .backend_hint
            .as_deref()
            .unwrap_or("models_tts")
            .to_lowercase();
        let (id, name) = match backend.as_str() {
            "kokoro" => ("af_sarah".to_string(), "Kokoro Voice".to_string()),
            "sherpa" => ("default".to_string(), "Sherpa Voice".to_string()),
            "xtts" => ("xtts-default".to_string(), "XTTS v2".to_string()),
            "rhvoice" => ("Alan".to_string(), "RHVoice".to_string()),
            _ => (
                self.voice_id
                    .clone()
                    .unwrap_or_else(|| "default".into()),
                "models_tts".into(),
            ),
        };
        Ok(vec![VoiceInfo {
            id,
            name,
            language: self.language.clone().unwrap_or_else(|| "en-US".into()),
        }])
    }
}
