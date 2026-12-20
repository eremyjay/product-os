//! Sherpa-ONNX offline TTS (VITS) via the upstream C API, linked against the same
//! ONNX Runtime as `ort` / Piper / Kokoro (`SHERPA_ONNX_LIB_DIR` + merged static libs).

use super::sherpa_onnx_ffi::{
    SherpaOnnxCreateOfflineTts, SherpaOnnxDestroyOfflineTts,
    SherpaOnnxDestroyOfflineTtsGeneratedAudio, SherpaOnnxGenerationConfig, SherpaOnnxOfflineTts,
    SherpaOnnxOfflineTtsConfig, SherpaOnnxOfflineTtsGenerateWithConfig,
    SherpaOnnxOfflineTtsModelConfig, SherpaOnnxOfflineTtsNumSpeakers,
    SherpaOnnxOfflineTtsVitsModelConfig,
};
use crate::engine::{AudioFormat, VoiceEngine, VoiceInfo, VoiceOptions};
use crate::error::VoiceError;
use std::ffi::CString;
#[cfg(unix)]
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

fn path_to_cstring(p: &Path) -> Result<CString, VoiceError> {
    #[cfg(unix)]
    {
        return CString::new(p.as_os_str().as_bytes()).map_err(|_| {
            VoiceError::InvalidOption(format!(
                "sherpa_embedded: path contains NUL byte: {}",
                p.display()
            ))
        });
    }
    #[cfg(not(unix))]
    {
        let s = p.to_str().ok_or_else(|| {
            VoiceError::InvalidOption(format!(
                "sherpa_embedded: path is not valid UTF-8: {}",
                p.display()
            ))
        })?;
        CString::new(s.as_bytes()).map_err(|_| {
            VoiceError::InvalidOption(format!(
                "sherpa_embedded: path contains NUL byte: {}",
                p.display()
            ))
        })
    }
}

fn require_file(root: &Path, names: &[&str], label: &str) -> Result<PathBuf, VoiceError> {
    for n in names {
        let p = root.join(n);
        if p.is_file() {
            return Ok(p);
        }
    }
    Err(VoiceError::BackendError(format!(
        "sherpa_embedded: {label}: expected one of [{}] under {}",
        names.join(", "),
        root.display()
    )))
}

/// Sherpa needs an explicit eSpeak data directory in its VITS configuration.
/// Prefer a model-local copy, then reuse the process-wide mobile location set by
/// the Capacitor bridge for Kokoro/Piper.  This keeps every eSpeak-dependent
/// local backend on the same verified resource rather than silently passing a
/// null path to Sherpa.
fn resolve_espeak_data_dir(root: &Path) -> Option<PathBuf> {
    let model_local = root.join("espeak-ng-data");
    if model_local.is_dir() {
        return Some(model_local);
    }
    for variable in [
        "PIPER_ESPEAKNG_DATA_DIRECTORY",
        "PIPER_ESPEAK_DATA_DIRECTORY",
        "ESPEAK_DATA_PATH",
    ] {
        let Ok(parent) = std::env::var(variable) else {
            continue;
        };
        let parent = PathBuf::from(parent);
        let candidate = parent.join("espeak-ng-data");
        if candidate.is_dir() {
            return Some(candidate);
        }
        // Accept a direct data-directory value too for compatibility with hosts
        // that set ESPEAK_DATA_PATH to the directory itself.
        if parent.join("phontab").is_file() {
            return Some(parent);
        }
    }
    None
}

struct LoadedState {
    _strings: Vec<CString>,
    tts: *const SherpaOnnxOfflineTts,
    default_sid: i32,
}

impl LoadedState {
    fn tts_ptr(&self) -> *const SherpaOnnxOfflineTts {
        self.tts
    }
}

unsafe impl Send for LoadedState {}

impl Drop for LoadedState {
    fn drop(&mut self) {
        if !self.tts.is_null() {
            unsafe { SherpaOnnxDestroyOfflineTts(self.tts) };
            self.tts = std::ptr::null();
        }
    }
}

/// Embedded Sherpa-ONNX offline TTS (VITS pack: `model.onnx` + `tokens.txt` + optional `lexicon.txt`).
pub struct SherpaEmbeddedEngine {
    model_dir: Option<PathBuf>,
    voice_id: Option<String>,
    language: Option<String>,
    loaded: OnceLock<Result<Mutex<LoadedState>, String>>,
}

