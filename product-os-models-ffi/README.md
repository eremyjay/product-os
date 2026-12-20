# Product OS : Models FFI

[![Crates.io](https://img.shields.io/crates/v/product-os-models-ffi)](https://crates.io/crates/product-os-models-ffi)
[![Documentation](https://docs.rs/product-os-models-ffi/badge.svg)](https://docs.rs/product-os-models-ffi)
[![Rust 1.75+](https://img.shields.io/badge/rust-1.75%2B-orange.svg)](https://www.rust-lang.org)
[![License: Apache-2.0](https://img.shields.io/badge/License-Apache_2.0-blue.svg)](https://www.apache.org/licenses/LICENSE-2.0)

[Source on GitHub](https://github.com/eremyjay/product-os/tree/main/product-os-models-ffi)

Product OS Models FFI exposes local model inference to Swift and Kotlin through UniFFI. It supports ONNX Runtime, JSON model backends, path-based text-to-speech, and local language-model inference through [`product-os-models`](https://crates.io/crates/product-os-models).

## Feature flags

Features are disabled by default. Enable only the APIs and backends your application uses.

| Feature | Purpose |
|---|---|
| `ffi` | UniFFI bindings for Swift and Kotlin |
| `ffi_bindgen` | Local UniFFI binding generator binary |
| `speech` | Local speech-recognition adapter contracts |
| `tts` | Text-to-speech through Product OS Models |
| `llm` | Candle-backed local language-model inference |
| `llm_no_gguf` | Language-model support without GGUF loading |
| `gguf_llm` | Opt-in GGUF/GGML quantized model support |
| `inference_onnx` | General ONNX inference through ONNX Runtime |
| `onnx_llm` | ONNX decoder language-model inference; enables `inference_onnx` |
| `inference_classical` | Classical JSON model backend |
| `inference_burn` | Burn JSON model backend |
| `inference_json` | Both JSON model backends |
| `inference_models` | Compatibility alias for `inference_json` |
| `ort_dynamic` | Runtime loading of ONNX Runtime on Android |

## Installation

```toml
[dependencies]
product-os-models-ffi = { version = "0.1.3", features = ["ffi", "inference_onnx"] }
```

## Build and bindings

Build the library with the features required by the application, then generate bindings for that build:

```bash
cargo build --release --features ffi,inference_onnx
cargo run --release --bin uniffi-bindgen --features ffi_bindgen -- generate \
  --library target/release/libproduct_os_models_ffi.dylib \
  --language swift \
  --out-dir bindings/swift
```

Use the target-specific `.a` or `.so` library and binding options for other platforms. See [MOBILE.md](https://github.com/eremyjay/product-os/blob/main/product-os-models-ffi/MOBILE.md) for iOS and Android targets, toolchains, linking, and helper scripts.

## ONNX Runtime

The crate archive does not include ONNX Runtime `.a` or `.so` binaries. Applications that enable `inference_onnx` must supply ONNX Runtime archives built for their target and configure `ORT_IOS_ROOT` or `ORT_ANDROID_ROOT`. Android applications using `ort_dynamic` must also package the matching runtime library. The crate includes scripts for preparing these archives; see [the ORT setup guide](https://github.com/eremyjay/product-os/blob/main/product-os-models-ffi/scripts/ort/README.txt).

## Documentation

Full API documentation is available on [docs.rs](https://docs.rs/product-os-models-ffi). See [`product-os-models`](https://docs.rs/product-os-models) for the underlying model APIs.

## Testing

Run the crate checks from the repository root:

```bash
cargo check --release --manifest-path product-os-models-ffi/Cargo.toml
cargo test --release --manifest-path product-os-models-ffi/Cargo.toml
cargo test --release --manifest-path product-os-models-ffi/Cargo.toml \
  --features ffi,inference_onnx --test smoke_inference_onnx
```

The ONNX smoke target checks missing-path handling and input JSON serialization; it does not require a model file.

## License

Licensed under [Apache License 2.0](https://www.apache.org/licenses/LICENSE-2.0).
