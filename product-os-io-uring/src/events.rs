//! Consumer-configured runtime events emitted by the IO accept backends.

use product_os_log_trace::{
    Event, EventCode, EventDescriptor, EventField, Explanation, FieldDescriptor, FieldValue,
    LogTrace,
};

const WARNING_FIELDS: &[FieldDescriptor] = &[
    FieldDescriptor::explanation(
        "explanation",
        "Reviewed cause and continued-operation guidance.",
    )
    .required(),
    FieldDescriptor::code("outcome", "Whether execution continues or fails.").required(),
    FieldDescriptor::code("backend", "Runtime backend category.").required(),
    FieldDescriptor::code("operation", "Runtime configuration operation category.").required(),
    FieldDescriptor::code("reason", "Allowlisted configuration warning category.").required(),
];
const FAILURE_FIELDS: &[FieldDescriptor] = &[
    FieldDescriptor::explanation("explanation", "Reviewed cause and investigation guidance.")
        .required(),
    FieldDescriptor::code("outcome", "Whether execution continues or fails.").required(),
    FieldDescriptor::code("backend", "Runtime backend category.").required(),
    FieldDescriptor::code("stage", "Runtime lifecycle stage category.").required(),
    FieldDescriptor::code("reason", "Allowlisted internal failure category.").required(),
];

/// A runtime option was ignored or could not be applied.
pub const CONFIGURATION_WARNING: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.io_uring.configuration.warning"),
    "IO runtime configuration warning",
    "Emitted when a best-effort runtime option cannot be applied.",
    WARNING_FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Degraded);

/// A worker or listener operation failed.
pub const WORKER_OPERATION_FAILED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.io_uring.worker.operation.failed"),
    "IO runtime worker operation failed",
    "Emitted for listener, affinity, buffer-registration, or accept failures.",
    FAILURE_FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Failed);

/// Emits a runtime configuration warning.
pub fn emit_configuration_warning(
    log_trace: &LogTrace,
    backend: &'static str,
    operation: &'static str,
    reason: &'static str,
) {
    let _ = log_trace.emit(&Event::new(
        &CONFIGURATION_WARNING,
        &[
            EventField::new("outcome", FieldValue::Code("continued")),
            EventField::new("backend", FieldValue::Code(backend)),
            EventField::new(
                "explanation",
                FieldValue::Explanation(
                    Explanation::from_reviewed(explanation(reason)).expect("reviewed guidance"),
                ),
            ),
            EventField::new("operation", FieldValue::Code(operation)),
            EventField::new("reason", FieldValue::Code(reason)),
        ],
    ));
}

/// Emits a runtime worker failure without raw OS or peer data.
pub fn emit_worker_failed(
    log_trace: &LogTrace,
    backend: &'static str,
    stage: &'static str,
    reason: &'static str,
) {
    let _ = log_trace.emit(&Event::new(
        &WORKER_OPERATION_FAILED,
        &[
            EventField::new("outcome", FieldValue::Code("failed")),
            EventField::new("backend", FieldValue::Code(backend)),
            EventField::new(
                "explanation",
                FieldValue::Explanation(
                    Explanation::from_reviewed(explanation(reason)).expect("reviewed guidance"),
                ),
            ),
            EventField::new("stage", FieldValue::Code(stage)),
            EventField::new("reason", FieldValue::Code(reason)),
        ],
    ));
}

/// Complete producer descriptor manifest for consumer policy coverage.
pub const ALL: &[&EventDescriptor] = &[
    &CONFIGURATION_WARNING,
    &WORKER_OPERATION_FAILED,
    &RUNTIME_STATE,
];

/// Classify OS failures without copying OS messages, addresses, or paths.
pub fn io_reason(error: &std::io::Error) -> &'static str {
    use std::io::ErrorKind::*;
    match error.kind() {
        PermissionDenied => "permission_denied",
        AddrInUse => "address_in_use",
        AddrNotAvailable => "address_unavailable",
        TimedOut => "timed_out",
        Interrupted => "interrupted",
        WouldBlock => "would_block",
        OutOfMemory => "out_of_memory",
        InvalidInput => "invalid_input",
        Unsupported => "unsupported_operation",
        ConnectionAborted => "connection_aborted",
        ConnectionReset => "connection_reset",
        _ => "io_error",
    }
}

