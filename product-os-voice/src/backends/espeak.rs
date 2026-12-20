//! eSpeak NG TTS backend (subprocess integration).
//!
//! Requires the [eSpeak NG](https://github.com/espeak-ng/espeak-ng) binary on PATH.
//! eSpeak NG outputs WAV to stdout when given `--stdout`.

use crate::engine::{AudioFormat, VoiceEngine, VoiceInfo, VoiceOptions};
use crate::error::VoiceError;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// Returns whether the eSpeak NG CLI binary is available.
///
/// This crate only has a **normal** (subprocess) eSpeak backend; there is no embedded variant.
/// If `binary_path` is `Some(p)`, runs `p` with `--version`; otherwise runs `"espeak-ng"` on PATH.
/// Returns `true` only if the process exits successfully. Swallows all errors (e.g. not found).
#[cfg(feature = "espeak")]
pub fn is_espeak_available(binary_path: Option<&Path>) -> bool {
    let path = binary_path.unwrap_or_else(|| Path::new("espeak-ng"));
    Command::new(path)
        .arg("--version")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

/// WAV header length (44 bytes for PCM).
const WAV_HEADER_LEN: usize = 44;

/// eSpeak NG TTS engine (subprocess).
///
/// Synthesizes speech by invoking `espeak-ng --stdout "text"` and reading WAV from stdout.
pub struct EspeakEngine {
    /// Path to the espeak-ng binary (default: "espeak-ng" on PATH).
    binary_path: PathBuf,
}

impl EspeakEngine {
    /// Create a new eSpeak engine using the default binary name.
    pub fn new() -> Self {
        Self {
            binary_path: PathBuf::from("espeak-ng"),
        }
    }

    /// Set the path to the espeak-ng binary.
    pub fn with_binary(mut self, path: PathBuf) -> Self {
        self.binary_path = path;
        self
    }

    /// Strip WAV header to get raw PCM (16-bit LE mono).
    fn wav_to_pcm(wav: &[u8]) -> Option<&[u8]> {
        if wav.len() > WAV_HEADER_LEN && wav.starts_with(b"RIFF") {
            Some(&wav[WAV_HEADER_LEN..])
        } else {
            None
        }
    }
}

impl Default for EspeakEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl VoiceEngine for EspeakEngine {
    fn synthesize(&self, text: &str, options: &VoiceOptions) -> Result<Vec<u8>, VoiceError> {
        if text.trim().is_empty() {
            return Err(VoiceError::InvalidOption("text must not be empty".into()));
        }

        let mut cmd = Command::new(&self.binary_path);
        cmd.arg("--stdout");
        if let Some(lang) = &options.language {
            cmd.arg("-l").arg(lang);
        }
        if let Some(voice_id) = &options.voice_id {
            cmd.arg("-v").arg(voice_id);
        }
        cmd.arg(text);
        cmd.stdout(Stdio::piped()).stderr(Stdio::inherit());

        let output = cmd
            .output()
            .map_err(|e| VoiceError::BackendError(format!("failed to run espeak-ng: {}", e)))?;

        if !output.status.success() {
            return Err(VoiceError::SynthesisFailed(format!(
                "espeak-ng exited with {} (stderr was shown above)",
                output.status
            )));
        }

        let wav = output.stdout;
        if wav.len() < WAV_HEADER_LEN {
            return Err(VoiceError::SynthesisFailed(
                "espeak-ng produced no or invalid WAV output".into(),
            ));
        }

        match &options.format {
            AudioFormat::Wav => Ok(wav),
            AudioFormat::Pcm { .. } => {
                Self::wav_to_pcm(&wav)
                    .map(|pcm| pcm.to_vec())
                    .ok_or_else(|| {
                        VoiceError::SynthesisFailed("could not extract PCM from WAV".into())
                    })
            }
        }
    }

    fn list_voices(&self) -> Result<Vec<VoiceInfo>, VoiceError> {
        let output = Command::new(&self.binary_path)
            .args(["--voices"])
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .output()
            .map_err(|e| VoiceError::BackendError(format!("failed to run espeak-ng: {}", e)))?;

        if !output.status.success() {
            return Err(VoiceError::BackendError(format!(
                "espeak-ng --voices exited with {} (stderr was shown above)",
                output.status
            )));
        }

        let stdout = String::from_utf8_lossy(&output.stdout);
        let mut voices = Vec::new();
        // Header line: "Pty Language Age Gender VoiceName File"; data lines have same columns.
        // Parsing is by whitespace; voice names containing spaces may be split incorrectly.
        for line in stdout.lines().skip(1) {
            let cols: Vec<&str> = line.split_whitespace().collect();
            if cols.len() >= 5 {
                let lang = cols.get(1).unwrap_or(&"").to_string();
                let name = cols.get(4).unwrap_or(&"").to_string();
                let id = format!("{}/{}", lang, name);
                voices.push(VoiceInfo {
                    id: id.clone(),
                    name,
                    language: lang,
                });
            }
        }
        if voices.is_empty() {
            voices.push(VoiceInfo {
                id: "default".into(),
                name: "Default".into(),
                language: "en".into(),
            });
        }
        Ok(voices)
    }
}
