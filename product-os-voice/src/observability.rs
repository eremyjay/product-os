//! Payload-free observations around hosted voice operations.

use crate::{create_engine, EngineConfig, VoiceEngine, VoiceError, VoiceInfo, VoiceOptions};
use product_os_log_trace::{
    DetailLevel, Event, EventCode, EventDescriptor, EventField, EventOutcome, FieldDescriptor,
    FieldValue, LogTrace,
};
use std::{sync::Arc, time::Instant};

const FIELDS: &[FieldDescriptor] = &[
    FieldDescriptor::code_with_values(
        "engine",
        &["piper", "espeak", "edge", "polly", "models", "other"],
        "Engine family.",
    )
    .required(),
    FieldDescriptor::code_with_values(
        "operation",
        &["setup", "synthesize", "list"],
        "Voice operation.",
    )
    .required(),
    FieldDescriptor::code_with_values(
        "reason",
        &[
            "returned",
            "unsupported",
            "invalid",
            "backend",
            "io",
            "unknown_engine",
        ],
        "Outcome category.",
    )
    .required(),
    FieldDescriptor::duration_ms("duration_ms", "Elapsed local operation time.").required(),
    FieldDescriptor::count("byte_count", "Output audio bytes when synthesis succeeds."),
];
static COMPLETED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.voice.operation.completed"),
    "Voice operation returned",
    "The requested local operation returned successfully.",
    FIELDS,
)
.with_outcome(EventOutcome::Completed);
static FAILED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.voice.operation.failed"),
    "Voice operation failed",
    "The local voice operation returned an error.",
    FIELDS,
)
.with_outcome(EventOutcome::Failed);

fn family(name: &str) -> &'static str {
    match name {
        "piper" | "piper_embedded" => "piper",
        "espeak" => "espeak",
        "edge" | "edge_tts" => "edge",
        "polly" | "aws_polly" => "polly",
        "models" | "models_tts" => "models",
        _ => "other",
    }
}

fn report<T>(
    trace: &LogTrace,
    engine: &'static str,
    operation: &'static str,
    started: Instant,
    result: &Result<T, VoiceError>,
    bytes: Option<usize>,
) {
    let (descriptor, reason) = match result {
        Ok(_) => (&COMPLETED, "returned"),
        Err(VoiceError::UnsupportedFormat(_)) => (&FAILED, "unsupported"),
        Err(VoiceError::InvalidOption(_)) => (&FAILED, "invalid"),
        Err(VoiceError::SynthesisFailed(_) | VoiceError::BackendError(_)) => (&FAILED, "backend"),
        Err(VoiceError::Io(_)) => (&FAILED, "io"),
        Err(VoiceError::UnknownEngine(_)) => (&FAILED, "unknown_engine"),
    };
    if !trace.enabled(descriptor, DetailLevel::Standard) {
        return;
    }
    let mut fields = vec![
        EventField::new("engine", FieldValue::Code(engine)),
        EventField::new("operation", FieldValue::Code(operation)),
        EventField::new("reason", FieldValue::Code(reason)),
        EventField::new(
            "duration_ms",
            FieldValue::DurationMs(started.elapsed().as_millis().min(u64::MAX as u128) as u64),
        ),
    ];
    if let Some(bytes) = bytes {
        fields.push(EventField::new(
            "byte_count",
            FieldValue::Count(bytes as u64),
        ));
    }
    let _ = trace.emit(&Event::new(descriptor, &fields));
}

/// A voice engine wrapper that observes operation outcomes without recording text or audio.
pub struct ObservedVoiceEngine {
    inner: Arc<dyn VoiceEngine>,
    engine: &'static str,
    trace: LogTrace,
}

impl ObservedVoiceEngine {
    /// Wrap an existing engine with a consumer-owned event hook.
    pub fn new(inner: Arc<dyn VoiceEngine>, name: &str, trace: LogTrace) -> Self {
        Self {
            inner,
            engine: family(name),
            trace,
        }
    }
}

impl VoiceEngine for ObservedVoiceEngine {
    fn synthesize(&self, text: &str, options: &VoiceOptions) -> Result<Vec<u8>, VoiceError> {
        let started = Instant::now();
        let result = self.inner.synthesize(text, options);
        report(
            &self.trace,
            self.engine,
            "synthesize",
            started,
            &result,
            result.as_ref().ok().map(Vec::len),
        );
        result
    }

    fn list_voices(&self) -> Result<Vec<VoiceInfo>, VoiceError> {
        let started = Instant::now();
        let result = self.inner.list_voices();
        report(&self.trace, self.engine, "list", started, &result, None);
        result
    }
}

/// Create an engine and observe setup and subsequent operations with the same hook.
pub fn create_engine_with_log_trace(
    name: &str,
    config: Option<EngineConfig>,
    trace: LogTrace,
) -> Result<Arc<dyn VoiceEngine>, VoiceError> {
    let started = Instant::now();
    let result = create_engine(name, config);
    report(&trace, family(name), "setup", started, &result, None);
    result
        .map(|inner| Arc::new(ObservedVoiceEngine::new(inner, name, trace)) as Arc<dyn VoiceEngine>)
}

#[cfg(test)]
mod tests {
    use super::*;
    use product_os_log_trace::{
        tracing::{product_os_server_default_policy, validate_policy_coverage},
        EmitError, EventHook,
    };
    use std::sync::Mutex;

    struct Engine;
    impl VoiceEngine for Engine {
        fn synthesize(&self, _: &str, _: &VoiceOptions) -> Result<Vec<u8>, VoiceError> {
            Ok(vec![1, 2])
        }
        fn list_voices(&self) -> Result<Vec<VoiceInfo>, VoiceError> {
            Err(VoiceError::BackendError("private".into()))
        }
    }
    #[derive(Default)]
    struct Capture(Mutex<Vec<&'static str>>);
    impl EventHook for Capture {
        fn emit(&self, event: &Event<'_>) -> Result<(), EmitError> {
            event.validate().unwrap();
            self.0.lock().unwrap().push(event.descriptor.code.as_str());
            Ok(())
        }
    }

    #[test]
    fn observes_results_without_voice_content() {
        for descriptor in [&COMPLETED, &FAILED] {
            validate_policy_coverage(
                descriptor,
                product_os_server_default_policy(descriptor.code.as_str()),
                &[],
            )
            .unwrap();
        }
        let capture = Arc::new(Capture::default());
        let engine = ObservedVoiceEngine::new(
            Arc::new(Engine),
            "piper",
            LogTrace::from_arc(capture.clone()),
        );
        assert_eq!(
            engine
                .synthesize("private text", &VoiceOptions::default())
                .unwrap(),
            [1, 2]
        );
        assert!(engine.list_voices().is_err());
        assert_eq!(
            *capture.0.lock().unwrap(),
            [COMPLETED.code.as_str(), FAILED.code.as_str()]
        );
    }
}
