//! Qwen3-TTS in-process backend.
//!
//! This module is deliberately a narrow wrapper over the pinned C runtime's public API.
//! It never invokes its CLI, opens sockets, or downloads assets: the application owns model
//! acquisition and supplies a completed local model directory.

use crate::engine::{pcm_to_wav, AudioFormat, VoiceEngine, VoiceInfo, VoiceOptions};
use crate::error::VoiceError;
use std::ffi::{c_char, c_int, c_void, CString};
use std::path::PathBuf;
use std::ptr::NonNull;
use std::sync::{Mutex, Once, OnceLock};

const SAMPLE_RATE: u32 = 24_000;
const BUILTIN_VOICES: &[(&str, &str)] = &[
    ("ryan", "Ryan"), ("vivian", "Vivian"), ("serena", "Serena"),
    ("aiden", "Aiden"), ("eric", "Eric"), ("dylan", "Dylan"),
    ("uncle_fu", "Uncle Fu"), ("ono_anna", "Ono Anna"), ("sohee", "Sohee"),
];

#[repr(C)]
struct QwenTtsContext {
    _private: [u8; 0],
}

unsafe extern "C" {
    fn qwen_tts_load_ex(model_dir: *const c_char, silent: c_int, use_int8: c_int, use_int4: c_int) -> *mut QwenTtsContext;
    fn qwen_tts_unload(ctx: *mut QwenTtsContext);
    fn qwen_tts_set_speaker(ctx: *mut QwenTtsContext, speaker_id: c_int);
    fn qwen_tts_set_language(ctx: *mut QwenTtsContext, language: *const c_char);
    fn qwen_tts_speaker_id(name: *const c_char) -> c_int;
    fn qwen_init_threads();
    fn qwen_tts_generate(ctx: *mut QwenTtsContext, text: *const c_char, out: *mut *mut f32, count: *mut c_int) -> c_int;
}

struct LoadedQwen {
    context: Mutex<NonNull<QwenTtsContext>>,
}

// The C runtime context is never accessed concurrently: every call, including destruction,
// is serialized by `context`. Moving this owning wrapper between Rust threads is therefore safe.
unsafe impl Send for LoadedQwen {}
unsafe impl Sync for LoadedQwen {}

impl Drop for LoadedQwen {
    fn drop(&mut self) {
        if let Ok(context) = self.context.get_mut() {
            // SAFETY: context is created by qwen_tts_load_ex and uniquely owned here.
            unsafe { qwen_tts_unload(context.as_ptr()) };
        }
    }
}

/// App-store-safe Qwen3-TTS backend. Model loading and synthesis happen entirely in process.
pub struct QwenEmbeddedEngine {
    model_dir: Option<PathBuf>,
    voice_id: Option<String>,
    language: Option<String>,
    loaded: OnceLock<Result<LoadedQwen, String>>,
}

impl QwenEmbeddedEngine {
    /// Create an unconfigured Qwen engine.
    pub fn new() -> Self {
        Self { model_dir: None, voice_id: None, language: None, loaded: OnceLock::new() }
    }
    /// Set the downloaded Qwen CustomVoice model directory.
    pub fn with_model_dir(mut self, path: PathBuf) -> Self { self.model_dir = Some(path); self }
    /// Set the default built-in Qwen speaker id.
    pub fn with_voice_id(mut self, voice_id: Option<String>) -> Self { self.voice_id = voice_id; self }
    /// Set the default Qwen language name.
    pub fn with_language(mut self, language: Option<String>) -> Self { self.language = language; self }

    fn c_string(value: &str, field: &str) -> Result<CString, VoiceError> {
        CString::new(value).map_err(|_| VoiceError::InvalidOption(format!("qwen_embedded: {field} contains a NUL byte")))
    }

