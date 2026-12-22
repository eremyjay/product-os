//! Producer-owned bounded explanations and typed operating-system causes.
use crate::events;
use product_os_log_trace::{Event, EventField, Explanation, FieldValue, LogTrace};

/// Correlates one new connection attempt and its subsequent child lifecycle.
pub(crate) struct ConnectionAttempt {
    pub(crate) trace: LogTrace,
    started: std::time::Instant,
    finished: bool,
}

impl ConnectionAttempt {
    pub(crate) fn new(parent: &LogTrace) -> Self {
        let trace = parent.clone().with_context(product_os_log_trace::EventContext {
            operation_id: Some(product_os_log_trace::Identifier(*uuid::Uuid::new_v4().as_bytes())),
            ..Default::default()
        });
        Self { trace, started: std::time::Instant::now(), finished: false }
    }

    pub(crate) fn finish(&mut self, status: &crate::protocols::Status) {
        self.finished = true;
        use crate::protocols::Status;
        let (reason, outcome) = match status {
            Status::CONNECTED => ("provider_connected", "connected"),
            Status::FAILED | Status::ERROR(_) => ("provider_failed", "failed"),
            _ => ("provider_returned_other", "unconfirmed"),
        };
        detail(&self.trace, &events::CONNECTION_ATTEMPT_FINISHED, "connect", reason, outcome,
            "The provider returned from the local connection attempt. Elapsed time includes configuration selection. Connected status does not independently verify routing, DNS, or remote reachability.",
            Some(self.started.elapsed()), &[]);
    }
}

impl Drop for ConnectionAttempt {
    fn drop(&mut self) {
        if !self.finished {
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                detail(&self.trace, &events::CONNECTION_INTERRUPTED, "connect", "scope_ended", "unconfirmed",
                    "The connection attempt ended before the provider returned. Local child termination and network cleanup are unconfirmed.",
                    Some(self.started.elapsed()), &[]);
            }));
        }
    }
}

