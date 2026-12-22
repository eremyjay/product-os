//! Stable operational event points published by the content crate.

use product_os_log_trace::{
    Event, EventCode, EventDescriptor, EventField, Explanation, FieldDescriptor, FieldValue,
    LogTrace,
};

const FIELDS: &[FieldDescriptor] = &[
    FieldDescriptor::code("operation", "Content boundary.").required(),
    FieldDescriptor::code("stage", "Affected stage.").required(),
    FieldDescriptor::code("reason", "Reviewed cause or decision category.").required(),
    FieldDescriptor::code("outcome", "Observed result.").required(),
    FieldDescriptor::explanation("explanation", "Meaning and investigation hints.").required(),
];
/// Content storage or rendering operation completed.
pub const OPERATION_COMPLETED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.content.operation.completed"),
    "Content operation completed",
    "Emitted after a content storage setup operation succeeds.",
    FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Completed);

/// Content storage or rendering operation failed.
pub const OPERATION_FAILED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.content.operation.failed"),
    "Content operation failed",
    "Emitted when an internal content operation fails.",
    FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Failed);

/// A content request was rejected by policy or because the resource is absent.
pub const REQUEST_REJECTED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.content.request.rejected"),
    "Content request rejected",
    "Emitted when content authorization or lookup rejects a request.",
    FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Rejected);

fn emit(
    trace: &LogTrace,
    descriptor: &'static EventDescriptor,
    operation: &'static str,
    stage: &'static str,
    reason: &'static str,
    outcome: &'static str,
    explanation: &str,
) {
    let fields = [
        EventField::new("operation", FieldValue::Code(operation)),
        EventField::new("stage", FieldValue::Code(stage)),
        EventField::new("reason", FieldValue::Code(reason)),
        EventField::new("outcome", FieldValue::Code(outcome)),
        EventField::new(
            "explanation",
            FieldValue::Explanation(
                Explanation::from_reviewed(explanation).expect("reviewed explanation"),
            ),
        ),
    ];
    let _ = trace.emit(&Event::new(descriptor, &fields));
}

/// Compatibility completion helper; existence checks do not establish new table creation.
pub fn emit_completed(trace: &LogTrace, operation: &'static str, outcome: &'static str) {
    emit(trace, &OPERATION_COMPLETED, operation, "schema", "statement_accepted", outcome,
        "The storage backend accepted this schema operation. An existing table may have been retained; this does not establish full schema compatibility or completion of later setup steps.");
}
/// Compatibility failure helper for producers that no longer retain a typed cause.
pub fn emit_failed(trace: &LogTrace, operation: &'static str, reason: &'static str) {
    let (stage, explanation) = match reason {
        "store_error" | "backend_error" => ("storage", "The content storage operation failed; the legacy error does not retain a typed backend cause. Check storage availability, schema, and permissions."),
        _ => ("processing", "Content processing failed; the legacy error does not retain a more specific cause. Check content format, template references, transformations, and response construction."),
    };
    emit(
        trace,
        &OPERATION_FAILED,
        operation,
        stage,
        reason,
        "failed",
        explanation,
    );
}
/// Categorized rejection without content paths, host values, or credentials.
pub fn emit_rejected(trace: &LogTrace, operation: &'static str, reason: &'static str) {
    let (stage, explanation) = match reason {
        "authorization_denied" => ("authorization", "Content authorization was not established; check credentials and required scopes without logging token or identity data."),
        "host_missing" => ("request_host", "Neither the request URI nor the Host header supplied a host; content routing was not attempted."),
        "host_invalid_encoding" => ("request_host", "The Host header could not be decoded as text; content routing was not attempted."),
        "host_empty" => ("request_host", "The Host header did not contain a usable host; content routing was not attempted."),
        _ => ("lookup", "The requested content or template was not found; check publication, site routing, and referenced resources without logging paths or content."),
    };
    emit(
        trace,
        &REQUEST_REJECTED,
        operation,
        stage,
        reason,
        "rejected",
        explanation,
    );
}
/// Preserve typed backend causes before returning a content-layer error.
pub fn emit_store_failed(
    trace: &LogTrace,
    operation: &'static str,
    error: &product_os_store::ProductOSStoreError,
) {
    let (reason, cause) = error.diagnostic_detail();
    emit(trace, &OPERATION_FAILED, operation, "storage", reason, "failed", &format!("The content storage operation failed; inspect its typed cause and any transaction outcome. Earlier completed schema steps may remain applied. {cause}"));
}

