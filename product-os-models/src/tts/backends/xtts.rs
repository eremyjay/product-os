use super::native_utils::{read_wav_f32, require_any, run_native_tts, temp_wav_path};
use crate::tts::backend::{BackendCapabilities, BackendId, TtsVoiceInfo};
use crate::tts::{TtsBackend, TtsError, TtsLoadOptions};
use std::path::{Path, PathBuf};

/// XTTS v2 backend via local native CLI runtime.
pub struct XttsBackend {
    root: PathBuf,
    model_path: PathBuf,
    config_path: PathBuf,
    speaker_ref_path: Option<PathBuf>,
    language: String,
    sample_rate: u32,
}

impl XttsBackend {
    pub fn load_from_path(root: &Path, options: &TtsLoadOptions) -> Result<Self, TtsError> {
        let model_path = require_any(root, &["model.onnx", "model.pth"], "xtts")?;
        let config_path = require_any(root, &["config.json"], "xtts")?;
        Ok(Self {
            root: root.to_path_buf(),
            model_path,
            config_path,
            speaker_ref_path: options.speaker_ref_path.clone(),
            language: options.language.clone().unwrap_or_else(|| "en".into()),
            sample_rate: 24_000,
        })
    }
}

impl TtsBackend for XttsBackend {
    fn synthesize(&self, text: &str) -> Result<(Vec<f32>, u32), TtsError> {
        if text.trim().is_empty() {
            return Err(TtsError::Synthesis("xtts: text must not be empty".into()));
        }
        let out = temp_wav_path("xtts");
        let mut args = vec![
            "--model".into(),
            self.model_path.display().to_string(),
            "--config".into(),
            self.config_path.display().to_string(),
            "--language".into(),
            self.language.clone(),
            "--text".into(),
            text.into(),
            "--output".into(),
            out.display().to_string(),
        ];
        if let Some(ref_wav) = &self.speaker_ref_path {
            args.push("--speaker-wav".into());
            args.push(ref_wav.display().to_string());
        }
        run_native_tts("xtts-local", &args, &out, "xtts")?;
        read_wav_f32(&out)
    }

    fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    fn backend_id(&self) -> BackendId {
        BackendId::Xtts
    }

    fn capabilities(&self) -> BackendCapabilities {
        BackendCapabilities {
            backend: BackendId::Xtts,
            supports_voice_cloning: true,
            supports_multilingual: true,
            required_assets: vec!["config.json", "model.onnx|model.pth"],
            runtime_notes: vec!["Requires xtts-local CLI on PATH"],
        }
    }

    fn list_voices(&self) -> Result<Vec<TtsVoiceInfo>, TtsError> {
        let _ = &self.root;
        Ok(vec![TtsVoiceInfo {
            id: "xtts-default".into(),
            name: "XTTS v2".into(),
            language: self.language.clone(),
        }])
    }
}
