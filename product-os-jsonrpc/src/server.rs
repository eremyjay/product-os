//! Stdio JSON-RPC server loop.

use std::io::BufReader;
use std::io::{BufRead, Write};
use std::time::Instant;

use product_os_log_trace::LogTrace;
use serde_json::Value;

use crate::error::Result;
use crate::framing::{read_message, write_message};
use crate::handler::{dispatch_diagnosed, JsonRpcHandler};
use crate::types::{response_err, JsonRpcErrorObject, JsonRpcId, JsonRpcMessage};

/// How the stdio request loop ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StdioServerExit {
    /// The client closed the stdio connection.
    ClientClosed,
    /// A request asked the server to restart after its response was flushed.
    RestartRequested,
    /// The process received a shutdown signal.
    ShutdownSignal,
}

/// Run the blocking stdio read/dispatch/write loop until EOF.
pub fn run_stdio_loop<H: JsonRpcHandler>(handler: &H) -> Result<()> {
    run_stdio_loop_with_log_trace(handler, LogTrace::noop())
}

/// Run the blocking stdio loop with an explicitly injected event hook.
pub fn run_stdio_loop_with_log_trace<H: JsonRpcHandler>(
    handler: &H,
    log_trace: LogTrace,
) -> Result<()> {
    run_stdio_loop_with_log_trace_and_lifecycle(handler, log_trace).map(|_| ())
}

/// Run the blocking stdio loop and report whether the handler requested a
/// graceful restart after the current response was flushed.
pub fn run_stdio_loop_with_log_trace_and_lifecycle<H: JsonRpcHandler>(
    handler: &H,
    log_trace: LogTrace,
) -> Result<StdioServerExit> {
    let stdin = std::io::stdin();
    let stdout = std::io::stdout();
    let mut reader = BufReader::new(stdin.lock());
    let mut writer = stdout.lock();

    run_loop_with_io(handler, &mut reader, &mut writer, &log_trace)
}

