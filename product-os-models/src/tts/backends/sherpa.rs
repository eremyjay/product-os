use super::native_utils::{read_wav_f32, require_any, run_native_tts, temp_wav_path};
use crate::tts::backend::{BackendCapabilities, BackendId, TtsVoiceInfo};
use crate::tts::{TtsBackend, TtsError, TtsLoadOptions};
use std::path::{Path, PathBuf};

/// Sherpa-ONNX backend driven via local native CLI runtime.
pub struct SherpaBackend {
    model_path: PathBuf,
    tokens_path: PathBuf,
    voice_id: String,
    language: String,
    sample_rate: u32,
}

impl SherpaBackend {
    pub fn load_from_path(root: &Path, options: &TtsLoadOptions) -> Result<Self, TtsError> {
        let model_path = require_any(
            root,
            &["model.onnx", "vits.onnx", "acoustic.onnx"],
            "sherpa",
        )?;
        let tokens_path = require_any(root, &["tokens.txt"], "sherpa")?;
        Ok(Self {
            model_path,
            tokens_path,
            voice_id: options.voice_id.clone().unwrap_or_else(|| "default".into()),
            language: options.language.clone().unwrap_or_else(|| "en-US".into()),
            sample_rate: 22_050,
        })
    }
}

impl TtsBackend for SherpaBackend {
    fn synthesize(&self, text: &str) -> Result<(Vec<f32>, u32), TtsError> {
        if text.trim().is_empty() {
            return Err(TtsError::Synthesis("sherpa: text must not be empty".into()));
        }
        let out = temp_wav_path("sherpa");
        let args = vec![
            "--model".into(),
            self.model_path.display().to_string(),
            "--tokens".into(),
            self.tokens_path.display().to_string(),
            "--speaker".into(),
            self.voice_id.clone(),
            "--lang".into(),
            self.language.clone(),
            "--text".into(),
            text.into(),
            "--output".into(),
            out.display().to_string(),
        ];
        run_native_tts("sherpa-onnx-offline-tts", &args, &out, "sherpa")?;
        read_wav_f32(&out)
    }

    fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    fn backend_id(&self) -> BackendId {
        BackendId::Sherpa
    }

    fn capabilities(&self) -> BackendCapabilities {
        BackendCapabilities {
            backend: BackendId::Sherpa,
            supports_voice_cloning: false,
            supports_multilingual: true,
            required_assets: vec!["model.onnx|vits.onnx|acoustic.onnx", "tokens.txt"],
            runtime_notes: vec!["Requires sherpa-onnx-offline-tts CLI on PATH"],
        }
    }

    fn list_voices(&self) -> Result<Vec<TtsVoiceInfo>, TtsError> {
        Ok(vec![TtsVoiceInfo {
            id: self.voice_id.clone(),
            name: "Sherpa Voice".into(),
            language: self.language.clone(),
        }])
    }
}
