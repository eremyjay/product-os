//! Optional observations for typed Workloom operations.

use crate::workloom::{Cancellation, OperationError, Workloom, WorkloomOperation, WorkloomResult};
use product_os_log_trace::{
    DetailLevel, Event, EventCode, EventDescriptor, EventField, EventOutcome, FieldDescriptor,
    FieldValue, LogTrace,
};
use std::time::Instant;

const FIELDS: &[FieldDescriptor] = &[
    FieldDescriptor::code_with_values(
        "operation",
        &[
            "status", "snapshot", "include", "record", "recover", "prefetch", "publish",
        ],
        "Workloom operation.",
    )
    .required(),
    FieldDescriptor::duration_ms("duration_ms", "Elapsed local operation time.").required(),
    FieldDescriptor::boolean(
        "outcome_uncertain",
        "Whether a mutation may have taken effect.",
    )
    .required(),
];
static COMPLETED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.patchwork.operation.completed"),
    "Workloom operation returned",
    "The typed operation returned successfully.",
    FIELDS,
)
.with_outcome(EventOutcome::Completed);
static FAILED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.patchwork.operation.failed"),
    "Workloom operation failed",
    "The operation failed or was cancelled before starting. Inspect uncertainty before retrying.",
    FIELDS,
)
.with_outcome(EventOutcome::Failed);

impl Workloom {
    /// Execute a typed operation with a content-free outcome observation.
    pub fn perform_with_log_trace(
        &self,
        operation: WorkloomOperation,
        cancellation: &Cancellation,
        trace: &LogTrace,
    ) -> Result<WorkloomResult, OperationError> {
        let category = match &operation {
            WorkloomOperation::Status => "status",
            WorkloomOperation::Snapshot => "snapshot",
            WorkloomOperation::Include { .. } => "include",
            WorkloomOperation::Record { .. } => "record",
            WorkloomOperation::Recover => "recover",
            WorkloomOperation::Prefetch { .. } => "prefetch",
            WorkloomOperation::Publish { .. } => "publish",
        };
        let started = Instant::now();
        let result = self.perform(operation, cancellation);
        let descriptor = if result.is_ok() { &COMPLETED } else { &FAILED };
        if trace.enabled(descriptor, DetailLevel::Standard) {
            let uncertain = matches!(
                &result,
                Err(OperationError::Failed {
                    outcome_uncertain: true,
                    ..
                })
            );
            let fields = [
                EventField::new("operation", FieldValue::Code(category)),
                EventField::new(
                    "duration_ms",
                    FieldValue::DurationMs(
                        started.elapsed().as_millis().min(u64::MAX as u128) as u64
                    ),
                ),
                EventField::new("outcome_uncertain", FieldValue::Bool(uncertain)),
            ];
            let _ = trace.emit(&Event::new(descriptor, &fields));
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use product_os_log_trace::tracing::{
        product_os_server_default_policy, validate_policy_coverage,
    };
    #[test]
    fn workloom_policy_covers_outcomes() {
        for descriptor in [&COMPLETED, &FAILED] {
            validate_policy_coverage(
                descriptor,
                product_os_server_default_policy(descriptor.code.as_str()),
                &[],
            )
            .unwrap();
        }
    }
}
