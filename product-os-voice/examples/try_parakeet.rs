//! Run a host-packaged local NVIDIA Parakeet TDT v3 runner.
//!
//! The runner must accept `--model <path> [--language <tag>] [--hotword <term>] <audio-path>`
//! and write the final transcript to stdout.

use product_os_voice::{ParakeetCommandTranscriber, SpeechTranscriber, TranscriptionRequest};
use std::path::PathBuf;

fn required_env(name: &str) -> Result<String, String> {
    std::env::var(name).map_err(|_| format!("{name} must be set"))
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let runner = required_env("PRODUCT_OS_PARAKEET_RUNNER")?;
    let model = required_env("PRODUCT_OS_PARAKEET_MODEL")?;
    let audio = required_env("PRODUCT_OS_PARAKEET_AUDIO")?;
    let language = std::env::var("PRODUCT_OS_PARAKEET_LANGUAGE").ok();
    let transcriber = ParakeetCommandTranscriber::new(runner, model);
    let result = transcriber.transcribe(&TranscriptionRequest {
        audio_path: PathBuf::from(audio),
        language,
        hotwords: Vec::new(),
    })?;
    println!("{}", result.text);
    Ok(())
}