fn run_loop_with_io<H, R, W>(
    handler: &H,
    reader: &mut R,
    writer: &mut W,
    log_trace: &LogTrace,
) -> Result<StdioServerExit>
where
    H: JsonRpcHandler,
    R: BufRead,
    W: Write,
{
    let mut messages_processed = 0;
    loop {
        let frame_started = Instant::now();
        let (message, framing) = match read_message(reader) {
            Ok(Some(frame)) => frame,
            Ok(None) => {
                handler.on_stdio_eof(messages_processed);
                crate::events::emit_eof(log_trace, messages_processed as u64);
                return Ok(StdioServerExit::ClientClosed);
            }
            Err(error) => {
                crate::events::emit_operation_detail(
                    log_trace,
                    &crate::events::OPERATION_FAILED,
                    "other",
                    "failed",
                    error.diagnostic_detail().0,
                    error.diagnostic_detail().1,
                    "frame_read",
                    frame_started.elapsed().as_millis().min(u64::MAX as u128) as u64,
                    "unknown",
                );
                return Err(error);
            }
        };
        let framing_code = match framing {
            crate::framing::StdioFraming::NewlineDelimited => "newline",
            crate::framing::StdioFraming::ContentLength => "content_length",
        };
        messages_processed += 1;
        let value: Value = match serde_json::from_str(&message) {
            Ok(value) => value,
            Err(error) => {
                crate::events::emit_operation_detail(
                    log_trace,
                    &crate::events::REQUEST_REJECTED,
                    "other",
                    "rejected",
                    "malformed_json",
                    "The frame is not valid JSON; check peer serialization.",
                    "json_parse",
                    frame_started.elapsed().as_millis().min(u64::MAX as u128) as u64,
                    framing_code,
                );
                if let Err(write_error) = write_message(
                    writer,
                    &response_err(
                        &JsonRpcId::Null,
                        JsonRpcErrorObject::parse_error(error.to_string()),
                    ),
                    framing,
                ) {
                    crate::events::emit_operation_detail(
                        log_trace,
                        &crate::events::OPERATION_FAILED,
                        "other",
                        "failed",
                        write_error.diagnostic_detail().0,
                        write_error.diagnostic_detail().1,
                        "response_write",
                        frame_started.elapsed().as_millis().min(u64::MAX as u128) as u64,
                        framing_code,
                    );
                    return Err(write_error);
                }
                continue;
            }
        };
        let msg = match JsonRpcMessage::from_value(value) {
            Ok(message) => message,
            Err(error) => {
                crate::events::emit_operation_detail(
                    log_trace,
                    &crate::events::REQUEST_REJECTED,
                    "other",
                    "rejected",
                    "invalid_envelope",
                    "The JSON-RPC envelope is invalid; check version and required fields.",
                    "envelope_validation",
                    frame_started.elapsed().as_millis().min(u64::MAX as u128) as u64,
                    framing_code,
                );
                if let Err(write_error) = write_message(
                    writer,
                    &response_err(
                        &JsonRpcId::Null,
                        JsonRpcErrorObject::invalid_request(error.to_string()),
                    ),
                    framing,
                ) {
                    crate::events::emit_operation_detail(
                        log_trace,
                        &crate::events::OPERATION_FAILED,
                        "other",
                        "failed",
                        write_error.diagnostic_detail().0,
                        write_error.diagnostic_detail().1,
                        "response_write",
                        frame_started.elapsed().as_millis().min(u64::MAX as u128) as u64,
                        framing_code,
                    );
                    return Err(write_error);
                }
                continue;
            }
        };
        let operation = match &msg {
            JsonRpcMessage::Request { method, .. }
            | JsonRpcMessage::Notification { method, .. } => crate::events::method_category(method),
        };
        // Notification handler failures do not have a request ID to answer.
        // Keep the transport alive so the next complete frame can be handled.
        let (outcome, handler_failure) = match dispatch_diagnosed(handler, msg) {
            Ok(outcome) => outcome,
            Err(error) => {
                crate::events::emit_operation_detail(
                    log_trace,
                    &crate::events::OPERATION_FAILED,
                    operation,
                    "failed",
                    error.diagnostic_detail().0,
                    error.diagnostic_detail().1,
                    "handler",
                    frame_started.elapsed().as_millis().min(u64::MAX as u128) as u64,
                    framing_code,
                );
                continue;
            }
        };
        let rejected = outcome
            .response
            .as_ref()
            .is_some_and(|response| response.get("error").is_some());
        let protocol_code = outcome
            .response
            .as_ref()
            .and_then(|response| response.get("error"))
            .and_then(|error| error.get("code"))
            .and_then(Value::as_i64);
        let internal_failure = protocol_code == Some(-32603);
        if rejected {
            let detail =
                handler_failure.unwrap_or_else(|| crate::error::protocol_diagnostic(protocol_code));
            crate::events::emit_operation_detail(
                log_trace,
                if internal_failure {
                    &crate::events::OPERATION_FAILED
                } else {
                    &crate::events::REQUEST_REJECTED
                },
                operation,
                if internal_failure {
                    "failed"
                } else {
                    "rejected"
                },
                detail.0,
                detail.1,
                "dispatch",
                frame_started.elapsed().as_millis().min(u64::MAX as u128) as u64,
                framing_code,
            );
        }
        if let Some(response) = &outcome.response {
            if let Err(error) = write_message(writer, response, framing) {
                crate::events::emit_operation_detail(
                    log_trace,
                    &crate::events::OPERATION_FAILED,
                    operation,
                    "failed",
                    error.diagnostic_detail().0,
                    error.diagnostic_detail().1,
                    "response_write",
                    frame_started.elapsed().as_millis().min(u64::MAX as u128) as u64,
                    framing_code,
                );
                return Err(error);
            }
        }
        let restart_requested = outcome.restart_requested;
        for notification in outcome.notifications {
            if let Err(error) = write_message(writer, &notification, framing) {
                crate::events::emit_operation_detail(
                    log_trace,
                    &crate::events::OPERATION_FAILED,
                    operation,
                    "failed",
                    error.diagnostic_detail().0,
                    error.diagnostic_detail().1,
                    "notification_write",
                    frame_started.elapsed().as_millis().min(u64::MAX as u128) as u64,
                    framing_code,
                );
                return Err(error);
            }
        }
        if let Err(error) = writer.flush() {
            let error = crate::error::JsonRpcError::from(error);
            crate::events::emit_operation_detail(
                log_trace,
                &crate::events::OPERATION_FAILED,
                operation,
                "failed",
                error.diagnostic_detail().0,
                error.diagnostic_detail().1,
                "response_flush",
                frame_started.elapsed().as_millis().min(u64::MAX as u128) as u64,
                framing_code,
            );
            return Err(error.into());
        }
        if !rejected {
            crate::events::emit_operation_detail(
                log_trace,
                &crate::events::REQUEST_COMPLETED,
                operation,
                "completed",
                "none",
                "Dispatch and response delivery completed successfully.",
                "dispatch",
                frame_started.elapsed().as_millis().min(u64::MAX as u128) as u64,
                framing_code,
            );
        }
        if restart_requested {
            crate::events::emit_operation_detail(log_trace, &crate::events::TRANSPORT_LIFECYCLE,
                "stdio", "restart_requested", "handler_requested_restart",
                "The handler requested restart; the response and queued notifications were flushed before returning control to the host.",
                "restart", frame_started.elapsed().as_millis().min(u64::MAX as u128) as u64, framing_code);
            return Ok(StdioServerExit::RestartRequested);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;
    use std::sync::atomic::{AtomicBool, Ordering};

    use serde_json::{json, Value};

    use super::run_loop_with_io;
    use crate::handler::{HandlerOutcome, JsonRpcHandler};
    use crate::types::notification;
    use crate::types::JsonRpcId;
    use product_os_log_trace::LogTrace;

    #[derive(Default)]
    struct Capture(std::sync::Mutex<Vec<(String, Vec<(String, String)>)>>);
    impl product_os_log_trace::EventHook for Capture {
        fn emit(
            &self,
            event: &product_os_log_trace::Event<'_>,
        ) -> Result<(), product_os_log_trace::EmitError> {
            event.validate().unwrap();
            let fields = event
                .fields
                .iter()
                .map(|field| {
                    (
                        field.key.into(),
                        match field.value {
                            product_os_log_trace::FieldValue::Code(value) => value.into(),
                            product_os_log_trace::FieldValue::Explanation(value) => {
                                value.as_str().into()
                            }
                            _ => String::new(),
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
    fn framing_causes_are_distinct_and_private() {
        for (input, reason) in [
            (
                b"Content-Length: PRIVATE_BAD\r\n\r\n".as_slice(),
                "invalid_content_length",
            ),
            (b"Content-Length: 20\r\n".as_slice(), "truncated_headers"),
            (
                b"Content-Length: 20\r\n\r\n{}".as_slice(),
                "truncated_frame",
            ),
            (
                b"Content-Length: 999999999\r\n\r\n".as_slice(),
                "message_limit_exceeded",
            ),
            (b"\xff\n".as_slice(), "invalid_utf8"),
        ] {
            let capture = Box::leak(Box::new(Capture::default()));
            let trace = LogTrace::from_static(capture);
            assert!(
                run_loop_with_io(&Ping, &mut Cursor::new(input), &mut Vec::new(), &trace).is_err()
            );
            let rows = capture.0.lock().unwrap();
            assert_eq!(rows.len(), 1);
            assert_eq!(rows[0].0, "product_os.jsonrpc.operation.failed");
            assert!(rows[0].1.contains(&("reason".into(), reason.into())));
            assert!(rows[0].1.contains(&("stage".into(), "frame_read".into())));
            assert!(!format!("{rows:?}").contains("PRIVATE_"));
        }
    }

    struct ProtocolFailure(i32);
    impl JsonRpcHandler for ProtocolFailure {
        fn handle(
            &self,
            _: &str,
            _: Option<Value>,
            _: Option<&JsonRpcId>,
        ) -> crate::error::Result<HandlerOutcome> {
            Ok(HandlerOutcome::ProtocolError(
                crate::types::JsonRpcErrorObject {
                    code: self.0,
                    message: "PRIVATE_MESSAGE".into(),
                    data: None,
                },
            ))
        }
    }

    #[test]
    fn protocol_codes_drive_rejection_or_failure_and_all_policies_cover_fields() {
        use product_os_log_trace::tracing::{
            product_os_jsonrpc_default_policy, validate_policy_coverage,
        };
        for (code, reason, event) in [
            (
                -32601,
                "method_not_found",
                "product_os.jsonrpc.request.rejected",
            ),
            (
                -32602,
                "invalid_params",
                "product_os.jsonrpc.request.rejected",
            ),
            (
                -32603,
                "handler_internal_error",
                "product_os.jsonrpc.operation.failed",
            ),
        ] {
            let capture = Box::leak(Box::new(Capture::default()));
            let trace = LogTrace::from_static(capture);
            let input = b"{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"PRIVATE_METHOD\"}\n";
            run_loop_with_io(
                &ProtocolFailure(code),
                &mut Cursor::new(input),
                &mut Vec::new(),
                &trace,
            )
            .unwrap();
            let rows = capture.0.lock().unwrap();
            assert_eq!(rows[0].0, event);
            assert!(rows[0].1.contains(&("reason".into(), reason.into())));
            assert!(rows[0].1.contains(&("operation".into(), "other".into())));
            assert_eq!(rows[1].0, "product_os.jsonrpc.transport.eof");
            assert!(rows[1].1.contains(&("reason".into(), "input_eof".into())));
            assert!(rows[1].1.contains(&("stage".into(), "frame_read".into())));
            assert!(rows[1].1.contains(&("outcome".into(), "input_closed".into())));
            assert!(rows[1].1.iter().any(|(key, value)| key == "explanation" && value.contains("EOF")));
            assert!(!format!("{rows:?}").contains("PRIVATE_"));
        }
        for descriptor in crate::events::ALL {
            assert_eq!(
                validate_policy_coverage(
                    descriptor,
                    product_os_jsonrpc_default_policy(descriptor.code.as_str()),
                    &[]
                ),
                Ok(())
            );
        }
    }

    #[test]
    fn request_handler_io_error_keeps_cause_after_protocol_conversion() {
        struct FailedHandler;
        impl JsonRpcHandler for FailedHandler {
            fn handle(
                &self,
                _: &str,
                _: Option<Value>,
                _: Option<&JsonRpcId>,
            ) -> crate::error::Result<HandlerOutcome> {
                Err(std::io::Error::new(std::io::ErrorKind::TimedOut, "PRIVATE_HANDLER").into())
            }
        }
        let capture = Box::leak(Box::new(Capture::default()));
        let trace = LogTrace::from_static(capture);
        let input = b"{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"ping\"}\n";
        let mut response = Vec::new();
        run_loop_with_io(
            &FailedHandler,
            &mut Cursor::new(input),
            &mut response,
            &trace,
        )
        .unwrap();
        let wire: Value = serde_json::from_slice(&response).unwrap();
        assert_eq!(wire["error"]["code"], -32603);
        let rows = capture.0.lock().unwrap();
        assert_eq!(rows[0].0, "product_os.jsonrpc.operation.failed");
        assert!(rows[0].1.contains(&("reason".into(), "io_timeout".into())));
        assert!(!format!("{rows:?}").contains("PRIVATE_"));
    }

    #[test]
    fn original_rejection_survives_error_response_write_failure() {
        struct Broken;
        impl std::io::Write for Broken {
            fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
                Err(std::io::Error::new(
                    std::io::ErrorKind::BrokenPipe,
                    "PRIVATE_PIPE",
                ))
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        for (input, expected) in [
            (b"{PRIVATE_BAD_JSON}\n".as_slice(), "malformed_json"),
            (
                b"{\"jsonrpc\":\"1.0\",\"method\":\"PRIVATE_METHOD\"}\n".as_slice(),
                "invalid_envelope",
            ),
            (
                b"{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"ping\"}\n".as_slice(),
                "handler_internal_error",
            ),
        ] {
            let capture = Box::leak(Box::new(Capture::default()));
            let trace = LogTrace::from_static(capture);
            assert!(run_loop_with_io(
                &ProtocolFailure(-32603),
                &mut Cursor::new(input),
                &mut Broken,
                &trace
            )
            .is_err());
            let rows = capture.0.lock().unwrap();
            assert_eq!(rows.len(), 2);
            assert!(rows[0].1.contains(&("reason".into(), expected.into())));
            assert!(rows[1]
                .1
                .contains(&("reason".into(), "peer_disconnected".into())));
            assert!(rows[1]
                .1
                .contains(&("stage".into(), "response_write".into())));
            assert!(!format!("{rows:?}").contains("PRIVATE_"));
        }
    }

    #[cfg(feature = "stdio")]
    #[tokio::test]
    async fn worker_panic_and_shutdown_have_honest_lifecycle_outcomes() {
        let capture = Box::leak(Box::new(Capture::default()));
        let trace = LogTrace::from_static(capture);
        let panicked = tokio::spawn(async { panic!("test worker panic") });
        assert!(
            super::supervise_stdio(panicked, std::future::pending(), &trace)
                .await
                .is_err()
        );
        let pending = tokio::spawn(std::future::pending());
        let abort = pending.abort_handle();
        assert_eq!(
            super::supervise_stdio(pending, std::future::ready(Ok(())), &trace)
                .await
                .unwrap(),
            super::StdioServerExit::ShutdownSignal
        );
        abort.abort();
        let rows = capture.0.lock().unwrap();
        assert!(rows[0]
            .1
            .contains(&("reason".into(), "worker_panicked".into())));
        assert_eq!(rows[1].0, "product_os.jsonrpc.transport.lifecycle");
        assert!(rows[1]
            .1
            .contains(&("outcome".into(), "shutdown_requested".into())));
        assert!(rows[1].1.iter().any(|(key, value)| key == "explanation"
            && value.contains("not confirmation of worker termination")));
    }

    #[cfg(feature = "stdio")]
    #[tokio::test]
    async fn signal_registration_failure_is_not_reported_as_shutdown() {
        let capture = Box::leak(Box::new(Capture::default()));
        let trace = LogTrace::from_static(capture);
        let worker = tokio::spawn(std::future::pending());
        let abort = worker.abort_handle();
        let failed = std::future::ready(Err(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            "PRIVATE_SIGNAL",
        )));
        assert!(super::supervise_stdio(worker, failed, &trace)
            .await
            .is_err());
        abort.abort();
        let rows = capture.0.lock().unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].0, "product_os.jsonrpc.operation.failed");
        assert!(rows[0].1.contains(&("stage".into(), "signal_wait".into())));
        assert!(rows[0]
            .1
            .contains(&("reason".into(), "io_permission_denied".into())));
        assert!(!format!("{rows:?}").contains("PRIVATE_"));
    }

    #[test]
    fn broken_response_pipe_reports_transport_cause() {
        struct Broken;
        impl std::io::Write for Broken {
            fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
                Err(std::io::Error::new(
                    std::io::ErrorKind::BrokenPipe,
                    "PRIVATE_PIPE",
                ))
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        let capture = Box::leak(Box::new(Capture::default()));
        let trace = LogTrace::from_static(capture);
        let input = b"{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"ping\"}\n";
        assert!(run_loop_with_io(&Ping, &mut Cursor::new(input), &mut Broken, &trace).is_err());
        let rows = capture.0.lock().unwrap();
        assert!(rows[0]
            .1
            .contains(&("reason".into(), "peer_disconnected".into())));
        assert!(rows[0]
            .1
            .contains(&("stage".into(), "response_write".into())));
        assert!(!format!("{rows:?}").contains("PRIVATE_"));
    }

    struct Ping;

    impl JsonRpcHandler for Ping {
        fn handle(
            &self,
            method: &str,
            _params: Option<Value>,
            _id: Option<&JsonRpcId>,
        ) -> crate::error::Result<HandlerOutcome> {
            Ok(HandlerOutcome::Result(json!({"method": method})))
        }
    }

    struct RestartOnce {
        requested: AtomicBool,
    }

    impl JsonRpcHandler for RestartOnce {
        fn handle(
            &self,
            method: &str,
            _params: Option<Value>,
            _id: Option<&JsonRpcId>,
        ) -> crate::error::Result<HandlerOutcome> {
            if method == "restart" {
                self.requested.store(true, Ordering::Release);
            }
            Ok(HandlerOutcome::Result(json!({"method": method})))
        }

        fn take_restart_request(&self) -> bool {
            self.requested.swap(false, Ordering::AcqRel)
        }

        fn take_notifications(&self) -> Vec<Value> {
            vec![notification("notifications/tools/list_changed", None)]
        }
    }

    #[test]
    fn malformed_json_does_not_discard_the_next_complete_frame() {
        let input = b"{bad json}\n{\"jsonrpc\":\"2.0\",\"id\":7,\"method\":\"ping\"}\n";
        let mut reader = Cursor::new(input);
        let mut output = Vec::new();
        run_loop_with_io(&Ping, &mut reader, &mut output, &LogTrace::noop()).unwrap();

        let responses: Vec<Value> = String::from_utf8(output)
            .unwrap()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        assert_eq!(responses[0]["error"]["code"], -32700);
        assert_eq!(responses[1]["id"], 7);
        assert_eq!(responses[1]["result"]["method"], "ping");
    }

    #[test]
    fn invalid_request_does_not_discard_the_next_complete_frame() {
        let input = b"{\"jsonrpc\":\"1.0\",\"id\":1,\"method\":\"old\"}\n{\"jsonrpc\":\"2.0\",\"id\":8,\"method\":\"ping\"}\n";
        let mut reader = Cursor::new(input);
        let mut output = Vec::new();
        run_loop_with_io(&Ping, &mut reader, &mut output, &LogTrace::noop()).unwrap();

        let responses: Vec<Value> = String::from_utf8(output)
            .unwrap()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        assert_eq!(responses[0]["error"]["code"], -32600);
        assert_eq!(responses[1]["id"], 8);
        assert_eq!(responses[1]["result"]["method"], "ping");
    }

    #[test]
    fn restart_waits_until_response_and_notifications_are_flushed() {
        let input = b"{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"restart\"}\n{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"ping\"}\n";
        let mut reader = Cursor::new(input);
        let mut output = Vec::new();
        let capture = Box::leak(Box::new(Capture::default()));
        let trace = LogTrace::from_static(capture);
        let exit = run_loop_with_io(
            &RestartOnce {
                requested: AtomicBool::new(false),
            },
            &mut reader,
            &mut output,
            &trace,
        )
        .unwrap();

        assert_eq!(exit, super::StdioServerExit::RestartRequested);
        let responses: Vec<Value> = String::from_utf8(output)
            .unwrap()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        let rows = capture.0.lock().unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].0, "product_os.jsonrpc.request.completed");
        assert_eq!(rows[1].0, "product_os.jsonrpc.transport.lifecycle");
        assert!(rows[1]
            .1
            .contains(&("outcome".into(), "restart_requested".into())));
        assert_eq!(responses.len(), 2);
        assert_eq!(responses[0]["id"], 1);
        assert_eq!(responses[1]["method"], "notifications/tools/list_changed");
    }
}

/// Wait for SIGTERM/SIGINT (or Ctrl-C on non-unix).
#[cfg(feature = "stdio")]
pub async fn shutdown_signal() {
    let _ = wait_shutdown_signal().await;
}

#[cfg(feature = "stdio")]
async fn wait_shutdown_signal() -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{signal, SignalKind};
        let mut term = signal(SignalKind::terminate())?;
        let mut int = signal(SignalKind::interrupt())?;
        let received = tokio::select! {
            value = term.recv() => value,
            value = int.recv() => value,
        };
        received.ok_or_else(|| {
            std::io::Error::new(std::io::ErrorKind::UnexpectedEof, "signal stream closed")
        })
    }
    #[cfg(not(unix))]
    {
        tokio::signal::ctrl_c().await
    }
}

/// Serve on stdio until EOF or shutdown signal.
#[cfg(feature = "stdio")]
pub async fn serve_stdio<H: JsonRpcHandler + 'static>(handler: H) -> Result<()> {
    serve_stdio_with_log_trace(handler, LogTrace::noop()).await
}

/// Serve on stdio with an explicitly injected event hook.
#[cfg(feature = "stdio")]
pub async fn serve_stdio_with_log_trace<H: JsonRpcHandler + 'static>(
    handler: H,
    log_trace: LogTrace,
) -> Result<()> {
    serve_stdio_with_log_trace_and_lifecycle(handler, log_trace)
        .await
        .map(|_| ())
}

/// Serve stdio and preserve a graceful-restart outcome for the embedding server.
#[cfg(feature = "stdio")]
pub async fn serve_stdio_with_log_trace_and_lifecycle<H: JsonRpcHandler + 'static>(
    handler: H,
    log_trace: LogTrace,
) -> Result<StdioServerExit> {
    let handler = std::sync::Arc::new(handler);
    let serve = {
        let handler = handler.clone();
        let log_trace = log_trace.clone();
        tokio::task::spawn_blocking(move || {
            run_stdio_loop_with_log_trace_and_lifecycle(handler.as_ref(), log_trace)
        })
    };
    supervise_stdio(serve, wait_shutdown_signal(), &log_trace).await
}

