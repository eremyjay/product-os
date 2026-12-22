//! Outbox diagnostics without event IDs, lease tokens, payloads, or raw destination codes.
use crate::DispatchReport;
use product_os_log_trace::{
    Event, EventCode, EventDescriptor, EventField, Explanation, FieldDescriptor, FieldValue,
    LogTrace,
};
const FIELDS: &[FieldDescriptor] = &[
    FieldDescriptor::code("operation", "Outbox boundary.").required(),
    FieldDescriptor::code("reason", "Reviewed decision or failure category.").required(),
    FieldDescriptor::code("outcome", "Observed state update outcome.").required(),
    FieldDescriptor::explanation("explanation", "Reviewed meaning and cause hints.").required(),
    FieldDescriptor::duration_ms("duration_ms", "Elapsed batch time.").required(),
    FieldDescriptor::count("claimed", "Rows claimed so far.").required(),
    FieldDescriptor::count("delivered", "Rows acknowledged so far.").required(),
    FieldDescriptor::count("retried", "Rows scheduled for retry so far.").required(),
    FieldDescriptor::count("dead_letter", "Rows dead-lettered so far.").required(),
    FieldDescriptor::count("lease_lost", "Stale or missing leases so far.").required(),
    FieldDescriptor::count("attempt_count", "Attempt count of the current item."),
    FieldDescriptor::duration_ms(
        "retry_delay_ms",
        "Scheduled delay relative to the dispatch time.",
    ),
    FieldDescriptor::code(
        "destination_reason",
        "Allowlisted provider failure category.",
    ),
];

/// Analytics batch completed.
pub const BATCH_COMPLETED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.analytics.dispatch.batch.completed"),
    "Analytics batch completed",
    "Observed outbox state with safe aggregate counts.",
    FIELDS,
)
    .with_outcome(::product_os_log_trace::EventOutcome::Completed);

/// No analytics rows claimed.
pub const BATCH_IDLE: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.analytics.dispatch.batch.idle"),
    "No analytics rows claimed",
    "Observed outbox state with safe aggregate counts.",
    FIELDS,
)
    .with_outcome(::product_os_log_trace::EventOutcome::Observed);

/// A dispatch future ended before observing the current operation's result.
pub const BATCH_INTERRUPTED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.analytics.dispatch.batch.interrupted"),
    "Analytics batch interrupted",
    "Confirmed transitions are counted; the in-flight operation has an unconfirmed result.",
    FIELDS,
)
    .with_outcome(::product_os_log_trace::EventOutcome::Interrupted);

/// Analytics delivery acknowledged.
pub const DELIVERED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.analytics.dispatch.delivered"),
    "Analytics delivery acknowledged",
    "Observed outbox state with safe aggregate counts.",
    FIELDS,
)
    .with_outcome(::product_os_log_trace::EventOutcome::Succeeded);

/// Analytics retry scheduled.
pub const RETRY_SCHEDULED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.analytics.dispatch.retry_scheduled"),
    "Analytics retry scheduled",
    "Observed outbox state with safe aggregate counts.",
    FIELDS,
)
    .with_outcome(::product_os_log_trace::EventOutcome::Retrying);

/// Analytics event dead-lettered.
pub const DEAD_LETTERED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.analytics.dispatch.dead_lettered"),
    "Analytics event dead-lettered",
    "Observed outbox state with safe aggregate counts.",
    FIELDS,
)
    .with_outcome(::product_os_log_trace::EventOutcome::Failed);

/// Analytics lease lost.
pub const LEASE_LOST: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.analytics.dispatch.lease_lost"),
    "Analytics lease lost",
    "Observed outbox state with safe aggregate counts.",
    FIELDS,
)
    .with_outcome(::product_os_log_trace::EventOutcome::Failed);

/// Analytics outbox operation failed.
pub const STORAGE_FAILED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.analytics.dispatch.storage_failed"),
    "Analytics outbox operation failed",
    "Observed outbox state with safe aggregate counts.",
    FIELDS,
)
    .with_outcome(::product_os_log_trace::EventOutcome::Failed);

/// Complete outbox producer manifest.
pub const ALL: &[&EventDescriptor] = &[
    &BATCH_COMPLETED,
    &BATCH_IDLE,
    &BATCH_INTERRUPTED,
    &DELIVERED,
    &RETRY_SCHEDULED,
    &DEAD_LETTERED,
    &LEASE_LOST,
    &STORAGE_FAILED,
    &ATTEMPT_FAILED,
];

