//! Synthesize "Hello from Product OS Voice" using eSpeak NG to a WAV file.
//!
//! Requires the `espeak` feature and the `espeak-ng` binary on PATH (e.g. `brew install espeak-ng`).
//!
//! ```bash
//! cargo run --example synthesize_espeak --features espeak
//! ```

fn main() {
    #[cfg(feature = "espeak")]
    {
        use product_os_voice::{create_engine, VoiceEngine, VoiceOptions};

        let engine = match create_engine("espeak", None) {
            Ok(e) => e,
            Err(e) => {
                eprintln!("Failed to create engine: {}", e);
                eprintln!("Make sure espeak-ng is on PATH (e.g. brew install espeak-ng)");
                std::process::exit(1);
            }
        };

        let options = VoiceOptions::default();
        let text = "Hello from Product OS Voice.";
        let audio = match VoiceEngine::synthesize(&*engine, text, &options) {
            Ok(bytes) => bytes,
            Err(e) => {
                eprintln!("Synthesis failed: {}", e);
                std::process::exit(1);
            }
        };

        let out_path = "output_espeak.wav";
        if let Err(e) = std::fs::write(out_path, &audio) {
            eprintln!("Failed to write {}: {}", out_path, e);
            std::process::exit(1);
        }
        println!(
            "Wrote {} ({} bytes). Play with: open {}",
            out_path,
            audio.len(),
            out_path
        );
    }

    #[cfg(not(feature = "espeak"))]
    {
        eprintln!("This example requires the 'espeak' feature. Run with:");
        eprintln!("  cargo run --example synthesize_espeak --features espeak");
        std::process::exit(1);
    }
}
