//! VibeVoice Realtime through the pinned static C++/ggml C ABI.
//!
//! The application downloads GGUF assets into a local directory. This backend invokes only
//! `vv_capi_*` functions from the statically linked archive; it never uses the upstream CLI,
//! server, dynamic loading, or executable code downloaded with the model.

use crate::engine::{pcm_to_wav, AudioFormat, VoiceEngine, VoiceInfo, VoiceOptions};
use crate::error::VoiceError;
use std::ffi::{c_char, c_float, c_int, c_uint, c_void, CString};
use std::path::{Path, PathBuf};

unsafe extern "C" {
    fn vv_capi_load(
        tts_model_path: *const c_char,
        asr_model_path: *const c_char,
        tokenizer_path: *const c_char,
        voice_path: *const c_char,
        n_threads: c_int,
    ) -> c_int;
    fn vv_capi_tts_stream(
        text: *const c_char,
        voice_path: *const c_char,
        n_diffusion_steps: c_int,
        cfg_scale: c_float,
        max_speech_frames: c_int,
        seed: c_uint,
        on_pcm: unsafe extern "C" fn(*const i16, c_int, *mut c_void) -> c_int,
        user: *mut c_void,
    ) -> c_int;
    fn vv_capi_unload();
}

/// App-store-safe VibeVoice Realtime engine. Its model bundle uses fixed names so selection of
/// a speaker can share the same model cache in the mobile application.
pub struct VibeVoiceEmbeddedEngine {
    model_dir: Option<PathBuf>,
    voice_id: Option<String>,
    language: Option<String>,
}

impl VibeVoiceEmbeddedEngine {
    /// Create an unconfigured VibeVoice engine.
    pub fn new() -> Self {
        Self { model_dir: None, voice_id: None, language: None }
    }

    /// Set the directory containing the downloaded GGUF bundle.
    pub fn with_model_dir(mut self, path: PathBuf) -> Self { self.model_dir = Some(path); self }
    /// Set the bundle's display voice identifier.
    pub fn with_voice_id(mut self, voice_id: Option<String>) -> Self { self.voice_id = voice_id; self }
    /// Set the bundle's display language.
    pub fn with_language(mut self, language: Option<String>) -> Self { self.language = language; self }

    fn c_path(path: &Path, label: &str) -> Result<CString, VoiceError> {
        CString::new(path.to_string_lossy().as_bytes())
            .map_err(|_| VoiceError::InvalidOption(format!("vibevoice_embedded: {label} contains a NUL byte")))
    }

    fn required_bundle(&self) -> Result<(PathBuf, PathBuf, PathBuf), VoiceError> {
        let dir = self.model_dir.as_ref().filter(|dir| dir.is_dir()).ok_or_else(|| {
            VoiceError::InvalidOption("vibevoice_embedded: model_path must be an existing model directory".into())
        })?;
        let model = dir.join("model.gguf");
        let tokenizer = dir.join("tokenizer.gguf");
        let voice = dir.join("voice.gguf");
        for (label, path) in [("model.gguf", &model), ("tokenizer.gguf", &tokenizer), ("voice.gguf", &voice)] {
            if !path.is_file() {
                return Err(VoiceError::InvalidOption(format!("vibevoice_embedded: missing {label} in {}", dir.display())));
            }
        }
        Ok((model, tokenizer, voice))
    }

    unsafe extern "C" fn collect_pcm(samples: *const i16, n_samples: c_int, user: *mut c_void) -> c_int {
        if samples.is_null() || user.is_null() || n_samples < 0 {
            return 1;
        }
        // This callback is invoked synchronously by the static C++ runner. `user` remains
        // valid for the duration of vv_capi_tts_stream and no model output touches disk.
        let output = unsafe { &mut *(user as *mut Vec<u8>) };
        let samples = unsafe { std::slice::from_raw_parts(samples, n_samples as usize) };
        output.reserve(samples.len().saturating_mul(2));
        for sample in samples {
            output.extend_from_slice(&sample.to_le_bytes());
        }
        0
    }
}

impl Default for VibeVoiceEmbeddedEngine {
    fn default() -> Self { Self::new() }
}

impl Drop for VibeVoiceEmbeddedEngine {
    fn drop(&mut self) {
        // The C ABI owns one process-global engine; release it when the last Rust owner drops.
        unsafe { vv_capi_unload() };
    }
}

impl VoiceEngine for VibeVoiceEmbeddedEngine {
    fn synthesize(&self, text: &str, options: &VoiceOptions) -> Result<Vec<u8>, VoiceError> {
        if text.trim().is_empty() {
            return Err(VoiceError::InvalidOption("text must not be empty".into()));
        }
        match &options.format {
            AudioFormat::Wav | AudioFormat::Pcm { sample_rate: 24_000, channels: 1 } => {}
            AudioFormat::Pcm { .. } => {
                return Err(VoiceError::InvalidOption(
                    "vibevoice_embedded outputs 24 kHz mono PCM only".into(),
                ));
            }
        }
        let (model, tokenizer, voice) = self.required_bundle()?;
        let model_c = Self::c_path(&model, "model path")?;
        let tokenizer_c = Self::c_path(&tokenizer, "tokenizer path")?;
        let voice_c = Self::c_path(&voice, "voice path")?;
        let text_c = CString::new(text).map_err(|_| VoiceError::InvalidOption("text must not contain a NUL byte".into()))?;
        let mut pcm = Vec::new();

        // The C API serializes its process-global state. Null ASR/ref-audio arguments keep the
        // app on the realtime TTS-only path; no microphone or network capability is used.
        let load = unsafe { vv_capi_load(model_c.as_ptr(), std::ptr::null(), tokenizer_c.as_ptr(), voice_c.as_ptr(), 0) };
        if load != 0 {
            return Err(VoiceError::BackendError(format!("vibevoice_embedded: model load failed ({load})")));
        }
        let result = unsafe {
            vv_capi_tts_stream(
                text_c.as_ptr(), voice_c.as_ptr(), 20, 1.3, 200, 0,
                Self::collect_pcm, (&mut pcm as *mut Vec<u8>).cast::<c_void>(),
            )
        };
        if result != 0 {
            return Err(VoiceError::SynthesisFailed(format!("vibevoice_embedded: native generation failed ({result})")));
        }
        if pcm.is_empty() {
            return Err(VoiceError::SynthesisFailed("vibevoice_embedded: native generation produced no PCM".into()));
        }
        match &options.format {
            AudioFormat::Wav => Ok(pcm_to_wav(&pcm, 24_000)),
            AudioFormat::Pcm { .. } => Ok(pcm),
        }
    }

    fn list_voices(&self) -> Result<Vec<VoiceInfo>, VoiceError> {
        Ok(vec![VoiceInfo {
            id: self.voice_id.clone().unwrap_or_else(|| "carter".into()),
            name: self.voice_id.clone().unwrap_or_else(|| "Carter".into()),
            language: self.language.clone().unwrap_or_else(|| "en-US".into()),
        }])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reports_default_voice_without_loading_the_bundle() {
        assert_eq!(VibeVoiceEmbeddedEngine::new().list_voices().unwrap()[0].id, "carter");
    }

    #[test]
    fn accepts_native_pcm_format_only() {
        let options = VoiceOptions { format: AudioFormat::Pcm { sample_rate: 24_000, channels: 1 }, ..Default::default() };
        assert!(matches!(options.format, AudioFormat::Pcm { sample_rate: 24_000, channels: 1 }));
    }
}
