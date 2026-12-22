//! Optional registry observations. Service names, routes and inputs are excluded.

use product_os_log_trace::{
    DetailLevel, Event, EventCode, EventDescriptor, EventField, EventOutcome, Explanation,
    FieldDescriptor, FieldValue, LogTrace,
};
use std::time::Instant;

const FIELDS: &[FieldDescriptor] = &[
    FieldDescriptor::code_with_values("kind", &["service", "feature"], "Registry kind.").required(),
    FieldDescriptor::code_with_values(
        "stage",
        &["register", "initialize", "router", "lock"],
        "Last observed registry stage.",
    )
    .required(),
    FieldDescriptor::duration_ms("duration_ms", "Elapsed registration time.").required(),
    FieldDescriptor::explanation("explanation", "Limits of the observed outcome.").required(),
];

pub(crate) static COMPLETED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.capabilities.registration.completed"),
    "Registry registration returned",
    "The registry operation returned successfully.",
    FIELDS,
)
.with_outcome(EventOutcome::Completed);
pub(crate) static DEGRADED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.capabilities.registration.degraded"),
    "Registry initialization failed",
    "The registry retained the entry despite an initialization failure.",
    FIELDS,
)
.with_outcome(EventOutcome::Degraded);
pub(crate) static FAILED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.capabilities.registration.failed"),
    "Registry registration failed",
    "The registry operation returned an error.",
    FIELDS,
)
.with_outcome(EventOutcome::Failed);
pub(crate) static INTERRUPTED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.capabilities.registration.interrupted"),
    "Registry registration interrupted",
    "The registration future ended before a result was observed.",
    FIELDS,
)
.with_outcome(EventOutcome::Interrupted);

pub(crate) struct Registration<'a> {
    trace: &'a LogTrace,
    kind: &'static str,
    pub(crate) stage: &'static str,
    started: Instant,
    finished: bool,
}

impl<'a> Registration<'a> {
    pub(crate) fn new(trace: &'a LogTrace, kind: &'static str) -> Self {
        Self {
            trace,
            kind,
            stage: "register",
            started: Instant::now(),
            finished: false,
        }
    }

    fn emit(&self, descriptor: &'static EventDescriptor, explanation: &'static str) {
        if !self.trace.enabled(descriptor, DetailLevel::Standard) {
            return;
        }
        let fields = [
            EventField::new("kind", FieldValue::Code(self.kind)),
            EventField::new("stage", FieldValue::Code(self.stage)),
            EventField::new(
                "duration_ms",
                FieldValue::DurationMs(
                    self.started.elapsed().as_millis().min(u64::MAX as u128) as u64
                ),
            ),
            EventField::new(
                "explanation",
                FieldValue::Explanation(
                    Explanation::from_reviewed(explanation).expect("reviewed explanation"),
                ),
            ),
        ];
        let _ = self.trace.emit(&Event::new(descriptor, &fields));
    }

    pub(crate) fn finish(
        mut self,
        descriptor: &'static EventDescriptor,
        explanation: &'static str,
    ) {
        self.finished = true;
        self.emit(descriptor, explanation);
    }
}

impl Drop for Registration<'_> {
    fn drop(&mut self) {
        if !self.finished {
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                self.emit(&INTERRUPTED,
                "Registration ended before its result was observed. An entry may already exist.")
            }));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use product_os_log_trace::{
        tracing::{product_os_server_default_policy, validate_policy_coverage},
        EmitError, EventHook,
    };
    use std::sync::{Arc, Mutex};
    use std::vec::Vec;

    #[derive(Default)]
    struct Capture(Mutex<Vec<&'static str>>);
    impl EventHook for Capture {
        fn emit(&self, event: &Event<'_>) -> Result<(), EmitError> {
            event.validate().unwrap();
            self.0.lock().unwrap().push(event.descriptor.code.as_str());
            Ok(())
        }
    }

    #[tokio::test]
    async fn registry_outcomes_and_policy_are_observable() {
        for descriptor in [&COMPLETED, &DEGRADED, &FAILED, &INTERRUPTED] {
            let policy = product_os_server_default_policy(descriptor.code.as_str());
            validate_policy_coverage(descriptor, policy, &[]).unwrap();
        }
        let capture = Arc::new(Capture::default());
        let trace = LogTrace::from_arc(capture.clone());
        let mut services = crate::Services::new();
        services
            .add_with_log_trace(Arc::new(crate::DefaultService {}), &trace)
            .await;
        drop(Registration::new(&trace, "feature"));
        assert_eq!(
            *capture.0.lock().unwrap(),
            [COMPLETED.code.as_str(), INTERRUPTED.code.as_str()]
        );
    }
}
