//! Piper TTS embedded backend (in-process ONNX via piper-rs).
//!
//! Loads a Piper model from a config JSON path (e.g. `*.onnx.json`); the `.onnx` file
//! must be in the same directory with matching stem. No subprocess; runs inference in-process.

use crate::engine::{AudioFormat, VoiceEngine, VoiceInfo, VoiceOptions};
use crate::error::VoiceError;
use piper_rs::synth::PiperSpeechSynthesizer;
use std::path::{Path, PathBuf};

/// Returns whether the **embedded** (in-process piper-rs) Piper backend is supported.
///
/// This is a compile-time check: returns `true` when built with the `piper_embedded` feature.
/// Does not verify that a specific model config can be loaded; use
/// [is_piper_embedded_config_usable] for that.
#[cfg(feature = "piper_embedded")]
pub fn is_piper_embedded_supported() -> bool {
    true
}

/// Returns whether the given Piper embedded config path is usable (model loads successfully).
///
/// Tries to load the config and create a synthesizer. Use this when you have a specific
/// config path and want to check before creating an engine.
#[cfg(feature = "piper_embedded")]
pub fn is_piper_embedded_config_usable(config_path: &Path) -> Result<bool, VoiceError> {
    let model = match piper_rs::from_config_path(config_path) {
        Ok(m) => m,
        Err(_e) => return Ok(false),
    };
    match PiperSpeechSynthesizer::new(model) {
        Ok(_) => Ok(true),
        Err(e) => Err(VoiceError::BackendError(e.to_string())),
    }
}

/// Piper embedded TTS engine (in-process ONNX).
///
/// Uses [piper-rs] to load the model from a config file path. The config JSON and
/// the `.onnx` file must be in the same directory (config path e.g. `model.onnx.json`).
pub struct PiperEmbeddedEngine {
    /// Path to the Piper config JSON (required for synthesis).
    config_path: Option<PathBuf>,
    /// Cached model (lazy-loaded on first synthesize).
    model: std::sync::OnceLock<Result<PiperSpeechSynthesizer, String>>,
}

impl PiperEmbeddedEngine {
    /// Create a new Piper embedded engine with no config path.
    ///
    /// You must call `with_config_path()` before synthesis, or synthesis will return an error.
    pub fn new() -> Self {
        Self {
            config_path: None,
            model: std::sync::OnceLock::new(),
        }
    }

    /// Set the path to the Piper config JSON (e.g. `en_US-lessac-medium.onnx.json`).
    pub fn with_config_path(mut self, path: PathBuf) -> Self {
        self.config_path = Some(path);
        self
    }

    /// Return the sample rate to use (from options or default 22050).
    fn sample_rate(options: &VoiceOptions) -> u32 {
        options.sample_rate.unwrap_or(22050)
    }

    fn get_model(&self) -> Result<&PiperSpeechSynthesizer, VoiceError> {
        let config_path = self.config_path.as_ref().ok_or_else(|| {
            VoiceError::InvalidOption(
                "PiperEmbedded requires config_path; use with_config_path()".into(),
            )
        })?;

        let result = self.model.get_or_init(|| {
            let model = piper_rs::from_config_path(config_path).map_err(|e| e.to_string())?;
            PiperSpeechSynthesizer::new(model).map_err(|e: piper_rs::PiperError| e.to_string())
        });

        result
            .as_ref()
            .map_err(|e| VoiceError::BackendError(e.clone()))
    }
}

impl Default for PiperEmbeddedEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl VoiceEngine for PiperEmbeddedEngine {
    fn synthesize(&self, text: &str, options: &VoiceOptions) -> Result<Vec<u8>, VoiceError> {
        let synthesizer = self.get_model()?;

        if text.trim().is_empty() {
            return Err(VoiceError::InvalidOption("text must not be empty".into()));
        }

        let stream = synthesizer
            .synthesize_parallel(text.to_string(), None)
            .map_err(|e: piper_rs::PiperError| VoiceError::SynthesisFailed(e.to_string()))?;

        let mut all_samples: Vec<i16> = Vec::new();
        let mut sample_rate = Self::sample_rate(options);

        for result in stream {
            let audio = result
                .map_err(|e: piper_rs::PiperError| VoiceError::SynthesisFailed(e.to_string()))?;
            sample_rate = audio.info.sample_rate as u32;
            let samples = audio.samples.to_i16_vec();
            all_samples.extend(samples);
        }

        if all_samples.is_empty() {
            return Err(VoiceError::SynthesisFailed(
                "piper_embedded produced no audio output".into(),
            ));
        }

        let pcm: Vec<u8> = all_samples.iter().flat_map(|s| s.to_le_bytes()).collect();

        match &options.format {
            AudioFormat::Wav => Ok(crate::engine::pcm_to_wav(&pcm, sample_rate)),
            AudioFormat::Pcm { .. } => Ok(pcm),
        }
    }

    fn list_voices(&self) -> Result<Vec<VoiceInfo>, VoiceError> {
        // piper_rs does not export PiperModel, so we cannot call get_language/get_speakers here.
        Ok(vec![VoiceInfo {
            id: "default".into(),
            name: "Default".into(),
            language: "en-US".into(),
        }])
    }
}
