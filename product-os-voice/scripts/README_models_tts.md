# models_tts (Generic Local Dispatcher)

The `models_tts` engine in product-os-voice uses the **product-os-models** generic local TTS dispatcher.
Supported backend families:
- XTTS v2
- Kokoro ONNX
- Sherpa-ONNX
- RHVoice

## Backend Selection

- Use `MODELS_TTS_BACKEND` to pick backend family:
  - `xtts`
  - `kokoro`
  - `sherpa`
  - `rhvoice`
- Set `MODELS_TTS_PATH` to a directory with that backend’s model assets (required for synthesis).

Examples:
- `MODELS_TTS_BACKEND=kokoro MODELS_TTS_PATH=./kokoro-assets cargo run --release --no-default-features --example try_models_tts --features models_tts`
- `MODELS_TTS_BACKEND=sherpa MODELS_TTS_PATH=./sherpa-assets cargo run --release --no-default-features --example try_models_tts --features models_tts`
- `MODELS_TTS_BACKEND=xtts MODELS_TTS_PATH=./xtts-assets MODELS_TTS_SPEAKER_REF=./speaker.wav cargo run --release --no-default-features --example try_models_tts --features models_tts`
- `MODELS_TTS_BACKEND=rhvoice MODELS_TTS_PATH=./rhvoice-assets cargo run --release --no-default-features --example try_models_tts --features models_tts`

## Reliable CPU TTS: Piper

For predictable, full-length CPU TTS with lower resource use, use **Piper** (ONNX, different backend):

1. `./scripts/download-piper-voice.sh`
2. `./scripts/grant-piper-permission.sh` (macOS)
3. `brew install espeak-ng`
4. `PIPER_MODEL="$(pwd)/.piper-voices/en_US-lessac-medium.onnx" PATH="$(pwd)/.piper-voices/bin/piper:$PATH" cargo run --release --no-default-features --example try_voice --features piper,espeak`
5. Play `try_voice_output.wav`

## Modern local voice models (`process_tts`)

The four newer model families are routed through the stable `process_tts` protocol rather than
being embedded as Python/PyTorch dependencies in this Rust crate. This allows one app integration
to support each family and lets an iOS/Android-specific native runner replace a desktop runner
without changing the public `VoiceEngine` API.

The runner receives these arguments and must write a 16-bit PCM WAV to `--output`:

```text
--model-id <stable-id> --model-path <local-model-directory> --input <utf8-text-file> --output <wav-file>
```

Optional arguments are `--voice`, `--language`, and `--sample-rate`. Stable model ids are:

- `qwen3-tts-0.6b` — use Qwen's `Qwen3TTSModel.generate_custom_voice()` with a selected speaker.
- `chatterbox-multilingual-v3-0.5b` — use `ChatterboxMultilingualTTS.from_pretrained(..., t3_model="v3")` and `generate()`.
- `vibevoice-realtime-0.5b` — use Microsoft's `realtime_model_inference_from_file.py` or its streaming runtime with a preset speaker.
- `fun-cosyvoice3-0.5b` — desktop adapters may use a separately installed local
  runner. Mobile builds must use the audited `cosyvoice_embedded` static core;
  a network or gRPC deployment is not eligible for an offline mobile host.

The caller owns model acquisition, pinning, licence acceptance, and reference-audio consent. Voice
passes text and reference-audio paths to the configured runner locally; network behavior is
controlled by that runner and its host.

Run a configured adapter with the included example:

```bash
PRODUCT_OS_TTS_RUNNER=/absolute/path/to/runner \
PRODUCT_OS_TTS_MODEL_ID=qwen3-tts-0.6b \
PRODUCT_OS_TTS_MODEL_PATH=/absolute/path/to/model \
cargo run --release --no-default-features --features process_tts --example try_process_tts
```
