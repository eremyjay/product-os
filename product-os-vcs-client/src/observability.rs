//! Optional coordination outcomes with repository details excluded.

use crate::{Coordinator, CoordinatorOperation, CoordinatorOutcome};
use product_os_log_trace::{
    DetailLevel, Event, EventCode, EventDescriptor, EventField, EventOutcome, FieldDescriptor,
    FieldValue, LogTrace,
};
use std::time::Instant;

const FIELDS: &[FieldDescriptor] = &[
    FieldDescriptor::code_with_values(
        "operation",
        &[
            "stage",
            "commit",
            "push",
            "fetch",
            "pull",
            "recover",
            "retry",
            "reconcile",
        ],
        "Coordination operation.",
    )
    .required(),
    FieldDescriptor::duration_ms("duration_ms", "Elapsed coordination time.").required(),
    FieldDescriptor::signed("exit_code", "Returned process exit code when available."),
];
static COMPLETED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.vcs_client.operation.completed"),
    "Coordination operation completed",
    "The operation returned a zero exit code.",
    FIELDS,
)
.with_outcome(EventOutcome::Completed);
static FAILED: EventDescriptor = EventDescriptor::new(EventCode::new("product_os.vcs_client.operation.failed"),
    "Coordination operation failed", "The operation returned an error or nonzero exit code. Inspect repository status before retrying.", FIELDS).with_outcome(EventOutcome::Failed);

fn category(operation: &CoordinatorOperation) -> &'static str {
    match operation {
        CoordinatorOperation::Stage { .. } => "stage",
        CoordinatorOperation::Commit { .. } => "commit",
        CoordinatorOperation::Push => "push",
        CoordinatorOperation::Fetch => "fetch",
        CoordinatorOperation::Pull => "pull",
        CoordinatorOperation::Recover { .. } => "recover",
        CoordinatorOperation::Retry { .. } => "retry",
        CoordinatorOperation::Reconcile { .. } => "reconcile",
    }
}

impl Coordinator {
    /// Execute a coordination operation with payload-free outcome observations.
    pub fn execute_with_log_trace(
        &self,
        operation: CoordinatorOperation,
        trace: &LogTrace,
    ) -> Result<CoordinatorOutcome, String> {
        let category = category(&operation);
        let started = Instant::now();
        let result = self.execute(operation);
        let descriptor = match &result {
            Ok(outcome) if outcome.exit_code == 0 => &COMPLETED,
            _ => &FAILED,
        };
        if trace.enabled(descriptor, DetailLevel::Standard) {
            let mut fields = vec![
                EventField::new("operation", FieldValue::Code(category)),
                EventField::new(
                    "duration_ms",
                    FieldValue::DurationMs(
                        started.elapsed().as_millis().min(u64::MAX as u128) as u64
                    ),
                ),
            ];
            if let Ok(outcome) = &result {
                fields.push(EventField::new(
                    "exit_code",
                    FieldValue::Signed(outcome.exit_code as i64),
                ));
            }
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
    fn coordination_policy_covers_outcomes() {
        for descriptor in [&COMPLETED, &FAILED] {
            validate_policy_coverage(
                descriptor,
                product_os_server_default_policy(descriptor.code.as_str()),
                &[],
            )
            .unwrap();
        }
        assert_eq!(
            category(&CoordinatorOperation::Commit {
                message: "private".into()
            }),
            "commit"
        );
    }
}