pub(crate) fn detail(
    trace: &LogTrace,
    descriptor: &'static product_os_log_trace::EventDescriptor,
    stage: &'static str,
    reason: &'static str,
    outcome: &'static str,
    explanation: &'static str,
    elapsed: Option<std::time::Duration>,
    extras: &[EventField<'_>],
) {
    let mut fields = vec![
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
    if let Some(elapsed) = elapsed {
        fields.push(EventField::new(
            "duration_ms",
            FieldValue::DurationMs(elapsed.as_millis().min(u64::MAX as u128) as u64),
        ));
    }
    fields.extend_from_slice(extras);
    let _ = trace.emit(&Event::new(descriptor, &fields));
}
pub(crate) fn emit(trace: &LogTrace, descriptor: &'static product_os_log_trace::EventDescriptor) {
    let (stage,reason,outcome,text)=match descriptor.code.as_str() {
        "product_os.vpn.protocol.fallback" => ("protocol_selection","unresolved_protocol","fallback","The unresolved ANY protocol fell back to TCP. Check provider/configuration selection; this does not establish a working connection."),
        "product_os.vpn.connection.started" => ("spawn","launch_requested","started","The local VPN client is about to be launched. Process creation, authentication, and tunnel readiness are not yet established."),
        "product_os.vpn.configuration.path_unavailable" => ("directory_create","directory_unavailable","failed","The configuration directory could not be created. Check filesystem permissions and parent paths; construction continues without a usable directory guarantee."),
        "product_os.vpn.configuration.failed" => ("configuration","configuration_failed","failed","A configuration operation failed. Previously applied files may remain; no rollback is claimed. Inspect stage-specific filesystem or request diagnostics."),
        _ => return,
    };
    detail(trace, descriptor, stage, reason, outcome, text, None, &[]);
}
pub(crate) fn emit_stage(trace: &LogTrace, stage: &'static str) {
    let failed = stage == "config_file_update_failed";
    detail(
        trace,
        if failed {
            &events::CONFIGURATION_FAILED
        } else {
            &events::CONFIGURATION_STAGE
        },
        stage,
        if failed {
            "file_update_failed"
        } else {
            "stage_entered"
        },
        if failed { "failed" } else { "started" },
        if failed {
            "A configuration file update failed; earlier files may already have changed. Check permissions and file format. No rollback is claimed."
        } else {
            "Configuration processing entered this stage; entry does not establish completion or a usable VPN configuration."
        },
        None,
        &[],
    );
}
pub(crate) fn emit_file_count(trace: &LogTrace, count: usize) {
    detail(trace,&events::CONFIGURATION_FILES_FOUND,"enumerate","files_discovered","observed","These configuration files were discovered; the count does not establish that each file was updated or that the VPN can connect.",None,&[EventField::new("file_count",FieldValue::Count(count as u64))]);
}
pub(crate) fn emit_wait(trace: &LogTrace, elapsed: std::time::Duration) {
    detail(trace,&events::CONNECTION_WAITING,"initialization","marker_pending","waiting","The initialization marker has not been observed before this elapsed interval. Check client availability, permissions, credentials, and network reachability; no specific cause is inferred from waiting alone.",Some(elapsed),&[EventField::new("wait_seconds",FieldValue::Count(elapsed.as_secs()))]);
}
pub(crate) fn io_failure(
    trace: &LogTrace,
    descriptor: &'static product_os_log_trace::EventDescriptor,
    stage: &'static str,
    error: &std::io::Error,
    elapsed: Option<std::time::Duration>,
) {
    use std::io::ErrorKind;
    let (reason,text)=match error.kind() {
        ErrorKind::NotFound => ("not_found","The required executable or filesystem resource was not found. Check installation and configured paths; resource values are excluded."),
        ErrorKind::PermissionDenied => ("permission_denied","The operating system denied access. Check process privileges, file ownership, and directory permissions."),
        ErrorKind::TimedOut => ("io_timed_out","The operating-system operation timed out. Check resource availability and the surrounding stage diagnostics."),
        ErrorKind::InvalidData => ("invalid_data","The operation encountered invalid data, such as non-UTF-8 process output. Check source format and encoding; raw content is excluded."),
        ErrorKind::BrokenPipe => ("broken_pipe","The process or I/O peer closed its pipe. Check whether the child exited and inspect protected local diagnostics."),
        ErrorKind::Interrupted => ("io_interrupted","The operating-system operation was interrupted; completion is not confirmed."),
        ErrorKind::AlreadyExists => ("already_exists","A filesystem resource already exists where a different resource was required; check directory and file configuration."),
        _ => ("io_failure","An operating-system I/O operation failed in this stage. Check resource availability and protected local diagnostics; arbitrary error text is excluded."),
    };
    detail(
        trace,
        descriptor,
        stage,
        reason,
        "failed",
        text,
        elapsed,
        &[],
    );
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::sync::Mutex;
    #[test]
    fn connection_attempts_preserve_parent_and_report_unconfirmed_drop() {
        #[derive(Default)]
        struct ContextCapture(Mutex<Vec<(String, product_os_log_trace::EventContext)>>);
        impl product_os_log_trace::EventHook for ContextCapture {
            fn emit(&self, event: &Event<'_>) -> Result<(), product_os_log_trace::EmitError> {
                event.validate().unwrap();
                self.0.lock().unwrap().push((event.descriptor.code.as_str().into(), event.context));
                Ok(())
            }
        }
        let capture = std::sync::Arc::new(ContextCapture::default());
        let parent_id = product_os_log_trace::Identifier([1; 16]);
        let trace = LogTrace::from_arc(capture.clone()).with_context(product_os_log_trace::EventContext {
            trace_id: Some(parent_id),
            ..Default::default()
        });
        {
            let mut attempt = ConnectionAttempt::new(&trace);
            attempt.finish(&crate::protocols::Status::CONNECTED);
        }
        drop(ConnectionAttempt::new(&trace));
        let records = capture.0.lock().unwrap();
        assert_eq!(records[0].0, events::CONNECTION_ATTEMPT_FINISHED.code.as_str());
        assert_eq!(records[1].0, events::CONNECTION_INTERRUPTED.code.as_str());
        assert_eq!(records[0].1.trace_id, Some(parent_id));
        assert_eq!(records[1].1.trace_id, Some(parent_id));
        assert!(records[0].1.operation_id.is_some());
        assert_ne!(records[0].1.operation_id, records[1].1.operation_id);
    }
    #[derive(Default)]
    pub(crate) struct Capture(pub(crate) Mutex<Vec<(String, Vec<(String, String)>)>>);
    impl product_os_log_trace::EventHook for Capture {
        fn emit(&self, event: &Event<'_>) -> Result<(), product_os_log_trace::EmitError> {
            event.validate().unwrap();
            for omitted in event.fields {
                let fields: Vec<_> = event
                    .fields
                    .iter()
                    .filter(|field| field.key != omitted.key)
                    .copied()
                    .collect();
                assert_eq!(
                    Event::new(event.descriptor, &fields).validate().is_err(),
                    event
                        .descriptor
                        .fields
                        .iter()
                        .any(|field| field.key == omitted.key && field.required)
                );
            }
            self.0.lock().unwrap().push((
                event.descriptor.code.as_str().into(),
                event
                    .fields
                    .iter()
                    .map(|field| {
                        (
                            field.key.into(),
                            match field.value {
                                FieldValue::Code(value) => value.into(),
                                FieldValue::Explanation(value) => value.as_str().into(),
                                FieldValue::Count(value) | FieldValue::DurationMs(value) => {
                                    value.to_string()
                                }
                                _ => panic!("unexpected value"),
                            },
                        )
                    })
                    .collect(),
            ));
            Ok(())
        }
    }
    #[test]
    fn diagnostic_vpn_manifest_and_configuration_helpers_preserve_detail() {
        let capture = Box::leak(Box::new(Capture::default()));
        let trace = LogTrace::from_static(capture);
        emit_stage(&trace, "request_archive");
        emit_stage(&trace, "config_file_update_failed");
        emit_file_count(&trace, 0);
        emit(&trace, &events::PROTOCOL_FALLBACK);
        io_failure(
            &trace,
            &events::CONFIGURATION_PATH_UNAVAILABLE,
            "directory_create",
            &std::io::Error::new(std::io::ErrorKind::PermissionDenied, "PRIVATE_PATH"),
            None,
        );
        let records = capture.0.lock().unwrap();
        assert_eq!(records[1].0, events::CONFIGURATION_FAILED.code.as_str());
        assert!(!format!("{records:?}").contains("PRIVATE_"));
        assert!(records[4]
            .1
            .iter()
            .any(|(key, value)| key == "reason" && value == "permission_denied"));
        for descriptor in events::ALL {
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
}
