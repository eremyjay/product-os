//! Consumer policy helpers for standalone sandbox applications.

use product_os_log_trace::{Event, EventField, Explanation, FieldValue, LogTrace};
use product_os_log_trace::tracing::{EventLevel, EventPolicy, TracingEventHook};

use crate::events;

/// Builds the model sandbox host policy. Applications may instead supply their
/// own [`LogTrace`] to the sandbox builders.
pub fn model_sandbox_log_trace() -> LogTrace {
    LogTrace::new(TracingEventHook::new(
        "product_os_model_sandbox",
        policy_for,
    ))
}

/// Resolves the sandbox event policy for hosts that embed the sandbox.
pub fn policy_for(code: &str) -> Option<EventPolicy> {
    let process_failure = match code {
        "product_os.model_sandbox.execution.pty_timeout" => {
            Some((EventLevel::Error, "Sandbox PTY deadline reached"))
        }
        "product_os.model_sandbox.execution.failed" => {
            Some((EventLevel::Error, "Sandbox process helper failed"))
        }
        "product_os.model_sandbox.execution.cancelled" => {
            Some((EventLevel::Info, "Sandbox process helper cancelled"))
        }
        _ => None,
    };
    if let Some((level, message)) = process_failure {
        return Some(EventPolicy::new(
            level,
            message,
            &[
                "operation",
                "reason",
                "explanation",
                "stage",
                "outcome",
                "duration_ms",
                "deadline_ms",
                "cause_reason",
                "stdout_bytes",
                "stderr_bytes",
            ],
        ));
    }
    let level = match code {
        "product_os.model_sandbox.gateway.stream.completed" => Some(EventLevel::Debug),
        "product_os.model_sandbox.gateway.stream.failed" => Some(EventLevel::Error),
        "product_os.model_sandbox.gateway.stream.interrupted" => Some(EventLevel::Warn),
        _ => None,
    };
    if let Some(level) = level {
        return Some(EventPolicy::new(
            level,
            "Model sandbox gateway response stream ended",
            &[
                "reason",
                "explanation",
                "stage",
                "outcome",
                "chunks",
                "bytes",
            ],
        ));
    }
    product_os_log_trace::tracing::product_os_server_default_policy(code)
}

fn detail_fields<'a>(
    reason: &'static str,
    explanation: &'a str,
    stage: &'static str,
    outcome: &'static str,
) -> Vec<EventField<'a>> {
    vec![
        EventField::new("reason", FieldValue::Code(reason)),
        EventField::new(
            "explanation",
            FieldValue::Explanation(
                Explanation::from_reviewed(explanation).expect("reviewed sandbox explanation"),
            ),
        ),
        EventField::new("stage", FieldValue::Code(stage)),
        EventField::new("outcome", FieldValue::Code(outcome)),
    ]
}

pub fn emit(log_trace: &LogTrace, descriptor: &'static product_os_log_trace::EventDescriptor) {
    let (reason, explanation, stage, outcome) = match descriptor.code.as_str() {
        "product_os.model_sandbox.configuration.permission_conflict" => (
            "permission_conflict",
            "Permission toggles conflict with legacy restrictions. The more restrictive configuration takes effect; inspect network and filesystem settings.",
            "configuration",
            "continued",
        ),
        "product_os.model_sandbox.policy.denied" => (
            "policy_denied",
            "Command policy or an interactive decision denied execution. Inspect configured rules and prompt decisions; command arguments are excluded.",
            "policy",
            "denied",
        ),
        "product_os.model_sandbox.audit.write_failed" => (
            "audit_write_failed",
            "The audit write failed. Execution continues and the in-memory audit record is retained subject to its limit; disk persistence and rollback are not established.",
            "audit_write",
            "continued",
        ),
        "product_os.model_sandbox.gateway.started" => (
            "startup_requested",
            "Gateway startup was requested before constructing its client and listener. Binding, readiness and successful upstream access are not established.",
            "startup",
            "requested",
        ),
        "product_os.model_sandbox.gateway.proxy_failed" => (
            "proxy_failed",
            "The proxy returned an error before its response was constructed. Inspect request, upstream and response-construction diagnostics; this boundary does not retain the underlying string error.",
            "proxy_response",
            "failed",
        ),
        "product_os.model_sandbox.configuration.discovered" => (
            "configuration_selected",
            "A discovered configuration path was selected. Reading, parsing and validation happen next and are not established by discovery.",
            "configuration_discovery",
            "selected",
        ),
        "product_os.model_sandbox.shell.completed" => (
            "shell_wait_returned",
            "Waiting for the shell returned. This legacy observation alone does not establish a successful exit or the success of individual shell commands.",
            "child_wait",
            "returned",
        ),
        _ => {
            let _ = log_trace.emit(&Event::new(descriptor, &[]));
            return;
        }
    };
    let mut fields = detail_fields(reason, explanation, stage, outcome);
    if descriptor.code.as_str() == "product_os.model_sandbox.policy.denied" {
        fields.push(EventField::new("category", FieldValue::Code("command")));
        fields.push(EventField::new("rule_source", FieldValue::Code("other")));
    }
    let _ = log_trace.emit(&Event::new(descriptor, &fields));
}

