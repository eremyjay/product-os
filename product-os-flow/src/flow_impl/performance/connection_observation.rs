//! Connection-driver observations without peer addresses or raw protocol errors.
use std::prelude::v1::*;
extern crate std as real_std;
use crate::events;
use product_os_log_trace::{Event, EventDescriptor, EventField, Explanation, FieldValue, LogTrace};
use real_std::{error::Error, time::Instant};

type Detail = (&'static str, &'static str, bool);
const SOURCE_LIMIT: u64 = 8;

pub(super) struct ConnectionObservation {
    trace: LogTrace,
    backend: &'static str,
    started: Instant,
    active: bool,
}
impl ConnectionObservation {
    pub(super) fn new(trace: LogTrace, backend: &'static str) -> Self {
        Self {
            trace,
            backend,
            started: Instant::now(),
            active: true,
        }
    }
    pub(super) fn finish(&mut self, result: Result<(), Box<dyn Error + Send + Sync>>) {
        self.active = false;
        match result {
            Ok(()) => self.emit(&events::CONNECTION_CLOSED, "driver_returned", "returned",
                "The HTTP connection driver returned successfully. This does not establish durable application effects, client receipt of every body, or completion of an upgraded stream.", None),
            Err(error) => {
                let detail = classify(error.as_ref());
                self.emit(if detail.primary.2 { &events::CONNECTION_DEGRADED } else { &events::CONNECTION_FAILED },
                    detail.primary.0, "failed", detail.primary.1, Some(&detail));
            }
        }
    }
    fn emit(
        &self,
        descriptor: &'static EventDescriptor,
        reason: &'static str,
        outcome: &'static str,
        explanation: &'static str,
        detail: Option<&Failure>,
    ) {
        let text = |value| {
            FieldValue::Explanation(
                Explanation::from_reviewed(value).expect("reviewed connection explanation"),
            )
        };
        let mut fields = vec![
            EventField::new("backend", FieldValue::Code(self.backend)),
            EventField::new("stage", FieldValue::Code("connection_driver")),
            EventField::new("reason", FieldValue::Code(reason)),
            EventField::new("outcome", FieldValue::Code(outcome)),
            EventField::new("explanation", text(explanation)),
            EventField::new(
                "duration_ms",
                FieldValue::DurationMs(
                    self.started.elapsed().as_millis().min(u64::MAX as u128) as u64
                ),
            ),
        ];
        if let Some(detail) = detail {
            fields.push(EventField::new(
                "cause_depth",
                FieldValue::Count(detail.depth),
            ));
            fields.push(EventField::new(
                "cause_truncated",
                FieldValue::Bool(detail.truncated),
            ));
            if let Some((reason, explanation, _)) = detail.io {
                fields.push(EventField::new("cause_reason", FieldValue::Code(reason)));
                fields.push(EventField::new("cause_explanation", text(explanation)));
            }
        }
        let _ = self.trace.emit(&Event::new(descriptor, &fields));
    }
}
impl Drop for ConnectionObservation {
    fn drop(&mut self) {
        if !self.active {
            return;
        }
        if real_std::thread::panicking() {
            self.emit(&events::CONNECTION_PANICKED, "panic_unwind", "unconfirmed",
                "Connection serving unwound before a result was observed. Request effects may be partial; inspect handler and dependency events before retrying. Panic payloads are excluded.", None);
        } else {
            self.emit(&events::CONNECTION_INTERRUPTED, "future_dropped", "unconfirmed",
                "The polled connection driver was dropped before returning. Task cancellation, timeout or shutdown may cause this; client disconnect, rollback and body delivery are not established.", None);
        }
    }
}

