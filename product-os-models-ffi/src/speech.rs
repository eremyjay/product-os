//! FFI facade for local speech recognition and data-only mobile model bundles.

use crate::config::{SpeechRecognitionConfig, SpeechTranscript};
use crate::error::ModelsFfiError;
use product_os_models::speech::{
    mobile_support, validate_voice_bundle, ParakeetCommandTranscriber, MobilePlatform,
    MobileSupport, SpeechTranscriber, TranscriptionRequest, VoiceModelId, VoiceModelRuntime,
    VoiceModelPublicationStatus,
    VOICE_MODEL_CATALOG,
};
use std::path::PathBuf;

/// A voice model's reusable mobile eligibility and capability metadata.
#[derive(Clone, Debug)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
pub struct MobileVoiceModelInfo {
    /// Stable Product OS model identifier.
    pub id: String,
    /// Upstream source/model identifier.
    pub source: String,
    /// `text_to_speech` or `speech_to_text`.
    pub task: String,
    /// `native_embedded`, `desktop_process`, or `unavailable`.
    pub runtime: String,
    /// Whether this model is eligible for iOS in the currently compiled Product OS release.
    pub ios_supported: bool,
    /// Whether this model is eligible for Android in the currently compiled Product OS release.
    pub android_supported: bool,
    /// Whether this model has an iOS runner available only for engineering validation.
    pub ios_engineering_supported: bool,
    /// Whether this model has an Android runner available only for engineering validation.
    pub android_engineering_supported: bool,
    /// `approved`, `research_only`, or `pending_asset_review`.
    pub publication_status: String,
    /// Whether the model accepts reference audio for voice cloning.
    pub supports_voice_cloning: bool,
    /// Whether the model supports streaming generation/transcription.
    pub supports_streaming: bool,
}

/// Result of filesystem-only validation of a downloaded voice-model bundle.
#[derive(Clone, Debug)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
pub struct VoiceBundleValidationInfo {
    /// True only when all required data files are present and large enough.
    pub valid: bool,
    /// Schema version expected by the runner, when a release bundle exists.
    pub schema_version: Option<u32>,
    /// Validation errors; no model data is ever executed to produce these.
    pub errors: Vec<String>,
}

fn runtime_name(runtime: VoiceModelRuntime) -> String {
    match runtime {
        VoiceModelRuntime::NativeEmbedded => "native_embedded",
        VoiceModelRuntime::LocalProcess => "desktop_process",
        VoiceModelRuntime::Unavailable => "unavailable",
        VoiceModelRuntime::PlatformRecognizer => "platform_recognizer",
    }.to_string()
}

fn task_name(task: product_os_models::speech::VoiceModelTask) -> String {
    match task {
        product_os_models::speech::VoiceModelTask::TextToSpeech => "text_to_speech",
        product_os_models::speech::VoiceModelTask::SpeechToText => "speech_to_text",
    }.to_string()
}

fn publication_status_name(status: VoiceModelPublicationStatus) -> String {
    match status {
        VoiceModelPublicationStatus::Approved => "approved",
        VoiceModelPublicationStatus::ResearchOnly => "research_only",
        VoiceModelPublicationStatus::PendingAssetReview => "pending_asset_review",
    }.to_string()
}

fn find_voice_model(id: &str) -> Option<VoiceModelId> {
    VOICE_MODEL_CATALOG.iter().find(|spec| spec.id.as_str() == id).map(|spec| spec.id)
}

/// List voice/STT models and their actual mobile eligibility. This does not load a runner.
#[cfg_attr(feature = "ffi", uniffi::export)]
pub fn list_mobile_voice_models() -> Vec<MobileVoiceModelInfo> {
    VOICE_MODEL_CATALOG.iter().map(|spec| MobileVoiceModelInfo {
        id: spec.id.as_str().to_string(),
        source: spec.source.to_string(),
        task: task_name(spec.task),
        runtime: runtime_name(spec.runtime),
        ios_supported: mobile_support(spec, MobilePlatform::Ios) == MobileSupport::Supported,
        android_supported: mobile_support(spec, MobilePlatform::Android) == MobileSupport::Supported,
        ios_engineering_supported: mobile_support(spec, MobilePlatform::Ios) == MobileSupport::EngineeringOnly,
        android_engineering_supported: mobile_support(spec, MobilePlatform::Android) == MobileSupport::EngineeringOnly,
        publication_status: publication_status_name(spec.publication_status),
        supports_voice_cloning: spec.supports_voice_cloning,
        supports_streaming: spec.supports_streaming,
    }).collect()
}

