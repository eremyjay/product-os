//! Core types and trait for voice synthesis.

use crate::error::VoiceError;

/// Options for voice synthesis (voice, language, sample rate, format).
///
/// Pass to [VoiceEngine::synthesize]. Backends may ignore unsupported options.
///
/// # Example
///
/// ```
/// use product_os_voice::{AudioFormat, VoiceOptions};
///
/// let opts = VoiceOptions {
///     voice_id: Some("Joanna".into()),
///     sample_rate: Some(16000),
///     format: AudioFormat::Wav,
///     ..Default::default()
/// };
/// ```
#[derive(Clone, Debug)]
pub struct VoiceOptions {
    /// Optional voice identifier (backend-specific).
    pub voice_id: Option<String>,
    /// Optional language code (e.g. "en-US").
    pub language: Option<String>,
    /// Optional sample rate in Hz (e.g. 22050).
    pub sample_rate: Option<u32>,
    /// Output audio format.
    pub format: AudioFormat,
}

impl Default for VoiceOptions {
    fn default() -> Self {
        Self {
            voice_id: None,
            language: None,
            sample_rate: Some(22050),
            format: AudioFormat::Wav,
        }
    }
}

/// Output audio format requested from [VoiceEngine::synthesize].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AudioFormat {
    /// WAV container (header + PCM).
    Wav,
    /// Raw PCM samples.
    Pcm {
        /// Sample rate in Hz.
        sample_rate: u32,
        /// Number of channels (typically 1 for TTS).
        channels: u8,
    },
}

/// Metadata for an available voice.
#[derive(Clone, Debug)]
pub struct VoiceInfo {
    /// Backend-specific voice identifier.
    pub id: String,
    /// Human-readable name.
    pub name: String,
    /// Language code (e.g. "en-US").
    pub language: String,
}

/// Prepend a WAV header to 16-bit mono PCM.
///
/// Used by backends that output raw PCM (e.g. Piper, Polly). Returns a complete WAV file.
///
/// # Example
///
/// ```
/// use product_os_voice::engine::pcm_to_wav;
///
/// let pcm: Vec<u8> = (0..100).collect(); // dummy 16-bit samples (50 bytes)
/// let wav = pcm_to_wav(&pcm, 22050);
/// assert!(wav.starts_with(b"RIFF"));
/// assert_eq!(wav.len(), 44 + pcm.len());
/// ```
pub fn pcm_to_wav(pcm: &[u8], sample_rate: u32) -> Vec<u8> {
    let data_len = pcm.len() as u32;
    let file_len = data_len + 36;
    let mut wav = Vec::with_capacity(44 + pcm.len());
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&file_len.to_le_bytes());
    wav.extend_from_slice(b"WAVE");
    wav.extend_from_slice(b"fmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&sample_rate.to_le_bytes());
    wav.extend_from_slice(&(sample_rate * 2).to_le_bytes());
    wav.extend_from_slice(&2u16.to_le_bytes());
    wav.extend_from_slice(&16u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&data_len.to_le_bytes());
    wav.extend_from_slice(pcm);
    wav
}

/// Engine that can synthesize speech from text.
///
/// Implementations may be local (e.g. Piper, eSpeak) or cloud-based (e.g. AWS Polly).
/// Use [crate::create_engine] to obtain an engine by name, or construct a backend type directly.
///
/// # Errors
///
/// [synthesize](VoiceEngine::synthesize) may return [VoiceError::InvalidOption], [VoiceError::SynthesisFailed],
/// [VoiceError::BackendError], or [VoiceError::Io]. [list_voices](VoiceEngine::list_voices) may return
/// [VoiceError::BackendError] or [VoiceError::Io].
pub trait VoiceEngine: Send + Sync {
    /// Synthesize speech from `text` using the given `options`.
    ///
    /// Returns raw audio bytes (WAV or PCM depending on `options.format`).
    fn synthesize(&self, text: &str, options: &VoiceOptions) -> Result<Vec<u8>, VoiceError>;

    /// List voices available for this engine.
    fn list_voices(&self) -> Result<Vec<VoiceInfo>, VoiceError>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn voice_options_default() {
        let opts = VoiceOptions::default();
        assert_eq!(opts.sample_rate, Some(22050));
        assert!(matches!(opts.format, AudioFormat::Wav));
    }

    #[test]
    fn audio_format_equality() {
        assert_eq!(AudioFormat::Wav, AudioFormat::Wav);
        assert_eq!(
            AudioFormat::Pcm {
                sample_rate: 22050,
                channels: 1
            },
            AudioFormat::Pcm {
                sample_rate: 22050,
                channels: 1
            }
        );
    }

    #[test]
    fn pcm_to_wav_header() {
        let pcm = [0i16; 100]
            .iter()
            .flat_map(|s| s.to_le_bytes())
            .collect::<Vec<_>>();
        let wav = pcm_to_wav(&pcm, 22050);
        assert!(wav.starts_with(b"RIFF"));
        assert!(wav.len() >= 44);
        assert_eq!(&wav[8..12], b"WAVE");
        assert_eq!(&wav[36..40], b"data");
        assert_eq!(wav.len(), 44 + pcm.len());
    }
}
