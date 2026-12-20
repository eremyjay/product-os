//! TTS backend implementations. Enable via feature flags:
//! `tts-kokoro`, `tts-sherpa`, `tts-xtts`, `tts-rhvoice`.

mod native_utils;
mod stub;

#[cfg(feature = "tts-kokoro")]
mod kokoro;
#[cfg(feature = "tts-rhvoice")]
mod rhvoice;
#[cfg(feature = "tts-sherpa")]
mod sherpa;
#[cfg(feature = "tts-xtts")]
mod xtts;

pub use stub::StubBackend;

#[cfg(feature = "tts-kokoro")]
pub use kokoro::KokoroBackend;
#[cfg(feature = "tts-rhvoice")]
pub use rhvoice::RhvoiceBackend;
#[cfg(feature = "tts-sherpa")]
pub use sherpa::SherpaBackend;
#[cfg(feature = "tts-xtts")]
pub use xtts::XttsBackend;

use crate::tts::{BackendId, TtsBackend, TtsError, TtsLoadOptions};
use std::path::Path;

/// Try to load a TTS backend from a directory. Uses detection or a configured backend hint.
pub fn load_backend_from_path(
    root_path: &Path,
    options: &TtsLoadOptions,
) -> Result<Box<dyn TtsBackend>, TtsError> {
    if !root_path.is_dir() {
        return Err(TtsError::Model(format!(
            "TTS root path is not a directory: {}",
            root_path.display()
        )));
    }
    let model_file = root_path.join("model.safetensors");
    let model_index = root_path.join("model.safetensors.index.json");
    let has_ref_wav = root_path.join("reference.wav").exists();
    let has_weights = model_file.exists() || model_index.exists();
    if !has_weights && !has_ref_wav {
        return Err(TtsError::Model(format!(
            "TTS directory has no model.safetensors, model.safetensors.index.json, or reference.wav: {}",
            root_path.display()
        )));
    }

    let hinted = options
        .backend_hint
        .as_deref()
        .and_then(BackendId::from_hint);
    if let Some(id) = hinted {
        if let Ok(b) = try_load_backend(root_path, options, id) {
            return Ok(b);
        }
        return Err(TtsError::Model(format!(
            "Requested backend '{}' is unavailable or misconfigured for {}",
            id.as_str(),
            root_path.display()
        )));
    }

    if let Some(id) = crate::tts::backend::detect_backend_from_path(root_path) {
        if let Ok(b) = try_load_backend(root_path, options, id) {
            return Ok(b);
        }
    }

    for id in [
        BackendId::Kokoro,
        BackendId::Sherpa,
        BackendId::Xtts,
        BackendId::Rhvoice,
    ] {
        if let Ok(b) = try_load_backend(root_path, options, id) {
            return Ok(b);
        }
    }

    let hint = "Enable one or more TTS features (tts-kokoro, tts-sherpa, tts-xtts, tts-rhvoice) and provide required local runtime/model assets.";
    Ok(Box::new(StubBackend::new(root_path, hint)))
}

fn try_load_backend(
    root_path: &Path,
    options: &TtsLoadOptions,
    backend: BackendId,
) -> Result<Box<dyn TtsBackend>, TtsError> {
    match backend {
        BackendId::Kokoro => {
            #[cfg(feature = "tts-kokoro")]
            {
                return KokoroBackend::load_from_path(root_path, options)
                    .map(|b| Box::new(b) as Box<dyn TtsBackend>);
            }
            #[cfg(not(feature = "tts-kokoro"))]
            return Err(TtsError::Model("kokoro feature is not enabled".into()));
        }
        BackendId::Sherpa => {
            #[cfg(feature = "tts-sherpa")]
            {
                return SherpaBackend::load_from_path(root_path, options)
                    .map(|b| Box::new(b) as Box<dyn TtsBackend>);
            }
            #[cfg(not(feature = "tts-sherpa"))]
            return Err(TtsError::Model("sherpa feature is not enabled".into()));
        }
        BackendId::Xtts => {
            #[cfg(feature = "tts-xtts")]
            {
                return XttsBackend::load_from_path(root_path, options)
                    .map(|b| Box::new(b) as Box<dyn TtsBackend>);
            }
            #[cfg(not(feature = "tts-xtts"))]
            return Err(TtsError::Model("xtts feature is not enabled".into()));
        }
        BackendId::Rhvoice => {
            #[cfg(feature = "tts-rhvoice")]
            {
                return RhvoiceBackend::load_from_path(root_path, options)
                    .map(|b| Box::new(b) as Box<dyn TtsBackend>);
            }
            #[cfg(not(feature = "tts-rhvoice"))]
            return Err(TtsError::Model("rhvoice feature is not enabled".into()));
        }
        BackendId::Stub => Err(TtsError::Model("stub backend cannot be requested".into())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk_temp_dir(name: &str) -> std::path::PathBuf {
        let p = std::env::temp_dir().join(format!(
            "pos-models-tts-dispatch-{name}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        std::fs::create_dir_all(&p).expect("create temp dir");
        p
    }

    #[test]
    fn backend_hint_takes_precedence() {
        let dir = mk_temp_dir("hint");
        // Assets for both candidate backends.
        std::fs::write(dir.join("kokoro.onnx"), b"x").expect("write kokoro");
        std::fs::write(dir.join("model.onnx"), b"x").expect("write sherpa model");
        std::fs::write(dir.join("tokens.txt"), b"x").expect("write sherpa tokens");
        let options = TtsLoadOptions {
            backend_hint: Some("sherpa".into()),
            ..Default::default()
        };
        let engine = load_backend_from_path(&dir, &options).expect("load backend");
        assert_eq!(engine.backend_id(), BackendId::Sherpa);
    }
}
