//! Single entry point to try the library: uses the first available backend to synthesize a short phrase.
//!
//! **Recommended:** Piper (subprocess) — works without piper-rs; the library downloads the voice and
//! binary on first run:
//!
//!   cargo run --example try_voice --features piper
//!
//! Optional: set PRODUCT_OS_VOICE_DATA to choose where voice data is stored (default: .piper-voices).
//!
//! models_tts (Kokoro / Sherpa / XTTS / RHVoice — set `MODELS_TTS_PATH` to a model directory):
//!   MODELS_TTS_PATH=/path/to/assets cargo run --release --example try_voice --features models_tts

#[cfg(all(
    feature = "models_tts",
    not(feature = "piper"),
    not(feature = "piper_embedded")
))]
use product_os_voice::config::EngineConfig;
use product_os_voice::{create_engine, VoiceEngine, VoiceOptions};
use std::io::Write;
#[cfg(all(
    feature = "models_tts",
    not(feature = "piper"),
    not(feature = "piper_embedded")
))]
use std::path::PathBuf;

const OUTPUT_PATH: &str = "try_voice_output.wav";
const SAMPLE_TEXT: &str = "Hello from Product OS Voice.";

fn main() {
    // Emit first line via raw write so it appears even when stderr is fully buffered (e.g. under cargo run).
    #[cfg(unix)]
    {
        let msg = b"try_voice: starting...\n";
        unsafe {
            libc::write(libc::STDERR_FILENO, msg.as_ptr() as *const _, msg.len());
        }
    }
    #[cfg(not(unix))]
    {
        let _ = std::io::stderr().flush();
    }
    eprintln!("try_voice: starting...");
    let _ = std::io::stderr().flush();

    let (name, config) = match pick_config() {
        Some(p) => p,
        None => {
            eprintln!("No backend available or configured.");
            eprintln!("  piper (recommended): cargo run --example try_voice --features piper");
            eprintln!("  piper_embedded:      cargo run --example try_voice --features piper_embedded  (needs cmake; deps may vary)");
            eprintln!("  models_tts: MODELS_TTS_PATH=/path/to/model-dir cargo run --release --example try_voice --features models_tts");
            eprintln!("  espeak:              cargo run --example try_voice --features espeak  (install: brew install espeak-ng)");
            eprintln!("  polly:               cargo run --example try_voice --features aws_polly");
            std::process::exit(1);
        }
    };

    eprintln!("Using backend: {}", name);
    let _ = std::io::stderr().flush();
    if name == "piper" {
        eprintln!("Setting up voice data (downloads on first run; may take a minute).");
        eprintln!("First synthesis may take 1–2 minutes while Piper loads the model.");
    } else if name == "models_tts" {
        eprintln!("Using models_tts: point MODELS_TTS_PATH at a backend-specific model directory.");
        eprintln!("Use --release for much faster inference.");
    } else if name == "piper_embedded" {
        eprintln!("Setting up voice data (downloads on first run; may take a minute)...");
    }
    let _ = std::io::stderr().flush();
    eprintln!("Creating engine (this may download voice + binary on first run)...");
    let _ = std::io::stderr().flush();
    let engine = match create_engine(name, config) {
        Ok(e) => e,
        Err(e) => {
            eprintln!("Failed to create engine '{}': {}", name, e);
            std::process::exit(1);
        }
    };
    eprintln!("Engine ready.");
    let _ = std::io::stderr().flush();

    let options = VoiceOptions::default();
    eprintln!("Synthesizing \"{}\"...", SAMPLE_TEXT);
    let _ = std::io::stderr().flush();
    let audio = match VoiceEngine::synthesize(&*engine, SAMPLE_TEXT, &options) {
        Ok(bytes) => bytes,
        Err(e) => {
            eprintln!("Synthesis failed: {}", e);
            std::process::exit(1);
        }
    };

    match std::fs::write(OUTPUT_PATH, &audio) {
        Ok(()) => {}
        Err(e) => {
            eprintln!("Failed to write {}: {}", OUTPUT_PATH, e);
            std::process::exit(1);
        }
    }

    println!(
        "Wrote {} ({} bytes). Play with: open {}",
        OUTPUT_PATH,
        audio.len(),
        OUTPUT_PATH
    );
}

/// Returns (engine_name, config) for the first backend we can use.
/// Prefers piper (subprocess) so the crate works without piper-rs; then piper_embedded,
/// models_tts, eSpeak, Polly.
fn pick_config() -> Option<(&'static str, Option<product_os_voice::EngineConfig>)> {
    #[cfg(feature = "piper")]
    return Some(("piper", None));

    #[cfg(all(not(feature = "piper"), feature = "piper_embedded"))]
    return Some(("piper_embedded", None));

    #[cfg(all(
        not(feature = "piper"),
        not(feature = "piper_embedded"),
        feature = "models_tts"
    ))]
    {
        let config = Some(EngineConfig::ModelsTts {
            backend_hint: std::env::var("MODELS_TTS_BACKEND").ok(),
            model_path: std::env::var_os("MODELS_TTS_PATH").map(PathBuf::from),
            hf_repo: std::env::var("MODELS_TTS_HF_REPO").ok(),
            voice_id: std::env::var("MODELS_TTS_VOICE_ID").ok(),
            speaker_ref_path: std::env::var_os("MODELS_TTS_SPEAKER_REF").map(PathBuf::from),
            language: std::env::var("MODELS_TTS_LANG").ok(),
        });
        return Some(("models_tts", config));
    }

    #[cfg(all(
        not(feature = "piper"),
        not(feature = "piper_embedded"),
        not(feature = "models_tts"),
        feature = "espeak"
    ))]
    return Some(("espeak", None));

    #[cfg(all(
        not(feature = "piper"),
        not(feature = "piper_embedded"),
        not(feature = "models_tts"),
        not(feature = "espeak"),
        feature = "aws_polly"
    ))]
    return Some(("polly", None));

    #[allow(unreachable_code)]
    None
}
