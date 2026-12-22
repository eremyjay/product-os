//! Reviewed analytics destination outcomes without payloads or credentials.
use product_os_log_trace::{
    Event, EventCode, EventDescriptor, EventField, Explanation, FieldDescriptor, FieldValue,
    LogTrace,
};
const FIELDS: &[FieldDescriptor] = &[
    FieldDescriptor::code("operation", "Destination operation.").required(),
    FieldDescriptor::code("reason", "Reviewed reason category.").required(),
    FieldDescriptor::code("stage", "Affected operation stage.").required(),
    FieldDescriptor::code("outcome", "Observed outcome.").required(),
    FieldDescriptor::explanation("explanation", "Reviewed meaning and investigation hints.")
        .required(),
    FieldDescriptor::duration_ms("duration_ms", "Elapsed operation time.").required(),
    FieldDescriptor::code(
        "status_class",
        "Provider HTTP status category when available.",
    ),
    FieldDescriptor::status_code("status", "Observed HTTP status when available."),
    FieldDescriptor::count(
        "issue_count",
        "Provider validation issue count; details are excluded.",
    ),
];
/// An operation produced its expected response.
pub const DESTINATION_OPERATION_COMPLETED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.analytics.destination.operation.completed"),
    "Analytics operation completed",
    "HTTP receipt or clean validation, not downstream processing confirmation.",
    FIELDS,
)
    .with_outcome(::product_os_log_trace::EventOutcome::Completed);
/// An operation could not complete.
pub const DESTINATION_OPERATION_FAILED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.analytics.destination.operation.failed"),
    "Analytics operation failed",
    "Transport, response, or upstream service failure.",
    FIELDS,
)
    .with_outcome(::product_os_log_trace::EventOutcome::Failed);
/// Input or provider validation rejected the operation.
pub const DESTINATION_OPERATION_REJECTED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.analytics.destination.operation.rejected"),
    "Analytics operation rejected",
    "Invalid event, HTTP rejection, or provider validation findings.",
    FIELDS,
)
    .with_outcome(::product_os_log_trace::EventOutcome::Rejected);
/// Complete producer manifest.
pub const ALL: &[&EventDescriptor] = &[
    &DESTINATION_OPERATION_COMPLETED,
    &DESTINATION_OPERATION_FAILED,
    &DESTINATION_OPERATION_REJECTED,
];