pub(crate) fn emit_conflict(log_trace: &LogTrace, explanation: &str) {
    // The sole caller supplies messages constructed from static literals by
    // permission_conflict_warnings; no configuration values are interpolated.
    let fields = detail_fields(
        "permission_conflict",
        explanation,
        "configuration",
        "continued",
    );
    let _ = log_trace.emit(&Event::new(&events::CONFIGURATION_CONFLICT, &fields));
}

pub(crate) fn emit_denied(log_trace: &LogTrace, prompted: bool) {
    crate::decision_diagnostics::emit(
        log_trace,
        crate::state::AuditCategory::Command,
        "command_rules",
        if prompted {
            "prompt_denied"
        } else {
            "rule_denied"
        },
    );
}

pub(crate) fn emit_audit_failure(log_trace: &LogTrace, failure: &crate::state::AuditWriteFailure) {
    use std::io::ErrorKind;
    let (reason, hint) = match failure.error.kind() {
        _ if failure.stage == "audit_serialize" => (
            "audit_serialization_failed",
            "The audit record could not be serialized. The destination may already have been created.",
        ),
        ErrorKind::NotFound => (
            "audit_path_missing",
            "The audit path or a parent was missing. Check the configured directory.",
        ),
        ErrorKind::PermissionDenied => (
            "audit_permission_denied",
            "Audit file access was denied. Check directory and file permissions.",
        ),
        ErrorKind::StorageFull => (
            "audit_storage_full",
            "Audit storage is full. Check available disk space and quotas.",
        ),
        ErrorKind::ReadOnlyFilesystem => (
            "audit_read_only",
            "The audit filesystem is read-only. Check the selected mount.",
        ),
        ErrorKind::IsADirectory => (
            "audit_path_is_directory",
            "The audit file path refers to a directory. Check file configuration.",
        ),
        ErrorKind::WriteZero => (
            "audit_write_zero",
            "The audit writer made no progress. Check filesystem health.",
        ),
        _ => (
            "audit_io_failed",
            "The audit operation failed with an unclassified I/O kind. Check filesystem health and configuration.",
        ),
    };
    let effect = match failure.stage {
        "audit_open" => "This attempt did not open the destination for writing.",
        "audit_serialize" => "The destination may have been created before serialization failed.",
        _ => "A partial disk write may exist; no rollback is established.",
    };
    let explanation = format!(
        "{hint} {effect} Execution continues and memory retention is subject to its entry limit."
    );
    let fields = detail_fields(reason, &explanation, failure.stage, "continued");
    let _ = log_trace.emit(&Event::new(&events::AUDIT_WRITE_FAILED, &fields));
}

pub(crate) fn emit_execution(log_trace: &LogTrace, succeeded: bool, duration_ms: u64) {
    let (reason, explanation, outcome) = exit_detail(succeeded);
    let mut fields = detail_fields(reason, explanation, "child_wait", outcome);
    fields.push(EventField::new("succeeded", FieldValue::Bool(succeeded)));
    fields.push(EventField::new(
        "duration_ms",
        FieldValue::DurationMs(duration_ms),
    ));
    let _ = log_trace.emit(&Event::new(
        if succeeded {
            &events::EXECUTION_COMPLETED
        } else {
            &events::EXECUTION_UNSUCCESSFUL
        },
        &fields,
    ));
}

fn exit_detail(succeeded: bool) -> (&'static str, &'static str, &'static str) {
    if succeeded {
        (
            "child_exit_zero",
            "The child result reports exit code zero. This does not establish durable effects or successful completion of every operation performed by the child.",
            "exit_zero",
        )
    } else {
        (
            "child_exit_unsuccessful",
            "The child did not report a successful exit. Check the caller's exit status and separately controlled output; command text and output are excluded from this event.",
            "exit_unsuccessful",
        )
    }
}

