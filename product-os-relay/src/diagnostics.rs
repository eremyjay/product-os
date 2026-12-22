//! Structured relay gateway diagnostics. Fields exclude peer credentials, addresses and payloads.

use product_os_log_trace::{EventCode, EventDescriptor, EventOutcome, FieldDescriptor};

const FIELDS: &[FieldDescriptor] = &[
    FieldDescriptor::code("outcome", "Observed operation outcome.").required(),
    FieldDescriptor::code("stage", "Gateway operation stage.").required(),
    FieldDescriptor::code("reason", "Reviewed gateway reason category.").required(),
    FieldDescriptor::explanation("explanation", "Reviewed cause and investigation guidance.")
        .required(),
    FieldDescriptor::count(
        "connection_id",
        "Gateway-local connection sequence, when assigned.",
    ),
    FieldDescriptor::count("byte_count", "Observed payload byte count, when available."),
];

/// A gateway operation was observed.
pub const OBSERVED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.relay.gateway.observed"),
    "A gateway operation was observed.",
    "A gateway operation reached the reported stage.",
    FIELDS,
)
.with_outcome(EventOutcome::Observed);

/// A gateway operation returned.
pub const COMPLETED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.relay.gateway.completed"),
    "A gateway operation returned.",
    "A gateway operation reached the reported stage.",
    FIELDS,
)
.with_outcome(EventOutcome::Completed);

/// A gateway request was rejected.
pub const REJECTED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.relay.gateway.rejected"),
    "A gateway request was rejected.",
    "A gateway operation reached the reported stage.",
    FIELDS,
)
.with_outcome(EventOutcome::Rejected);

/// A gateway operation failed.
pub const FAILED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.relay.gateway.failed"),
    "A gateway operation failed.",
    "A gateway operation reached the reported stage.",
    FIELDS,
)
.with_outcome(EventOutcome::Failed);

/// A gateway wait expired.
pub const TIMED_OUT: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.relay.gateway.timed_out"),
    "A gateway wait expired.",
    "A gateway operation reached the reported stage.",
    FIELDS,
)
.with_outcome(EventOutcome::TimedOut);

/// Complete gateway producer descriptor manifest.
pub const ALL: &[&EventDescriptor] = &[&OBSERVED, &COMPLETED, &REJECTED, &FAILED, &TIMED_OUT];

#[cfg(feature = "gateway")]
pub(crate) fn reason(code: &crate::RelayErrorCode) -> &'static str {
    use crate::RelayErrorCode::*;
    match code {
        MalformedFrame => "malformed_frame",
        FrameTooLarge => "frame_too_large",
        UnsupportedVersion => "unsupported_version",
        InvalidMessage => "invalid_message",
        PolicyDenied => "policy_denied",
        InvalidToken => "invalid_token",
        CapabilityDenied => "capability_denied",
        Unauthorized => "unauthorized",
        ClientNotFound => "client_not_found",
        ClientRevoked => "client_revoked",
        ClientAtCapacity => "client_at_capacity",
        ClientUnavailable => "client_unavailable",
        Timeout => "timeout",
        QuotaExceeded => "quota_exceeded",
        StreamError => "stream_error",
        SizeLimitExceeded => "size_limit_exceeded",
    }
}

#[cfg(feature = "gateway")]
pub(crate) fn emit(
    trace: &product_os_log_trace::LogTrace,
    descriptor: &'static EventDescriptor,
    stage: &'static str,
    reason: &'static str,
    explanation: &'static str,
    connection: Option<u64>,
    bytes: Option<u64>,
) {
    use product_os_log_trace::{Event, EventField, Explanation, FieldValue};
    let mut fields = vec![
        EventField::new("outcome", FieldValue::Code(descriptor.outcome.as_str())),
        EventField::new("stage", FieldValue::Code(stage)),
        EventField::new("reason", FieldValue::Code(reason)),
        EventField::new(
            "explanation",
            FieldValue::Explanation(
                Explanation::from_reviewed(explanation).expect("reviewed relay guidance"),
            ),
        ),
    ];
    if let Some(id) = connection {
        fields.push(EventField::new("connection_id", FieldValue::Count(id)));
    }
    if let Some(count) = bytes {
        fields.push(EventField::new("byte_count", FieldValue::Count(count)));
    }
    let _ = trace.emit(&Event::new(descriptor, &fields));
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