impl SherpaEmbeddedEngine {
    /// New engine; configure `model_dir` before synthesis.
    pub fn new() -> Self {
        Self {
            model_dir: None,
            voice_id: None,
            language: None,
            loaded: OnceLock::new(),
        }
    }

    /// Model asset directory (same cache layout as Kokoro: `tts-models/models_tts/<id>/`).
    pub fn with_model_dir(mut self, path: PathBuf) -> Self {
        self.model_dir = Some(path);
        self
    }

    /// Default speaker id (`sid`) for multi-speaker VITS; parsed from manifest `voice_id` when numeric.
    pub fn with_voice_id(mut self, id: Option<String>) -> Self {
        self.voice_id = id;
        self
    }

    /// Language label for [VoiceInfo] only (Sherpa VITS uses model-internal language).
    pub fn with_language(mut self, lang: Option<String>) -> Self {
        self.language = lang;
        self
    }

    fn root_dir(&self) -> Result<&Path, VoiceError> {
        self.model_dir.as_deref().ok_or_else(|| {
            VoiceError::InvalidOption(
                "sherpa_embedded requires model_path (directory with model.onnx and tokens.txt)."
                    .into(),
            )
        })
    }

    fn parse_default_sid(&self) -> i32 {
        self.voice_id
            .as_deref()
            .and_then(|s| s.trim().parse::<i32>().ok())
            .unwrap_or(0)
    }

    fn load(&self) -> Result<&Mutex<LoadedState>, VoiceError> {
        let res = self.loaded.get_or_init(|| self.load_inner());
        res.as_ref()
            .map_err(|e| VoiceError::BackendError(e.clone()))
    }

    fn load_inner(&self) -> Result<Mutex<LoadedState>, String> {
        // Ensure the Rust `ort` crate can resolve the C API (OrtGetApiBase/GetApi) before Sherpa’s
        // C++ Ort::Env. Misaligned ORT source vs libonnxruntime (see `build-ort-ios.sh` tag pin) can
        // otherwise segfault in Ort::Env.
        ort::environment::get_environment()
            .map_err(|e| format!("sherpa_embedded: onnx runtime (ort) init failed: {e}"))?;
        let root = self
            .model_dir
            .clone()
            .filter(|p| p.is_dir())
            .ok_or_else(|| "sherpa_embedded: model_dir missing or not a directory".to_string())?;
        let model_path = require_file(&root, &["model.onnx", "vits-ljs.onnx"], "model")
            .map_err(|e| e.to_string())?;
        let tokens_path =
            require_file(&root, &["tokens.txt"], "tokens").map_err(|e| e.to_string())?;
        let lexicon_path = root.join("lexicon.txt");
        let data_dir = resolve_espeak_data_dir(&root);
        let model_c = path_to_cstring(&model_path).map_err(|e| e.to_string())?;
        let tokens_c = path_to_cstring(&tokens_path).map_err(|e| e.to_string())?;
        let lex_c = if lexicon_path.is_file() {
            Some(path_to_cstring(&lexicon_path).map_err(|e| e.to_string())?)
        } else {
            None
        };
        let data_c = data_dir
            .as_deref()
            .map(|path| path_to_cstring(path).map_err(|e| e.to_string()))
            .transpose()?;
        let provider_c = CString::new("cpu").map_err(|e| e.to_string())?;
        let lex_ptr = lex_c.as_ref().map_or(std::ptr::null(), |c| c.as_ptr());
        let data_ptr = data_c.as_ref().map_or(std::ptr::null(), |c| c.as_ptr());
        let mut strings: Vec<CString> = vec![model_c, tokens_c, provider_c];
        if let Some(c) = lex_c {
            strings.push(c);
        }
        if let Some(c) = data_c {
            strings.push(c);
        }
        let model_ptr = strings[0].as_ptr();
        let tokens_ptr = strings[1].as_ptr();
        let provider_ptr = strings[2].as_ptr();

        let vits = SherpaOnnxOfflineTtsVitsModelConfig {
            model: model_ptr,
            lexicon: lex_ptr,
            tokens: tokens_ptr,
            data_dir: data_ptr,
            noise_scale: 0.667,
            noise_scale_w: 0.8,
            length_scale: 1.0,
            dict_dir: std::ptr::null(),
        };
        let model = SherpaOnnxOfflineTtsModelConfig {
            vits,
            num_threads: 2,
            debug: 0,
            provider: provider_ptr,
            matcha: unsafe { std::mem::zeroed() },
            kokoro: unsafe { std::mem::zeroed() },
            kitten: unsafe { std::mem::zeroed() },
            zipvoice: unsafe { std::mem::zeroed() },
            pocket: unsafe { std::mem::zeroed() },
            supertonic: unsafe { std::mem::zeroed() },
        };
        let cfg = SherpaOnnxOfflineTtsConfig {
            model,
            rule_fsts: std::ptr::null(),
            max_num_sentences: 2,
            rule_fars: std::ptr::null(),
            silence_scale: 0.2,
        };
        let tts = unsafe { SherpaOnnxCreateOfflineTts(&cfg) };
        if tts.is_null() {
            return Err("sherpa_embedded: SherpaOnnxCreateOfflineTts returned null (check model paths and ORT)".into());
        }
        Ok(Mutex::new(LoadedState {
            _strings: strings,
            tts,
            default_sid: self.parse_default_sid(),
        }))
    }

