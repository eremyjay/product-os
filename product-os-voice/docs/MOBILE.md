# Mobile (iOS / Android) support

product-os-voice can be used from iOS and Android via a thin **FFI facade** and generated bindings (Kotlin/Swift). The recommended path is **uniffi** for native libraries, which can then be wrapped in an Ionic/Capacitor plugin or used directly from Swift/Kotlin.

## Backends on mobile

| Backend | Android | iOS | Notes |
|--------|---------|-----|--------|
| **piper_embedded** | ✅ Supported | ✅ Supported | In-process Piper ONNX via piper-rs. Requires build with `ffi,piper_embedded`, ONNX Runtime libs for the target, and a **model path** (path to `.onnx.json`) passed in config. No subprocess. |
| **aws_polly** | ✅ Supported | ✅ Supported | Cloud TTS; needs network and credentials. |
| **piper** (subprocess) | ⚠️ Optional | ⚠️ Optional | Only if you ship a Piper binary and set its path in config. |
| **espeak** | ⚠️ Optional | ⚠️ Optional | Only if you ship espeak-ng and set path. |
| **edge_tts** | ❌ Not typical | ❌ Not typical | Requires Python/edge-tts on device. |

## FFI boundary audit

The core API uses types that are **FFI-friendly** when restricted to the facade:

| Type / API | FFI-safe? | Notes |
|------------|-----------|--------|
| `String`, `Vec<u8>` | Yes | Primitives and buffers. |
| `VoiceInfo` (id, name, language as String) | Yes | Plain struct. |
| `VoiceError` (enum with string payloads) | Yes | Uniffi supports error enums. |
| `create_engine` returning `Arc<dyn VoiceEngine>` | No | Trait objects are not exposed across FFI. |
| `VoiceEngine` trait | No | Use a concrete **facade object** (e.g. `VoiceSession`) that holds the engine and exposes `synthesize` / `list_voices`. |

**Constraint**: Config at the FFI boundary uses **simple structs with optional strings** (e.g. region, access_key_id, secret_access_key, model_path). No nested traits or complex generics.

The **mobile facade** (`VoiceSession` + `create_voice_session`) exposes only: create by name + optional config, synthesize(text) → bytes, list_voices() → list of VoiceInfo. The engine is held inside the facade and never exposed.

## Requirements

- Rust targets for mobile:
  - iOS: `aarch64-apple-ios`, `x86_64-apple-ios` (simulator), `aarch64-apple-ios-sim`
  - Android: `aarch64-linux-android`, `armv7-linux-androideabi`, `i686-linux-android`, `x86_64-linux-android`
- Install targets: `rustup target add aarch64-apple-ios` (and others as needed).
- For binding generation: UniFFI is enabled with the `ffi` feature. Build mobile artifacts with `--no-default-features` and the backend features you need; this omits the default `process_tts` runner.

## Binding strategy: uniffi

We use [uniffi](https://mozilla.github.io/uniffi-rs/) to generate C FFI and Kotlin/Swift bindings from the Rust facade. The facade lives in the `mobile` module behind the **`ffi`** feature so that non-mobile users do not pull in uniffi.

- **With `ffi`**: The crate exposes the mobile API and calls `uniffi::setup_scaffolding!()`. You can then run `uniffi-bindgen` (or use the uniffi build pipeline) to produce Swift and Kotlin.
- **Ionic/Capacitor**: Use the generated native library (Swift on iOS, Kotlin on Android) inside a Capacitor plugin; expose a minimal JS API that calls into the native bindings (e.g. `synthesize(text)` returning base64 or array buffer).

## Generating bindings

1. Build the library for the target with the facade and the backend features you need. For example:
   ```bash
   cargo build --release --target aarch64-apple-ios --no-default-features --features ffi,piper_embedded
   ```
2. Run the crate's UniFFI binding generator on the host, pointing it at the target library. For example, generate Swift bindings for iOS:
   ```bash
   cargo run --release --no-default-features --bin uniffi-bindgen --features ffi -- \
     generate --library target/aarch64-apple-ios/release/libproduct_os_voice.a \
     --out-dir bindings/swift --language swift
   ```
   For Android, build the Android target and point the same command at `target/aarch64-linux-android/release/libproduct_os_voice.so`, using `--language kotlin` and a Kotlin output directory.

3. Add the generated files to your Xcode project (Swift) or Android project (Kotlin), and link the static/dynamic library. See uniffi documentation for [Swift](https://mozilla.github.io/uniffi-rs/0.27/bindings/swift.html) and [Kotlin](https://mozilla.github.io/uniffi-rs/0.27/bindings/kotlin.html).

## Building with piper_embedded for iOS/Android

To use **piper_embedded** on mobile:

1. **Features**: Build with `--features ffi,piper_embedded` (and the desired target, e.g. `--target aarch64-apple-ios` or `--target aarch64-linux-android`).

2. **ONNX Runtime**: The `ort` crate (a dependency of piper-rs) needs ONNX Runtime native libs for the target. For cross-compilation:
   - **iOS**: Build ONNX Runtime for iOS (static libraries), then set `ORT_LIB_LOCATION` to the directory containing `libonnxruntime.a` and its matching support libraries. Set `ORT_LIB_PROFILE=Release` when the libraries are in a `Release` subdirectory.
   - **Android**: Build ONNX Runtime for the desired ABI and set `ORT_LIB_LOCATION` to the directory containing its static libraries. See [the ONNX Runtime linking guide](https://ort.pyke.io/setup/linking).

3. **Model path**: On iOS/Android, the crate does **not** auto-download a default voice. The app must pass **model_path** in `MobileConfig` (the path to the Piper `.onnx.json` file; the `.onnx` file must be in the same directory). Download the model (e.g. from [Hugging Face piper-voices](https://huggingface.co/rhasspy/piper-voices)) and ship it or cache it in app storage, then pass the config path when creating the session.

4. **Optional**: If piper-rs uses espeak-ng data for phonemization on your model, set the `PIPER_ESPEAKNG_DATA_DIRECTORY` environment variable to a directory containing `espeak-ng-data` (e.g. bundled in the app). On desktop, the crate auto-searches common paths; on mobile it does not.

## Platform constraints

- **piper_embedded**: Supported on iOS and Android when built with `ffi,piper_embedded`, with ort libs for the target and a provided model path (see "Building with piper_embedded" above).
- **Piper (subprocess) / eSpeak**: Only if you ship the binary and configure its path; not included in this crate.
- **AWS Polly**: Works on mobile with network and credentials (env or config). The same `aws_polly` feature and config apply; the facade passes config through as optional strings.
- **WASM**: Not currently supported. Browser applications can use a platform speech API or a separate TTS service.

## Summary

- Use the **`ffi`** feature and the **mobile** module for a single, small API surface (create session, synthesize, list voices).
- Use **uniffi** to generate Kotlin/Swift and integrate into an iOS/Android or Capacitor app.
- For **local TTS on device**, use **`ffi,piper_embedded`** and pass **model_path** in config; for **cloud TTS**, use **`ffi,aws_polly`** with credentials.

For build and usage details, see the [README](../README.md) “Mobile (iOS/Android)” section.