pub(crate) fn explanation(reason: &str) -> &'static str {
    match reason {
        "permission_denied" => "The OS denied this operation; check process permissions, sandbox restrictions, and kernel policy.",
        "address_in_use" => "The bind address is already in use; check existing listeners and whether all workers can enable port reuse.",
        "address_unavailable" => "The requested bind address is unavailable; check interface configuration and address family.",
        "timed_out" => "The OS operation timed out; check resource pressure and the operation's timeout configuration.",
        "interrupted" => "The OS interrupted the operation; this path returns the failure without retrying it.",
        "would_block" => "The OS reported that the operation would block; check nonblocking setup and readiness handling.",
        "out_of_memory" => "The OS could not allocate resources; check memory pressure and worker or buffer configuration.",
        "invalid_input" => "The OS rejected an operation argument; check socket, runtime, and buffer configuration.",
        "unsupported_operation" => "The OS does not support this operation; check platform and kernel capabilities.",
        "connection_aborted" => "The pending connection was aborted; the accept loop returns this failure rather than retrying.",
        "connection_reset" => "The connection was reset; the accept loop returns this failure rather than retrying.",
        "unsupported_socket_option" => "Port reuse could not be enabled; listener setup continues, but other workers may fail to bind.",
        "pin_failed" => "CPU affinity could not be applied; the worker continues without confirmed core pinning.",
        "unsupported_backend" => "The selected backend cannot provide this capability; check backend selection and strict feature configuration.",
        "unsupported_platform" => "The platform cannot provide this capability; the optional configuration is ignored.",
        "unsupported_option" => "Strict configuration rejects an option unsupported by this backend; select a compatible backend or remove the option.",
        "connection_task_panicked" => "A connection handler panicked; inspect a separately captured panic report. The accept worker may continue.",
        "worker_panicked" => "A worker thread panicked; inspect a separately captured panic report. Other workers are not confirmed stopped.",
        "buffer_registration_failed" => "Kernel buffer registration failed; check locked-memory limits and kernel support. The outcome indicates whether the worker continues.",
        "invalid_buffer_config" => "Buffer size and count must both be nonzero; correct the registered-buffer configuration.",
        "feature_disabled" => "The required backend feature is disabled in this build; enable the feature before starting this backend.",
        _ => "The runtime operation failed; the stage identifies the affected operation. No raw OS message is exported.",
    }
}

/// Backend selection, individual worker readiness and shutdown transitions.
pub const RUNTIME_STATE: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.io_uring.runtime.state"),
    "IO runtime state",
    "Reports backend selection, worker readiness and shutdown transitions.",
    FAILURE_FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Contextual);

pub(crate) fn emit_state(trace: &LogTrace, backend: &'static str, ready: bool) {
    let (stage, reason, text) = if ready {
        ("accept_loop", "worker_ready", "This worker initialized its listener and is entering the accept loop; other workers are not confirmed ready.")
    } else {
        ("backend_selection", "backend_selected", "The platform and requested configuration selected this backend; runtime initialization has not yet completed. Auto selection does not retry Linux runtime failures on the portable backend.")
    };
    let _ = trace.emit(&Event::new(
        &RUNTIME_STATE,
        &[
            EventField::new("backend", FieldValue::Code(backend)),
            EventField::new("stage", FieldValue::Code(stage)),
            EventField::new("reason", FieldValue::Code(reason)),
            EventField::new(
                "outcome",
                FieldValue::Code(if ready { "ready" } else { "selected" }),
            ),
            EventField::new(
                "explanation",
                FieldValue::Explanation(
                    Explanation::from_reviewed(text).expect("reviewed guidance"),
                ),
            ),
        ],
    ));
}