    fn f32_samples_to_pcm_i16(samples: &[f32]) -> Vec<u8> {
        samples
            .iter()
            .flat_map(|&x| {
                let x = x.clamp(-1.0, 1.0);
                let s = (x * f32::from(i16::MAX)).round() as i16;
                s.to_le_bytes()
            })
            .collect()
    }
}

impl Default for SherpaEmbeddedEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl VoiceEngine for SherpaEmbeddedEngine {
    fn synthesize(&self, text: &str, options: &VoiceOptions) -> Result<Vec<u8>, VoiceError> {
        if text.trim().is_empty() {
            return Err(VoiceError::InvalidOption("text must not be empty".into()));
        }
        let state = self.load()?.lock().map_err(|_| {
            VoiceError::SynthesisFailed("sherpa_embedded: engine mutex poisoned".into())
        })?;
        let sid = options
            .voice_id
            .as_deref()
            .and_then(|s| s.trim().parse::<i32>().ok())
            .unwrap_or(state.default_sid);
        let text_c = CString::new(text).map_err(|_| {
            VoiceError::InvalidOption("sherpa_embedded: text must not contain NUL".into())
        })?;
        let gen = SherpaOnnxGenerationConfig {
            silence_scale: 0.2,
            speed: 1.0,
            sid,
            reference_audio: std::ptr::null(),
            reference_audio_len: 0,
            reference_sample_rate: 0,
            reference_text: std::ptr::null(),
            num_steps: 0,
            extra: std::ptr::null(),
        };
        let audio = unsafe {
            SherpaOnnxOfflineTtsGenerateWithConfig(
                state.tts_ptr(),
                text_c.as_ptr(),
                &gen,
                None,
                std::ptr::null_mut(),
            )
        };
        if audio.is_null() {
            return Err(VoiceError::SynthesisFailed(
                "sherpa_embedded: generation returned null".into(),
            ));
        }
        let (pcm, rate) = unsafe {
            let slice = std::slice::from_raw_parts((*audio).samples, (*audio).n as usize);
            let pcm = Self::f32_samples_to_pcm_i16(slice);
            let rate = (*audio).sample_rate;
            SherpaOnnxDestroyOfflineTtsGeneratedAudio(audio);
            (pcm, rate)
        };
        let sample_rate = rate as u32;
        match &options.format {
            AudioFormat::Wav => Ok(crate::engine::pcm_to_wav(&pcm, sample_rate)),
            AudioFormat::Pcm { .. } => Ok(pcm),
        }
    }

    fn list_voices(&self) -> Result<Vec<VoiceInfo>, VoiceError> {
        let _ = self.root_dir()?;
        let lang = self.language.clone().unwrap_or_else(|| "en-US".into());
        let state = self.load()?.lock().map_err(|_| {
            VoiceError::SynthesisFailed("sherpa_embedded: engine mutex poisoned".into())
        })?;
        let n = unsafe { SherpaOnnxOfflineTtsNumSpeakers(state.tts_ptr()) }.max(1);
        let mut out = Vec::new();
        for sid in 0..n {
            out.push(VoiceInfo {
                id: format!("{sid}"),
                name: format!("Speaker {sid}"),
                language: lang.clone(),
            });
        }
        Ok(out)
    }
}
