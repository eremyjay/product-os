//! Scheduler operation events. Hosts select severity and field output.

use product_os_log_trace::{EventCode, EventDescriptor, FieldDescriptor};

/// Fields shared by scheduler operation events.
pub const KEYS: &[&str] = &[
    "operation",
    "stage",
    "reason",
    "explanation",
    "outcome",
    "duration_ms",
    "dispatch_returned",
    "run_saved",
    "lease_claimed",
    "lease_released",
    "retry_enqueued",
    "cause_reason",
    "prior_cause",
];

static FIELDS: &[FieldDescriptor] = &[
    FieldDescriptor::code("operation", "Scheduler operation.").required(),
    FieldDescriptor::code("stage", "Last observed stage.").required(),
    FieldDescriptor::code("reason", "Reviewed outcome category.").required(),
    FieldDescriptor::explanation("explanation", "Reviewed outcome guidance.").required(),
    FieldDescriptor::code("outcome", "Observed outcome.").required(),
    FieldDescriptor::duration_ms("duration_ms", "Elapsed operation time.").required(),
    FieldDescriptor::count(
        "dispatch_returned",
        "External dispatch calls that returned a receipt.",
    )
    .required(),
    FieldDescriptor::count("run_saved", "Run saves that returned successfully.").required(),
    FieldDescriptor::count("lease_claimed", "Lease claims that returned successfully.").required(),
    FieldDescriptor::count(
        "lease_released",
        "Lease releases that returned successfully.",
    )
    .required(),
    FieldDescriptor::count(
        "retry_enqueued",
        "Retry enqueues that returned successfully.",
    )
    .required(),
    FieldDescriptor::code("cause_reason", "Typed error category without backend text."),
    FieldDescriptor::code(
        "prior_cause",
        "Earlier dispatch failure when releasing the lease also failed.",
    ),
];

/// A scheduler operation returned successfully.
pub static COMPLETED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.jobs.operation.completed"),
    "Scheduler operation completed",
    "A scheduler operation returned after making observed progress.",
    FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Completed);
/// A scheduler operation failed.
pub static FAILED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.jobs.operation.failed"),
    "Scheduler operation failed",
    "A scheduler operation failed, possibly after external dispatch or persistence.",
    FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Failed);
/// A scheduler operation unwound.
pub static PANICKED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.jobs.operation.panicked"),
    "Scheduler operation unwound",
    "A scheduler operation unwound before returning its result.",
    FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Failed);
/// A scheduler operation ended before its result was observed.
pub static INTERRUPTED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.jobs.operation.interrupted"),
    "Scheduler operation interrupted",
    "The operation ended before returning and its effects may be unconfirmed.",
    FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Interrupted);
/// All scheduler operation descriptors.
pub static ALL: &[&EventDescriptor] = &[&COMPLETED, &FAILED, &PANICKED, &INTERRUPTED];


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
