//! TTS session wrapping product-os-models TtsEngine (path-based safetensors/Candle backends).

use crate::config::{TtsConfig, VoiceInfo};
use crate::error::ModelsFfiError;
use product_os_models::tts::{load_from_path_with_options, TtsEngine, TtsLoadOptions};
use std::path::Path;

/// Opaque TTS session holding a product-os-models TtsEngine.
#[cfg_attr(feature = "ffi", derive(uniffi::Object))]
pub struct TtsSession {
    engine: TtsEngine,
}

fn pcm_f32_to_wav(samples: &[f32], sample_rate: u32) -> Vec<u8> {
    let num_samples = samples.len();
    let data_size = num_samples * 2; // 16-bit = 2 bytes per sample
    let file_size = 36 + data_size; // 44 byte header, but we use 36 + data for data chunk
    let mut buf = Vec::with_capacity(44 + data_size);

    // RIFF header
    buf.extend_from_slice(b"RIFF");
    buf.extend_from_slice(&(file_size as u32).to_le_bytes());
    buf.extend_from_slice(b"WAVE");

    // fmt subchunk
    buf.extend_from_slice(b"fmt ");
    buf.extend_from_slice(&16u32.to_le_bytes()); // chunk size
    buf.extend_from_slice(&1u16.to_le_bytes()); // PCM format
    buf.extend_from_slice(&1u16.to_le_bytes()); // mono
    buf.extend_from_slice(&sample_rate.to_le_bytes());
    buf.extend_from_slice(&(sample_rate * 2).to_le_bytes()); // byte rate
    buf.extend_from_slice(&2u16.to_le_bytes()); // block align
    buf.extend_from_slice(&16u16.to_le_bytes()); // bits per sample

    // data subchunk
    buf.extend_from_slice(b"data");
    buf.extend_from_slice(&(data_size as u32).to_le_bytes());
    for &s in samples {
        let clamped = s.clamp(-1.0, 1.0);
        let i = (clamped * 32767.0).round() as i16;
        buf.extend_from_slice(&i.to_le_bytes());
    }
    buf
}

#[cfg_attr(feature = "ffi", uniffi::export)]
impl TtsSession {
    /// Synthesize speech from text. Returns WAV bytes (16-bit PCM, mono).
    pub fn synthesize(&self, text: String) -> Result<Vec<u8>, ModelsFfiError> {
        let (samples, sample_rate) = self.engine.synthesize(&text).map_err(|e| {
            ModelsFfiError::Inference {
                message: e.to_string(),
            }
        })?;
        Ok(pcm_f32_to_wav(&samples, sample_rate))
    }

    /// List voices known by this backend.
    pub fn list_voices(&self) -> Result<Vec<VoiceInfo>, ModelsFfiError> {
        let voices = self.engine.list_voices().map_err(|e| ModelsFfiError::Inference {
            message: e.to_string(),
        })?;
        Ok(voices
            .into_iter()
            .map(|v| VoiceInfo {
                id: v.id,
                name: v.name,
                language: v.language,
            })
            .collect())
    }
}

/// Create a TTS session from a model directory path.
#[cfg_attr(feature = "ffi", uniffi::export)]
pub fn create_tts_session(config: TtsConfig) -> Result<TtsSession, ModelsFfiError> {
    if config.model_path.is_empty() {
        return Err(ModelsFfiError::Load {
            message: "model_path is required".into(),
        });
    }
    let path = Path::new(&config.model_path);
    if !path.exists() {
        return Err(ModelsFfiError::Load {
            message: format!("Model path not found: {}", config.model_path),
        });
    }
    let options = TtsLoadOptions {
        backend_hint: config.backend_hint,
        hf_repo: config.hf_repo,
        voice_id: config.voice_id,
        speaker_ref_path: config
            .speaker_ref_path
            .as_ref()
            .map(std::path::PathBuf::from),
        language: config.language,
    };
    let engine = load_from_path_with_options(path, &options).map_err(|e| ModelsFfiError::Load {
        message: e.to_string(),
    })?;
    Ok(TtsSession { engine })
}