/// Preserve the producer's known boundary and classify input rejection separately from infrastructure failure.
pub fn emit_known_failure(
    trace: &LogTrace,
    operation: &'static str,
    kind: crate::ContentFailureKind,
) {
    let (stage, reason, explanation, rejected) = kind.diagnostic_detail();
    emit(
        trace,
        if rejected {
            &REQUEST_REJECTED
        } else {
            &OPERATION_FAILED
        },
        operation,
        stage,
        reason,
        if rejected { "rejected" } else { "failed" },
        explanation,
    );
}

const RESPONSE_FIELDS: &[FieldDescriptor] = &[
    FieldDescriptor::code("operation", "Content request operation.").required(),
    FieldDescriptor::code("stage", "Last observed handler boundary.").required(),
    FieldDescriptor::code("reason", "Response or interruption category.").required(),
    FieldDescriptor::code("outcome", "Observed response state.").required(),
    FieldDescriptor::explanation("explanation", "Meaning and investigation hints.").required(),
    FieldDescriptor::duration_ms(
        "duration_ms",
        "Elapsed operation time; not body delivery time.",
    )
    .required(),
    FieldDescriptor::status_code("status", "Actual response status if constructed."),
];
/// A non-error response was constructed, not necessarily transferred.
pub const RESPONSE_READY: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.content.response.ready"),
    "Content response ready",
    "Handler response construction finished.",
    RESPONSE_FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Succeeded);
/// A client-error response was constructed.
pub const RESPONSE_REJECTED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.content.response.rejected"),
    "Content rejection response ready",
    "Actual 4xx response; inspect preceding causal event.",
    RESPONSE_FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Rejected);
/// A server-error response was constructed.
pub const RESPONSE_FAILED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.content.response.failed"),
    "Content failure response ready",
    "Actual 5xx response; inspect preceding causal event.",
    RESPONSE_FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Failed);
/// A handler scope ended without a response result.
pub const REQUEST_INTERRUPTED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.content.request.interrupted"),
    "Content request interrupted",
    "No response construction result was observed.",
    RESPONSE_FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Interrupted);

/// No custom error page was configured; the default empty body was constructed.
pub const ERROR_PAGE_DEFAULT: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.content.error_page.default"),
    "Default content error page",
    "Expected absence of a custom error page.",
    RESPONSE_FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Degraded);
/// Custom error page lookup/render failed, but a fallback response was constructed.
pub const ERROR_PAGE_DEGRADED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.content.error_page.degraded"),
    "Content error page degraded",
    "Fallback preserves the original HTTP status.",
    RESPONSE_FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Degraded);

