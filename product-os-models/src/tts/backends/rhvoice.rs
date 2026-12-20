use super::native_utils::{read_wav_f32, run_native_tts, temp_wav_path};
use crate::tts::backend::{BackendCapabilities, BackendId, TtsVoiceInfo};
use crate::tts::{TtsBackend, TtsError, TtsLoadOptions};
use std::path::{Path, PathBuf};

/// RHVoice backend via local runtime binary.
pub struct RhvoiceBackend {
    root: PathBuf,
    voice_id: String,
    language: String,
    sample_rate: u32,
}

impl RhvoiceBackend {
    pub fn load_from_path(root: &Path, options: &TtsLoadOptions) -> Result<Self, TtsError> {
        // For system-installed RHVoice, model_path may point to the data directory.
        if !root.exists() {
            return Err(TtsError::Model(format!(
                "rhvoice: model/data path does not exist: {}",
                root.display()
            )));
        }
        Ok(Self {
            root: root.to_path_buf(),
            voice_id: options.voice_id.clone().unwrap_or_else(|| "Alan".into()),
            language: options.language.clone().unwrap_or_else(|| "en-US".into()),
            sample_rate: 24_000,
        })
    }
}

impl TtsBackend for RhvoiceBackend {
    fn synthesize(&self, text: &str) -> Result<(Vec<f32>, u32), TtsError> {
        if text.trim().is_empty() {
            return Err(TtsError::Synthesis(
                "rhvoice: text must not be empty".into(),
            ));
        }
        let out = temp_wav_path("rhvoice");
        let args = vec![
            "--voice".into(),
            self.voice_id.clone(),
            "--text".into(),
            text.into(),
            "--output".into(),
            out.display().to_string(),
        ];
        run_native_tts("RHVoice-test", &args, &out, "rhvoice")?;
        read_wav_f32(&out)
    }

    fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    fn backend_id(&self) -> BackendId {
        BackendId::Rhvoice
    }

    fn capabilities(&self) -> BackendCapabilities {
        BackendCapabilities {
            backend: BackendId::Rhvoice,
            supports_voice_cloning: false,
            supports_multilingual: true,
            required_assets: vec!["system RHVoice data"],
            runtime_notes: vec!["Requires RHVoice-test binary on PATH"],
        }
    }

    fn list_voices(&self) -> Result<Vec<TtsVoiceInfo>, TtsError> {
        let _ = &self.root;
        Ok(vec![TtsVoiceInfo {
            id: self.voice_id.clone(),
            name: "RHVoice".into(),
            language: self.language.clone(),
        }])
    }
}
