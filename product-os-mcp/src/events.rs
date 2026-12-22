//! Safe MCP operation event points for consumer-owned logging policy.

use product_os_log_trace::{
    Event, EventCode, EventContext, EventDescriptor, EventField, Explanation, FieldDescriptor,
    FieldValue, LogTrace,
};

const OPERATION_FIELDS: &[FieldDescriptor] = &[
    FieldDescriptor::code("operation", "Allowlisted MCP operation category.").required(),
    FieldDescriptor::code("outcome", "Operation outcome category.").required(),
    FieldDescriptor::code("reason", "Static operation reason category.").required(),
    FieldDescriptor::explanation("explanation", "Reviewed cause and guidance.").required(),
    FieldDescriptor::code("stage", "Protocol or handler stage.").required(),
    FieldDescriptor::duration_ms("duration_ms", "Elapsed time in milliseconds.").required(),
];
const INITIALIZATION_MISSING_FIELDS: &[FieldDescriptor] = &[
    FieldDescriptor::count(
        "frames_processed",
        "Frames processed before EOF without initialization.",
    )
    .required(),
    FieldDescriptor::code("reason", "Reason initialization is missing.").required(),
    FieldDescriptor::explanation("explanation", "Reviewed initialization guidance.").required(),
    FieldDescriptor::code("stage", "Protocol stage at closure.").required(),
    FieldDescriptor::code("outcome", "Observed input outcome.").required(),
];

/// An MCP operation completed.
pub static OPERATION_COMPLETED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.mcp.operation.completed"),
    "An MCP operation completed.",
    "After an MCP method completed without a protocol rejection or tool error.",
    OPERATION_FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Completed);

/// An MCP operation was rejected by protocol validation or policy.
pub static OPERATION_REJECTED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.mcp.operation.rejected"),
    "An MCP operation was rejected.",
    "After an MCP method returned a protocol error or an explicit tool error.",
    OPERATION_FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Rejected);

/// An MCP operation failed unexpectedly.
pub static OPERATION_FAILED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.mcp.operation.failed"),
    "An MCP operation failed.",
    "After the MCP method handler returned an internal error.",
    OPERATION_FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Failed);

/// A polled HTTP authentication operation ended before returning.
pub static OPERATION_INTERRUPTED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.mcp.operation.interrupted"),
    "An MCP operation was interrupted.",
    "An observed future was dropped before its result was available.",
    OPERATION_FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Interrupted);

#[cfg(feature = "http")]
struct HttpAuthGuard<'a> {
    trace: &'a LogTrace,
    started: std::time::Instant,
    returned: bool,
}

#[cfg(feature = "http")]
impl Drop for HttpAuthGuard<'_> {
    fn drop(&mut self) {
        if !self.returned {
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                emit_operation_detail(
                    self.trace, &OPERATION_INTERRUPTED, "http_auth", "unconfirmed", "future_dropped",
                    "The polled authentication future ended before returning. The issuer may have received the request; no remote cancellation is confirmed.",
                    "authentication", self.started.elapsed().as_millis().min(u64::MAX as u128) as u64,
                    EventContext::default(),
                );
            }));
        }
    }
}

#[cfg(feature = "http")]
pub(crate) async fn observe_http_auth<T>(
    trace: &LogTrace,
    future: impl core::future::Future<Output = T>,
) -> T {
    let mut guard = HttpAuthGuard {
        trace,
        started: std::time::Instant::now(),
        returned: false,
    };
    let result = future.await;
    guard.returned = true;
    result
}

/// An MCP stdio transport closed before initialization completed.
pub static INITIALIZATION_MISSING: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.mcp.transport.initialization_missing"),
    "The MCP stdio transport closed before initialization.",
    "When EOF is observed before the router has accepted an initialize request.",
    INITIALIZATION_MISSING_FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Failed);

/// Protocol discovery selected a compatibility fallback.
pub static PROTOCOL_FALLBACK: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.mcp.protocol.fallback"), "MCP protocol discovery selected legacy initialization.",
    "After discovery failure or lack of support; fallback selection does not imply initialization succeeded.", OPERATION_FIELDS,
)
    .with_outcome(::product_os_log_trace::EventOutcome::Degraded);