pub(crate) fn emit_error_page_fallback(
    trace: &LogTrace,
    stage: &'static str,
    error: Option<&crate::ProductOSContentError>,
    status: u16,
    duration: u64,
) {
    use crate::ProductOSContentError;
    let (reason, detail) = match error {
        None => ("not_configured", "No custom error page matched; the configured default is an empty body."),
        Some(ProductOSContentError::StorageFailure(error)) => error.diagnostic_detail(),
        Some(ProductOSContentError::Failure(kind)) => { let (_, reason, detail, _) = kind.diagnostic_detail(); (reason, detail) },
        Some(ProductOSContentError::StoreError(_)) => ("legacy_storage_error", "Custom error-page rendering returned a legacy storage/configuration error without a typed cause; check template references and storage."),
        Some(ProductOSContentError::DoesNotExist(_)) => ("reference_missing", "A referenced error-page resource was not found; check template and publication state."),
        Some(ProductOSContentError::AuthenticationError(_)) => ("authorization_unconfirmed", "Custom error-page authorization was not established; check policy and controller diagnostics."),
        Some(ProductOSContentError::ProcessingError(_)) => ("legacy_processing_error", "Custom error-page rendering failed without a typed cause; check content format and template processing."),
    };
    let explanation = format!("An empty fallback response was constructed while preserving the requested HTTP status. {detail} Body transfer is not confirmed.");
    let fields = [
        EventField::new("operation", FieldValue::Code("error_page")),
        EventField::new("stage", FieldValue::Code(stage)),
        EventField::new("reason", FieldValue::Code(reason)),
        EventField::new("outcome", FieldValue::Code("empty_response_ready")),
        EventField::new(
            "explanation",
            FieldValue::Explanation(
                Explanation::from_reviewed(&explanation).expect("reviewed explanation"),
            ),
        ),
        EventField::new("duration_ms", FieldValue::DurationMs(duration)),
        EventField::new("status", FieldValue::StatusCode(status)),
    ];
    let _ = trace.emit(&Event::new(
        if error.is_some() {
            &ERROR_PAGE_DEGRADED
        } else {
            &ERROR_PAGE_DEFAULT
        },
        &fields,
    ));
}

pub(crate) struct RequestOperation {
    trace: LogTrace,
    started: std::time::Instant,
    pub(crate) stage: &'static str,
    finished: bool,
}
impl RequestOperation {
    pub(crate) fn new(trace: LogTrace) -> Self {
        Self {
            trace,
            started: std::time::Instant::now(),
            stage: "request_host",
            finished: false,
        }
    }
    fn emit(
        &self,
        descriptor: &'static EventDescriptor,
        reason: &'static str,
        outcome: &'static str,
        explanation: &'static str,
        status: Option<u16>,
    ) {
        let mut fields = vec![
            EventField::new("operation", FieldValue::Code("content_request")),
            EventField::new("stage", FieldValue::Code(self.stage)),
            EventField::new("reason", FieldValue::Code(reason)),
            EventField::new("outcome", FieldValue::Code(outcome)),
            EventField::new(
                "explanation",
                FieldValue::Explanation(
                    Explanation::from_reviewed(explanation).expect("reviewed explanation"),
                ),
            ),
            EventField::new(
                "duration_ms",
                FieldValue::DurationMs(
                    self.started.elapsed().as_millis().min(u64::MAX as u128) as u64
                ),
            ),
        ];
        if let Some(status) = status {
            fields.push(EventField::new("status", FieldValue::StatusCode(status)));
        }
        let _ = self.trace.emit(&Event::new(descriptor, &fields));
    }
    pub(crate) fn response_ready(&mut self, status: u16) {
        self.finished = true;
        let (descriptor, reason) = match status {
            400..=499 => (&RESPONSE_REJECTED, "client_error_response"),
            500..=599 => (&RESPONSE_FAILED, "server_error_response"),
            300..=399 => (&RESPONSE_READY, "redirect_response"),
            _ => (&RESPONSE_READY, "response_constructed"),
        };
        self.emit(descriptor, reason, "response_ready", "The handler constructed a response with the reported status; body transfer to the client is not confirmed. For error responses inspect the preceding causal event; status alone does not identify the failure cause.", Some(status));
    }
}
impl Drop for RequestOperation {
    fn drop(&mut self) {
        if !self.finished {
            self.emit(&REQUEST_INTERRUPTED, "scope_ended", "unconfirmed", "The handler scope ended before a response result was observed, for example through cancellation or unwinding. This does not prove client disconnection, rollback, or that downstream work stopped.", None);
        }
    }
}