#[cfg(feature = "stdio")]
async fn supervise_stdio(
    serve: tokio::task::JoinHandle<Result<StdioServerExit>>,
    shutdown: impl std::future::Future<Output = std::io::Result<()>>,
    log_trace: &LogTrace,
) -> Result<StdioServerExit> {
    let started = Instant::now();
    tokio::select! {
        joined = serve => match joined {
            Ok(result) => result,
            Err(error) => {
                let reason = if error.is_panic() { "worker_panicked" } else { "worker_cancelled" };
                crate::events::emit_operation_detail(log_trace, &crate::events::OPERATION_FAILED,
                    "stdio", "failed", reason,
                    "The stdio worker terminated without a normal result; inspect worker lifecycle and optional host panic diagnostics.",
                    "worker_join", started.elapsed().as_millis().min(u64::MAX as u128) as u64, "unknown");
                Err(crate::error::JsonRpcError::Client(reason.into()))
            }
        },
        signal_result = shutdown => {
            if let Err(error) = signal_result {
                let reason = if error.kind() == std::io::ErrorKind::UnexpectedEof { "signal_stream_closed" } else if error.kind() == std::io::ErrorKind::PermissionDenied { "io_permission_denied" } else { "signal_monitor_failed" };
                let error = crate::error::JsonRpcError::from(error);
                crate::events::emit_operation_detail(log_trace, &crate::events::OPERATION_FAILED,
                    "stdio", "failed", reason, "Signal monitoring failed before shutdown was confirmed; inspect signal registration permissions and runtime lifecycle.", "signal_wait",
                    started.elapsed().as_millis().min(u64::MAX as u128) as u64, "unknown");
                return Err(error);
            }
            crate::events::emit_operation_detail(log_trace, &crate::events::TRANSPORT_LIFECYCLE,
                "stdio", "shutdown_requested", "shutdown_signal",
                "The host observed a shutdown signal; control is returning while the blocking input worker may still be waiting for input. This is not confirmation of worker termination.",
                "shutdown", started.elapsed().as_millis().min(u64::MAX as u128) as u64, "unknown");
            Ok(StdioServerExit::ShutdownSignal)
        },
    }
}
