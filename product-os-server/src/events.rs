pub use product_os_server_core::events::*;

/// Reports a setup failure using the store's reviewed cause classification.
#[cfg(any(feature = "oidc", feature = "authentication", feature = "content"))]
use product_os_log_trace::{EventField, FieldValue, LogTrace};

#[cfg(any(feature = "oidc", feature = "authentication", feature = "content"))]
pub(crate) fn emit_store_operation_failed(
    log_trace: &LogTrace,
    component: &'static str,
    operation: &'static str,
    error: &product_os_store::ProductOSStoreError,
) {
    let (reason, explanation) = error.diagnostic_detail();
    emit_lifecycle(
        log_trace,
        &OPERATION_FAILED,
        reason,
        explanation,
        operation,
        "setup_failed",
        &[
            EventField::new("component", FieldValue::Code(component)),
            EventField::new("operation", FieldValue::Code(operation)),
        ],
    );
}

#[cfg(test)]
mod context_diagnostic_tests {
    use super::*;
    use product_os_log_trace::{EmitError, Event, EventHook, FieldValue, Identifier, LogTrace};
    use std::prelude::v1::*;
    struct Capture(std::sync::Mutex<Vec<&'static str>>);
    impl EventHook for Capture {
        fn emit(&self, event: &Event<'_>) -> Result<(), EmitError> {
            event.validate().unwrap();
            for field in event.fields {
                if let FieldValue::Explanation(text) = field.value {
                    assert!(!text.as_str().contains("PRIVATE"));
                }
                if field.key == "reason" {
                    if let FieldValue::Code(reason) = field.value {
                        self.0.lock().unwrap().push(reason);
                    }
                }
            }
            Ok(())
        }
    }
    #[test]
    fn diagnostic_context_returned_error_is_preserved() {
        static CAPTURE: Capture = Capture(std::sync::Mutex::new(Vec::new()));
        let result: Result<(), &str> =
            acquire_default_executor(&LogTrace::from_static(&CAPTURE), || {
                Err("PRIVATE executor failure")
            });
        assert_eq!(result, Err("PRIVATE executor failure"));
        assert_eq!(
            *CAPTURE.0.lock().unwrap(),
            ["executor_not_supplied", "context_acquisition_failed"]
        );
    }

    #[test]
    #[cfg(feature = "executor_tokio")]
    fn accepted_connection_failures_keep_their_identifier() {
        struct ConnectionCapture(std::sync::Mutex<Vec<(Option<Identifier>, Option<&'static str>)>>);
        impl EventHook for ConnectionCapture {
            fn emit(&self, event: &Event<'_>) -> Result<(), EmitError> {
                event.validate().unwrap();
                let id = event.fields.iter().find_map(|field| match field.value {
                    FieldValue::Identifier(id) if field.key == "connection_id" => Some(id),
                    _ => None,
                });
                let reason = event.fields.iter().find_map(|field| match field.value {
                    FieldValue::Code(reason) if field.key == "reason" => Some(reason),
                    _ => None,
                });
                self.0.lock().unwrap().push((id, reason));
                Ok(())
            }
        }
        let capture = std::boxed::Box::leak(std::boxed::Box::new(ConnectionCapture(
            std::sync::Mutex::new(Vec::new()),
        )));
        let trace = LogTrace::from_static(capture);
        let id = Identifier([7; 16]);
        emit_connection_failed_for_connection(
            &trace,
            Some(id),
            "https",
            "tls_handshake",
            "protocol_error",
        );
        emit_connection_failed(&trace, "https", "bind", "io_error");
        emit_tls_handshake_failed(
            &trace,
            Some(id),
            "https",
            &std::io::Error::from(std::io::ErrorKind::UnexpectedEof),
        );
        assert_eq!(
            *capture.0.lock().unwrap(),
            [
                (Some(id), Some("protocol_error")),
                (None, Some("io_error")),
                (Some(id), Some("peer_disconnected")),
            ]
        );
    }

    #[cfg(all(feature = "executor_tokio", feature = "framework_axum"))]
    #[tokio::test]
    #[ignore = "requires permission to bind a loopback TCP listener"]
    async fn malformed_http_reports_the_connection_parse_failure() {
        struct Capture(std::sync::Mutex<Vec<(Option<Identifier>, &'static str)>>);
        impl EventHook for Capture {
            fn emit(&self, event: &Event<'_>) -> Result<(), EmitError> {
                event.validate().unwrap();
                if event.descriptor.code.as_str() == "product_os.server.connection.failed" {
                    let mut id = None;
                    let mut reason = "";
                    for field in event.fields {
                        match (field.key, field.value) {
                            ("connection_id", FieldValue::Identifier(value)) => id = Some(value),
                            ("reason", FieldValue::Code(value)) => reason = value,
                            ("explanation", FieldValue::Explanation(value)) => {
                                assert!(!value.as_str().contains("PRIVATE"));
                            }
                            _ => {}
                        }
                    }
                    self.0.lock().unwrap().push((id, reason));
                }
                Ok(())
            }
        }
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        drop(listener);
        let capture = std::boxed::Box::leak(std::boxed::Box::new(Capture(std::sync::Mutex::new(
            Vec::new(),
        ))));
        let server = tokio::spawn(crate::http_server::create_http_tokio_service(
            address,
            axum::Router::new(),
            false,
            LogTrace::from_static(capture),
        ));
        tokio::task::spawn_blocking(move || {
            use std::io::Write;
            let mut stream = (0..100)
                .find_map(|_| {
                    let connection = std::net::TcpStream::connect(address).ok();
                    if connection.is_none() {
                        std::thread::sleep(std::time::Duration::from_millis(10));
                    }
                    connection
                })
                .expect("local server did not start");
            stream
                .set_read_timeout(Some(std::time::Duration::from_secs(3)))
                .unwrap();
            stream
                .write_all(b"GET PRIVATE_INVALID HTTP/9.9\r\nHost: localhost\r\n\r\n")
                .unwrap();
            let _ = stream.shutdown(std::net::Shutdown::Write);
            let _ = std::io::copy(&mut stream, &mut std::io::sink());
        })
        .await
        .unwrap();
        for _ in 0..100 {
            if !capture.0.lock().unwrap().is_empty() {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        server.abort();
        let records = capture.0.lock().unwrap();
        assert_eq!(records.len(), 1);
        assert!(records[0].0.is_some());
        assert_eq!(records[0].1, "invalid_http");
    }
}
