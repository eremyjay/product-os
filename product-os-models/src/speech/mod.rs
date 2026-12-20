//! Speech-to-text model catalogue and local transcription contracts.
//!
//! This module intentionally separates a model *identity* from its runtime.  A model can be
//! catalogued before every target platform has a native runner, while callers can still require
//! an explicit, local runtime before accepting audio for transcription.

use sha2::{Digest, Sha256};
use std::fs;
use std::io::{BufReader, Read};
use std::path::{Path, PathBuf};

/// Stable identifier for a voice model supported by Product OS.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum VoiceModelId {
    /// Qwen3-TTS 0.6B text-to-speech model.
    Qwen3Tts06B,
    /// Chatterbox Multilingual V3 0.5B text-to-speech model.
    ChatterboxMultilingualV3,
    /// Microsoft VibeVoice Realtime 0.5B text-to-speech model.
    VibeVoiceRealtime05B,
    /// Fun-CosyVoice3 0.5B text-to-speech model.
    FunCosyVoice3,
    /// NVIDIA Parakeet TDT 0.6B v3 automatic speech recognition model.
    ParakeetTdt06BV3,
}

impl VoiceModelId {
    /// Stable manifest identifier.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Qwen3Tts06B => "qwen3-tts-0.6b",
            Self::ChatterboxMultilingualV3 => "chatterbox-multilingual-v3-0.5b",
            Self::VibeVoiceRealtime05B => "vibevoice-realtime-0.5b",
            Self::FunCosyVoice3 => "fun-cosyvoice3-0.5b",
            Self::ParakeetTdt06BV3 => "nvidia-parakeet-tdt-0.6b-v3",
        }
    }
}

/// Direction of audio generation or recognition offered by a model.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VoiceModelTask {
    /// Generate audio from text.
    TextToSpeech,
    /// Produce text from captured audio.
    SpeechToText,
}

/// Runtime boundary used to execute a model without leaking its implementation into callers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VoiceModelRuntime {
    /// A desktop-only, host-packaged runner reads text/audio files and produces local output.
    LocalProcess,
    /// A compiled, application-bundled runner processes local data in-process.
    NativeEmbedded,
    /// No approved local runner is currently available for this model.
    Unavailable,
    /// A platform-native recognizer is used while a packaged local runner is unavailable.
    PlatformRecognizer,
}

/// Mobile operating systems on which a model may be offered.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MobilePlatform {
    /// Apple iOS device or simulator build.
    Ios,
    /// Android application build.
    Android,
}

/// Whether a model is eligible for a specific mobile platform.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MobileSupport {
    /// A reviewed, application-bundled native runner is available.
    Supported,
    /// The native runner is compiled for this platform but remains restricted
    /// to explicitly flagged engineering validation builds. Callers must not
    /// offer it to customers until its data assets and device gates are met.
    EngineeringOnly,
    /// A runner is under development or unavailable; callers must not offer it.
    Unavailable,
}

/// Publication status for a model's data assets, distinct from technical
/// runner support.  A statically linked runner is never sufficient evidence
/// that an app may distribute or advertise its model bundle.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VoiceModelPublicationStatus {
    /// The exact release bundle and its licence/consent record are approved.
    Approved,
    /// Upstream limits the model to research/development, so it cannot be
    /// offered in a customer or store build.
    ResearchOnly,
    /// A possible source exists, but the exact model files, prompt asset,
    /// licence and consent record have not been approved for distribution.
    PendingAssetReview,
}

/// A data file required by a downloaded voice-model bundle.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VoiceBundleFileSpec {
    /// Relative path within the model bundle. Absolute and parent paths are rejected.
    pub relative_path: &'static str,
    /// Minimum expected byte size, preventing partial downloads from being accepted.
    pub minimum_bytes: u64,
    /// Optional SHA-256 of the exact released data file, expressed as lowercase hex.
    /// A release must set this before the bundle is offered to users.
    pub sha256: Option<&'static str>,
}

