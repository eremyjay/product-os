//! Stable, data-minimized event descriptors for command-control operations.

use std::prelude::v1::*;
use std::vec;

use product_os_log_trace::{
    Event, EventCode, EventDescriptor, EventField, Explanation, FieldDescriptor, FieldValue,
    LogTrace,
};

static AUTHENTICATION_FIELDS: &[FieldDescriptor] = &[
    FieldDescriptor::code("reason", "Authentication decision category.").required(),
    FieldDescriptor::explanation("explanation", "Reviewed authentication guidance.").required(),
];
static OPERATION_FIELDS: &[FieldDescriptor] = &[
    FieldDescriptor::code("operation", "Command-control operation category.").required(),
    FieldDescriptor::code("outcome", "Operation outcome category.").required(),
    FieldDescriptor::code("reason", "Operation reason category.").required(),
    FieldDescriptor::explanation("explanation", "Reviewed cause and guidance.").required(),
    FieldDescriptor::code("stage", "Failing or completed operation stage.").required(),
    FieldDescriptor::status_code("status", "Remote HTTP status, when available."),
    FieldDescriptor::duration_ms(
        "duration_ms",
        "Elapsed time at this operation boundary, when measured.",
    ),
    FieldDescriptor::count(
        "discovered_count",
        "Registry records imported into the local node map, when summarized.",
    ),
    FieldDescriptor::count(
        "skipped_count",
        "Registry records skipped during discovery, when summarized.",
    ),
    FieldDescriptor::count("error_count", "Observed discovery errors, when summarized."),
];
static REGISTRY_FIELDS: &[FieldDescriptor] = &[
    FieldDescriptor::code("operation", "Registry operation category.").required(),
    FieldDescriptor::code("reason", "Storage or registry cause.").required(),
    FieldDescriptor::explanation("explanation", "Reviewed cause and guidance.").required(),
    FieldDescriptor::code("stage", "Registry operation stage.").required(),
];

/// A command-control request passed local authentication.
pub static AUTHENTICATION_ALLOWED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.command_control.authentication.allowed"),
    "A command-control request passed signature verification.",
    "After the verification tag is checked against the stored shared key.",
    AUTHENTICATION_FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Succeeded);

/// A command-control request failed local authentication.
pub static AUTHENTICATION_DENIED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.command_control.authentication.denied"),
    "A command-control request failed signature verification.",
    "After required verification credentials are missing or the signature does not validate.",
    AUTHENTICATION_FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Rejected);

/// A command-control operation completed.
pub static OPERATION_COMPLETED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.command_control.operation.completed"),
    "A command-control operation completed.",
    "At the boundary where a self-trust, key exchange, pulse, announcement, service action, or health recovery completes.",
    OPERATION_FIELDS,
)
    .with_outcome(::product_os_log_trace::EventOutcome::Completed);

/// A command-control operation was rejected or failed.
pub static OPERATION_FAILED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.command_control.operation.failed"),
    "A command-control operation failed.",
    "At the boundary where a key exchange, remote request, pulse, announcement, or service action cannot complete.",
    OPERATION_FIELDS,
)
    .with_outcome(::product_os_log_trace::EventOutcome::Failed);

/// A command-control operation or monitored health state is degraded.
pub static OPERATION_DEGRADED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.command_control.operation.degraded"),
    "A command-control operation or monitored health state is degraded.",
    "When optional work is unavailable or a monitored sample becomes stale or crosses a configured threshold.",
    OPERATION_FIELDS,
)
    .with_outcome(::product_os_log_trace::EventOutcome::Degraded);

/// A command-control operation was rejected by a local or remote policy.
pub static OPERATION_REJECTED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.command_control.operation.rejected"),
    "A command-control operation was rejected.",
    "When a peer or local policy rejects an operation; credentials and peer details are excluded.",
    OPERATION_FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Rejected);

