//! Synthesize "Hello, world!" to a WAV file.
//!
//! Requires the `piper` feature and Piper installed. Set `PIPER_MODEL` to the path of your
//! .onnx model, or pass the path as the first argument.
//!
//! ```bash
//! PIPER_MODEL=/path/to/en_US-lessac-medium.onnx cargo run --example synthesize --features piper
//! # or
//! cargo run --example synthesize --features piper -- /path/to/model.onnx
//! ```

fn main() {
    #[cfg(feature = "piper")]
    {
        use product_os_voice::{PiperEngine, VoiceEngine, VoiceOptions};
        use std::path::PathBuf;

        let model_path = std::env::args()
            .nth(1)
            .or_else(|| std::env::var("PIPER_MODEL").ok())
            .unwrap_or_else(|| {
                eprintln!(
                    "Usage: PIPER_MODEL=/path/to/model.onnx cargo run --example synthesize --features piper"
                );
                eprintln!("   or: cargo run --example synthesize --features piper -- /path/to/model.onnx");
                std::process::exit(1);
            });

        let engine = PiperEngine::new().with_model(PathBuf::from(&model_path));
        let options = VoiceOptions::default();
        let audio = engine
            .synthesize("Hello, world!", &options)
            .expect("synthesis failed");

        let out_path = "output.wav";
        std::fs::write(out_path, &audio).expect("write output.wav");
        println!("Wrote {} ({} bytes) to {}", out_path, audio.len(), out_path);
    }

    #[cfg(not(feature = "piper"))]
    {
        eprintln!("This example requires the 'piper' feature. Run with:");
        eprintln!("  cargo run --example synthesize --features piper");
        std::process::exit(1);
    }
}
