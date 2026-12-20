//! Integration tests for voice synthesis.
//!
//! Default `cargo test` does not require Piper, eSpeak, or cloud credentials.
//! Set `PRODUCT_OS_VOICE_INTEGRATION=1` (and e.g. `PIPER_MODEL`) to run ignored synthesis tests.

#![cfg(any(
    feature = "piper",
    feature = "models_tts",
    feature = "espeak",
    feature = "edge_tts",
    feature = "aws_polly"
))]

#[cfg(feature = "piper")]
use product_os_voice::{PiperEngine, VoiceEngine, VoiceOptions};
#[cfg(feature = "piper")]
use std::path::PathBuf;

/// Asserts that `bytes` look like a valid WAV file (RIFF header, "WAVE", "data" chunk).
#[allow(dead_code)]
fn assert_valid_wav(bytes: &[u8]) {
    assert!(bytes.len() >= 44, "WAV must be at least 44 bytes");
    assert!(bytes.starts_with(b"RIFF"), "WAV must start with RIFF");
    assert_eq!(&bytes[8..12], b"WAVE");
    assert_eq!(&bytes[36..40], b"data");
    let data_len = u32::from_le_bytes([bytes[40], bytes[41], bytes[42], bytes[43]]);
    assert_eq!(
        bytes.len(),
        44 + data_len as usize,
        "WAV data length mismatch"
    );
}

#[test]
#[cfg(feature = "piper")]
fn create_engine_piper() {
    let engine = product_os_voice::create_engine("piper", None).expect("piper feature is enabled");
    let voices = engine.list_voices().expect("list_voices");
    assert!(!voices.is_empty());
}

#[test]
#[cfg(feature = "espeak")]
fn create_engine_espeak() {
    let engine =
        product_os_voice::create_engine("espeak", None).expect("espeak feature is enabled");
    // list_voices may fail if espeak-ng binary is not on PATH (e.g. in CI)
    if let Ok(voices) = engine.list_voices() {
        assert!(!voices.is_empty());
    }
}

#[test]
#[cfg(feature = "models_tts")]
fn create_engine_models_tts_aliases() {
    for name in ["models_tts", "model_tts", "tts"] {
        let engine = product_os_voice::create_engine(name, None)
            .unwrap_or_else(|e| panic!("failed to create engine {name}: {e}"));
        let voices = engine.list_voices().expect("list_voices");
        assert!(!voices.is_empty(), "expected non-empty voices for {name}");
    }
}

#[test]
#[cfg(feature = "models_tts")]
fn create_engine_models_tts_config_shapes() {
    let tmp = std::env::temp_dir();
    let configs = vec![
        product_os_voice::EngineConfig::ModelsTts {
            backend_hint: None,
            model_path: Some(tmp.clone()),
            hf_repo: None,
            voice_id: Some("default".into()),
            speaker_ref_path: None,
            language: Some("en-US".into()),
        },
        product_os_voice::EngineConfig::ModelsTts {
            backend_hint: Some("kokoro".into()),
            model_path: Some(tmp.clone()),
            hf_repo: Some("hexgrad/Kokoro-82M".into()),
            voice_id: Some("af_sarah".into()),
            speaker_ref_path: None,
            language: Some("en-US".into()),
        },
        product_os_voice::EngineConfig::ModelsTts {
            backend_hint: Some("sherpa".into()),
            model_path: Some(tmp.clone()),
            hf_repo: None,
            voice_id: Some("default".into()),
            speaker_ref_path: None,
            language: Some("en-US".into()),
        },
        product_os_voice::EngineConfig::ModelsTts {
            backend_hint: Some("xtts".into()),
            model_path: Some(tmp.clone()),
            hf_repo: None,
            voice_id: Some("default".into()),
            speaker_ref_path: Some(tmp.join("ref.wav")),
            language: Some("en".into()),
        },
        product_os_voice::EngineConfig::ModelsTts {
            backend_hint: Some("rhvoice".into()),
            model_path: Some(tmp),
            hf_repo: None,
            voice_id: Some("Alan".into()),
            speaker_ref_path: None,
            language: Some("en-US".into()),
        },
    ];
    for cfg in configs {
        let _engine =
            product_os_voice::create_engine("models_tts", Some(cfg)).expect("create models_tts");
    }
}