/// A registry operation failed while reading or writing node state.
pub static REGISTRY_FAILED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.command_control.registry.failed"),
    "A command-control registry operation failed.",
    "When a registry storage operation or stored-node decode fails; node data and keys are excluded.",
    REGISTRY_FIELDS,
)
    .with_outcome(::product_os_log_trace::EventOutcome::Failed);

/// Expected absence while reading registry state.
pub static REGISTRY_MISSING: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.command_control.registry.missing"),
    "Registry entry absent.",
    "When storage reports an absent value or row; absence is distinct from a backend outage.",
    REGISTRY_FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Observed);

/// Emit successful completion with explicit boundary guidance.
pub fn emit_completed(log_trace: &LogTrace, operation: &'static str) {
    emit_operation_detail(
        log_trace,
        &OPERATION_COMPLETED,
        operation,
        "completed",
        "none",
        "The reported command-control operation completed.",
        "operation",
        None,
    );
}

/// Emit a successful operation with its observed elapsed time.
pub fn emit_completed_with_duration(
    log_trace: &LogTrace,
    operation: &'static str,
    duration: std::time::Duration,
) {
    emit_operation_timed(
        log_trace,
        &OPERATION_COMPLETED,
        operation,
        "completed",
        "none",
        "The reported command-control operation completed.",
        "operation",
        None,
        Some(duration),
    );
}

/// Emit the aggregate result of a node-discovery pass without node identifiers.
pub fn emit_discovery_summary(
    log_trace: &LogTrace,
    discovered_count: u64,
    skipped_count: u64,
    error_count: u64,
    stage: &'static str,
    duration: std::time::Duration,
) {
    let (descriptor, outcome, reason, explanation) = if error_count == 0 {
        (
            &OPERATION_COMPLETED,
            "completed",
            "discovery_completed",
            "The registry discovery pass imported all returned records into the local node map.",
        )
    } else {
        (
            &OPERATION_DEGRADED,
            "degraded",
            "discovery_partial",
            "The registry discovery pass completed with records unavailable or skipped. Counts summarize observed local processing; inspect individual registry failures for typed causes.",
        )
    };
    let fields = [
        EventField::new("operation", FieldValue::Code("node_discovery")),
        EventField::new("outcome", FieldValue::Code(outcome)),
        EventField::new("reason", FieldValue::Code(reason)),
        EventField::new(
            "explanation",
            FieldValue::Explanation(
                Explanation::from_reviewed(explanation).expect("reviewed discovery summary"),
            ),
        ),
        EventField::new("stage", FieldValue::Code(stage)),
        EventField::new(
            "duration_ms",
            FieldValue::DurationMs(duration.as_millis().min(u128::from(u64::MAX)) as u64),
        ),
        EventField::new("discovered_count", FieldValue::Count(discovered_count)),
        EventField::new("skipped_count", FieldValue::Count(skipped_count)),
        EventField::new("error_count", FieldValue::Count(error_count)),
    ];
    let _ = log_trace.emit(&Event::new(descriptor, &fields));
}

/// Emit failure with reviewed stage-specific guidance.
pub fn emit_failed(
    log_trace: &LogTrace,
    operation: &'static str,
    reason: &'static str,
    status: Option<u16>,
) {
    let (stage, explanation) = reason_detail(reason);
    emit_operation_detail(
        log_trace,
        &OPERATION_FAILED,
        operation,
        "failed",
        reason,
        explanation,
        stage,
        status,
    );
}

/// Emit a failed operation with its observed elapsed time.
pub fn emit_failed_with_duration(
    log_trace: &LogTrace,
    operation: &'static str,
    reason: &'static str,
    status: Option<u16>,
    duration: std::time::Duration,
) {
    let (stage, explanation) = reason_detail(reason);
    emit_operation_timed(
        log_trace,
        &OPERATION_FAILED,
        operation,
        "failed",
        reason,
        explanation,
        stage,
        status,
        Some(duration),
    );
}