pub(crate) fn emit_shell(log_trace: &LogTrace, succeeded: bool) {
    let (reason, explanation, outcome) = exit_detail(succeeded);
    let fields = detail_fields(reason, explanation, "child_wait", outcome);
    let _ = log_trace.emit(&Event::new(
        if succeeded {
            &events::SHELL_COMPLETED
        } else {
            &events::SHELL_UNSUCCESSFUL
        },
        &fields,
    ));
}

pub(crate) fn emit_restriction_unavailable(log_trace: &LogTrace, restriction: &'static str) {
    let mut fields = detail_fields(
        "os_enforcement_unavailable",
        "The selected OS backend cannot fully enforce this configured restriction. Software checks may cover only explicit sandbox API calls; do not infer equivalent kernel isolation for child activity.",
        "os_configuration",
        "degraded",
    );
    fields.push(EventField::new(
        "restriction",
        FieldValue::Code(restriction),
    ));
    let _ = log_trace.emit(&Event::new(&events::OS_RESTRICTION_UNAVAILABLE, &fields));
}

#[cfg(target_os = "linux")]
pub(crate) fn emit_linux_capabilities(
    log_trace: &LogTrace,
    seccomp_available: bool,
    landlock_available: bool,
) {
    let mut fields = detail_fields(
        "capabilities_probed",
        "Linux capability probes returned. Availability does not establish that a particular child successfully installed or retained the restrictions.",
        "capability_probe",
        "observed",
    );
    fields.push(EventField::new(
        "seccomp_available",
        FieldValue::Bool(seccomp_available),
    ));
    fields.push(EventField::new(
        "landlock_available",
        FieldValue::Bool(landlock_available),
    ));
    let _ = log_trace.emit(&Event::new(&events::LINUX_CAPABILITIES_DETECTED, &fields));
}

#[cfg(all(test, feature = "gateway"))]
pub(crate) mod tests {
    use super::*;
    use product_os_log_trace::{EmitError, EventHook};
    use std::sync::Mutex;

    #[derive(Default)]
    pub(crate) struct Capture(
        pub Mutex<Vec<(String, String, String, EventLevel)>>,
        pub Mutex<Vec<Vec<(String, String)>>>,
    );
    impl EventHook for Capture {
        fn emit(&self, event: &Event<'_>) -> Result<(), EmitError> {
            event.validate().unwrap();
            let mut required = vec!["reason", "explanation", "stage", "outcome"];
            if event
                .descriptor
                .code
                .as_str()
                .starts_with("product_os.model_sandbox.policy.")
            {
                required.extend(["category", "rule_source"]);
            }
            for key in required {
                assert!(
                    event
                        .descriptor
                        .fields
                        .iter()
                        .find(|f| f.key == key)
                        .unwrap()
                        .required
                );
                let incomplete: Vec<_> = event
                    .fields
                    .iter()
                    .copied()
                    .filter(|f| f.key != key)
                    .collect();
                assert!(
                    Event::new(event.descriptor, &incomplete)
                        .validate()
                        .is_err()
                );
            }
            let policy = policy_for(event.descriptor.code.as_str()).unwrap();
            product_os_log_trace::tracing::validate_policy_coverage(
                event.descriptor,
                Some(policy),
                &[],
            )
            .unwrap();
            self.1.lock().unwrap().push(
                event
                    .fields
                    .iter()
                    .filter_map(|field| {
                        let text = match field.value {
                            FieldValue::Code(text) => text,
                            FieldValue::Explanation(text) => text.as_str(),
                            _ => return None,
                        };
                        assert!(!text.contains("PRIVATE"));
                        Some((field.key.to_string(), text.to_string()))
                    })
                    .collect(),
            );
            let value = |key| {
                event
                    .fields
                    .iter()
                    .find(|f| f.key == key)
                    .map(|f| match f.value {
                        FieldValue::Code(v) => v.to_string(),
                        FieldValue::Explanation(v) => v.as_str().to_string(),
                        _ => panic!("unexpected detail field"),
                    })
                    .unwrap()
            };
            let explanation: String = value("explanation");
            assert!(!explanation.contains("PRIVATE"));
            self.0.lock().unwrap().push((
                event.descriptor.code.as_str().into(),
                value("reason"),
                value("stage"),
                policy.level,
            ));
            Ok(())
        }
    }

