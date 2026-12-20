//! Kokoro TTS embedded backend (in-process ONNX via ort + eSpeak phonemization).
//!
//! Loads `kokoro.onnx` or `model.onnx` and voice `.bin` assets from a model directory,
//! same layout as the Kokoro pack used elsewhere in Product OS.

use crate::engine::{AudioFormat, VoiceEngine, VoiceInfo, VoiceOptions};
use crate::error::VoiceError;
use ort::session::Session;
use ort::value::Tensor;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

const KOKORO_SAMPLE_RATE: u32 = 24_000;
const KOKORO_STYLE_DIM: usize = 256;
const KOKORO_MAX_PHONEMES: usize = 510;

fn require_any(root: &Path, candidates: &[&str], label: &str) -> Result<PathBuf, VoiceError> {
    for name in candidates {
        let p = root.join(name);
        if p.is_file() {
            return Ok(p);
        }
    }
    Err(VoiceError::BackendError(format!(
        "{label}: missing required asset; expected one of [{}] under {}",
        candidates.join(", "),
        root.display()
    )))
}

fn default_kokoro_vocab() -> &'static HashMap<char, i64> {
    static VOCAB: OnceLock<HashMap<char, i64>> = OnceLock::new();
    VOCAB.get_or_init(|| {
        let raw: HashMap<String, i64> = serde_json::from_str(include_str!("kokoro_vocab.json"))
            .expect("embedded Kokoro vocab must be valid JSON");
        raw.into_iter()
            .filter_map(|(key, value)| key.chars().next().map(|ch| (ch, value)))
            .collect()
    })
}

fn normalize_voice_language(language: &str) -> String {
    let normalized = language.trim().to_ascii_lowercase();
    match normalized.as_str() {
        "en" | "en-us" | "en_us" => "en-US".into(),
        "en-gb" | "en_gb" | "en-uk" | "en_uk" => "en-GB".into(),
        "es" | "es-es" | "es_es" => "es-ES".into(),
        "fr" | "fr-fr" | "fr_fr" => "fr-FR".into(),
        "hi" | "hi-in" | "hi_in" => "hi-IN".into(),
        "it" | "it-it" | "it_it" => "it-IT".into(),
        "ja" | "ja-jp" | "ja_jp" => "ja-JP".into(),
        "pt" | "pt-br" | "pt_br" => "pt-BR".into(),
        "zh" | "zh-cn" | "zh_cn" | "cmn" => "zh-CN".into(),
        _ => "en-US".into(),
    }
}

fn tokenize_phonemes(phonemes: &str, vocab: &HashMap<char, i64>) -> Vec<i64> {
    let mut ids = Vec::with_capacity(phonemes.len() + 2);
    ids.push(0);
    for ch in phonemes.chars().take(KOKORO_MAX_PHONEMES) {
        if let Some(id) = vocab.get(&ch) {
            ids.push(*id);
        } else if ch.is_whitespace() {
            if let Some(space_id) = vocab.get(&' ') {
                ids.push(*space_id);
            }
        }
    }
    ids.push(0);
    ids
}

fn read_voice_style(voice_path: &Path, phoneme_count: usize) -> Result<Vec<f32>, VoiceError> {
    let bytes = fs::read(voice_path).map_err(|e| {
        VoiceError::BackendError(format!(
            "kokoro_embedded: failed to read voice asset {}: {e}",
            voice_path.display()
        ))
    })?;
    if bytes.len() % 4 != 0 {
        return Err(VoiceError::BackendError(format!(
            "kokoro_embedded: invalid voice asset length for {}",
            voice_path.display()
        )));
    }
    let floats: Vec<f32> = bytes
        .chunks_exact(4)
        .map(|chunk| f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]))
        .collect();
    if floats.is_empty() || floats.len() % KOKORO_STYLE_DIM != 0 {
        return Err(VoiceError::BackendError(format!(
            "kokoro_embedded: voice asset {} does not contain {}-dim style rows",
            voice_path.display(),
            KOKORO_STYLE_DIM
        )));
    }
    let rows = floats.len() / KOKORO_STYLE_DIM;
    let row = phoneme_count.min(rows.saturating_sub(1));
    let start = row * KOKORO_STYLE_DIM;
    Ok(floats[start..start + KOKORO_STYLE_DIM].to_vec())
}

fn discover_voice_paths(root: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let voices_dir = root.join("voices");
    if let Ok(entries) = fs::read_dir(&voices_dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|ext| ext.to_str()) == Some("bin") {
                out.push(path);
            }
        }
    }
    out.sort();
    out
}