fn emit(
    trace: &LogTrace,
    descriptor: &'static EventDescriptor,
    operation: &'static str,
    reason: &'static str,
    outcome: &'static str,
    text: &str,
    report: &DispatchReport,
    duration: u64,
    attempt: Option<u32>,
    delay: Option<u64>,
    destination_reason: Option<&'static str>,
) {
    let mut fields = vec![
        EventField::new("operation", FieldValue::Code(operation)),
        EventField::new("reason", FieldValue::Code(reason)),
        EventField::new("outcome", FieldValue::Code(outcome)),
        EventField::new(
            "explanation",
            FieldValue::Explanation(
                Explanation::from_reviewed(text).expect("reviewed bounded explanation"),
            ),
        ),
        EventField::new("duration_ms", FieldValue::DurationMs(duration)),
        EventField::new("claimed", FieldValue::Count(report.claimed)),
        EventField::new("delivered", FieldValue::Count(report.delivered)),
        EventField::new("retried", FieldValue::Count(report.retried)),
        EventField::new("dead_letter", FieldValue::Count(report.dead_letter)),
        EventField::new("lease_lost", FieldValue::Count(report.lease_lost)),
    ];
    if let Some(v) = attempt {
        fields.push(EventField::new(
            "attempt_count",
            FieldValue::Count(v.into()),
        ));
    }
    if let Some(v) = delay {
        fields.push(EventField::new("retry_delay_ms", FieldValue::DurationMs(v)));
    }
    if let Some(v) = destination_reason {
        fields.push(EventField::new("destination_reason", FieldValue::Code(v)));
    }
    let _ = trace.emit(&Event::new(descriptor, &fields));
}
fn safe_destination_reason(code: &str) -> &'static str {
    match code {
        "event_invalid" => "event_invalid",
        "transport_error" => "transport_error",
        "provider_rejected" => "provider_rejected",
        "configuration_invalid" => "configuration_invalid",
        _ => "destination_error",
    }
}
pub(crate) fn transition(
    trace: &LogTrace,
    operation: &'static str,
    reason: &'static str,
    report: &DispatchReport,
    duration: u64,
    attempt: u32,
    delay: Option<u64>,
    provider: Option<&str>,
) {
    let (descriptor, outcome, text) = match operation {
        "event_decode" => (&ATTEMPT_FAILED, "rejected", "The stored payload could not be decoded into the analytics envelope; check the named syntax, truncation, or schema-shape category and storage writer compatibility. The destination was not called; dead-letter storage has not yet been confirmed."),
        "event_validate" => (&ATTEMPT_FAILED, "rejected", "The decoded stored event failed the named local validation requirement; check the event contract and writer compatibility. The destination was not called; dead-letter storage has not yet been confirmed."),
        "destination" => (&ATTEMPT_FAILED, "failed", "The destination attempt failed; retry or dead-letter state has not yet been confirmed. Inspect the following outbox transition or storage failure."),
        "acknowledge" => (&DELIVERED, "acknowledged", "The destination returned success and the outbox acknowledged the current lease; this is not proof of downstream analytics processing."),
        "retry" => (&RETRY_SCHEDULED, "scheduled", "The outbox confirmed a retry schedule after a retryable destination failure; the attempt limit has not been reached."),
        "dead_letter" => (&DEAD_LETTERED, "dead_lettered", if reason == "attempts_exhausted" { "The attempt limit was reached and the outbox confirmed dead-letter state; no automatic retry remains scheduled." } else { "The event or destination failure was non-retryable and the outbox confirmed dead-letter state; review the failure before replay." }),
        _ => (&LEASE_LOST, "not_updated", "The lease token was missing or stale; this worker did not confirm the requested outbox state update. Another worker or a later lease may process the event."),
    };
    emit(
        trace,
        descriptor,
        operation,
        reason,
        outcome,
        text,
        report,
        duration,
        Some(attempt),
        delay,
        provider.map(safe_destination_reason),
    );
}
pub(crate) fn storage_failed(
    trace: &LogTrace,
    operation: &'static str,
    error: &product_os_store::ProductOSStoreError,
    report: &DispatchReport,
    duration: u64,
) {
    let (reason, cause) = error.diagnostic_detail();
    let context = if operation == "acknowledge" {
        "Destination delivery succeeded but acknowledgement failed; a later attempt may deliver the event again."
    } else {
        "The outbox operation failed; this batch stopped and earlier confirmed transitions remain reflected in the counts."
    };
    let text = format!("{context} {cause}");
    emit(
        trace,
        &STORAGE_FAILED,
        operation,
        reason,
        "failed",
        &text,
        report,
        duration,
        None,
        None,
        None,
    );
}
pub(crate) fn completed(trace: &LogTrace, report: &DispatchReport, duration: u64) {
    emit(trace, if report.claimed == 0 { &BATCH_IDLE } else { &BATCH_COMPLETED }, "batch", if report.claimed == 0 { "no_claims" } else { "batch_processed" }, "completed", "The batch finished processing its claims. Counts distinguish acknowledgements, retries, dead letters, and lease losses; completion does not mean every event was delivered.", report, duration, None, None, None);
}

pub(crate) fn interrupted(
    trace: &LogTrace,
    operation: &'static str,
    report: &DispatchReport,
    duration: u64,
) {
    let explanation = match operation {
        "claim" => "Dispatch ended while claiming rows. The claim may have taken effect; inspect lease expiry before retrying.",
        "destination" => "Dispatch ended during a destination call. Delivery is unconfirmed and a later attempt may duplicate it.",
        "acknowledge" => "The destination returned success, but acknowledgement is unconfirmed. A later attempt may duplicate delivery.",
        _ => "Dispatch ended during an outbox update. Its durable result is unconfirmed; inspect the lease and stored state before retrying.",
    };
    emit(
        trace,
        &BATCH_INTERRUPTED,
        operation,
        "scope_ended",
        "unconfirmed",
        explanation,
        report,
        duration,
        None,
        None,
        None,
    );
}

/// A destination failed before its retry/dead-letter transition was attempted.
pub const ATTEMPT_FAILED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.analytics.dispatch.attempt_failed"),
    "Analytics delivery attempt failed",
    "Preserves the primary destination outcome before a possible secondary storage failure.",
    FIELDS,
)
    .with_outcome(::product_os_log_trace::EventOutcome::Failed);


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