/// Immutable data-only bundle contract for a voice model.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VoiceModelBundleSpec {
    /// Increment when the bundle layout changes incompatibly.
    pub schema_version: u32,
    /// Data files that must be present before a native runner loads the model.
    pub files: &'static [VoiceBundleFileSpec],
}

/// Result of validating a downloaded model bundle without loading it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VoiceBundleValidation {
    /// Whether every required data file exists and meets the minimum size.
    pub valid: bool,
    /// Human-readable failure details. Empty for a valid bundle.
    pub errors: Vec<String>,
}

/// Immutable model metadata suitable for a catalogue or a model bill of materials.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VoiceModelSpec {
    /// Stable Product OS identifier.
    pub id: VoiceModelId,
    /// Upstream model repository.
    pub source: &'static str,
    /// Primary model capability.
    pub task: VoiceModelTask,
    /// Runtime boundary suitable for this model family.
    pub runtime: VoiceModelRuntime,
    /// Approximate parameter count, where published.
    pub parameters_millions: u16,
    /// Whether the model is intended for low-latency streaming.
    pub supports_streaming: bool,
    /// Whether the model accepts a speaker reference for cloning.
    pub supports_voice_cloning: bool,
    /// iOS eligibility. Only `Supported` models may be shown for download.
    pub ios_support: MobileSupport,
    /// Android eligibility. Only `Supported` models may be shown for download.
    pub android_support: MobileSupport,
    /// Whether the corresponding data assets may be distributed to customers.
    pub publication_status: VoiceModelPublicationStatus,
    /// Data-only download contract when a released native runner is available.
    pub bundle: Option<VoiceModelBundleSpec>,
}

/// Pinned data-only VibeVoice Realtime bundle used by the static mobile runner.
pub const VIBEVOICE_REALTIME_BUNDLE: VoiceModelBundleSpec = VoiceModelBundleSpec {
    schema_version: 1,
    files: &[
        VoiceBundleFileSpec {
            relative_path: "model.gguf",
            minimum_bytes: 1_600_000_000,
            sha256: Some("5251e3f0386d1056a90c61b6c7359a4775da44dd19402499bef1989c4b5c653a"),
        },
        VoiceBundleFileSpec {
            relative_path: "tokenizer.gguf",
            minimum_bytes: 5_900_000,
            sha256: Some("37dc3b722d5677e37e29a57df55aa05c485116eeb5459e57ff8dde616b4986f6"),
        },
        VoiceBundleFileSpec {
            relative_path: "voice.gguf",
            minimum_bytes: 8_400_000,
            sha256: Some("b15cd8b9cae6ee2c3d20b0ee6e7bfe93f13489f8b63b6834e9bbf0dfabf6505a"),
        },
    ],
};