/// Emit an operation result using only bounded, producer-owned categories.
pub fn emit_operation(
    log_trace: &LogTrace,
    descriptor: &'static EventDescriptor,
    operation: &'static str,
    outcome: &'static str,
    reason: &'static str,
    duration_ms: u64,
    context: EventContext,
) {
    let explanation = match reason {
        "none" => "The MCP handler completed without a protocol rejection or explicit tool error.",
        "invalid_request" => "The request was rejected as invalid; check required fields and negotiated protocol requirements.",
        "protocol_error" => "The peer request was rejected by the MCP protocol; check method support and parameters.",
        "operation_error" => "The tool reported an explicit operation error; inspect tool-specific diagnostics for its cause.",
        _ => "The MCP handler failed; inspect its dependency diagnostics and originating implementation.",
    };
    emit_operation_detail(
        log_trace,
        descriptor,
        operation,
        outcome,
        reason,
        explanation,
        "handler",
        duration_ms,
        context,
    );
}

/// Emit reviewed details without exposing protocol payloads or raw error text.
#[allow(clippy::too_many_arguments)]
pub fn emit_operation_detail(
    log_trace: &LogTrace,
    descriptor: &'static EventDescriptor,
    operation: &'static str,
    outcome: &'static str,
    reason: &'static str,
    explanation: &'static str,
    stage: &'static str,
    duration_ms: u64,
    context: EventContext,
) {
    let fields = [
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
        EventField::new("duration_ms", FieldValue::DurationMs(duration_ms)),
    ];
    let _ = log_trace.emit(&Event::new(descriptor, &fields).with_context(context));
}

/// Emit a bounded diagnostic when the transport closes before initialization.
pub fn emit_initialization_missing(log_trace: &LogTrace, frames_processed: u64) {
    let fields = [
        EventField::new("frames_processed", FieldValue::Count(frames_processed)),
        EventField::new("reason", FieldValue::Code("initialization_not_observed")),
        EventField::new("explanation", FieldValue::Explanation(Explanation::from_reviewed(
            "The input stream closed before the server observed initialization or modern protocol metadata. Check the client handshake and transport lifetime."
        ).expect("reviewed initialization explanation"))),
        EventField::new("stage", FieldValue::Code("initialization")),
        EventField::new("outcome", FieldValue::Code("input_closed")),
    ];
    let _ = log_trace.emit(&Event::new(&INITIALIZATION_MISSING, &fields));
}

/// Complete producer descriptor manifest for consumer policy coverage.
pub const ALL: &[&EventDescriptor] = &[
    &OPERATION_COMPLETED,
    &OPERATION_REJECTED,
    &OPERATION_FAILED,
    &OPERATION_INTERRUPTED,
    &INITIALIZATION_MISSING,
    &PROTOCOL_FALLBACK,
];

#[cfg(test)]
mod tests {
    use super::*;
    use product_os_log_trace::{EmitError, EventHook};
    use std::sync::{Arc, Mutex};

    #[derive(Default)]
    struct Capture(Mutex<Vec<(String, String)>>);

    impl EventHook for Capture {
        fn emit(&self, event: &Event<'_>) -> Result<(), EmitError> {
            event.validate().unwrap();
            let mut fields = self.0.lock().unwrap();
            for field in event.fields {
                let value = match field.value {
                    FieldValue::Code(value) => value.to_owned(),
                    FieldValue::Explanation(value) => value.as_str().to_owned(),
                    FieldValue::Count(value) => value.to_string(),
                    _ => panic!("unexpected field kind"),
                };
                fields.push((field.key.to_owned(), value));
            }
            Ok(())
        }
    }

    #[test]
    fn missing_initialization_preserves_closure_details_and_policy() {
        let capture = Arc::new(Capture::default());
        emit_initialization_missing(&LogTrace::from_arc(capture.clone()), 3);
        let fields = capture.0.lock().unwrap();
        for (key, value) in [
            ("frames_processed", "3"),
            ("reason", "initialization_not_observed"),
            ("stage", "initialization"),
            ("outcome", "input_closed"),
        ] {
            assert!(fields.iter().any(|(k, v)| k == key && v == value));
        }
        assert!(fields
            .iter()
            .any(|(k, v)| k == "explanation" && v.contains("handshake")));
        for descriptor in ALL {
            product_os_log_trace::tracing::validate_policy_coverage(
                descriptor,
                product_os_log_trace::tracing::product_os_mcp_default_policy(
                    descriptor.code.as_str(),
                ),
                &[],
            )
            .unwrap();
        }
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
