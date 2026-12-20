//! Chatterbox Multilingual through the pinned, static mobile C ABI.
//!
//! The application downloads and validates a complete model bundle. This wrapper calls only
//! the patched `from_local` ABI; it cannot invoke Chatterbox's upstream downloader or a shell.

use crate::engine::{AudioFormat, VoiceEngine, VoiceInfo, VoiceOptions};
use crate::error::VoiceError;
use std::ffi::{c_char, c_int, c_void, CString};
use std::fs;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};

unsafe extern "C" {
    fn chatterbox_mobile_load(bundle_dir: *const c_char, error: *mut c_char, error_size: usize) -> *mut c_void;
    fn chatterbox_mobile_generate(
        context: *mut c_void,
        text: *const c_char,
        language: *const c_char,
        output_wav: *const c_char,
        error: *mut c_char,
        error_size: usize,
    ) -> c_int;
    fn chatterbox_mobile_unload(context: *mut c_void);
}

struct LoadedChatterbox(Mutex<*mut c_void>);

unsafe impl Send for LoadedChatterbox {}
unsafe impl Sync for LoadedChatterbox {}

impl Drop for LoadedChatterbox {
    fn drop(&mut self) {
        if let Ok(context) = self.0.get_mut() {
            if !context.is_null() {
                // SAFETY: the pointer was returned by chatterbox_mobile_load and is uniquely owned.
                unsafe { chatterbox_mobile_unload(*context) };
            }
        }
    }
}

/// App-store-safe Chatterbox Multilingual engine backed by a static local-bundle runner.
pub struct ChatterboxEmbeddedEngine {
    model_dir: Option<PathBuf>,
    voice_id: Option<String>,
    language: Option<String>,
    loaded: OnceLock<Result<LoadedChatterbox, String>>,
}

impl ChatterboxEmbeddedEngine {
    /// Create an unconfigured engine.
    pub fn new() -> Self {
        Self { model_dir: None, voice_id: None, language: None, loaded: OnceLock::new() }
    }
    /// Set the directory holding the fully downloaded local bundle.
    pub fn with_model_dir(mut self, path: PathBuf) -> Self { self.model_dir = Some(path); self }
    /// Set the display voice id for the bundle's default conditioning.
    pub fn with_voice_id(mut self, voice_id: Option<String>) -> Self { self.voice_id = voice_id; self }
    /// Set a default Chatterbox language id.
    pub fn with_language(mut self, language: Option<String>) -> Self { self.language = language; self }

    fn c_string(value: impl AsRef<[u8]>, label: &str) -> Result<CString, VoiceError> {
        CString::new(value.as_ref().to_vec())
            .map_err(|_| VoiceError::InvalidOption(format!("chatterbox_embedded: {label} contains a NUL byte")))
    }

    fn load(&self) -> Result<&LoadedChatterbox, VoiceError> {
        let loaded = self.loaded.get_or_init(|| {
            let Some(dir) = self.model_dir.as_ref().filter(|path| path.is_dir()) else {
                return Err("chatterbox_embedded: model_path must be an existing completed bundle directory".into());
            };
            let path = CString::new(dir.to_string_lossy().as_bytes())
                .map_err(|_| "chatterbox_embedded: model path contains a NUL byte".to_string())?;
            let mut error = [0 as c_char; 1024];
            let context = unsafe { chatterbox_mobile_load(path.as_ptr(), error.as_mut_ptr(), error.len()) };
            if context.is_null() {
                return Err(format!("chatterbox_embedded: {}", Self::error_message(&error)));
            }
            Ok(LoadedChatterbox(Mutex::new(context)))
        });
        loaded.as_ref().map_err(|message| VoiceError::BackendError(message.clone()))
    }

    fn error_message(buffer: &[c_char]) -> String {
        let bytes: Vec<u8> = buffer.iter().take_while(|&&byte| byte != 0).map(|&byte| byte as u8).collect();
        String::from_utf8_lossy(&bytes).into_owned()
    }

    fn output_path() -> PathBuf {
        let nonce = format!("{:x}", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos());
        std::env::temp_dir().join(format!("product-os-chatterbox-{nonce}.wav"))
    }

    fn language_id(language: &str) -> &str {
        language.split('-').next().filter(|id| !id.is_empty()).unwrap_or("en")
    }
}

impl Default for ChatterboxEmbeddedEngine { fn default() -> Self { Self::new() } }

impl VoiceEngine for ChatterboxEmbeddedEngine {
    fn synthesize(&self, text: &str, options: &VoiceOptions) -> Result<Vec<u8>, VoiceError> {
        if text.trim().is_empty() { return Err(VoiceError::InvalidOption("text must not be empty".into())); }
        if !matches!(options.format, AudioFormat::Wav) {
            return Err(VoiceError::InvalidOption("chatterbox_embedded outputs WAV only".into()));
        }
        let loaded = self.load()?;
        let text = Self::c_string(text, "text")?;
        let language = Self::c_string(Self::language_id(options.language.as_deref().or(self.language.as_deref()).unwrap_or("en")), "language")?;
        let output = Self::output_path();
        let output_c = Self::c_string(output.to_string_lossy().as_bytes(), "output path")?;
        let mut error = [0 as c_char; 1024];
        let context = loaded.0.lock().map_err(|_| VoiceError::SynthesisFailed("chatterbox_embedded: engine mutex poisoned".into()))?;
        let result = unsafe {
            chatterbox_mobile_generate(*context, text.as_ptr(), language.as_ptr(), output_c.as_ptr(), error.as_mut_ptr(), error.len())
        };
        if result != 0 {
            let _ = fs::remove_file(&output);
            return Err(VoiceError::SynthesisFailed(format!("chatterbox_embedded: {}", Self::error_message(&error))));
        }
        let wav = fs::read(&output).map_err(VoiceError::Io)?;
        let _ = fs::remove_file(&output);
        if !wav.starts_with(b"RIFF") { return Err(VoiceError::SynthesisFailed("chatterbox_embedded: native output was not WAV".into())); }
        Ok(wav)
    }

    fn list_voices(&self) -> Result<Vec<VoiceInfo>, VoiceError> {
        let id = self.voice_id.clone().unwrap_or_else(|| "chatterbox-default".into());
        Ok(vec![VoiceInfo { name: id.clone(), id, language: self.language.clone().unwrap_or_else(|| "en".into()) }])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reports_its_default_voice_without_loading_a_bundle() {
        assert_eq!(ChatterboxEmbeddedEngine::new().list_voices().unwrap()[0].id, "chatterbox-default");
    }
    #[test]
    fn reduces_bcp47_to_chatterbox_language_id() {
        assert_eq!(ChatterboxEmbeddedEngine::language_id("pt-BR"), "pt");
    }
}
