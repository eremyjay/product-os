# Product OS : Voice

[![Crates.io](https://img.shields.io/crates/v/product-os-voice)](https://crates.io/crates/product-os-voice)
[![Documentation](https://docs.rs/product-os-voice/badge.svg)](https://docs.rs/product-os-voice)
[![Rust 1.75+](https://img.shields.io/badge/rust-1.75%2B-orange.svg)](https://www.rust-lang.org)
[![License: Apache-2.0](https://img.shields.io/badge/License-Apache_2.0-blue.svg)](https://www.apache.org/licenses/LICENSE-2.0)

[Source on GitHub](https://github.com/eremyjay/product-os/tree/main/product-os-voice)

Product OS Voice provides a shared Rust API for speech synthesis with host-provided, local, embedded, and cloud backends. Enable features for the backends you use. Its default `process_tts` feature supports a host-provided runner; use `--no-default-features` for builds that should not use process execution, such as mobile builds.

## Feature flags

| Feature | Default | Purpose |
|---|---:|---|
| `process_tts` | Yes | Run a host-provided local TTS runner using the stable file-based protocol. |
| `piper` | No | Use the Piper executable and a supplied or downloaded voice model. |
| `piper_embedded` | No | Run Piper in process through `piper-rs` and ONNX Runtime. |
| `espeak` | No | Use the local `espeak-ng` executable. |
| `edge_tts` | No | Use the `edge-tts` command-line client. Requires network access. |
| `aws_polly` | No | Use AWS Polly through the AWS SDK. Requires credentials and network access. |
| `models_tts` | No | Use the Product OS Models local TTS backends. |
| `models_tts_metal` | No | Enable Models TTS with Metal acceleration on supported Apple targets. |
| `models_voice` | No | Expose the Product OS Models voice catalogue and speech-recognition contracts. |
| `models_speech` | No | Compatibility alias for `models_voice`. |
| `kokoro_embedded` | No | Run Kokoro locally through ONNX Runtime and eSpeak phonemization. |
| `sherpa_embedded` | No | Use the Sherpa-ONNX offline TTS C API and target libraries. |
| `qwen_embedded` | No | Enable the host-linked static Qwen3-TTS runtime. |
| `vibevoice_embedded` | No | Enable the host-linked static VibeVoice runtime. |
| `cosyvoice_embedded` | No | Enable the host-linked static CosyVoice runtime. |
| `chatterbox_embedded` | No | Enable the host-linked static Chatterbox runtime. |
| `ffi` | No | Expose the UniFFI facade for Swift and Kotlin. |
| `ort_dynamic` | No | Load ONNX Runtime dynamically on supported targets. Omit it when static linking is required. |

## Installation

```toml
[dependencies]
product-os-voice = { version = "0.1.3", features = ["piper"] }
```

## Quick start

The Piper backend can download its executable and default voice on first use. Set `PRODUCT_OS_VOICE_DATA` to choose its data directory.

```bash
cargo run --release --example try_voice --features piper
```

The example writes `try_voice_output.wav`. For other backends, see the feature table and set the backend-specific options described in the API documentation.

## Local runner protocol

The default `process_tts` feature lets a host provide its own runner without adding model runtimes to this crate. The runner receives arguments in this form and writes a WAV file to the requested output path:

```text
--model-id <id> --model-path <directory> --input <text-file> --output <wav-file>
```

Optional arguments include `--voice`, `--language`, and `--sample-rate`. The application owns runner and model installation, version selection, and any required licence or consent steps. See [the local TTS guide](https://github.com/eremyjay/product-os/blob/main/product-os-voice/scripts/README_models_tts.md) for examples.

## Mobile builds

Enable `ffi` for the UniFFI facade and build with `--no-default-features` so mobile artifacts do not include the process runner by default. The application supplies target-compatible native runtime archives and model files for embedded backends; those binaries and model weights are not included in this crate archive. See [docs/MOBILE.md](https://github.com/eremyjay/product-os/blob/main/product-os-voice/docs/MOBILE.md) for target setup, binding generation, and linking.

## Documentation

Full API documentation is available on [docs.rs](https://docs.rs/product-os-voice). See [CHANGELOG.md](https://github.com/eremyjay/product-os/blob/main/product-os-voice/CHANGELOG.md) for release history.

## Testing

Run checks from the repository root:

```bash
cargo check --release --manifest-path product-os-voice/Cargo.toml
cargo test --release --manifest-path product-os-voice/Cargo.toml
```

The default test suite does not need a model or cloud credentials. Backend tests that require an external executable or network are gated or ignored; see the crate examples for feature-specific commands.

## License

Licensed under [Apache License 2.0](https://www.apache.org/licenses/LICENSE-2.0).