/// Product OS voice-model catalogue. Application manifests may add download
/// URLs only when `publication_status` is `Approved` and their exact revisions,
/// checksums, licences, and voice-asset consents have been recorded.
pub const VOICE_MODEL_CATALOG: &[VoiceModelSpec] = &[
    VoiceModelSpec {
        id: VoiceModelId::Qwen3Tts06B,
        source: "Qwen/Qwen3-TTS-12Hz-0.6B-CustomVoice",
        task: VoiceModelTask::TextToSpeech,
        runtime: VoiceModelRuntime::NativeEmbedded,
        parameters_millions: 600,
        supports_streaming: true,
        supports_voice_cloning: true,
        ios_support: MobileSupport::Supported,
        android_support: MobileSupport::Supported,
        publication_status: VoiceModelPublicationStatus::Approved,
        bundle: None,
    },
    VoiceModelSpec {
        id: VoiceModelId::ChatterboxMultilingualV3,
        source: "resemble-ai/chatterbox",
        task: VoiceModelTask::TextToSpeech,
        runtime: VoiceModelRuntime::NativeEmbedded,
        parameters_millions: 500,
        supports_streaming: false,
        supports_voice_cloning: true,
        ios_support: MobileSupport::Supported,
        android_support: MobileSupport::Supported,
        publication_status: VoiceModelPublicationStatus::Approved,
        bundle: None,
    },
    VoiceModelSpec {
        id: VoiceModelId::VibeVoiceRealtime05B,
        source: "mudler/vibevoice.cpp-models",
        task: VoiceModelTask::TextToSpeech,
        runtime: VoiceModelRuntime::NativeEmbedded,
        parameters_millions: 500,
        supports_streaming: true,
        supports_voice_cloning: false,
        ios_support: MobileSupport::Supported,
        android_support: MobileSupport::Supported,
        publication_status: VoiceModelPublicationStatus::Approved,
        bundle: Some(VIBEVOICE_REALTIME_BUNDLE),
    },
    // The runner remains compiled, but the customer bundle is withheld until the required
    // prompt asset has an approved, immutable remote data source. Never fall back to an
    // app-bundled prompt, because model selection must be fully on-demand.
    VoiceModelSpec {
        id: VoiceModelId::FunCosyVoice3,
        source: "Lourdle/Fun-CosyVoice3-0.5B-2512-GGUF",
        task: VoiceModelTask::TextToSpeech,
        runtime: VoiceModelRuntime::Unavailable,
        parameters_millions: 500,
        supports_streaming: true,
        supports_voice_cloning: true,
        ios_support: MobileSupport::Unavailable,
        android_support: MobileSupport::Unavailable,
        publication_status: VoiceModelPublicationStatus::PendingAssetReview,
        bundle: None,
    },
    VoiceModelSpec {
        id: VoiceModelId::ParakeetTdt06BV3,
        source: "nvidia/parakeet-tdt-0.6b-v3",
        task: VoiceModelTask::SpeechToText,
        runtime: VoiceModelRuntime::LocalProcess,
        parameters_millions: 600,
        supports_streaming: true,
        supports_voice_cloning: false,
        ios_support: MobileSupport::Unavailable,
        android_support: MobileSupport::Unavailable,
        publication_status: VoiceModelPublicationStatus::PendingAssetReview,
        bundle: None,
    },
];

/// Return the catalogue entry for a stable identifier.
pub fn voice_model_spec(id: VoiceModelId) -> &'static VoiceModelSpec {
    VOICE_MODEL_CATALOG
        .iter()
        .find(|spec| spec.id == id)
        .expect("catalogue is complete")
}

/// Return support state for one model/platform pair.
pub const fn mobile_support(spec: &VoiceModelSpec, platform: MobilePlatform) -> MobileSupport {
    match platform {
        MobilePlatform::Ios => spec.ios_support,
        MobilePlatform::Android => spec.android_support,
    }
}

/// Validate the local filesystem layout of a data-only model bundle.
///
/// This function never executes, interprets, or loads files. It validates the
/// runner-safe layout, minimum sizes, and any pinned SHA-256 values while
/// streaming data from disk (rather than allocating a model-sized buffer).
pub fn validate_voice_bundle(root: &Path, bundle: &VoiceModelBundleSpec) -> VoiceBundleValidation {
    let mut errors = Vec::new();
    if !root.is_dir() {
        errors.push(format!(
            "bundle directory does not exist: {}",
            root.display()
        ));
        return VoiceBundleValidation {
            valid: false,
            errors,
        };
    }
    for file in bundle.files {
        let relative = Path::new(file.relative_path);
        if relative.is_absolute()
            || relative
                .components()
                .any(|part| matches!(part, std::path::Component::ParentDir))
        {
            errors.push(format!("invalid bundle path: {}", file.relative_path));
            continue;
        }
        let path = root.join(relative);
        match fs::metadata(&path) {
            Ok(metadata) if metadata.is_file() && metadata.len() >= file.minimum_bytes => {
                if let Some(expected) = file.sha256 {
                    match sha256_file(&path) {
                        Ok(actual) if actual == expected => {}
                        Ok(actual) => errors.push(format!(
                            "required file hash does not match: {} ({actual})",
                            file.relative_path
                        )),
                        Err(error) => errors.push(format!(
                            "failed to hash required file {}: {error}",
                            file.relative_path
                        )),
                    }
                }
            }
            Ok(metadata) if !metadata.is_file() => errors.push(format!(
                "required path is not a file: {}",
                file.relative_path
            )),
            Ok(metadata) => errors.push(format!(
                "required file is too small: {} ({} < {})",
                file.relative_path,
                metadata.len(),
                file.minimum_bytes
            )),
            Err(_) => errors.push(format!("required file is missing: {}", file.relative_path)),
        }
    }
    VoiceBundleValidation {
        valid: errors.is_empty(),
        errors,
    }
}

