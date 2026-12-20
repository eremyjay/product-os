# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Added

- Initial release of product-os-voice crate.
- Unified [VoiceEngine] trait for synthesis and listing voices.
- **Piper** backend (feature `piper`): local TTS via Piper CLI and ONNX model.
- **eSpeak NG** backend (feature `espeak`): local TTS via espeak-ng binary.
- **AWS Polly** backend (feature `aws_polly`): cloud TTS with config or env credentials.
- [EngineConfig] enum and [create_engine](name, config) for backend-specific configuration.
- [VoiceOptions], [AudioFormat], [VoiceInfo], [VoiceError] types.
- `engine::pcm_to_wav` helper for 16-bit mono PCM to WAV.
- README and rustdoc for all public items.