#[test]
#[cfg(feature = "edge_tts")]
fn create_engine_edge_tts() {
    if !product_os_voice::is_edge_tts_available(None) {
        return;
    }
    let engine = product_os_voice::create_engine("edge_tts", None).expect("edge_tts available");
    let voices = engine.list_voices().expect("list_voices");
    assert!(!voices.is_empty());
}

#[test]
#[cfg(feature = "aws_polly")]
fn create_engine_polly() {
    // Without credentials this may fail; we only check that the engine is created.
    let engine = product_os_voice::create_engine("polly", None);
    let _ = engine; // may be Ok or Err depending on env
}

#[test]
fn create_engine_unknown() {
    let result = product_os_voice::create_engine("unknown_engine", None);
    let err = match &result {
        Ok(_) => panic!("expected error for unknown engine"),
        Err(e) => e,
    };
    let msg = err.to_string();
    assert!(msg.contains("unknown") || msg.contains("disabled"));
}

#[test]
#[cfg(feature = "piper")]
fn synthesize_requires_model() {
    let engine = PiperEngine::new();
    let options = VoiceOptions::default();
    let result = engine.synthesize("hi", &options);
    assert!(result.is_err());
    let err = result.unwrap_err();
    assert!(err.to_string().to_lowercase().contains("model"));
}

#[test]
#[cfg(feature = "piper")]
#[ignore = "requires Piper binary and PIPER_MODEL or model path; run with PRODUCT_OS_VOICE_INTEGRATION=1"]
fn synthesize_end_to_end() {
    if std::env::var("PRODUCT_OS_VOICE_INTEGRATION").is_err() {
        return;
    }
    let model_path = std::env::var("PIPER_MODEL").ok();
    let model_path = match model_path {
        Some(p) => PathBuf::from(p),
        None => return,
    };
    if !model_path.exists() {
        return;
    }
    let engine = PiperEngine::new().with_model(model_path);
    let options = VoiceOptions::default();
    let result = engine.synthesize("Hello.", &options);
    assert!(result.is_ok(), "synthesis failed: {:?}", result.err());
    let bytes = result.unwrap();
    assert!(!bytes.is_empty());
    assert_valid_wav(&bytes);
}

#[test]
#[cfg(feature = "piper")]
fn is_piper_available_returns_bool() {
    let _: bool = product_os_voice::is_piper_available(None);
    let bad = std::path::Path::new("/nonexistent/piper-binary");
    assert!(!product_os_voice::is_piper_available(Some(bad)));
}

#[test]
#[cfg(feature = "espeak")]
fn is_espeak_available_returns_bool() {
    let _: bool = product_os_voice::is_espeak_available(None);
    let bad = std::path::Path::new("/nonexistent/espeak-ng");
    assert!(!product_os_voice::is_espeak_available(Some(bad)));
}

#[test]
#[cfg(feature = "edge_tts")]
fn is_edge_tts_available_returns_bool() {
    let _: bool = product_os_voice::is_edge_tts_available(None);
    let bad = std::path::Path::new("/nonexistent/edge-tts");
    assert!(!product_os_voice::is_edge_tts_available(Some(bad)));
}

#[test]
#[cfg(feature = "edge_tts")]
#[ignore = "requires edge-tts CLI; run with PRODUCT_OS_VOICE_INTEGRATION=1"]
fn edge_tts_synthesize_end_to_end() {
    if std::env::var("PRODUCT_OS_VOICE_INTEGRATION").is_err() {
        return;
    }
    if !product_os_voice::is_edge_tts_available(None) {
        return;
    }
    let engine = product_os_voice::create_engine("edge_tts", None).expect("edge_tts");
    let options = product_os_voice::VoiceOptions::default();
    let result = engine.synthesize("Hello.", &options);
    assert!(result.is_ok(), "synthesis failed: {:?}", result.err());
    let bytes = result.unwrap();
    assert!(!bytes.is_empty());
    assert_valid_wav(&bytes);
}
