//! Example: synthesize speech using the `models_tts` backend (Kokoro, Sherpa, XTTS, RHVoice, etc. via
//! [product_os_models::tts]).
//!
//! You must point at a **directory** with the required model assets for the chosen backend.
//! Use `MODELS_TTS_BACKEND` to select the family; use `--release` for practical speed.
//!
//! ```text
//! MODELS_TTS_BACKEND=kokoro MODELS_TTS_PATH=./kokoro-assets cargo run --release --example try_models_tts --features models_tts
//! MODELS_TTS_BACKEND=sherpa MODELS_TTS_PATH=./sherpa-assets cargo run --release --example try_models_tts --features models_tts
//! MODELS_TTS_BACKEND=xtts MODELS_TTS_PATH=./xtts-assets MODELS_TTS_SPEAKER_REF=./speaker.wav cargo run --release --example try_models_tts --features models_tts
//! MODELS_TTS_BACKEND=rhvoice MODELS_TTS_PATH=./rhvoice-assets cargo run --release --example try_models_tts --features models_tts
//! ```
//!
//! Progress: `RUST_LOG=info cargo run --release --example try_models_tts --features models_tts`
//! Output: `models_tts_output.wav` (play with `open models_tts_output.wav` on macOS).

use product_os_voice::config::EngineConfig;
use product_os_voice::{create_engine, VoiceOptions};
use std::path::PathBuf;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};
use std::time::{Duration, Instant};

const OUTPUT_PATH: &str = "models_tts_output.wav";
const SAMPLE_TEXT: &str = "Hello, this is a test of the models TTS backend.";

fn main() {
    init_logging();
    let t0 = std::time::Instant::now();
    eprintln!("try_models_tts: starting...");

    let model_path = std::env::var_os("MODELS_TTS_PATH")
        .map(PathBuf::from)
        .or_else(|| std::env::args().nth(1).map(PathBuf::from));

    let model_path = match model_path {
        Some(p) if p.is_dir() => p,
        Some(p) => {
            eprintln!("Error: path is not a directory: {}", p.display());
            std::process::exit(1);
        }
        None => {
            eprintln!("Error: set MODELS_TTS_PATH or pass a model directory as the first argument.");
            eprintln!("  Example: MODELS_TTS_BACKEND=kokoro MODELS_TTS_PATH=./kokoro-assets ...");
            std::process::exit(1);
        }
    };

    let config = Some(EngineConfig::ModelsTts {
        backend_hint: std::env::var("MODELS_TTS_BACKEND").ok(),
        model_path: Some(model_path.clone()),
        hf_repo: std::env::var("MODELS_TTS_HF_REPO").ok(),
        voice_id: std::env::var("MODELS_TTS_VOICE_ID").ok(),
        speaker_ref_path: std::env::var_os("MODELS_TTS_SPEAKER_REF").map(PathBuf::from),
        language: std::env::var("MODELS_TTS_LANG").ok(),
    });

    eprintln!("Loading models_tts from {}...", model_path.display());
    if cfg!(debug_assertions) {
        eprintln!("  (Debug build detected: use --release for much faster synthesis.)");
    } else {
        eprintln!("  (Release build detected.)");
    }
    let engine = match create_engine("models_tts", config) {
        Ok(e) => e,
        Err(e) => {
            eprintln!("Failed to create engine: {}", e);
            std::process::exit(1);
        }
    };

    eprintln!(
        "Synthesizing \"{}\"... (inference time depends on model and device)",
        SAMPLE_TEXT
    );
    eprintln!("Progress: status heartbeat every 10s (exact % is not available from models_tts).");
    // Use engine native sample rate so WAV playback is correct.
    let options = VoiceOptions {
        sample_rate: None,
        ..VoiceOptions::default()
    };
    let synth_start = Instant::now();
    let done = Arc::new(AtomicBool::new(false));
    let done_for_thread = Arc::clone(&done);
    let progress_thread = std::thread::spawn(move || {
        let mut tick = 1u32;
        while !done_for_thread.load(Ordering::Relaxed) {
            std::thread::sleep(Duration::from_secs(10));
            if done_for_thread.load(Ordering::Relaxed) {
                break;
            }
            eprintln!(
                "  still synthesizing... {}s elapsed (tick #{})",
                synth_start.elapsed().as_secs(),
                tick
            );
            tick += 1;
        }
    });

    let audio = match engine.synthesize(SAMPLE_TEXT, &options) {
        Ok(bytes) => bytes,
        Err(e) => {
            done.store(true, Ordering::Relaxed);
            let _ = progress_thread.join();
            eprintln!("Synthesis failed: {}", e);
            std::process::exit(1);
        }
    };
    done.store(true, Ordering::Relaxed);
    let _ = progress_thread.join();
    eprintln!(
        "Synthesis completed in {:.2}s.",
        synth_start.elapsed().as_secs_f64()
    );

    match std::fs::write(OUTPUT_PATH, &audio) {
        Ok(()) => {}
        Err(e) => {
            eprintln!("Failed to write {}: {}", OUTPUT_PATH, e);
            std::process::exit(1);
        }
    }

    let (duration_sec, sample_rate) = wav_duration_and_rate(&audio);
    println!(
        "Wrote {} ({} bytes). Duration: {:.2} s, sample rate: {} Hz. Play with: open {}",
        OUTPUT_PATH,
        audio.len(),
        duration_sec,
        sample_rate,
        OUTPUT_PATH
    );
    println!("Total wall time: {:.2} s", t0.elapsed().as_secs_f64());
    println!("  (If macOS blocks opening: ./scripts/fix-wav-macos-permission.sh)");
}

fn init_logging() {
    let _ = tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .with_target(false)
        .without_time()
        .try_init();
}

/// Read WAV header to get duration and sample rate (16-bit mono assumed for data length).
fn wav_duration_and_rate(wav: &[u8]) -> (f64, u32) {
    if wav.len() < 44 {
        return (0.0, 0);
    }
    let sample_rate = u32::from_le_bytes([wav[24], wav[25], wav[26], wav[27]]);
    let data_size = u32::from_le_bytes([wav[40], wav[41], wav[42], wav[43]]) as usize;
    let num_samples = (data_size / 2).min(wav.len().saturating_sub(44) / 2);
    let duration_sec = if sample_rate > 0 {
        num_samples as f64 / sample_rate as f64
    } else {
        0.0
    };
    (duration_sec, sample_rate)
}
