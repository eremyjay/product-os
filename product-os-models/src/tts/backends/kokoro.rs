use super::native_utils::require_any;
use crate::tts::backend::{BackendCapabilities, BackendId, TtsVoiceInfo};
use crate::tts::{TtsBackend, TtsError, TtsLoadOptions};
use ort::session::Session;
use ort::value::Tensor;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

const KOKORO_SAMPLE_RATE: u32 = 24_000;
const KOKORO_STYLE_DIM: usize = 256;
const KOKORO_MAX_PHONEMES: usize = 510;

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

fn read_voice_style(voice_path: &Path, phoneme_count: usize) -> Result<Vec<f32>, TtsError> {
    let bytes = fs::read(voice_path).map_err(|e| {
        TtsError::Model(format!(
            "kokoro: failed to read voice asset {}: {e}",
            voice_path.display()
        ))
    })?;
    if bytes.len() % 4 != 0 {
        return Err(TtsError::Model(format!(
            "kokoro: invalid voice asset length for {}",
            voice_path.display()
        )));
    }
    let floats: Vec<f32> = bytes
        .chunks_exact(4)
        .map(|chunk| f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]))
        .collect();
    if floats.is_empty() || floats.len() % KOKORO_STYLE_DIM != 0 {
        return Err(TtsError::Model(format!(
            "kokoro: voice asset {} does not contain {}-dim style rows",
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

fn resolve_voice_path(root: &Path, voice_id: &str) -> Result<PathBuf, TtsError> {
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
    Err(TtsError::Model(format!(
        "kokoro: missing voice asset for '{voice_id}'. Expected voices/{voice_id}.bin or voice.bin under {}",
        root.display()
    )))
}

/// Kokoro ONNX backend driven via local native CLI runtime.
pub struct KokoroBackend {
    root: PathBuf,
    voice_path: PathBuf,
    voice_id: String,
    language: String,
    session: Arc<Mutex<Session>>,
}

impl KokoroBackend {
    pub fn load_from_path(root: &Path, options: &TtsLoadOptions) -> Result<Self, TtsError> {
        let model_path = require_any(root, &["kokoro.onnx", "model.onnx"], "kokoro")?;
        let voice_id = options
            .voice_id
            .clone()
            .unwrap_or_else(|| "af_sarah".into());
        let voice_path = resolve_voice_path(root, &voice_id)?;
        let session = Session::builder()
            .map_err(|e| TtsError::Model(format!("kokoro: session builder failed: {e}")))?
            .commit_from_file(&model_path)
            .map_err(|e| {
                TtsError::Model(format!(
                    "kokoro: failed to load ONNX model {}: {e}",
                    model_path.display()
                ))
            })?;
        Ok(Self {
            root: root.to_path_buf(),
            voice_path,
            voice_id,
            language: normalize_voice_language(options.language.as_deref().unwrap_or("en-US")),
            session: Arc::new(Mutex::new(session)),
        })
    }
}

impl TtsBackend for KokoroBackend {
    fn synthesize(&self, text: &str) -> Result<(Vec<f32>, u32), TtsError> {
        if text.trim().is_empty() {
            return Err(TtsError::Synthesis("kokoro: text must not be empty".into()));
        }
        // BCP-47 through `text_to_phonemes` (espeak-rs maps e.g. en-GB → `gmw/en`).
        let lang = self.language.trim();
        let lang = if lang.is_empty() { "en-US" } else { lang };
        let phonemes = espeak_rs::text_to_phonemes(text, lang, None, true, false)
            .map_err(|e| TtsError::Synthesis(format!("kokoro: phonemization failed: {e}")))?
            .join(" ");
        let token_ids = tokenize_phonemes(&phonemes, default_kokoro_vocab());
        if token_ids.len() <= 2 {
            return Err(TtsError::Synthesis(
                "kokoro: phonemization produced no supported tokens".into(),
            ));
        }

        let style = read_voice_style(&self.voice_path, token_ids.len())?;
        let session = self
            .session
            .lock()
            .map_err(|_| TtsError::Synthesis("kokoro: session lock poisoned".into()))?;
        let id_tensor = Tensor::<i64>::from_array((vec![1, token_ids.len()], token_ids))
            .map_err(|e| TtsError::Synthesis(format!("kokoro: input_ids tensor failed: {e}")))?;
        let style_tensor = Tensor::<f32>::from_array((vec![1, KOKORO_STYLE_DIM], style))
            .map_err(|e| TtsError::Synthesis(format!("kokoro: style tensor failed: {e}")))?;
        let speed_tensor = Tensor::<f32>::from_array((vec![1], vec![1.0f32]))
            .map_err(|e| TtsError::Synthesis(format!("kokoro: speed tensor failed: {e}")))?;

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
            .map_err(|e| TtsError::Synthesis(format!("kokoro: ONNX run failed: {e}")))?;
        let output_name = session
            .outputs
            .first()
            .map(|o| o.name.as_str())
            .unwrap_or("output");
        let output = outputs
            .get(output_name)
            .ok_or_else(|| TtsError::Synthesis("kokoro: model produced no outputs".into()))?;
        let (_, samples) = output.try_extract_raw_tensor::<f32>().map_err(|e| {
            TtsError::Synthesis(format!("kokoro: failed to read output tensor: {e}"))
        })?;
        Ok((samples.to_vec(), KOKORO_SAMPLE_RATE))
    }

    fn sample_rate(&self) -> u32 {
        KOKORO_SAMPLE_RATE
    }

    fn backend_id(&self) -> BackendId {
        BackendId::Kokoro
    }

    fn capabilities(&self) -> BackendCapabilities {
        BackendCapabilities {
            backend: BackendId::Kokoro,
            supports_voice_cloning: false,
            supports_multilingual: true,
            required_assets: vec!["kokoro.onnx|model.onnx", "voices/<voice>.bin|voice.bin"],
            runtime_notes: vec!["Uses embedded ONNX Runtime plus eSpeak phonemization"],
        }
    }

    fn list_voices(&self) -> Result<Vec<TtsVoiceInfo>, TtsError> {
        let mut voices = discover_voice_paths(&self.root)
            .into_iter()
            .filter_map(|path| {
                path.file_stem()
                    .and_then(|stem| stem.to_str())
                    .map(|id| TtsVoiceInfo {
                        id: id.to_string(),
                        name: id.replace('_', " "),
                        language: self.language.clone(),
                    })
            })
            .collect::<Vec<_>>();
        if voices.is_empty() {
            voices.push(TtsVoiceInfo {
                id: self.voice_id.clone(),
                name: self.voice_id.replace('_', " "),
                language: self.language.clone(),
            });
        }
        Ok(voices)
    }
}