fn resolve_voice_path(root: &Path, voice_id: &str) -> Result<PathBuf, VoiceError> {
    let candidates = [
        root.join("voices").join(format!("{voice_id}.bin")),
        root.join(format!("{voice_id}.bin")),
        root.join("voice.bin"),
    ];
    for candidate in candidates {
        if candidate.is_file() {
            return Ok(candidate);
        }
    }
    let available = discover_voice_paths(root);
    if let Some(first) = available.first() {
        return Ok(first.clone());
    }
    Err(VoiceError::BackendError(format!(
        "kokoro_embedded: missing voice asset for '{voice_id}'. Expected voices/{voice_id}.bin or voice.bin under {}",
        root.display()
    )))
}

struct LoadedState {
    root: PathBuf,
    voice_path: PathBuf,
    language: String,
    session: Mutex<Session>,
}

/// Kokoro embedded TTS engine (in-process ONNX + eSpeak phonemes).
pub struct KokoroEmbeddedEngine {
    model_dir: Option<PathBuf>,
    voice_id: Option<String>,
    language: Option<String>,
    loaded: OnceLock<Result<LoadedState, String>>,
}

impl KokoroEmbeddedEngine {
    /// New engine; set `model_dir` (and optional voice/language) before synthesis.
    pub fn new() -> Self {
        Self {
            model_dir: None,
            voice_id: None,
            language: None,
            loaded: OnceLock::new(),
        }
    }

    /// Root directory containing ONNX model and `voices/` (or `voice.bin`).
    pub fn with_model_dir(mut self, path: PathBuf) -> Self {
        self.model_dir = Some(path);
        self
    }

    /// Default voice id (e.g. `af_sarah`); falls back to first `.bin` under `voices/`.
    pub fn with_voice_id(mut self, id: Option<String>) -> Self {
        self.voice_id = id;
        self
    }

    /// BCP-47–style language tag for phonemization (e.g. `en-US`).
    pub fn with_language(mut self, lang: Option<String>) -> Self {
        self.language = lang;
        self
    }

    fn root_dir(&self) -> Result<&Path, VoiceError> {
        self.model_dir.as_deref().ok_or_else(|| {
            VoiceError::InvalidOption(
                "kokoro_embedded requires model_path (directory with kokoro.onnx and voices/)."
                    .into(),
            )
        })
    }