struct Failure {
    primary: Detail,
    io: Option<Detail>,
    depth: u64,
    truncated: bool,
}
fn classify(error: &(dyn Error + 'static)) -> Failure {
    let mut node = Some(error);
    let mut depth = 0;
    let mut protocol = None;
    let mut io = None;
    while let Some(error) = node {
        if depth == SOURCE_LIMIT {
            break;
        }
        depth += 1;
        if protocol.is_none() {
            if let Some(error) = error.downcast_ref::<hyper::Error>() {
                protocol = Some(error);
            }
        }
        if io.is_none() {
            if let Some(error) = error.downcast_ref::<real_std::io::Error>() {
                io = Some(io_detail(error));
            }
        }
        node = error.source();
    }
    // Hyper's timeout predicate walks its sources internally. Only use it after
    // our bounded walk established an end; truncated/cyclic chains stay bounded.
    let mut primary = protocol.map(|error| hyper_detail(error, node.is_none())).or(io).unwrap_or(("connection_error_unclassified",
        "The connection driver returned an unclassified error. Inspect runtime and protocol configuration; opaque error text is excluded.", false));
    // Hyper wraps transport I/O in an otherwise unclassified error.
    if primary.0 == "hyper_error_unclassified" {
        if let Some(io) = io {
            primary = io;
        }
    }
    Failure {
        primary,
        io,
        depth,
        truncated: node.is_some(),
    }
}
fn hyper_detail(error: &hyper::Error, complete_sources: bool) -> Detail {
    if error.is_parse_too_large() {
        ("http_message_too_large", "An HTTP message exceeded parser limits. Check configured header limits and expected client request size; request contents are excluded.", true)
    } else if error.is_parse() {
        ("http_parse_failed", "The HTTP parser rejected a message. Check client protocol and proxy configuration; malformed request contents are excluded.", true)
    } else if error.is_incomplete_message() {
        ("http_message_incomplete", "The connection ended before a complete HTTP message was received. Check interrupted clients and network paths; peer intent is unknown.", true)
    } else if complete_sources && error.is_timeout() {
        ("http_timeout", "The HTTP driver reported a timeout. Check configured deadlines and peer or resource delays; no retry safety is inferred.", true)
    } else if error.is_body_write_aborted() {
        ("body_write_aborted", "Response body writing was aborted. Inspect the body producer and request cancellation; full body delivery is unconfirmed.", false)
    } else if error.is_canceled() {
        ("http_canceled", "The HTTP driver reported cancellation. Inspect request lifecycle and shutdown events; the initiator and application effects are unknown.", true)
    } else if error.is_closed() {
        ("http_channel_closed", "An HTTP driver's channel closed before normal completion. Check request and task lifecycle; this does not independently identify a client disconnect.", true)
    } else if error.is_shutdown() {
        ("http_shutdown_failed", "Transport shutdown failed after HTTP serving. Inspect the underlying I/O cause; clean shutdown and final body delivery are unconfirmed.", false)
    } else if error.is_user() {
        ("http_application_error", "The HTTP driver reported an application-side error. Inspect service and body-producer diagnostics; application error text is excluded.", false)
    } else {
        ("hyper_error_unclassified", "The HTTP driver returned an unclassified protocol or transport error. Inspect the bounded underlying cause and runtime configuration; raw error text is excluded.", false)
    }
}
fn io_detail(error: &real_std::io::Error) -> Detail {
    use real_std::io::ErrorKind;
    match error.kind() {
        ErrorKind::ConnectionReset => ("connection_reset", "The transport reported a reset. Check peer lifecycle and network interruptions; body delivery is unconfirmed.", true),
        ErrorKind::ConnectionAborted => ("connection_aborted", "The transport reported an aborted connection. Check peer and local connection lifecycle before retrying.", true),
        ErrorKind::BrokenPipe => ("broken_pipe", "The transport could no longer write to its peer. Check peer closure and response delivery; application effects may already exist.", true),
        ErrorKind::UnexpectedEof => ("unexpected_eof", "The transport ended earlier than expected. Check truncated messages and peer lifecycle; contents are excluded.", true),
        ErrorKind::TimedOut => ("io_timeout", "Transport I/O timed out. Check configured deadlines, peer responsiveness and runtime pressure.", true),
        ErrorKind::PermissionDenied => ("permission_denied", "Transport I/O was denied by the operating system. Check runtime permissions and policy without disabling security controls.", false),
        ErrorKind::OutOfMemory => ("resource_exhausted", "Transport I/O could not allocate memory. Check process and system resource pressure.", false),
        ErrorKind::NotConnected => ("not_connected", "The transport was not connected during the requested operation. Check stream ownership and connection lifecycle.", false),
        _ => ("io_failed", "Transport I/O failed with an unclassified kind. Inspect runtime and connection lifecycle; raw OS messages are excluded.", false),
    }
}

#[cfg(test)]
pub(crate) mod test_support {
    use super::*;
    use product_os_log_trace::tracing::{
        product_os_server_default_policy, validate_policy_coverage, EventLevel,
    };
    use product_os_log_trace::{EmitError, EventHook};
    use real_std::sync::Mutex;
    #[derive(Default)]
    pub(crate) struct Capture(pub(crate) Mutex<Vec<(String, EventLevel, Vec<(String, String)>)>>);
    impl EventHook for Capture {
        fn emit(&self, event: &Event<'_>) -> Result<(), EmitError> {
            event.validate().unwrap();
            let policy = product_os_server_default_policy(event.descriptor.code.as_str()).unwrap();
            validate_policy_coverage(event.descriptor, Some(policy), &[]).unwrap();
            self.0.lock().unwrap().push((
                event.descriptor.code.as_str().into(),
                policy.level,
                event
                    .fields
                    .iter()
                    .map(|field| {
                        (
                            field.key.into(),
                            match field.value {
                                FieldValue::Code(v) => v.into(),
                                FieldValue::Explanation(v) => v.as_str().into(),
                                FieldValue::Count(v) | FieldValue::DurationMs(v) => v.to_string(),
                                FieldValue::Bool(v) => v.to_string(),
                                _ => panic!("unexpected connection field"),
                            },
                        )
                    })
                    .collect(),
            ));
            Ok(())
        }
    }
    #[test]
    fn diagnostic_connection_source_cycles_are_bounded_and_io_causes_remain_typed() {
        #[derive(Debug)]
        struct Cycle;
        impl core::fmt::Display for Cycle {
            fn fmt(&self, _: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
                panic!("error Display must not be called")
            }
        }
        impl Error for Cycle {
            fn source(&self) -> Option<&(dyn Error + 'static)> {
                Some(self)
            }
        }
        let capture = Box::leak(Box::new(Capture::default()));
        let trace = LogTrace::from_static(capture);
        ConnectionObservation::new(trace.clone(), "portable").finish(Err(Box::new(Cycle)));
        for (kind, reason, level) in [
            (
                real_std::io::ErrorKind::PermissionDenied,
                "permission_denied",
                EventLevel::Error,
            ),
            (
                real_std::io::ErrorKind::ConnectionReset,
                "connection_reset",
                EventLevel::Warn,
            ),
            (
                real_std::io::ErrorKind::BrokenPipe,
                "broken_pipe",
                EventLevel::Warn,
            ),
        ] {
            ConnectionObservation::new(trace.clone(), "portable").finish(Err(Box::new(
                real_std::io::Error::new(kind, "PRIVATE_OS_DETAIL"),
            )));
            let rows = capture.0.lock().unwrap();
            let row = rows.last().unwrap();
            assert_eq!(row.1, level);
            assert!(row.2.contains(&("reason".into(), reason.into())));
            assert!(row.2.contains(&("cause_reason".into(), reason.into())));
            assert!(row.2.contains(&("cause_truncated".into(), "false".into())));
        }
        let rows = capture.0.lock().unwrap();
        assert_eq!(rows.len(), 4);
        assert!(rows[0].2.contains(&("cause_depth".into(), "8".into())));
        assert!(rows[0]
            .2
            .contains(&("cause_truncated".into(), "true".into())));
        assert!(!format!("{rows:?}").contains("PRIVATE_"));
    }
}