/// Validate a downloaded data-only model bundle without loading or executing its contents.
#[cfg_attr(feature = "ffi", uniffi::export)]
pub fn validate_mobile_voice_bundle(
    model_id: String,
    bundle_path: String,
) -> Result<VoiceBundleValidationInfo, ModelsFfiError> {
    let id = find_voice_model(&model_id).ok_or_else(|| ModelsFfiError::Unsupported {
        message: format!("unknown voice model: {model_id}"),
    })?;
    let spec = product_os_models::speech::voice_model_spec(id);
    let bundle = match spec.bundle {
        Some(bundle) => bundle,
        None => return Ok(VoiceBundleValidationInfo {
            valid: false,
            schema_version: None,
            errors: vec![format!("{model_id} has no published native mobile bundle contract")],
        }),
    };
    let result = validate_voice_bundle(&PathBuf::from(bundle_path), &bundle);
    Ok(VoiceBundleValidationInfo {
        valid: result.valid,
        schema_version: Some(bundle.schema_version),
        errors: result.errors,
    })
}

/// Opaque local speech-recognition session.
#[cfg_attr(feature = "ffi", derive(uniffi::Object))]
pub struct SpeechRecognitionSession {
    runner: ParakeetCommandTranscriber,
    language: Option<String>,
}

#[cfg_attr(feature = "ffi", uniffi::export)]
impl SpeechRecognitionSession {
    /// Transcribe a local audio file. No network access is performed by this method.
    pub fn transcribe_file(&self, audio_path: String) -> Result<SpeechTranscript, ModelsFfiError> {
        let result = self.runner.transcribe(&TranscriptionRequest {
            audio_path: PathBuf::from(audio_path),
            language: self.language.clone(),
            hotwords: Vec::new(),
        }).map_err(|error| ModelsFfiError::Inference { message: error.to_string() })?;
        Ok(SpeechTranscript { text: result.text, model_id: result.model.as_str().to_string() })
    }
}

/// Create a local Parakeet speech-recognition session.
#[cfg_attr(feature = "ffi", uniffi::export)]
pub fn create_speech_recognition_session(
    config: SpeechRecognitionConfig,
) -> Result<SpeechRecognitionSession, ModelsFfiError> {
    if config.model_path.trim().is_empty() || config.runner_path.trim().is_empty() {
        return Err(ModelsFfiError::Load { message: "model_path and runner_path are required for local Parakeet recognition".into() });
    }
    Ok(SpeechRecognitionSession {
        runner: ParakeetCommandTranscriber::new(config.runner_path, config.model_path),
        language: config.language,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parakeet_session_requires_explicit_local_assets() {
        let error = match create_speech_recognition_session(SpeechRecognitionConfig::default()) {
            Ok(_) => panic!("empty configuration must not create a runner"),
            Err(error) => error,
        };
        assert!(error.to_string().contains("model_path and runner_path"));
    }

    #[test]
    fn catalogue_exposes_mobile_runners_for_both_platforms() {
        let models = list_mobile_voice_models();
        let vibe = models.iter().find(|model| model.id == "vibevoice-realtime-0.5b").expect("VibeVoice catalogue entry");
        assert!(vibe.ios_supported && vibe.android_supported);
        assert!(!vibe.ios_engineering_supported && !vibe.android_engineering_supported);
        assert_eq!(vibe.runtime, "native_embedded");
        assert_eq!(vibe.publication_status, "approved");
        let cosy = models.iter().find(|model| model.id == "fun-cosyvoice3-0.5b").expect("CosyVoice catalogue entry");
        assert!(cosy.ios_supported && cosy.android_supported);
        assert!(!cosy.ios_engineering_supported && !cosy.android_engineering_supported);
        assert_eq!(cosy.publication_status, "approved");
    }
}