/// Emit expected rejection with reviewed guidance.
pub fn emit_rejected(
    log_trace: &LogTrace,
    operation: &'static str,
    reason: &'static str,
    status: Option<u16>,
) {
    let (stage, explanation) = reason_detail(reason);
    emit_operation_detail(
        log_trace,
        &OPERATION_REJECTED,
        operation,
        "rejected",
        reason,
        explanation,
        stage,
        status,
    );
}

/// Emit an expected rejection with its observed elapsed time.
pub fn emit_rejected_with_duration(
    log_trace: &LogTrace,
    operation: &'static str,
    reason: &'static str,
    status: Option<u16>,
    duration: std::time::Duration,
) {
    let (stage, explanation) = reason_detail(reason);
    emit_operation_timed(
        log_trace,
        &OPERATION_REJECTED,
        operation,
        "rejected",
        reason,
        explanation,
        stage,
        status,
        Some(duration),
    );
}

/// Emit reviewed detail; raw peer, credential, and payload data must not be supplied.
#[allow(clippy::too_many_arguments)]
pub fn emit_operation_detail(
    trace: &LogTrace,
    descriptor: &'static EventDescriptor,
    operation: &'static str,
    outcome: &'static str,
    reason: &'static str,
    explanation: &'static str,
    stage: &'static str,
    status: Option<u16>,
) {
    emit_operation_timed(
        trace,
        descriptor,
        operation,
        outcome,
        reason,
        explanation,
        stage,
        status,
        None,
    );
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn emit_operation_timed(
    trace: &LogTrace,
    descriptor: &'static EventDescriptor,
    operation: &'static str,
    outcome: &'static str,
    reason: &'static str,
    explanation: &'static str,
    stage: &'static str,
    status: Option<u16>,
    duration: Option<std::time::Duration>,
) {
    let mut fields = vec![
        EventField::new("operation", FieldValue::Code(operation)),
        EventField::new("outcome", FieldValue::Code(outcome)),
        EventField::new("reason", FieldValue::Code(reason)),
        EventField::new(
            "explanation",
            FieldValue::Explanation(
                Explanation::from_reviewed(explanation).expect("reviewed explanation"),
            ),
        ),
        EventField::new("stage", FieldValue::Code(stage)),
    ];
    if let Some(status) = status {
        fields.push(EventField::new("status", FieldValue::StatusCode(status)));
    }
    if let Some(duration) = duration {
        fields.push(EventField::new(
            "duration_ms",
            FieldValue::DurationMs(duration.as_millis().min(u128::from(u64::MAX)) as u64),
        ));
    }
    let _ = trace.emit(&Event::new(descriptor, &fields));
}

/// Emit authentication outcome without credentials or peer identity.
pub fn emit_authentication(trace: &LogTrace, allowed: bool, reason: &'static str) {
    let fields = [
        EventField::new("reason", FieldValue::Code(reason)),
        EventField::new(
            "explanation",
            FieldValue::Explanation(
                Explanation::from_reviewed(reason_detail(reason).1).expect("reviewed explanation"),
            ),
        ),
    ];
    let _ = trace.emit(&Event::new(
        if allowed {
            &AUTHENTICATION_ALLOWED
        } else {
            &AUTHENTICATION_DENIED
        },
        &fields,
    ));
}

/// Emit category-level registry failure for compatibility callers.
pub fn emit_registry_failed(trace: &LogTrace, operation: &'static str, reason: &'static str) {
    let (stage, explanation) = reason_detail(reason);
    emit_registry_detail(trace, operation, reason, explanation, stage);
}

/// Emit the actual reviewed storage or decoding cause at a registry boundary.
pub fn emit_registry_detail(
    trace: &LogTrace,
    operation: &'static str,
    reason: &'static str,
    explanation: &'static str,
    stage: &'static str,
) {
    let fields = [
        EventField::new("operation", FieldValue::Code(operation)),
        EventField::new("reason", FieldValue::Code(reason)),
        EventField::new(
            "explanation",
            FieldValue::Explanation(
                Explanation::from_reviewed(explanation).expect("reviewed explanation"),
            ),
        ),
        EventField::new("stage", FieldValue::Code(stage)),
    ];
    let _ = trace.emit(&Event::new(
        if matches!(reason, "value_missing" | "row_not_found") {
            &REGISTRY_MISSING
        } else {
            &REGISTRY_FAILED
        },
        &fields,
    ));
}

/// Preserve typed public request errors without formatting their payloads.
#[allow(deprecated)]
pub fn emit_request_failed(
    trace: &LogTrace,
    operation: &'static str,
    error: &product_os_request::ProductOSRequestError,
) {
    emit_request_failed_with_duration(trace, operation, error, None);
}

/// Report a request failure with the measured request duration when available.
#[allow(deprecated)]
pub fn emit_request_failed_with_duration(
    trace: &LogTrace,
    operation: &'static str,
    error: &product_os_request::ProductOSRequestError,
    duration: Option<std::time::Duration>,
) {
    use product_os_request::ProductOSRequestError as E;
    let reason = match error {
        E::InvalidUri(_) => "request_uri_invalid",
        E::Timeout(_) => "request_timeout",
        E::Tls(_) => "request_tls_failed",
        E::BodyError(_) => "response_read_failed",
        _ => "transport_error",
    };
    let (stage, explanation) = reason_detail(reason);
    emit_operation_timed(
        trace,
        &OPERATION_FAILED,
        operation,
        "failed",
        reason,
        explanation,
        stage,
        None,
        duration,
    );
}

/// Decode a peer response without substituting an empty body for a failed read.
pub fn decode_response<T: serde::de::DeserializeOwned>(
    trace: &LogTrace,
    operation: &'static str,
    body: Result<String, product_os_request::ProductOSRequestError>,
) -> Option<T> {
    decode_response_with_duration(trace, operation, body, None)
}

/// Decode a peer response and include the elapsed request duration on failures.
pub fn decode_response_with_duration<T: serde::de::DeserializeOwned>(
    trace: &LogTrace,
    operation: &'static str,
    body: Result<String, product_os_request::ProductOSRequestError>,
    duration: Option<std::time::Duration>,
) -> Option<T> {
    let body = match body {
        Ok(body) => body,
        Err(error) => {
            emit_request_failed_with_duration(trace, operation, &error, duration);
            return None;
        }
    };
    match serde_json::from_str(&body) {
        Ok(value) => Some(value),
        Err(error) => {
            let reason = match error.classify() {
                serde_json::error::Category::Eof => "response_json_incomplete",
                serde_json::error::Category::Syntax => "response_json_invalid",
                serde_json::error::Category::Data => "response_schema_invalid",
                serde_json::error::Category::Io => "response_read_failed",
            };
            if let Some(duration) = duration {
                emit_failed_with_duration(trace, operation, reason, None, duration);
            } else {
                emit_failed(trace, operation, reason, None);
            }
            None
        }
    }
}

/// Classify HTTP outcome without treating an error response as completed command execution.
pub fn emit_response(trace: &LogTrace, operation: &'static str, status: Option<u16>) {
    emit_response_with_duration(trace, operation, status, None);
}

/// Report the response-header outcome and the time spent obtaining it.
pub fn emit_response_with_duration(
    trace: &LogTrace,
    operation: &'static str,
    status: Option<u16>,
    duration: Option<std::time::Duration>,
) {
    let (descriptor, outcome, reason, stage, explanation) = match status {
        Some(200..=299) => (&OPERATION_COMPLETED, "completed", "response_received", "response_status", "The peer returned a successful HTTP response; any application-level result still requires caller interpretation."),
        Some(400..=499) => {
            let (stage, explanation) = reason_detail("remote_status_rejected");
            (&OPERATION_REJECTED, "rejected", "remote_status_rejected", stage, explanation)
        }
        Some(_) => {
            let (stage, explanation) = reason_detail("remote_status_unhealthy");
            (&OPERATION_FAILED, "failed", "remote_status_unhealthy", stage, explanation)
        }
        None => {
            let (stage, explanation) = reason_detail("response_status_missing");
            (&OPERATION_FAILED, "failed", "response_status_missing", stage, explanation)
        }
    };
    emit_operation_timed(
        trace,
        descriptor,
        operation,
        outcome,
        reason,
        explanation,
        stage,
        status,
        duration,
    );
}

/// Reviewed explanations for existing producer-owned reasons.
pub fn reason_detail(reason: &str) -> (&'static str, &'static str) {
    match reason {
        "signature_valid" => ("authentication", "Request authentication succeeded using the stored verification key."),
        "signature_invalid" => ("authentication", "The verification tag did not validate; check shared-key agreement and signed request canonicalization."),
        "verification_key_missing" => ("authentication", "No verification key is registered for the supplied identifier; complete key exchange before sending authenticated commands."),
        "verification_credentials_missing" => ("authentication", "Required verification credentials are absent or malformed; check the authentication headers."),
        "ml_kem_session_create_failed" => ("key_session", "The ML-KEM session could not be created; inspect the security provider and key-store diagnostics."),
        "ml_kem_encapsulation_failed" => ("key_encapsulation", "ML-KEM encapsulation failed; check key format and security-provider diagnostics."),
        "ml_kem_decapsulation_failed" => ("key_decapsulation", "ML-KEM decapsulation failed; check session matching and peer protocol compatibility."),
        "unsupported_key_exchange_protocol" => ("key_exchange_validation", "The peer key-exchange envelope does not match the required version, algorithm, session, or ciphertext shape."),
        "remote_key_conflict" => ("key_exchange", "The peer rejected a conflicting key exchange; inspect peer session and key lifecycle."),
        "request_encode_failed" => ("request_encode", "The outgoing key-exchange request could not be serialized; inspect its data model."),
        "response_decode_failed" => ("response_decode", "The response did not match the expected protocol shape; check peer version and response content type."),
        "response_json_incomplete" => ("response_decode", "The peer response ended before the JSON document was complete; inspect peer framing and transfer completion."),
        "response_json_invalid" => ("response_decode", "The peer response contains invalid JSON; check the peer response format and content type."),
        "response_schema_invalid" => ("response_decode", "The peer JSON does not match the expected protocol schema; check peer version and required fields."),
        "response_read_failed" => ("response_read", "The response body could not be read or decoded; inspect transfer completion and peer framing."),
        "remote_request_failed" => ("request", "The remote request failed; inspect the request-client diagnostics for the transport cause."),
        "transport_error" => ("request", "The request transport failed; inspect shared request-client diagnostics for DNS, connection, or body-transfer causes."),
        "request_uri_invalid" => ("request_build", "The configured endpoint is not a valid request URI; inspect endpoint configuration."),
        "request_timeout" => ("request", "The remote request exceeded its deadline; inspect peer responsiveness and timeout configuration."),
        "request_tls_failed" => ("tls", "TLS setup or verification failed; check the approved provider, certificate trust, and peer configuration."),
        "remote_status_unhealthy" => ("response_status", "The peer returned an unexpected HTTP status; inspect its service health and protocol expectations."),
        "remote_status_rejected" => ("response_status", "The peer rejected the request; use the status to distinguish authentication, authorization, conflict, and input rejection."),
        "response_status_missing" => ("response_status", "The response has no HTTP status; inspect the response adapter and transport result."),
        "controller_lock_timeout" => ("controller_lock", "The controller lock was not acquired before its deadline; inspect contention or a stalled operation."),
        "local_presence_lost" => ("presence_check", "The local node no longer matches remote registry state; inspect discovery, persistence failures, and identity configuration."),
        "duplicate_local_identity" => ("identity_check", "Another registry entry conflicts with the local identity; inspect node identity provisioning."),
        "invalid_schedule" => ("schedule_parse", "The configured schedule could not be parsed; check cron syntax and supported ranges."),
        "no_following_run" => ("schedule_next", "The schedule has no run after the current occurrence; inspect schedule boundaries."),
        "no_next_run" => ("schedule_next", "The schedule has no future occurrence; inspect date and time constraints."),
        "timer_range_exceeded" => ("schedule_timer", "The next scheduled delay exceeds the timer range; reduce the scheduling interval."),
        "local_node_encode_failed" => ("node_encode", "Local node state could not be serialized for announcement; inspect its data model."),
        "remote_authentication_rejected" => ("authentication", "The peer rejected authentication; inspect key agreement and required verification credentials."),
        "remote_key_mismatch" => ("authentication", "The peer reported mismatched key state; inspect the key-exchange lifecycle."),
        "service_start_failed" => ("service_start", "A configured service did not start; inspect service-specific startup diagnostics."),
        "service_status_failed" => ("service_status", "A service health/status operation failed; inspect service state and dependencies."),
        "storage_read_failed" => ("registry_read", "Registry state could not be read; inspect storage availability and typed backend diagnostics."),
        "storage_write_failed" => ("registry_write", "Registry state could not be persisted; inspect backend availability, permissions, and capacity."),
        "registry_write_failed" => ("registry_write", "The local node could not be persisted to the registry. Inspect the correlated typed storage or serialization failure before retrying."),
        "stored_node_decode_failed" => ("node_decode", "Stored node data is malformed or incompatible; inspect registry schema/version and the failed writer."),
        "node_encode_failed" => ("node_encode", "Node state could not be serialized; storage was not attempted."),
        "node_routes_invalid" => ("node_routes", "Stored node capabilities contain invalid routing entries; inspect route patterns and duplicates."),
        _ => ("operation", "The operation failed without a more specific cause; inspect its producer and related dependency diagnostics."),
    }
}

/// Complete producer descriptor manifest for consumer policy coverage.
pub const ALL: &[&EventDescriptor] = &[
    &AUTHENTICATION_ALLOWED,
    &AUTHENTICATION_DENIED,
    &OPERATION_COMPLETED,
    &OPERATION_FAILED,
    &OPERATION_DEGRADED,
    &OPERATION_REJECTED,
    &REGISTRY_FAILED,
    &REGISTRY_MISSING,
];

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;
    #[derive(Default)]
    struct Capture(Mutex<Vec<(String, Vec<(String, String)>)>>);
    impl product_os_log_trace::EventHook for Capture {
        fn emit(&self, event: &Event<'_>) -> Result<(), product_os_log_trace::EmitError> {
            event.validate().unwrap();
            let fields = event
                .fields
                .iter()
                .map(|field| {
                    (
                        field.key.into(),
                        match field.value {
                            FieldValue::Code(value) => value.into(),
                            FieldValue::Explanation(value) => value.as_str().into(),
                            FieldValue::StatusCode(value) => value.to_string(),
                            FieldValue::DurationMs(value) => value.to_string(),
                            _ => panic!("unexpected field"),
                        },
                    )
                })
                .collect();
            self.0
                .lock()
                .unwrap()
                .push((event.descriptor.code.as_str().into(), fields));
            Ok(())
        }
    }

    #[test]
    fn diagnostics_distinguish_remote_status_and_request_causes() {
        let capture = Box::leak(Box::new(Capture::default()));
        let trace = LogTrace::from_static(capture);
        for status in [Some(200), Some(403), Some(503), None] {
            emit_response(&trace, "remote_command_request", status);
        }
        use product_os_request::ProductOSRequestError as E;
        for error in [
            E::Timeout("PRIVATE_TIMEOUT".into()),
            E::Tls("PRIVATE_CERT".into()),
            E::InvalidUri("PRIVATE_URI".into()),
            E::BodyError("PRIVATE_BODY".into()),
        ] {
            emit_request_failed(&trace, "remote_ask_request", &error);
        }
        let rows = capture.0.lock().unwrap();
        assert_eq!(rows[0].0, OPERATION_COMPLETED.code.as_str());
        assert_eq!(rows[1].0, OPERATION_REJECTED.code.as_str());
        assert_eq!(rows[2].0, OPERATION_FAILED.code.as_str());
        assert!(rows[3]
            .1
            .contains(&("reason".into(), "response_status_missing".into())));
        for (index, reason) in [
            "request_timeout",
            "request_tls_failed",
            "request_uri_invalid",
            "response_read_failed",
        ]
        .iter()
        .enumerate()
        {
            assert!(rows[index + 4]
                .1
                .contains(&("reason".into(), (*reason).into())));
        }
        assert!(!std::format!("{rows:?}").contains("PRIVATE_"));
    }

    #[test]
    fn diagnostics_authentication_registry_and_consumers_keep_explanations() {
        let capture = Box::leak(Box::new(Capture::default()));
        let trace = LogTrace::from_static(capture);
        emit_authentication(&trace, false, "verification_key_missing");
        emit_authentication(&trace, false, "signature_invalid");
        emit_registry_failed(&trace, "get_node", "stored_node_decode_failed");
        let detail = product_os_store::StoreFailureKind::ValueMissing.diagnostic_detail();
        emit_registry_detail(&trace, "get_node", detail.0, detail.1, "registry_read");
        let rows = capture.0.lock().unwrap();
        assert!(rows[0]
            .1
            .iter()
            .any(|(key, value)| key == "explanation" && value.contains("key exchange")));
        assert!(rows[1]
            .1
            .iter()
            .any(|(key, value)| key == "explanation" && value.contains("canonicalization")));
        assert_eq!(rows[3].0, REGISTRY_MISSING.code.as_str());
        for descriptor in ALL {
            let policy = product_os_log_trace::tracing::product_os_command_control_default_policy(
                descriptor.code.as_str(),
            );
            assert_eq!(
                product_os_log_trace::tracing::validate_policy_coverage(descriptor, policy, &[]),
                Ok(())
            );
        }
    }

    #[test]
    fn response_decoding_preserves_read_and_schema_causes_and_request_duration() {
        let capture = Box::leak(Box::new(Capture::default()));
        let trace = LogTrace::from_static(capture);
        for body in [
            Err(product_os_request::ProductOSRequestError::BodyError(
                "PRIVATE_BODY".into(),
            )),
            Ok("{\"PRIVATE_BODY\":".into()),
            Ok("{PRIVATE_BODY}".into()),
            Ok("42".into()),
        ] {
            assert!(
                decode_response::<serde_json::Map<String, serde_json::Value>>(
                    &trace, "announce", body
                )
                .is_none()
            );
        }
        assert!(
            decode_response::<serde_json::Value>(&trace, "announce", Ok("{}".into())).is_some()
        );
        emit_response_with_duration(
            &trace,
            "remote_command_request",
            Some(200),
            Some(std::time::Duration::from_millis(42)),
        );
        let rows = capture.0.lock().unwrap();
        for (row, reason) in rows.iter().zip([
            "response_read_failed",
            "response_json_incomplete",
            "response_json_invalid",
            "response_schema_invalid",
        ]) {
            assert!(
                row.1.contains(&("reason".into(), reason.into())),
                "expected {reason}, got {row:?}"
            );
        }
        assert!(rows[4].1.contains(&("duration_ms".into(), "42".into())));
        assert!(!std::format!("{rows:?}").contains("PRIVATE_BODY"));
    }
}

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