/// Complete producer descriptor manifest for consumer policy coverage.
pub const ALL: &[&EventDescriptor] = &[
    &OPERATION_COMPLETED,
    &OPERATION_FAILED,
    &REQUEST_REJECTED,
    &RESPONSE_READY,
    &RESPONSE_REJECTED,
    &RESPONSE_FAILED,
    &REQUEST_INTERRUPTED,
    &ERROR_PAGE_DEFAULT,
    &ERROR_PAGE_DEGRADED,
];

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};
    #[derive(Default)]
    pub(crate) struct Capture(pub(crate) Mutex<Vec<(String, Vec<(String, String)>)>>);
    impl product_os_log_trace::EventHook for Capture {
        fn emit(&self, event: &Event<'_>) -> Result<(), product_os_log_trace::EmitError> {
            event.validate().unwrap();
            let fields = event
                .fields
                .iter()
                .map(|field| {
                    (
                        field.key.to_owned(),
                        match field.value {
                            FieldValue::Code(value) => value.to_owned(),
                            FieldValue::Explanation(value) => value.as_str().to_owned(),
                            FieldValue::DurationMs(value) => value.to_string(),
                            FieldValue::StatusCode(value) => value.to_string(),
                            _ => panic!("unexpected field"),
                        },
                    )
                })
                .collect();
            self.0
                .lock()
                .unwrap()
                .push((event.descriptor.code.as_str().to_owned(), fields));
            Ok(())
        }
    }
    pub(crate) fn fixture() -> (
        Arc<product_os_store::ProductOSRelationalStore>,
        LogTrace,
        Arc<Capture>,
    ) {
        let config = product_os_store::RelationalStore {
            enabled: true,
            kind: product_os_store::RelationalKind::Sink,
            host: "PRIVATE_HOST".into(),
            port: 5432,
            secure: false,
            db_name: "PRIVATE_DB".into(),
            username: None,
            password: None,
            pool_size: 1,
            default_limit: 100,
            default_offset: 0,
            prefix: None,
            connection_url: None,
        };
        let capture = Arc::new(Capture::default());
        (
            Arc::new(product_os_store::ProductOSRelationalStore::try_new(&config).unwrap()),
            LogTrace::from_arc(capture.clone()),
            capture,
        )
    }
    #[test]
    fn diagnostic_content_typed_cause_privacy_and_policy() {
        let (_, trace, capture) = fixture();
        let error =
            product_os_store::ProductOSStoreError::ConnectionError("PRIVATE_BACKEND_ERROR".into());
        let reason = error.diagnostic_detail().0;
        emit_store_failed(&trace, "content_lookup", &error);
        let wrapper = crate::ProductOSContentError::StorageFailure(error);
        assert!(std::error::Error::source(&wrapper).is_some());
        assert_eq!(wrapper.to_string(), "content storage operation failed");
        emit_failed(&trace, "render", "processing_error");
        emit_rejected(&trace, "content_request", "authorization_denied");
        let records = capture.0.lock().unwrap();
        assert_eq!(records.len(), 3);
        assert!(records[0]
            .1
            .iter()
            .any(|(k, v)| k == "reason" && v == reason));
        assert!(!format!("{records:?}").contains("PRIVATE_"));
        for descriptor in ALL {
            assert_eq!(
                product_os_log_trace::tracing::validate_policy_coverage(
                    descriptor,
                    product_os_log_trace::tracing::product_os_server_default_policy(
                        descriptor.code.as_str()
                    ),
                    &[]
                ),
                Ok(())
            );
        }
    }
    #[tokio::test]
    async fn diagnostic_content_schema_acceptance_is_not_creation_claim() {
        let (store, trace, capture) = fixture();
        crate::setup_content_store_with_log_trace(store, trace)
            .await
            .unwrap();
        let records = capture.0.lock().unwrap();
        assert_eq!(records.len(), 5);
        assert!(records
            .iter()
            .all(|(code, fields)| code == OPERATION_COMPLETED.code.as_str()
                && fields
                    .iter()
                    .any(|(k, v)| k == "outcome" && v == "accepted")));
        assert!(!format!("{records:?}").contains("PRIVATE_"));
    }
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
