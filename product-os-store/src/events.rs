//! Stable structured event descriptors emitted by Product OS Store.

use product_os_log_trace::{EventCode, EventDescriptor, FieldDescriptor};

static OPERATION_FIELDS: &[FieldDescriptor] = &[
    FieldDescriptor::code("backend", "Storage backend category.").required(),
    FieldDescriptor::code("operation", "Store operation category.").required(),
    FieldDescriptor::code("outcome", "Operation outcome category.").required(),
    FieldDescriptor::duration_ms("duration_ms", "Elapsed operation time.").required(),
    FieldDescriptor::code("reason", "Stable successful-return reason.").required(),
    FieldDescriptor::explanation("explanation", "What the operation return establishes.")
        .required(),
    FieldDescriptor::code("stage", "Observed operation boundary.").required(),
    FieldDescriptor::code("backend_scope", "Backend persistence scope.").required(),
    FieldDescriptor::explanation("backend_explanation", "Persistence limits of this backend.")
        .required(),
    FieldDescriptor::count("statement_count", "Number of requested batch statements."),
    FieldDescriptor::count(
        "statements_completed",
        "Number of statement results returned before failure or commit.",
    ),
    FieldDescriptor::count(
        "rows_affected",
        "Rows reported by returned statements; may have been rolled back or remain unconfirmed.",
    ),
    FieldDescriptor::count("result_count", "Number of rows returned to the caller."),
];
static FAILURE_FIELDS: &[FieldDescriptor] = &[
    FieldDescriptor::code("backend", "Storage backend category.").required(),
    FieldDescriptor::code("operation", "Store operation category.").required(),
    FieldDescriptor::code("outcome", "Operation outcome category.").required(),
    FieldDescriptor::duration_ms("duration_ms", "Elapsed operation time.").required(),
    FieldDescriptor::code(
        "error_kind",
        "Legacy error category, now preserving typed driver causes.",
    )
    .required(),
    FieldDescriptor::code("reason", "Stable failure reason.").required(),
    FieldDescriptor::explanation("explanation", "Reviewed failure cause and guidance.").required(),
    FieldDescriptor::code("stage", "Stage at which the failure occurred.").required(),
    FieldDescriptor::code_location(
        "code_location",
        "Validated producer call site for the primary failure.",
    ),
    FieldDescriptor::count(
        "cause_depth",
        "Number of primary transaction wrappers inspected, bounded by the diagnostic limit.",
    ),
    FieldDescriptor::boolean(
        "cause_truncated",
        "Whether deeper primary causes were omitted.",
    ),
    FieldDescriptor::code(
        "rollback_outcome",
        "Whether rollback succeeded or failed after execution failed.",
    ),
    FieldDescriptor::code("rollback_reason", "Secondary rollback failure category."),
    FieldDescriptor::explanation(
        "rollback_explanation",
        "Reviewed guidance for the secondary rollback failure.",
    ),
    FieldDescriptor::count("statement_count", "Number of requested batch statements."),
    FieldDescriptor::count(
        "statements_completed",
        "Number of statement results returned before failure or commit.",
    ),
    FieldDescriptor::count(
        "rows_affected",
        "Rows reported by returned statements; may have been rolled back or remain unconfirmed.",
    ),
    FieldDescriptor::count("result_count", "Number of rows returned to the caller."),
];

/// A key-value, queue, or relational store operation completed.
pub static OPERATION_COMPLETED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.store.operation.completed"),
    "A storage operation completed.",
    "After a key-value, queue, or relational operation returns successfully.",
    OPERATION_FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Completed);

/// A key-value, queue, or relational store operation failed.
pub static OPERATION_FAILED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.store.operation.failed"),
    "A storage operation failed.",
    "After a key-value, queue, or relational operation returns an error; raw keys, values, SQL, and error text are never included.",
    FAILURE_FIELDS,
)
    .with_outcome(::product_os_log_trace::EventOutcome::Failed);

/// Complete producer descriptor manifest for consumer policy coverage.
pub const ALL: &[&EventDescriptor] = &[
    &OPERATION_COMPLETED,
    &OPERATION_FAILED,
    &OPERATION_REJECTED,
    &OPERATION_EMPTY,
    &OPERATION_INTERRUPTED,
    &OPERATION_PANICKED,
];

/// A storage operation was rejected by a constraint, missing row, or unsupported capability.
pub static OPERATION_REJECTED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.store.operation.rejected"), "Storage operation rejected",
    "Expected data/capability rejection; a secondary rollback failure escalates to operation.failed.", FAILURE_FIELDS,
)
    .with_outcome(::product_os_log_trace::EventOutcome::Rejected);

/// A queue read returned no item without a backend failure.
pub static OPERATION_EMPTY: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.store.operation.empty"),
    "Queue read returned no item",
    "Expected empty polling result; the caller-facing Result API is preserved.",
    FAILURE_FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Observed);

static INTERRUPTED_FIELDS: &[FieldDescriptor] = &[
    FieldDescriptor::code("backend", "Storage backend category.").required(),
    FieldDescriptor::code("operation", "Store operation category.").required(),
    FieldDescriptor::code(
        "stage",
        "Last observed wrapper boundary; driver substage is unknown.",
    )
    .required(),
    FieldDescriptor::code("outcome", "Unconfirmed operation outcome.").required(),
    FieldDescriptor::code("reason", "Reason observation ended without a result.").required(),
    FieldDescriptor::explanation(
        "explanation",
        "Limits of effect and rollback knowledge, with investigation guidance.",
    )
    .required(),
    FieldDescriptor::duration_ms(
        "duration_ms",
        "Elapsed time since first poll or synchronous entry.",
    )
    .required(),
    FieldDescriptor::count("statement_count", "Number of requested batch statements."),
];

/// A polled storage operation was dropped without returning a result.
pub static OPERATION_INTERRUPTED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.store.operation.interrupted"),
    "Storage operation outcome unconfirmed",
    "When a wrapped storage operation is dropped before returning; no rollback or retry safety is inferred.",
    INTERRUPTED_FIELDS,
)
    .with_outcome(::product_os_log_trace::EventOutcome::Interrupted);

/// A storage operation unwound before returning a result.
pub static OPERATION_PANICKED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.store.operation.panicked"),
    "Storage operation unwound",
    "During panic unwinding at a storage wrapper; aborts and process termination cannot emit this event.",
    INTERRUPTED_FIELDS,
)
    .with_outcome(::product_os_log_trace::EventOutcome::Failed);

#[cfg(test)]
mod observability_policy_contract {
    use super::*;
    use product_os_log_trace::tracing::{
        product_os_server_default_policy, validate_policy_coverage,
    };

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
