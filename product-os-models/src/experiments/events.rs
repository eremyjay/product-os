//! Stable event contracts for best-effort experiment metric persistence.

use product_os_log_trace::{EventCode, EventDescriptor, FieldDescriptor};

const FIELDS: &[FieldDescriptor] = &[
    FieldDescriptor::code_with_values(
        "reason",
        &[
            "store_failed",
            "runtime_unavailable",
            "submission_returned",
            "store_returned",
            "outcome_unconfirmed",
            "epoch_requested",
            "empty_epoch",
        ],
        "Observed metric submission or store outcome.",
    )
    .required(),
    FieldDescriptor::explanation(
        "explanation",
        "Reviewed scope, possible checks and uncertainty of persistence.",
    )
    .required(),
    FieldDescriptor::code_with_values(
        "stage",
        &["scheduling", "queued", "store_write"],
        "Last local stage reached; queued does not imply the task was polled.",
    )
    .required(),
    FieldDescriptor::count(
        "metric_count",
        "Number of requested metrics represented by this event, not confirmed durable rows.",
    )
    .required(),
    FieldDescriptor::count(
        "step",
        "Training step or epoch supplied by the caller; excludes run and metric names.",
    )
    .required(),
    FieldDescriptor::boolean(
        "values_finite",
        "Whether all represented metric values are finite; values themselves are excluded.",
    )
    .required(),
    FieldDescriptor::duration_ms(
        "duration_ms",
        "Elapsed time since this logger request began, including any task queue delay.",
    )
    .required(),
    FieldDescriptor::code_with_values(
        "cause_reason",
        &[
            "shape_mismatch",
            "invalid_input",
            "training_failed",
            "inference_failed",
            "resource_not_found",
            "permission_denied",
            "io_timeout",
            "io_failed",
            "serialization_failed",
            "unsupported_operation",
            "tensor_runtime_failed",
            "internal_error",
        ],
        "Retained ModelError category at the experiment-store boundary, when available.",
    ),
    FieldDescriptor::explanation(
        "cause_explanation",
        "Reviewed typed-error guidance; never the arbitrary error payload.",
    ),
];

/// A store call returned an error; training remains best effort.
pub static METRIC_PERSISTENCE_FAILED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.models.experiments.metric_persistence.failed"),
    "An experiment metric store write failed.",
    "After the experiment store returns an error; training continues and partial store effects remain possible.", FIELDS,
)
    .with_outcome(::product_os_log_trace::EventOutcome::Failed);
/// No current Tokio handle was available to submit the metric.
pub static RUNTIME_UNAVAILABLE: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.models.experiments.runtime.unavailable"),
    "A metric write could not be scheduled without a Tokio runtime.",
    "When the synchronous logger has no current Tokio handle; the metric is dropped without calling the store.", FIELDS,
)
    .with_outcome(::product_os_log_trace::EventOutcome::Degraded);
/// Task submission returned without confirming execution.
pub static METRIC_SUBMISSION_RETURNED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.models.experiments.metric_persistence.submitted"),
    "The metric task submission call returned.",
    "After spawning best-effort work; this does not confirm execution, successful storage or task completion order.", FIELDS,
)
    .with_outcome(::product_os_log_trace::EventOutcome::Started);
/// The selected store returned Ok; backend durability remains independent.
pub static METRIC_STORE_RETURNED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.models.experiments.metric_persistence.returned"),
    "The experiment store accepted a metric write.",
    "After the store returns Ok; durability is determined by the selected backend and is not established by this event.", FIELDS,
)
    .with_outcome(::product_os_log_trace::EventOutcome::Completed);
/// A queued or running task ended without an observed result.
pub static METRIC_WRITE_INTERRUPTED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.models.experiments.metric_persistence.interrupted"),
    "The metric task ended without an observed store result.",
    "On task-future drop before a terminal outcome, including before its first poll; abrupt process termination cannot emit this record.", FIELDS,
)
    .with_outcome(::product_os_log_trace::EventOutcome::Interrupted);
/// An epoch batch was requested, including an explicit empty-batch no-op.
pub static EPOCH_METRICS_REQUESTED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.models.experiments.epoch_metrics.requested"),
    "An epoch metric batch was requested.",
    "Before per-metric submissions; an empty batch is a no-op, and other batches are not atomic or awaited.", FIELDS,
)
    .with_outcome(::product_os_log_trace::EventOutcome::Started);

/// Complete experiment metric descriptor manifest for consumer policy checks.
pub static ALL: &[&EventDescriptor] = &[
    &METRIC_PERSISTENCE_FAILED,
    &RUNTIME_UNAVAILABLE,
    &METRIC_SUBMISSION_RETURNED,
    &METRIC_STORE_RETURNED,
    &METRIC_WRITE_INTERRUPTED,
    &EPOCH_METRICS_REQUESTED,
];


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