    fn load(&self) -> Result<&LoadedState, VoiceError> {
        let result = self.loaded.get_or_init(|| {
            let root = match &self.model_dir {
                Some(p) if p.is_dir() => p.clone(),
                Some(p) => {
                    return Err(format!(
                        "kokoro_embedded: model path is not a directory: {}",
                        p.display()
                    ));
                }
                None => {
                    return Err(
                        "kokoro_embedded: model_dir not set; pass model_path in config.".into(),
                    );
                }
            };
            let model_path = match require_any(&root, &["kokoro.onnx", "model.onnx"], "kokoro") {
                Ok(p) => p,
                Err(e) => return Err(e.to_string()),
            };
            let voice_id = self.voice_id.clone().unwrap_or_else(|| "af_sarah".into());
            let voice_path = match resolve_voice_path(&root, &voice_id) {
                Ok(p) => p,
                Err(e) => return Err(e.to_string()),
            };
            let language = normalize_voice_language(self.language.as_deref().unwrap_or("en-US"));
            let session = match Session::builder()
                .map_err(|e| format!("kokoro_embedded: session builder failed: {e}"))
                .and_then(|b| {
                    b.commit_from_file(&model_path).map_err(|e| {
                        format!(
                            "kokoro_embedded: failed to load ONNX {}: {e}",
                            model_path.display()
                        )
                    })
                }) {
                Ok(s) => s,
                Err(e) => return Err(e),
            };
            Ok(LoadedState {
                root,
                voice_path,
                language,
                session: Mutex::new(session),
            })
        });
        result
            .as_ref()
            .map_err(|e| VoiceError::BackendError(e.clone()))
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

impl Default for KokoroEmbeddedEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl VoiceEngine for KokoroEmbeddedEngine {
    fn synthesize(&self, text: &str, options: &VoiceOptions) -> Result<Vec<u8>, VoiceError> {
        if text.trim().is_empty() {
            return Err(VoiceError::InvalidOption("text must not be empty".into()));
        }
        let state = self.load()?;
        // Pass BCP-47 tags (e.g. en-GB) directly: `espeak_rs::text_to_phonemes` maps them to bundled
        // `SetVoiceByName` targets (UK → `gmw/en`, US → `en-us`, etc.).
        let lang = options
            .language
            .as_deref()
            .unwrap_or(state.language.as_str())
            .trim();
        let lang = if lang.is_empty() {
            state.language.as_str()
        } else {
            lang
        };
        let phonemes = espeak_rs::text_to_phonemes(text, lang, None, true, false)
            .map_err(|e| {
                VoiceError::SynthesisFailed(format!("kokoro_embedded: phonemization: {e}"))
            })?
            .join(" ");
        let phoneme_char_count = phonemes.chars().count();
        if phoneme_char_count > KOKORO_MAX_PHONEMES {
            #[cfg(debug_assertions)]
            eprintln!(
                "[kokoro_embedded] phoneme string will be truncated: {} chars (limit {}) — shorten chunk text in the app",
                phoneme_char_count,
                KOKORO_MAX_PHONEMES
            );
        }
        let token_ids = tokenize_phonemes(&phonemes, default_kokoro_vocab());
        if token_ids.len() <= 2 {
            return Err(VoiceError::SynthesisFailed(
                "kokoro_embedded: phonemization produced no supported tokens".into(),
            ));
        }
        let voice_path = if let Some(ref vid) = options.voice_id {
            resolve_voice_path(&state.root, vid)?
        } else {
            state.voice_path.clone()
        };
        let style = read_voice_style(&voice_path, token_ids.len())?;
        let session = state.session.lock().map_err(|_| {
            VoiceError::SynthesisFailed("kokoro_embedded: session lock poisoned".into())
        })?;
        let id_tensor =
            Tensor::<i64>::from_array((vec![1, token_ids.len()], token_ids)).map_err(|e| {
                VoiceError::SynthesisFailed(format!("kokoro_embedded: input_ids tensor: {e}"))
            })?;
        let style_tensor =
            Tensor::<f32>::from_array((vec![1, KOKORO_STYLE_DIM], style)).map_err(|e| {
                VoiceError::SynthesisFailed(format!("kokoro_embedded: style tensor: {e}"))
            })?;
        let speed_tensor = Tensor::<f32>::from_array((vec![1], vec![1.0f32])).map_err(|e| {
            VoiceError::SynthesisFailed(format!("kokoro_embedded: speed tensor: {e}"))
        })?;
        let input_ids_name = session
            .inputs
            .iter()
            .find(|input| input.name.contains("input"))
            .map(|input| input.name.clone())
            .unwrap_or_else(|| "input_ids".into());
        let style_name = session
            .inputs
            .iter()
            .find(|input| input.name.contains("style"))
            .map(|input| input.name.clone())
            .unwrap_or_else(|| "style".into());
        let speed_name = session
            .inputs
            .iter()
            .find(|input| input.name.contains("speed"))
            .map(|input| input.name.clone())
            .unwrap_or_else(|| "speed".into());
        let outputs = session
            .run(vec![
                (input_ids_name, id_tensor.into_dyn()),
                (style_name, style_tensor.into_dyn()),
                (speed_name, speed_tensor.into_dyn()),
            ])
            .map_err(|e| VoiceError::SynthesisFailed(format!("kokoro_embedded: ONNX run: {e}")))?;
        let output_name = session
            .outputs
            .first()
            .map(|o| o.name.as_str())
            .unwrap_or("output");
        let output = outputs.get(output_name).ok_or_else(|| {
            VoiceError::SynthesisFailed("kokoro_embedded: no output tensor".into())
        })?;
        let (_, samples) = output.try_extract_raw_tensor::<f32>().map_err(|e| {
            VoiceError::SynthesisFailed(format!("kokoro_embedded: read output: {e}"))
        })?;
        let pcm = Self::f32_samples_to_pcm_i16(samples);
        let sample_rate = KOKORO_SAMPLE_RATE;
        match &options.format {
            AudioFormat::Wav => Ok(crate::engine::pcm_to_wav(&pcm, sample_rate)),
            AudioFormat::Pcm { .. } => Ok(pcm),
        }
    }

    fn list_voices(&self) -> Result<Vec<VoiceInfo>, VoiceError> {
        let root = self.root_dir()?;
        let language = normalize_voice_language(self.language.as_deref().unwrap_or("en-US"));
        let default_voice = self.voice_id.clone().unwrap_or_else(|| "af_sarah".into());
        let mut voices = discover_voice_paths(root)
            .into_iter()
            .filter_map(|path| {
                path.file_stem()
                    .and_then(|stem| stem.to_str())
                    .map(|id| VoiceInfo {
                        id: id.to_string(),
                        name: id.replace('_', " "),
                        language: language.clone(),
                    })
            })
            .collect::<Vec<_>>();
        if voices.is_empty() {
            voices.push(VoiceInfo {
                id: default_voice.clone(),
                name: default_voice.replace('_', " "),
                language,
            });
        }
        Ok(voices)
    }
}