    #[test]
    fn audit_failure_retains_stage_and_excludes_error_content() {
        let capture = std::sync::Arc::new(Capture::default());
        let log = LogTrace::from_arc(capture.clone());
        for stage in ["audit_open", "audit_serialize", "audit_write"] {
            emit_audit_failure(
                &log,
                &crate::state::AuditWriteFailure {
                    stage,
                    error: std::io::Error::other("PRIVATE_PAYLOAD"),
                },
            );
        }
        let records = capture.0.lock().unwrap();
        assert_eq!(records[0].2, "audit_open");
        assert_eq!(records[1].1, "audit_serialization_failed");
        assert_eq!(records[1].2, "audit_serialize");
        assert_eq!(records[2].2, "audit_write");
    }

    #[test]
    fn diagnostic_sandbox_exit_and_typed_audit_details() {
        let capture = std::sync::Arc::new(Capture::default());
        let log = LogTrace::from_arc(capture.clone());
        emit_execution(&log, true, 10);
        emit_execution(&log, false, 12);
        emit_shell(&log, false);
        for kind in [
            std::io::ErrorKind::PermissionDenied,
            std::io::ErrorKind::StorageFull,
            std::io::ErrorKind::ReadOnlyFilesystem,
            std::io::ErrorKind::WriteZero,
            std::io::ErrorKind::Other,
        ] {
            emit_audit_failure(
                &log,
                &crate::state::AuditWriteFailure {
                    stage: "audit_write",
                    error: std::io::Error::new(kind, "PRIVATE error with secret path"),
                },
            );
        }
        let records = capture.0.lock().unwrap();
        assert_eq!(records[0].1, "child_exit_zero");
        assert_eq!(records[1].1, "child_exit_unsuccessful");
        assert_eq!(records[1].3, EventLevel::Warn);
        assert_eq!(records[2].3, EventLevel::Warn);
        assert_eq!(records[3].1, "audit_permission_denied");
        assert_eq!(records[7].1, "audit_io_failed");
    }

    #[test]
    fn host_policy_covers_every_sandbox_descriptor_and_field() {
        for descriptor in events::ALL
            .iter()
            .chain(product_os_server::events::ALL.iter())
            .chain(product_os_request::events::ALL.iter())
        {
            assert_eq!(
                product_os_log_trace::tracing::validate_policy_coverage(
                    descriptor,
                    policy_for(descriptor.code.as_str()),
                    &[],
                ),
                Ok(()),
                "policy coverage for {}",
                descriptor.code,
            );
        }
    }
}

#[cfg(feature = "gateway")]
pub(crate) fn emit_proxy_failure(log_trace: &LogTrace, stage: &'static str) {
    let explanation = match stage {
        "authentication_response" | "path_response" => {
            "Constructing a local rejection response failed. Inspect response-builder diagnostics; credentials and paths are excluded."
        }
        "upstream_url" => {
            "The upstream request URL could not be constructed. Check gateway upstream configuration and URL structure; request paths and queries are excluded."
        }
        "request_body" => {
            "Collecting the incoming request body failed. Check client transport completion and body handling; body bytes are excluded."
        }
        "input_encoding" => {
            "Re-encoding the filtered input document failed. Inspect input transformation and serialization; document contents are excluded."
        }
        "upstream_request" => {
            "The upstream request failed before a response was obtained. Inspect the Request crate's typed transport diagnostics and configured deadlines."
        }
        "upstream_response" => {
            "Upstream response metadata or body setup failed. Inspect response construction and body availability; raw headers and bodies are excluded."
        }
        "upstream_body" => {
            "Reading the upstream JSON response body failed. Check transport completion and response body diagnostics."
        }
        "output_encoding" => {
            "Re-encoding the filtered output document failed. Inspect output transformation and serialization; document contents are excluded."
        }
        _ => {
            "Constructing the gateway response failed. The underlying string error is not copied; inspect adjacent dependency diagnostics."
        }
    };
    let fields = detail_fields("proxy_failed", explanation, stage, "failed");
    let _ = log_trace.emit(&Event::new(&events::GATEWAY_PROXY_FAILED, &fields));
}

#[cfg(feature = "gateway")]
pub(crate) fn emit_gateway_stream_end(
    log_trace: &LogTrace,
    descriptor: &'static product_os_log_trace::EventDescriptor,
    reason: &'static str,
    outcome: &'static str,
    explanation: &'static str,
    chunks: u64,
    bytes: u64,
) {
    let mut fields = detail_fields(reason, explanation, "response_stream", outcome);
    fields.push(EventField::new("chunks", FieldValue::Count(chunks)));
    fields.push(EventField::new("bytes", FieldValue::Count(bytes)));
    let _ = log_trace.emit(&Event::new(descriptor, &fields));
}
