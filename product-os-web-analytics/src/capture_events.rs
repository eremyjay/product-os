//! Capture diagnostics without application SQL, event content, or destination names.
use product_os_log_trace::{
    Event, EventCode, EventDescriptor, EventField, Explanation, FieldDescriptor, FieldValue,
    LogTrace,
};
use std::time::Instant;
const FIELDS: &[FieldDescriptor] = &[
    FieldDescriptor::code("operation", "Capture operation.").required(),
    FieldDescriptor::code("stage", "Last observed boundary.").required(),
    FieldDescriptor::code("reason", "Reviewed cause category.").required(),
    FieldDescriptor::code("outcome", "Observed outcome.").required(),
    FieldDescriptor::explanation("explanation", "Meaning and investigation hints.").required(),
    FieldDescriptor::duration_ms("duration_ms", "Elapsed capture time.").required(),
    FieldDescriptor::count(
        "destination_count",
        "Requested destination entries, not confirmed inserts.",
    )
    .required(),
    FieldDescriptor::count(
        "statement_count",
        "Application statements supplied, not confirmed writes.",
    )
    .required(),
];
/// Analytics capture accepted
pub const COMPLETED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.analytics.capture.completed"),
    "Analytics capture accepted",
    "The outbox accepted the append; delivery is not confirmed.",
    FIELDS,
)
    .with_outcome(::product_os_log_trace::EventOutcome::Completed);

/// Analytics capture rejected
pub const REJECTED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.analytics.capture.rejected"),
    "Analytics capture rejected",
    "Validation or retention configuration rejected the event before append.",
    FIELDS,
)
    .with_outcome(::product_os_log_trace::EventOutcome::Rejected);

/// Analytics capture failed
pub const FAILED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.analytics.capture.failed"),
    "Analytics capture failed",
    "Serialization or storage did not complete successfully.",
    FIELDS,
)
    .with_outcome(::product_os_log_trace::EventOutcome::Failed);

/// Analytics capture interrupted
pub const INTERRUPTED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.analytics.capture.interrupted"),
    "Analytics capture interrupted",
    "The capture future ended before observing a terminal result.",
    FIELDS,
)
    .with_outcome(::product_os_log_trace::EventOutcome::Interrupted);

/// Complete capture producer manifest.
pub const ALL: &[&EventDescriptor] = &[&COMPLETED, &REJECTED, &FAILED, &INTERRUPTED];

pub(crate) struct CaptureOperation<'a> {
    trace: &'a LogTrace,
    started: Instant,
    pub(crate) stage: &'static str,
    destinations: usize,
    statements: usize,
    finished: bool,
}
impl<'a> CaptureOperation<'a> {
    pub(crate) fn new(trace: &'a LogTrace, destinations: usize, statements: usize) -> Self {
        Self {
            trace,
            started: Instant::now(),
            stage: "event_validate",
            destinations,
            statements,
            finished: false,
        }
    }
    pub(crate) fn finish(
        &mut self,
        descriptor: &'static EventDescriptor,
        reason: &'static str,
        outcome: &'static str,
        text: &str,
    ) {
        self.finished = true;
        let fields = [
            EventField::new("operation", FieldValue::Code("capture")),
            EventField::new("stage", FieldValue::Code(self.stage)),
            EventField::new("reason", FieldValue::Code(reason)),
            EventField::new("outcome", FieldValue::Code(outcome)),
            EventField::new(
                "explanation",
                FieldValue::Explanation(
                    Explanation::from_reviewed(text).expect("reviewed explanation"),
                ),
            ),
            EventField::new(
                "duration_ms",
                FieldValue::DurationMs(
                    self.started.elapsed().as_millis().min(u64::MAX as u128) as u64
                ),
            ),
            EventField::new(
                "destination_count",
                FieldValue::Count(self.destinations as u64),
            ),
            EventField::new("statement_count", FieldValue::Count(self.statements as u64)),
        ];
        let _ = self.trace.emit(&Event::new(descriptor, &fields));
    }
}
impl Drop for CaptureOperation<'_> {
    fn drop(&mut self) {
        if !self.finished {
            self.finish(&INTERRUPTED, "scope_ended", "unconfirmed", "Capture ended before observing the append result, for example through cancellation or unwinding. Persistence and rollback are unconfirmed; inspect backend state before retrying.");
        }
    }
}


#[cfg(test)]
mod observability_policy_contract {
    use super::*;
    use product_os_log_trace::tracing::{product_os_server_default_policy, validate_policy_coverage};

    #[test]
    fn shared_policy_covers_compiled_descriptors() {
        for manifest in [ALL] {
            for descriptor in manifest {
                let suppressions = &[];
                let policy = product_os_server_default_policy(descriptor.code.as_str());
                let result = validate_policy_coverage(descriptor, policy, suppressions);
                assert!(result.is_ok(), "{}: {result:?}", descriptor.code.as_str());
            }
        }
    }
}