#[cfg(test)]
mod tests {
    use super::*;
    use product_os_log_trace::{EmitError, EventHook};
    use std::sync::Mutex;
    #[derive(Default)]
    struct Capture(Mutex<Vec<(String, Vec<(String, String)>)>>);
    impl EventHook for Capture {
        fn emit(&self, event: &Event<'_>) -> Result<(), EmitError> {
            event.validate().unwrap();
            // Every diagnostic field is mandatory, including reason and explanation.
            for omitted in event.fields {
                let remaining: Vec<_> = event
                    .fields
                    .iter()
                    .filter(|field| field.key != omitted.key)
                    .map(|field| EventField::new(field.key, field.value))
                    .collect();
                assert!(
                    Event::new(event.descriptor, &remaining).validate().is_err(),
                    "omitting {} must fail",
                    omitted.key
                );
            }
            let fields = event
                .fields
                .iter()
                .map(|f| {
                    (
                        f.key.into(),
                        match f.value {
                            FieldValue::Code(v) => v.into(),
                            FieldValue::Explanation(v) => v.as_str().into(),
                            _ => panic!("unexpected value"),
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
    fn diagnostic_os_causes_and_policy_coverage() {
        use product_os_log_trace::tracing::{
            product_os_server_default_policy, validate_policy_coverage,
        };
        let capture = Box::leak(Box::new(Capture::default()));
        let trace = LogTrace::from_static(capture);
        for (kind, reason) in [
            (std::io::ErrorKind::PermissionDenied, "permission_denied"),
            (std::io::ErrorKind::AddrInUse, "address_in_use"),
            (std::io::ErrorKind::AddrNotAvailable, "address_unavailable"),
            (std::io::ErrorKind::TimedOut, "timed_out"),
            (std::io::ErrorKind::Interrupted, "interrupted"),
            (std::io::ErrorKind::Other, "io_error"),
        ] {
            let error = std::io::Error::new(kind, "PRIVATE_OS_PAYLOAD");
            assert_eq!(io_reason(&error), reason);
            emit_worker_failed(&trace, "portable", "socket_bind", io_reason(&error));
        }
        emit_state(&trace, "portable", false);
        emit_state(&trace, "portable", true);
        let captured = capture.0.lock().unwrap();
        assert_eq!(captured.len(), 8);
        assert!(!format!("{captured:?}").contains("PRIVATE_OS_PAYLOAD"));
        for descriptor in ALL {
            assert_eq!(
                validate_policy_coverage(
                    descriptor,
                    product_os_server_default_policy(descriptor.code.as_str()),
                    &[]
                ),
                Ok(())
            );
        }
    }
    #[cfg(feature = "net")]
    #[test]
    fn diagnostic_strict_rejection_and_optional_degradation() {
        let capture = Box::leak(Box::new(Capture::default()));
        let trace = LogTrace::from_static(capture);
        for strict in [false, true] {
            let config = crate::RuntimeConfig::builder()
                .backend(crate::BackendPreference::Portable)
                .sqpoll(100)
                .strict_uring_features(strict)
                .log_trace(trace.clone())
                .build();
            assert_eq!(crate::AcceptServer::new(config).is_err(), strict);
        }
        let events = capture.0.lock().unwrap();
        assert_eq!(events.len(), 2);
        assert_eq!(events[0].0, CONFIGURATION_WARNING.code.as_str());
        assert!(events[0]
            .1
            .contains(&("outcome".into(), "continued".into())));
        assert_eq!(events[1].0, WORKER_OPERATION_FAILED.code.as_str());
        assert!(events[1].1.contains(&("outcome".into(), "failed".into())));
    }
}

pub(crate) fn emit_shutdown(trace: &LogTrace, backend: &'static str, complete: bool) {
    let (stage, reason, outcome, text) = if complete {
        (
            "worker_join",
            "workers_stopped",
            "stopped",
            "All accept worker threads joined. Connection tasks may have been interrupted.",
        )
    } else {
        ("shutdown", "shutdown_requested", "requested", "Shutdown was requested. Accept workers are being stopped; connection draining is not guaranteed.")
    };
    let _ = trace.emit(&Event::new(
        &RUNTIME_STATE,
        &[
            EventField::new("backend", FieldValue::Code(backend)),
            EventField::new("stage", FieldValue::Code(stage)),
            EventField::new("reason", FieldValue::Code(reason)),
            EventField::new("outcome", FieldValue::Code(outcome)),
            EventField::new(
                "explanation",
                FieldValue::Explanation(
                    Explanation::from_reviewed(text).expect("reviewed guidance"),
                ),
            ),
        ],
    ));
}

pub(crate) fn emit_drain(
    trace: &LogTrace,
    backend: &'static str,
    completed: u64,
    failed: u64,
    interrupted: u64,
    elapsed: std::time::Duration,
) {
    let (outcome, reason) = if interrupted > 0 {
        ("interrupted", "drain_deadline")
    } else if failed > 0 {
        ("failed", "connection_task_failed")
    } else {
        ("completed", "connections_drained")
    };
    let text = format!(
        "Connection drain observed {completed} completed, {failed} failed and {interrupted} interrupted handlers in {} ms.",
        elapsed.as_millis()
    );
    let _ = trace.emit(&Event::new(
        &RUNTIME_STATE,
        &[
            EventField::new("backend", FieldValue::Code(backend)),
            EventField::new("stage", FieldValue::Code("connection_drain")),
            EventField::new("outcome", FieldValue::Code(outcome)),
            EventField::new("reason", FieldValue::Code(reason)),
            EventField::new(
                "explanation",
                FieldValue::Explanation(
                    Explanation::from_reviewed(&text).expect("reviewed guidance"),
                ),
            ),
        ],
    ));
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
