//! CosyVoice3 through the pinned static C++/GGML core.
//!
//! The bundle contains a converted `model.gguf` and a pre-encoded
//! `prompt_speech.gguf`; both are data files. The runner is statically linked
//! and returns PCM through a synchronous callback.

use crate::engine::{pcm_to_wav, AudioFormat, VoiceEngine, VoiceInfo, VoiceOptions};
use crate::error::VoiceError;
use std::ffi::{c_char, c_float, c_uint, c_void, CString};
use std::path::{Path, PathBuf};

type CosyHandle = *mut c_void;
type PcmCallback = unsafe extern "C" fn(*const c_float, c_uint, *mut c_void) -> bool;

unsafe extern "C" {
    fn cosyvoice_init_backend();
    fn cosyvoice_load_from_file(filename: *const c_char) -> CosyHandle;
    fn cosyvoice_free(ctx: CosyHandle);
    fn cosyvoice_prompt_speech_load_from_file(filename: *const c_char) -> CosyHandle;
    fn cosyvoice_prompt_speech_free(prompt: CosyHandle);
    fn cosyvoice_prompt_init_from_prompt_speech(ctx: CosyHandle, prompt: CosyHandle) -> CosyHandle;
    fn cosyvoice_prompt_free(prompt: CosyHandle);
    fn cosyvoice_tts_context_new(ctx: CosyHandle, prompt: CosyHandle) -> CosyHandle;
    fn cosyvoice_tts_context_free(ctx: CosyHandle);
    fn cosyvoice_tts_zero_shot_stream(ctx: CosyHandle, text: *const c_char, speed: c_float, callback: PcmCallback, user: *mut c_void) -> bool;
    fn cosyvoice_get_sample_rate(ctx: CosyHandle) -> c_uint;
}

/// App-store-safe CosyVoice3 engine backed by the pinned static runner.
pub struct CosyVoiceEmbeddedEngine { model_dir: Option<PathBuf>, voice_id: Option<String>, language: Option<String> }

impl CosyVoiceEmbeddedEngine {
    /// Create an unconfigured engine.
    pub fn new() -> Self { Self { model_dir: None, voice_id: None, language: None } }
    /// Set the completed local model bundle directory.
    pub fn with_model_dir(mut self, path: PathBuf) -> Self { self.model_dir = Some(path); self }
    /// Set the display voice identifier.
    pub fn with_voice_id(mut self, id: Option<String>) -> Self { self.voice_id = id; self }
    /// Set the display language tag.
    pub fn with_language(mut self, language: Option<String>) -> Self { self.language = language; self }

    fn c_path(path: &Path) -> Result<CString, VoiceError> {
        CString::new(path.to_string_lossy().as_bytes()).map_err(|_| VoiceError::InvalidOption("cosyvoice_embedded: path contains a NUL byte".into()))
    }
    fn bundle(&self) -> Result<(PathBuf, PathBuf), VoiceError> {
        let dir = self.model_dir.as_ref().filter(|p| p.is_dir()).ok_or_else(|| VoiceError::InvalidOption("cosyvoice_embedded: model_path must be a bundle directory".into()))?;
        let model = dir.join("model.gguf");
        let prompt = dir.join("prompt_speech.gguf");
        if !model.is_file() || !prompt.is_file() { return Err(VoiceError::InvalidOption("cosyvoice_embedded requires model.gguf and prompt_speech.gguf".into())); }
        Ok((model, prompt))
    }
    unsafe extern "C" fn collect(samples: *const c_float, count: c_uint, user: *mut c_void) -> bool {
        if samples.is_null() || user.is_null() { return false; }
        let out = unsafe { &mut *(user as *mut Vec<u8>) };
        for value in unsafe { std::slice::from_raw_parts(samples, count as usize) } {
            let pcm = (value.clamp(-1.0, 1.0) * i16::MAX as f32).round() as i16;
            out.extend_from_slice(&pcm.to_le_bytes());
        }
        true
    }
}
impl Default for CosyVoiceEmbeddedEngine { fn default() -> Self { Self::new() } }

impl VoiceEngine for CosyVoiceEmbeddedEngine {
    fn synthesize(&self, text: &str, options: &VoiceOptions) -> Result<Vec<u8>, VoiceError> {
        if text.trim().is_empty() { return Err(VoiceError::InvalidOption("text must not be empty".into())); }
        let (model, prompt_file) = self.bundle()?;
        let (model, prompt_file, text) = (Self::c_path(&model)?, Self::c_path(&prompt_file)?, CString::new(text).map_err(|_| VoiceError::InvalidOption("text must not contain a NUL byte".into()))?);
        unsafe { cosyvoice_init_backend(); }
        let model_ctx = unsafe { cosyvoice_load_from_file(model.as_ptr()) };
        if model_ctx.is_null() { return Err(VoiceError::BackendError("cosyvoice_embedded: model load failed".into())); }
        let prompt_speech = unsafe { cosyvoice_prompt_speech_load_from_file(prompt_file.as_ptr()) };
        if prompt_speech.is_null() { unsafe { cosyvoice_free(model_ctx) }; return Err(VoiceError::BackendError("cosyvoice_embedded: prompt load failed".into())); }
        let prompt = unsafe { cosyvoice_prompt_init_from_prompt_speech(model_ctx, prompt_speech) };
        let tts = if prompt.is_null() { std::ptr::null_mut() } else { unsafe { cosyvoice_tts_context_new(model_ctx, prompt) } };
        if tts.is_null() { unsafe { cosyvoice_prompt_free(prompt); cosyvoice_prompt_speech_free(prompt_speech); cosyvoice_free(model_ctx) }; return Err(VoiceError::BackendError("cosyvoice_embedded: synthesis context creation failed".into())); }
        let sample_rate = unsafe { cosyvoice_get_sample_rate(model_ctx) };
        let mut pcm = Vec::new();
        let ok = unsafe { cosyvoice_tts_zero_shot_stream(tts, text.as_ptr(), 1.0, Self::collect, (&mut pcm as *mut Vec<u8>).cast()) };
        unsafe { cosyvoice_tts_context_free(tts); cosyvoice_prompt_free(prompt); cosyvoice_prompt_speech_free(prompt_speech); cosyvoice_free(model_ctx); }
        if !ok || pcm.is_empty() { return Err(VoiceError::SynthesisFailed("cosyvoice_embedded: native generation produced no PCM".into())); }
        match options.format { AudioFormat::Wav => Ok(pcm_to_wav(&pcm, sample_rate)), AudioFormat::Pcm { sample_rate: requested, channels: 1 } if requested == sample_rate => Ok(pcm), _ => Err(VoiceError::InvalidOption(format!("cosyvoice_embedded outputs {sample_rate} Hz mono PCM only"))) }
    }
    fn list_voices(&self) -> Result<Vec<VoiceInfo>, VoiceError> { Ok(vec![VoiceInfo { id: self.voice_id.clone().unwrap_or_else(|| "default".into()), name: self.voice_id.clone().unwrap_or_else(|| "CosyVoice".into()), language: self.language.clone().unwrap_or_else(|| "en-US".into()) }]) }
}

#[cfg(test)]
mod tests { use super::*; #[test] fn default_voice_needs_no_bundle() { assert_eq!(CosyVoiceEmbeddedEngine::new().list_voices().unwrap()[0].id, "default"); } }