fn emit(
    trace: &LogTrace,
    descriptor: &'static EventDescriptor,
    operation: &'static str,
    reason: &'static str,
    stage: &'static str,
    text: &'static str,
    duration: u64,
    status_class: Option<&'static str>,
    status: Option<u16>,
    count: Option<u64>,
) {
    let outcome = if descriptor.code == DESTINATION_OPERATION_COMPLETED.code {
        "completed"
    } else if descriptor.code == DESTINATION_OPERATION_REJECTED.code {
        "rejected"
    } else {
        "failed"
    };
    let mut fields = vec![
        EventField::new("operation", FieldValue::Code(operation)),
        EventField::new("reason", FieldValue::Code(reason)),
        EventField::new("stage", FieldValue::Code(stage)),
        EventField::new("outcome", FieldValue::Code(outcome)),
        EventField::new(
            "explanation",
            FieldValue::Explanation(
                Explanation::from_reviewed(text).expect("reviewed explanation"),
            ),
        ),
        EventField::new("duration_ms", FieldValue::DurationMs(duration)),
    ];
    if let Some(value) = status_class {
        fields.push(EventField::new("status_class", FieldValue::Code(value)));
    }
    if let Some(value) = status {
        fields.push(EventField::new("status", FieldValue::StatusCode(value)));
    }
    if let Some(value) = count {
        fields.push(EventField::new("issue_count", FieldValue::Count(value)));
    }
    let _ = trace.emit(&Event::new(descriptor, &fields));
}
/// Compatibility completion helper; no HTTP status is fabricated.
pub fn emit_completed(trace: &LogTrace, operation: &'static str, duration: u64) {
    let (reason, text) = if operation == "validation" {
        ("validation_clear", "The provider validation response contained no issues; this does not establish downstream delivery or credential validity.")
    } else {
        ("http_accepted", "The delivery endpoint returned an HTTP success response; downstream analytics processing is not confirmed.")
    };
    emit(
        trace,
        &DESTINATION_OPERATION_COMPLETED,
        operation,
        reason,
        "provider_response",
        text,
        duration,
        None,
        None,
        None,
    );
}
/// Compatibility failure helper retaining reviewed stages and reasons.
pub fn emit_failed(
    trace: &LogTrace,
    operation: &'static str,
    reason: &'static str,
    status_class: &'static str,
    duration: u64,
) {
    let (stage, text) = match reason {
        "event_invalid" => ("event_validate", "The event failed local validation; check its schema, consent, source, context, and allowed properties."),
        "provider_rejected" if status_class == "rate_limited" => ("provider_response", "The provider rate-limited the request; the dispatcher may schedule retry according to its configured policy."),
        "provider_rejected" => ("provider_response", "The provider returned a non-success HTTP status; check endpoint configuration and provider availability. Response content is excluded."),
        "response_missing" => ("response_body", "The validation endpoint returned no readable body; a validation report could not be established."),
        "response_read_failed" => ("response_body", "The provider response body could not be read; parsing did not complete and validation was not established."),
        "response_invalid" => ("response_decode", "The validation report could not be decoded; check response format and endpoint compatibility."),
        _ => ("request_send", "The destination request failed before a successful response was established; inspect transport and configuration."),
    };
    let rejected = reason == "event_invalid"
        || (reason == "provider_rejected" && status_class != "server_error");
    emit(
        trace,
        if rejected {
            &DESTINATION_OPERATION_REJECTED
        } else {
            &DESTINATION_OPERATION_FAILED
        },
        operation,
        reason,
        stage,
        text,
        duration,
        Some(status_class),
        None,
        None,
    );
}
/// Preserve typed request failure causes without copying URL-bearing error strings.
pub fn emit_request_failed(
    trace: &LogTrace,
    operation: &'static str,
    error: &product_os_request::ProductOSRequestError,
    duration: u64,
) {
    use product_os_request::ProductOSRequestError::{BodyError, InvalidUri, Timeout, Tls};
    let (reason, stage, text) = match error {
        InvalidUri(_) => ("invalid_uri", "request_build", "The destination URI is invalid; check endpoint configuration."),
        Timeout(_) => ("request_timeout", "request_send", "The request timed out; check provider responsiveness, connectivity, and timeout configuration."),
        Tls(_) => ("tls_failed", "tls", "TLS setup or verification failed; check provider trust and TLS configuration without bypassing verification."),
        BodyError(_) => ("body_read_failed", "response_body", "The response body could not be read; the HTTP status alone does not establish a complete validation report."),
        _ => ("transport_failed", "request_send", "The request transport failed; check connectivity and provider availability."),
    };
    emit(
        trace,
        &DESTINATION_OPERATION_FAILED,
        operation,
        reason,
        stage,
        text,
        duration,
        None,
        None,
        None,
    );
}
/// Preserve local event-validation categories without event or identifier values.
pub fn emit_event_invalid(
    trace: &LogTrace,
    operation: &'static str,
    error: &crate::EventValidationError,
    duration: u64,
) {
    let reason = error.diagnostic_reason();
    emit(trace, &DESTINATION_OPERATION_REJECTED, operation, reason, "event_validate", "The event failed the named local validation requirement; delivery was not attempted. Check the event contract without logging its content.", duration, None, None, None);
}
/// Publish the outcome of a parsed provider validation report, without provider messages.
pub fn emit_validation_report(trace: &LogTrace, count: usize, duration: u64) {
    if count == 0 {
        emit_completed(trace, "validation", duration);
    } else {
        emit(trace, &DESTINATION_OPERATION_REJECTED, "validation", "validation_findings", "provider_validation", "The provider returned validation issues; inspect the restricted validation report. Provider field paths and descriptions are excluded from operational logs.", duration, None, None, Some(count as u64));
    }
}

/// Report the actual provider HTTP status without response content.
pub fn emit_provider_response(
    trace: &LogTrace,
    operation: &'static str,
    status: u16,
    duration: u64,
) {
    let class = if status == 429 {
        "rate_limited"
    } else if status >= 500 {
        "server_error"
    } else if status >= 400 {
        "client_error"
    } else if (200..300).contains(&status) {
        "success"
    } else {
        "other"
    };
    let (reason, text) = match status {
        200..=299 => ("http_accepted", "The destination returned HTTP success; downstream analytics processing is not confirmed."),
        401 | 403 => ("provider_authorization", "The provider denied authentication or authorization; check server-side credentials and destination permissions."),
        404 => ("provider_endpoint_missing", "The provider endpoint was not found; check the configured endpoint and region."),
        429 => ("provider_rate_limited", "The provider rate-limited the request; retry is subject to dispatcher backoff and attempt limits."),
        500..=599 => ("provider_service_failed", "The provider reported a server error; retry is subject to dispatcher policy and provider availability."),
        400..=499 => ("provider_request_rejected", "The provider rejected the request; check endpoint configuration and payload compatibility without logging the payload."),
        _ => ("provider_status_unexpected", "The provider returned an unexpected non-success status; check redirects and endpoint configuration."),
    };
    let descriptor = if (200..300).contains(&status) {
        &DESTINATION_OPERATION_COMPLETED
    } else if status >= 500 {
        &DESTINATION_OPERATION_FAILED
    } else {
        &DESTINATION_OPERATION_REJECTED
    };
    emit(
        trace,
        descriptor,
        operation,
        reason,
        "provider_response",
        text,
        duration,
        Some(class),
        Some(status),
        None,
    );
}

/// Configuration rejection before a destination or request client is available.
pub(crate) fn emit_configuration_rejected(
    trace: &LogTrace,
    reason: &'static str,
    explanation: &'static str,
    duration: u64,
) {
    emit(
        trace,
        &DESTINATION_OPERATION_REJECTED,
        "configuration",
        reason,
        "configuration",
        explanation,
        duration,
        None,
        None,
        None,
    );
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