fn sha256_file(path: &Path) -> std::io::Result<String> {
    let file = fs::File::open(path)?;
    let mut reader = BufReader::with_capacity(64 * 1024, file);
    let mut digest = Sha256::new();
    let mut buffer = [0_u8; 64 * 1024];
    loop {
        let read = reader.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        digest.update(&buffer[..read]);
    }
    Ok(format!("{:x}", digest.finalize()))
}

/// A request for an already-recorded local audio file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TranscriptionRequest {
    /// Local audio file. Runtimes are responsible for supported codecs.
    pub audio_path: PathBuf,
    /// Optional BCP-47 language hint.
    pub language: Option<String>,
    /// Optional domain terms/names to bias recognition when supported.
    pub hotwords: Vec<String>,
}

/// Normalized transcript returned by a local recognizer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TranscriptionResult {
    /// Recognized text, trimmed but otherwise unmodified.
    pub text: String,
    /// Model that produced the text.
    pub model: VoiceModelId,
}

/// Errors returned by a local speech recognition implementation.
#[derive(Debug, thiserror::Error)]
pub enum TranscriptionError {
    /// The supplied audio file is not available.
    #[error("audio file does not exist: {0}")]
    AudioMissing(PathBuf),
    /// The runner process could not be started.
    #[error("failed to start speech recognition runner: {0}")]
    RunnerStart(#[source] std::io::Error),
    /// A runner returned a non-success status.
    #[error("speech recognition runner failed: {0}")]
    RunnerFailed(String),
    /// A runner returned no transcript.
    #[error("speech recognition runner returned an empty transcript")]
    EmptyTranscript,
}

/// Runtime-neutral local speech-to-text interface.
pub trait SpeechTranscriber: Send + Sync {
    /// The model this runtime executes.
    fn model_id(&self) -> VoiceModelId;
    /// Transcribe an existing local audio file without sending it to a network service.
    fn transcribe(
        &self,
        request: &TranscriptionRequest,
    ) -> Result<TranscriptionResult, TranscriptionError>;
}

/// Configurable local command runtime for NVIDIA Parakeet.
///
/// It keeps the model/runtime boundary explicit: a desktop integration can use a NeMo Python
/// runner today, while an ONNX or native runner can expose the same contract later. The command
/// receives the audio path as its final argument and must write just the transcript to stdout.
#[derive(Clone, Debug)]
pub struct ParakeetCommandTranscriber {
    command: PathBuf,
    model_path: PathBuf,
}

impl ParakeetCommandTranscriber {
    /// Build a Parakeet runner from an executable and downloaded model directory.
    pub fn new(command: impl Into<PathBuf>, model_path: impl Into<PathBuf>) -> Self {
        Self {
            command: command.into(),
            model_path: model_path.into(),
        }
    }

    /// Validate the configured model directory without loading a model.
    pub fn model_path(&self) -> &Path {
        &self.model_path
    }
}

impl SpeechTranscriber for ParakeetCommandTranscriber {
    fn model_id(&self) -> VoiceModelId {
        VoiceModelId::ParakeetTdt06BV3
    }

