//! Generic file-based adapter for locally installed voice-model runners.
//!
//! This is deliberately model-family-neutral: Qwen3-TTS, Chatterbox, VibeVoice, and CosyVoice
//! each have different upstream runtimes, but an application only needs one safe contract to
//! execute a locally packaged runner and receive WAV audio.

use crate::engine::{AudioFormat, VoiceEngine, VoiceInfo, VoiceOptions};
use crate::error::VoiceError;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

static RUN_ID: AtomicU64 = AtomicU64::new(0);

/// Local file-based TTS runner.
pub struct ProcessTtsEngine {
    command_path: PathBuf,
    model_id: String,
    model_path: PathBuf,
}

impl ProcessTtsEngine {
    /// Create an engine from an approved local executable and model location.
    pub fn new(command_path: PathBuf, model_id: String, model_path: PathBuf) -> Self {
        Self { command_path, model_id, model_path }
    }

    fn temporary_path(extension: &str) -> PathBuf {
        let number = RUN_ID.fetch_add(1, Ordering::Relaxed);
        std::env::temp_dir().join(format!("product-os-voice-{}-{number}.{extension}", std::process::id()))
    }

    fn require_wav(path: &Path) -> Result<Vec<u8>, VoiceError> {
        let bytes = fs::read(path)?;
        if bytes.len() < 12 || &bytes[..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
            return Err(VoiceError::SynthesisFailed("local TTS runner did not produce a WAV file".into()));
        }
        Ok(bytes)
    }
}

impl VoiceEngine for ProcessTtsEngine {
    fn synthesize(&self, text: &str, options: &VoiceOptions) -> Result<Vec<u8>, VoiceError> {
        if text.trim().is_empty() { return Err(VoiceError::InvalidOption("text must not be empty".into())); }
        if !matches!(options.format, AudioFormat::Wav) {
            return Err(VoiceError::UnsupportedFormat("process_tts only returns WAV audio".into()));
        }
        if !self.command_path.is_file() { return Err(VoiceError::InvalidOption(format!("local TTS runner does not exist: {}", self.command_path.display()))); }
        if !self.model_path.exists() { return Err(VoiceError::InvalidOption(format!("model path does not exist: {}", self.model_path.display()))); }

        let input_path = Self::temporary_path("txt");
        let output_path = Self::temporary_path("wav");
        fs::write(&input_path, text)?;
        let mut command = std::process::Command::new(&self.command_path);
        command
            .arg("--model-id").arg(&self.model_id)
            .arg("--model-path").arg(&self.model_path)
            .arg("--input").arg(&input_path)
            .arg("--output").arg(&output_path);
        if let Some(voice) = &options.voice_id { command.arg("--voice").arg(voice); }
        if let Some(language) = &options.language { command.arg("--language").arg(language); }
        if let Some(sample_rate) = options.sample_rate { command.arg("--sample-rate").arg(sample_rate.to_string()); }
        let output = command.output()?;
        let result = if output.status.success() {
            Self::require_wav(&output_path)
        } else {
            Err(VoiceError::SynthesisFailed(String::from_utf8_lossy(&output.stderr).trim().to_string()))
        };
        let _ = fs::remove_file(input_path);
        let _ = fs::remove_file(output_path);
        result
    }

    fn list_voices(&self) -> Result<Vec<VoiceInfo>, VoiceError> { Ok(Vec::new()) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_non_wav_runner_output() {
        let path = ProcessTtsEngine::temporary_path("wav");
        fs::write(&path, b"not-a-wave").expect("write fixture");
        let error = ProcessTtsEngine::require_wav(&path).expect_err("invalid output");
        let _ = fs::remove_file(path);
        assert!(matches!(error, VoiceError::SynthesisFailed(_)));
    }
}
