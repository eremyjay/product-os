# Mobile (iOS / Android) support

`product-os-models-ffi` exposes iOS and Android APIs through UniFFI-generated Swift and Kotlin bindings. Consumers build the Rust library for their target, generate bindings for that library version, and link the resulting artifacts in their native application.

## Backends on mobile

| Session / backend | Android | iOS | Notes |
|-------------------|---------|-----|--------|
| **TtsSession**     | Supported | Supported | product-os-models path-based TTS (safetensors/Candle). Enable `tts` + desired backends. |
| **LlmSession**    | Supported | Supported | GGUF/safetensors via Candle (Llama). Enable `llm`. Run `generate()` on a background thread. |
| **InferenceSession** | Supported | Supported | **`onnx_runtime`:** full ONNX via ort (same ORT setup as ONNX LLM). **`classical_json` / `burn_json`:** JSON `ModelInput` → `ModelOutput` (enable `inference_classical` / `inference_burn` or bundle `inference_json`). |

## Build

### Prerequisites

- Rust targets: `aarch64-apple-ios`, `x86_64-apple-ios`, `aarch64-apple-ios-sim` (iOS); `aarch64-linux-android`, `x86_64-linux-android` (Android)
- **iOS:** Build ONNX Runtime for each selected target and set `ORT_IOS_ROOT` to the directory containing the target subdirectories and `libonnxruntime.a` archives. The crate package does not include ONNX Runtime binaries.
- **Android:** Build or obtain ONNX Runtime for each selected ABI and set `ORT_ANDROID_ROOT` to the directory containing the ABI subdirectories and required archives. The crate package does not include ONNX Runtime binaries. For a runtime-loaded `.so`, enable `ort_dynamic` and include the matching library in the application package.

### iOS

1. Set `ORT_IOS_ROOT` if using InferenceSession (path to built ORT per-target dirs).
2. Build with either the crate script or direct cargo:
   `bash scripts/build-ios.sh all`
   or `cargo build --release --target aarch64-apple-ios --features ffi,tts,llm,onnx_llm,inference_json` (and similarly for `x86_64-apple-ios`, `aarch64-apple-ios-sim`). Use `inference_onnx` only if you need ORT without JSON engines; `onnx_llm` already enables ORT.
3. Use **staticlib** (`.a`); merge with other static libs if needed and copy to the app/plugin `Frameworks/`.
4. Generate Swift bindings: `cargo run --release --bin uniffi-bindgen --features ffi_bindgen -- generate --library target/<target>/release/libproduct_os_models_ffi.a --language swift --out-dir <plugin>/ios/ProductOsModelsFfi/` (bindgen may need a host cdylib for generation).
5. Link the static lib and Swift bindings in Xcode / CocoaPods.

### Android

1. Set `ORT_ANDROID_ROOT` if using InferenceSession (per-ABI dirs with `libonnxruntime.so`).
2. Build with either the crate script or direct cargo:
   `bash scripts/build-android.sh all`
   or `cargo build --release --target aarch64-linux-android --features ffi,tts,llm,onnx_llm,inference_json,ort_dynamic` (and for `x86_64-linux-android`).
3. Copy `libproduct_os_models_ffi.so` to the app/plugin `jniLibs/arm64-v8a/` and `x86_64/`. If using `ort_dynamic`, also copy `libonnxruntime.so` into the same jniLibs dirs.
4. Load libraries in order: `System.loadLibrary("onnxruntime");` then `System.loadLibrary("product_os_models_ffi");`. Before creating an InferenceSession, call `setOrtLibraryPath(applicationInfo.nativeLibraryDir + "/libonnxruntime.so")`.
5. Kotlin bindings are generated with uniffi-bindgen (from the host cdylib) and placed under the plugin’s `android/.../uniffi/` (or equivalent).

## FFI surface

- **set_ort_library_path**(path) — Call once on Android before creating an InferenceSession when using `ort_dynamic`.
- **create_tts_session**(config) → TtsSession — config: model_path, backend_hint, hf_repo, voice_id, speaker_ref_path, language.
- **create_llm_session**(config) → LlmSession — config: model_path, format (gguf/safetensors), tokenizer_path, max_tokens, temperature, repeat_penalty, repeat_last_n.
- **create_inference_session**(config) → InferenceSession — config: `model_path`, `backend` (`onnx_runtime` \| `classical_json` \| `burn_json`), optional deprecated `format`.
- **TtsSession**: `synthesize(text)` → WAV bytes; `list_voices()` → list of VoiceInfo.
- **LlmSession**: `generate(prompt, params?)` → full response string. Run on a background thread.
- **InferenceSession**: `predict(input_json)` → output_json. **ORT (`onnx_runtime`):** `{"tabular": [f32...]}` or `{"tensors": {"name": {"shape": [...], "data": [...]}}}`. Output: `{"outputs": {"name": [f32...]}}`. **Classical / Burn (`classical_json` / `burn_json`):** JSON matching product-os-models `ModelInput` / `ModelOutput`.

Application bridges can expose the same operations using their platform's naming and lifecycle conventions. Android callers using dynamic ONNX Runtime must initialize the library path before creating an ONNX session.

## Scripts and docs

Use the crate-owned `scripts/build-ios.sh`, `scripts/build-android.sh`, and `scripts/setup-*-env.sh` helpers as starting points. Supply target-specific toolchains and ONNX Runtime archives through the documented environment variables.
