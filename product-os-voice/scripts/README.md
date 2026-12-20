# Voice examples and build scripts

The scripts in this directory prepare local example dependencies and audit native archives. Run them from the crate root or by using their path from another directory.

## Try Piper

The Piper example uses the subprocess backend. Download a voice and the matching Piper executable:

```bash
bash scripts/download-piper-voice.sh
```

On macOS, run the permission helper once if Gatekeeper blocks the downloaded executable:

```bash
bash scripts/grant-piper-permission.sh
```

Install eSpeak NG if required by the downloaded Piper binary, then run the example:

```bash
export PIPER_MODEL="$(pwd)/.piper-voices/en_US-lessac-medium.onnx"
export PATH="$(pwd)/.piper-voices/bin/piper:$PATH"
bash scripts/setup-and-run.sh
```

The example writes `try_voice_output.wav`. The first run may take longer while Piper loads its model.

## Try eSpeak NG

If Piper is not configured, `setup-and-run.sh` installs eSpeak NG with Homebrew on macOS when needed, then runs the eSpeak example. On other platforms, install eSpeak NG using the platform's package manager first.

```bash
bash scripts/setup-and-run.sh
```

You can also run the example directly:

```bash
cargo run --release --no-default-features --example try_voice --features espeak
```

## Other backends

```bash
cargo run --release --no-default-features --example try_voice --features edge_tts
cargo run --release --no-default-features --example try_voice --features aws_polly
MODELS_TTS_BACKEND=kokoro MODELS_TTS_PATH=./kokoro-assets \
  cargo run --release --no-default-features --example try_models_tts --features models_tts
```

Edge TTS requires the `edge-tts` command and network access. AWS Polly requires AWS credentials and network access. For Product OS Models TTS options, see [README_models_tts.md](README_models_tts.md).

## Mobile archive audits

Run these checks on application-provided native archives before packaging them:

```bash
bash scripts/audit-mobile-static-archive.sh path/to/libvoice_runner.a "Runner name"
bash scripts/audit-mobile-linked-binary.sh path/to/product_os_voiceFFI "Voice library"
```

The static archive check rejects process execution, dynamic loading, and listener sockets. The linked-binary check reviews the final executable after the platform linker removes unused code. Audit each native runner archive separately. See [docs/MOBILE.md](../docs/MOBILE.md) for mobile build and linking guidance.