    fn load(&self) -> Result<&LoadedQwen, VoiceError> {
        let loaded = self.loaded.get_or_init(|| {
            let Some(model_dir) = self.model_dir.as_ref().filter(|path| path.is_dir()) else {
                return Err("qwen_embedded: model_path must be an existing model directory".into());
            };
            let path = CString::new(model_dir.to_string_lossy().as_bytes())
                .map_err(|_| "qwen_embedded: model path contains a NUL byte".to_string())?;
            // The runtime keeps its own worker pool. Initialize it once per process, rather
            // than spawning any process or using a platform-private background service.
            static INIT_THREADS: Once = Once::new();
            INIT_THREADS.call_once(|| unsafe { qwen_init_threads() });
            // INT8 reduces memory pressure substantially and is the recommended upstream mobile setting.
            let context = unsafe { qwen_tts_load_ex(path.as_ptr(), 1, 1, 0) };
            let context = NonNull::new(context).ok_or_else(|| "qwen_embedded: native runtime could not load the model".to_string())?;
            Ok(LoadedQwen { context: Mutex::new(context) })
        });
        loaded.as_ref().map_err(|message| VoiceError::BackendError(message.clone()))
    }

    fn pcm(samples: &[f32]) -> Vec<u8> {
        samples.iter().flat_map(|sample| {
            let value = (sample.clamp(-1.0, 1.0) * i16::MAX as f32).round() as i16;
            value.to_le_bytes()
        }).collect()
    }

    fn runtime_language(language: &str) -> &str {
        match language {
            "en" | "en-US" | "en-GB" => "English",
            "zh" | "zh-CN" | "zh-TW" => "Chinese",
            "ja" | "ja-JP" => "Japanese",
            "ko" | "ko-KR" => "Korean",
            "de" | "de-DE" => "German",
            "fr" | "fr-FR" => "French",
            "es" | "es-ES" => "Spanish",
            "it" | "it-IT" => "Italian",
            "pt" | "pt-BR" | "pt-PT" => "Portuguese",
            "ru" | "ru-RU" => "Russian",
            other => other,
        }
    }
}

impl Default for QwenEmbeddedEngine { fn default() -> Self { Self::new() } }

impl VoiceEngine for QwenEmbeddedEngine {
    fn synthesize(&self, text: &str, options: &VoiceOptions) -> Result<Vec<u8>, VoiceError> {
        if text.trim().is_empty() { return Err(VoiceError::InvalidOption("text must not be empty".into())); }
        let loaded = self.load()?;
        let context = loaded.context.lock().map_err(|_| VoiceError::SynthesisFailed("qwen_embedded: engine mutex poisoned".into()))?;
        let voice = options.voice_id.as_deref().or(self.voice_id.as_deref()).unwrap_or("ryan");
        let voice_c = Self::c_string(voice, "voice id")?;
        let speaker_id = unsafe { qwen_tts_speaker_id(voice_c.as_ptr()) };
        if speaker_id < 0 { return Err(VoiceError::InvalidOption(format!("qwen_embedded: unknown built-in speaker '{voice}'"))); }
        let language = Self::runtime_language(options.language.as_deref().or(self.language.as_deref()).unwrap_or("English"));
        let language_c = Self::c_string(language, "language")?;
        let text_c = Self::c_string(text, "text")?;
        unsafe {
            qwen_tts_set_speaker(context.as_ptr(), speaker_id);
            qwen_tts_set_language(context.as_ptr(), language_c.as_ptr());
            let mut samples: *mut f32 = std::ptr::null_mut();
            let mut count = 0;
            let result = qwen_tts_generate(context.as_ptr(), text_c.as_ptr(), &mut samples, &mut count);
            if result != 0 || samples.is_null() || count <= 0 {
                if !samples.is_null() {
                    libc::free(samples.cast::<c_void>());
                }
                return Err(VoiceError::SynthesisFailed(format!("qwen_embedded: native generation failed ({result})")));
            }
            let output = std::slice::from_raw_parts(samples, count as usize);
            let pcm = Self::pcm(output);
            libc::free(samples.cast::<c_void>());
            match options.format {
                AudioFormat::Wav => Ok(pcm_to_wav(&pcm, SAMPLE_RATE)),
                AudioFormat::Pcm { .. } => Ok(pcm),
            }
        }
    }

    fn list_voices(&self) -> Result<Vec<VoiceInfo>, VoiceError> {
        Ok(BUILTIN_VOICES.iter().map(|(id, name)| VoiceInfo {
            id: (*id).into(), name: (*name).into(), language: self.language.clone().unwrap_or_else(|| "en-US".into()),
        }).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn lists_the_preset_voices_without_loading_a_model() {
        assert_eq!(QwenEmbeddedEngine::new().list_voices().unwrap().len(), 9);
    }
}
