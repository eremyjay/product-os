//! Stable operation events published by the generic service handler.

use product_os_log_trace::{
    Event, EventCode, EventDescriptor, EventField, Explanation, FieldDescriptor, FieldValue,
    LogTrace,
};

const FIELDS: &[FieldDescriptor] = &[
    FieldDescriptor::code("operation", "Registration operation.").required(),
    FieldDescriptor::code("stage", "Registration stage.").required(),
    FieldDescriptor::code("reason", "Reviewed registration reason.").required(),
    FieldDescriptor::code("outcome", "Observed registration outcome.").required(),
    FieldDescriptor::explanation("explanation", "Reviewed meaning and next steps.").required(),
];

/// Service route registration succeeded.
pub const SERVICE_REGISTERED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.service_handler.service.registered"),
    "Service routes registered",
    "Emitted after the generic CRUD service is added to a router.",
    FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Succeeded);

/// Emits the route-registration lifecycle event without a dynamic service name or path.
pub fn emit_registered(log_trace: &LogTrace) {
    emit_registration(
        log_trace,
        &SERVICE_REGISTERED,
        "route_registration",
        "registered",
        "completed",
        "The collection and resource routes were added to the router; this does not confirm a running listener or database readiness.",
    );
}

/// Registration did not add routes.
pub const REGISTRATION_REJECTED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.service_handler.registration.rejected"),
    "Service registration rejected",
    "Missing controller or unsupported mutable registration prevented route registration.",
    FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Rejected);

/// Route insertion failed while registering a service.
pub const REGISTRATION_FAILED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.service_handler.registration.failed"),
    "Service route registration failed",
    "A router route insertion unwound; registration is incomplete and router state may need rebuilding.",
    FIELDS,
)
    .with_outcome(::product_os_log_trace::EventOutcome::Failed);

/// Report an unsupported registration path without service names or routes.
pub fn emit_registration_rejected(trace: &LogTrace, reason: &'static str) {
    let explanation = match reason {
        "controller_missing" => "No controller is attached, so load_service did not register routes. Attach a controller or use the immutable Feature registration API.",
        _ => "Mutable registration is unsupported; use immutable Feature registration. The existing mutable API panics after this diagnostic.",
    };
    emit_registration(
        trace,
        &REGISTRATION_REJECTED,
        "route_registration",
        reason,
        "rejected",
        explanation,
    );
}

/// Report a router insertion panic without including route or panic payload data.
pub fn emit_registration_failed(trace: &LogTrace, stage: &'static str) {
    let explanation = match stage {
        "collection_route" => "The router panicked while adding the collection route; service registration did not complete. Inspect route syntax and conflicts, then rebuild the router before retrying.",
        _ => "The router panicked while adding the resource route after collection-route registration began. Router state may be partial; inspect route syntax and conflicts, then rebuild the router before retrying.",
    };
    emit_registration(
        trace,
        &REGISTRATION_FAILED,
        stage,
        "route_registration_panicked",
        "failed",
        explanation,
    );
}

fn emit_registration(
    trace: &LogTrace,
    descriptor: &'static EventDescriptor,
    stage: &'static str,
    reason: &'static str,
    outcome: &'static str,
    text: &'static str,
) {
    let _ = trace.emit(&Event::new(
        descriptor,
        &[
            EventField::new("operation", FieldValue::Code("register_routes")),
            EventField::new("stage", FieldValue::Code(stage)),
            EventField::new("reason", FieldValue::Code(reason)),
            EventField::new("outcome", FieldValue::Code(outcome)),
            EventField::new(
                "explanation",
                FieldValue::Explanation(
                    Explanation::from_reviewed(text).expect("reviewed explanation"),
                ),
            ),
        ],
    ));
}

/// Complete producer descriptor manifest for consumer policy coverage.
pub const ALL: &[&EventDescriptor] = &[
    &SERVICE_REGISTERED,
    &REGISTRATION_REJECTED,
    &REGISTRATION_FAILED,
    &OPERATION_COMPLETED,
    &OPERATION_FAILED,
    &OPERATION_REJECTED,
    &OPERATION_DEGRADED,
    &OPERATION_INTERRUPTED,
];

const OPERATION_FIELDS: &[FieldDescriptor] = &[
    FieldDescriptor::code_location(
        "code_location",
        "Validated producer or storage failure location, when available.",
    ),
    FieldDescriptor::code(
        "backend",
        "Configured relational backend; sink does not persist data.",
    )
    .required(),
    FieldDescriptor::code("operation", "CRUD operation.").required(),
    FieldDescriptor::code("outcome", "Observed handler outcome.").required(),
    FieldDescriptor::code("stage", "Affected handler stage.").required(),
    FieldDescriptor::code("reason", "Reviewed reason category.").required(),
    FieldDescriptor::explanation("explanation", "Reviewed meaning and cause hints.").required(),
    FieldDescriptor::duration_ms("duration_ms", "Elapsed handler duration.").required(),
    FieldDescriptor::status_code("status", "HTTP response status, when observed."),
    FieldDescriptor::count("fetched_count", "Rows fetched from storage when known."),
    FieldDescriptor::count("skipped_count", "Fetched rows omitted during conversion."),
    FieldDescriptor::count(
        "total_count",
        "Total matching rows returned by a count query.",
    ),
    FieldDescriptor::count(
        "affected_count",
        "Rows reported affected by the storage backend.",
    ),
];

/// CRUD handler completed.
pub const OPERATION_COMPLETED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.service_handler.operation.completed"),
    "CRUD handler completed",
    "Emitted at the handler boundary without request, row, or identifier values.",
    OPERATION_FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Completed);

/// CRUD handler failed.
pub const OPERATION_FAILED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.service_handler.operation.failed"),
    "CRUD handler failed",
    "Emitted at the handler boundary without request, row, or identifier values.",
    OPERATION_FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Failed);

/// CRUD request rejected.
pub const OPERATION_REJECTED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.service_handler.operation.rejected"),
    "CRUD request rejected",
    "Emitted at the handler boundary without request, row, or identifier values.",
    OPERATION_FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Rejected);

/// CRUD response degraded.
pub const OPERATION_DEGRADED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.service_handler.operation.degraded"),
    "CRUD response degraded",
    "Emitted at the handler boundary without request, row, or identifier values.",
    OPERATION_FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Degraded);

/// CRUD completion unobserved.
pub const OPERATION_INTERRUPTED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.service_handler.operation.interrupted"),
    "CRUD completion unobserved",
    "Emitted at the handler boundary without request, row, or identifier values.",
    OPERATION_FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Interrupted);

#[cfg(test)]
mod observability_policy_contract {
    use super::*;
    use product_os_log_trace::tracing::{
        product_os_server_default_policy, validate_policy_coverage, FieldSuppression,
    };

    #[test]
    fn shared_policy_covers_compiled_descriptors() {
        for manifest in [ALL] {
            for descriptor in manifest {
                let suppressions = if descriptor
                    .code
                    .as_str()
                    .starts_with("product_os.service_handler.operation.")
                {
                    &[FieldSuppression { key: "code_location", rationale: "Routine output omits source locations; focused host policies can enable them." }][..]
                } else {
                    &[][..]
                };
                let policy = product_os_server_default_policy(descriptor.code.as_str());
                let result = validate_policy_coverage(descriptor, policy, suppressions);
                assert!(result.is_ok(), "{}: {result:?}", descriptor.code.as_str());
            }
        }
    }
}
