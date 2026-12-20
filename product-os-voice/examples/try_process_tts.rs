//! Run a locally packaged Qwen3-TTS, Chatterbox, VibeVoice, or CosyVoice adapter.
//!
//! ```text
//! PRODUCT_OS_TTS_RUNNER=/absolute/path/to/runner \
//! PRODUCT_OS_TTS_MODEL_ID=qwen3-tts-0.6b \
//! PRODUCT_OS_TTS_MODEL_PATH=/absolute/path/to/model \
//! cargo run --example try_process_tts
//! ```

use product_os_voice::{create_engine, EngineConfig, VoiceOptions};
use std::path::PathBuf;

fn required_env(name: &str) -> Result<String, String> {
    std::env::var(name).map_err(|_| format!("{name} must be set"))
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let runner = PathBuf::from(required_env("PRODUCT_OS_TTS_RUNNER")?);
    let model_id = required_env("PRODUCT_OS_TTS_MODEL_ID")?;
    let model_path = PathBuf::from(required_env("PRODUCT_OS_TTS_MODEL_PATH")?);
    let text = std::env::var("PRODUCT_OS_TTS_TEXT").unwrap_or_else(|_| "Hello from Product OS.".into());
    let engine = create_engine(
        "process_tts",
        Some(EngineConfig::ProcessTts { command_path: runner, model_id, model_path }),
    )?;
    let wav = engine.synthesize(&text, &VoiceOptions::default())?;
    std::fs::write("try_process_tts_output.wav", wav)?;
    println!("Wrote try_process_tts_output.wav");
    Ok(())
}