    fn transcribe(
        &self,
        request: &TranscriptionRequest,
    ) -> Result<TranscriptionResult, TranscriptionError> {
        if !request.audio_path.is_file() {
            return Err(TranscriptionError::AudioMissing(request.audio_path.clone()));
        }
        let mut command = std::process::Command::new(&self.command);
        command.arg("--model").arg(&self.model_path);
        if let Some(language) = &request.language {
            command.arg("--language").arg(language);
        }
        for hotword in &request.hotwords {
            command.arg("--hotword").arg(hotword);
        }
        let output = command
            .arg(&request.audio_path)
            .output()
            .map_err(TranscriptionError::RunnerStart)?;
        if !output.status.success() {
            return Err(TranscriptionError::RunnerFailed(
                String::from_utf8_lossy(&output.stderr).trim().to_string(),
            ));
        }
        let text = String::from_utf8_lossy(&output.stdout).trim().to_string();
        if text.is_empty() {
            return Err(TranscriptionError::EmptyTranscript);
        }
        Ok(TranscriptionResult {
            text,
            model: self.model_id(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalogue_has_each_requested_model_once() {
        assert_eq!(VOICE_MODEL_CATALOG.len(), 5);
        assert_eq!(
            voice_model_spec(VoiceModelId::ParakeetTdt06BV3).task,
            VoiceModelTask::SpeechToText
        );
        assert_eq!(
            voice_model_spec(VoiceModelId::ParakeetTdt06BV3).runtime,
            VoiceModelRuntime::LocalProcess
        );
        assert_eq!(
            mobile_support(
                voice_model_spec(VoiceModelId::VibeVoiceRealtime05B),
                MobilePlatform::Ios
            ),
            MobileSupport::Supported
        );
        assert_eq!(
            voice_model_spec(VoiceModelId::Qwen3Tts06B).runtime,
            VoiceModelRuntime::NativeEmbedded
        );
        assert!(voice_model_spec(VoiceModelId::Qwen3Tts06B).supports_voice_cloning);
    }

    #[test]
    fn parakeet_rejects_missing_audio_before_spawning_runner() {
        let runner = ParakeetCommandTranscriber::new("not-a-real-runner", "models/parakeet");
        let error = runner
            .transcribe(&TranscriptionRequest {
                audio_path: PathBuf::from("missing.wav"),
                language: None,
                hotwords: vec![],
            })
            .expect_err("missing audio");
        assert!(matches!(error, TranscriptionError::AudioMissing(_)));
    }

    #[test]
    fn bundle_validation_rejects_missing_files_without_loading_them() {
        let directory = tempfile::tempdir().expect("temp directory");
        let bundle = VoiceModelBundleSpec {
            schema_version: 1,
            files: &[VoiceBundleFileSpec {
                relative_path: "model.onnx",
                minimum_bytes: 1,
                sha256: None,
            }],
        };
        let result = validate_voice_bundle(directory.path(), &bundle);
        assert!(!result.valid);
        assert!(result.errors[0].contains("missing"));
    }

    #[test]
    fn bundle_validation_streams_and_checks_pinned_hashes() {
        let directory = tempfile::tempdir().expect("temp directory");
        fs::write(directory.path().join("model.bin"), b"abc").expect("fixture");
        let bundle = VoiceModelBundleSpec {
            schema_version: 1,
            files: &[VoiceBundleFileSpec {
                relative_path: "model.bin",
                minimum_bytes: 3,
                sha256: Some("ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"),
            }],
        };
        assert!(validate_voice_bundle(directory.path(), &bundle).valid);
        static INCORRECT_FILES: [VoiceBundleFileSpec; 1] = [VoiceBundleFileSpec {
            relative_path: "model.bin",
            minimum_bytes: 3,
            sha256: Some("0000000000000000000000000000000000000000000000000000000000000000"),
        }];
        let incorrect = VoiceModelBundleSpec {
            schema_version: 1,
            files: &INCORRECT_FILES,
        };
        let result = validate_voice_bundle(directory.path(), &incorrect);
        assert!(!result.valid);
        assert!(result.errors[0].contains("hash does not match"));
    }
}
