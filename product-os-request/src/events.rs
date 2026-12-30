//! Stable, data-minimized events for HTTP request configuration and execution.

use product_os_log_trace::{
    CodeLocation, Event, EventCode, EventDescriptor, EventField, Explanation, FieldDescriptor,
    FieldValue, LogTrace,
};

static REQUEST_FIELDS: &[FieldDescriptor] = &[
    FieldDescriptor::code("backend", "Static HTTP backend category.").required(),
    FieldDescriptor::code(
        "operation",
        "Static request configuration or operation category.",
    )
    .required(),
    FieldDescriptor::code("reason", "Static failure or warning category.").required(),
    FieldDescriptor::explanation(
        "explanation",
        "Reviewed cause, consequence, and investigation guidance.",
    )
    .required(),
    FieldDescriptor::code_location("code_location", "Validated request failure reporting site."),
];
static OPERATION_INTERRUPTED_FIELDS: &[FieldDescriptor] = &[
    FieldDescriptor::code("backend", "Static HTTP backend category.").required(),
    FieldDescriptor::code("operation", "Static request entry point.").required(),
    FieldDescriptor::code_with_values(
        "phase",
        &["request_build", "response_wait", "response_body"],
        "Request phase when the future was dropped.",
    )
    .required(),
    FieldDescriptor::code("reason", "Observed interruption category.").required(),
    FieldDescriptor::explanation(
        "explanation",
        "Reviewed meaning and retry guidance without asserting remote effects.",
    )
    .required(),
    FieldDescriptor::duration_ms("duration_ms", "Elapsed request lifetime before drop.").required(),
];

/// An HTTP client configuration value could not be applied.
pub static CONFIGURATION_FAILED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.request.configuration.failed"),
    "An HTTP client configuration value could not be applied.",
    "When a header, proxy, certificate, or client configuration fails validation or setup.",
    REQUEST_FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Failed);

/// An HTTP client configuration uses a security-sensitive override.
pub static CONFIGURATION_WARNING: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.request.configuration.warning"),
    "An HTTP client configuration uses a security-sensitive override.",
    "When invalid headers are skipped or a native certificate cannot be loaded.",
    REQUEST_FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Degraded);

/// An HTTP request operation failed.
pub static OPERATION_FAILED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.request.operation.failed"),
    "An HTTP request operation failed.",
    "When request construction, transport, redirect handling, form serialization, or response reading fails.",
    REQUEST_FIELDS,
)
    .with_outcome(::product_os_log_trace::EventOutcome::Failed);

/// An HTTP request future was dropped before returning its result.
pub static OPERATION_INTERRUPTED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.request.operation.interrupted"),
    "HTTP request operation interrupted",
    "When the caller drops a request future before it returns a response; streamed body consumption is reported separately and remote effects may be unknown.",
    OPERATION_INTERRUPTED_FIELDS,
)
    .with_outcome(::product_os_log_trace::EventOutcome::Interrupted);

/// Emits a request configuration failure using static categories only.
#[track_caller]
pub fn emit_configuration_failed(
    log_trace: &LogTrace,
    backend: &'static str,
    operation: &'static str,
    reason: &'static str,
) {
    emit(log_trace, &CONFIGURATION_FAILED, backend, operation, reason);
}

/// Emits a security-sensitive request configuration warning.
#[track_caller]
pub fn emit_configuration_warning(
    log_trace: &LogTrace,
    backend: &'static str,
    operation: &'static str,
    reason: &'static str,
) {
    emit(
        log_trace,
        &CONFIGURATION_WARNING,
        backend,
        operation,
        reason,
    );
}

/// Emits a request operation failure using static categories only.
#[track_caller]
pub fn emit_operation_failed(
    log_trace: &LogTrace,
    backend: &'static str,
    operation: &'static str,
    reason: &'static str,
) {
    emit(log_trace, &OPERATION_FAILED, backend, operation, reason);
}

#[track_caller]
fn emit(
    log_trace: &LogTrace,
    descriptor: &'static EventDescriptor,
    backend: &'static str,
    operation: &'static str,
    reason: &'static str,
) {
    let caller = core::panic::Location::caller();
    let location = CodeLocation::from_compiler_location(
        "product-os-request",
        env!("CARGO_MANIFEST_DIR"),
        caller.file(),
        caller.line(),
        caller.column(),
    )
    .ok();
    let fields = [
        EventField::new("backend", FieldValue::Code(backend)),
        EventField::new("operation", FieldValue::Code(operation)),
        EventField::new("reason", FieldValue::Code(reason)),
        EventField::new(
            "explanation",
            FieldValue::Explanation(
                Explanation::from_reviewed(reason_explanation(reason))
                    .expect("reviewed request explanation"),
            ),
        ),
    ];
    if let Some(location) = location {
        let fields = [
            fields[0],
            fields[1],
            fields[2],
            fields[3],
            EventField::new("code_location", FieldValue::CodeLocation(location)),
        ];
        let _ = log_trace.emit(&Event::new(descriptor, &fields));
    } else {
        let _ = log_trace.emit(&Event::new(descriptor, &fields));
    }
}

/// Complete producer descriptor manifest for consumer policy coverage.
pub const ALL: &[&EventDescriptor] = &[
    &CONFIGURATION_FAILED,
    &CONFIGURATION_WARNING,
    &OPERATION_FAILED,
    &OPERATION_INTERRUPTED,
    &RESPONSE_RECEIVED,
    &RESPONSE_REJECTED,
    &RESPONSE_FAILED,
    &STREAM_COMPLETED,
    &STREAM_CLOSED,
    &STREAM_FAILED,
];

/// Tracks cancellation across request setup, response wait, and buffered-body read.
/// Streamed body cancellation is reported by the stream wrapper after handoff.
#[cfg(feature = "std_hyper")]
pub(crate) struct RequestOperationGuard {
    log_trace: LogTrace,
    backend: &'static str,
    operation: &'static str,
    phase: &'static str,
    started: std::time::Instant,
    finished: bool,
}

#[cfg(feature = "std_hyper")]
impl RequestOperationGuard {
    pub(crate) fn new(
        log_trace: &LogTrace,
        backend: &'static str,
        operation: &'static str,
    ) -> Self {
        Self {
            log_trace: log_trace.clone(),
            backend,
            operation,
            phase: "request_build",
            started: std::time::Instant::now(),
            finished: false,
        }
    }

    pub(crate) fn phase(&mut self, phase: &'static str) {
        self.phase = phase;
    }

    pub(crate) fn finish(&mut self) {
        self.finished = true;
    }
}

#[cfg(feature = "std_hyper")]
impl Drop for RequestOperationGuard {
    fn drop(&mut self) {
        if self.finished || std::thread::panicking() {
            return;
        }
        let _ = self.log_trace.emit(&Event::new(
            &OPERATION_INTERRUPTED,
            &[
                EventField::new("backend", FieldValue::Code(self.backend)),
                EventField::new("operation", FieldValue::Code(self.operation)),
                EventField::new("phase", FieldValue::Code(self.phase)),
                EventField::new("reason", FieldValue::Code("future_dropped")),
                EventField::new(
                    "explanation",
                    FieldValue::Explanation(
                        Explanation::from_reviewed(
                            "The caller dropped the request future before it returned. The request may have reached the peer or changed remote state; check caller cancellation and retry semantics before repeating it.",
                        )
                        .expect("reviewed request interruption explanation"),
                    ),
                ),
                EventField::new(
                    "duration_ms",
                    FieldValue::DurationMs(
                        self.started.elapsed().as_millis().min(u128::from(u64::MAX)) as u64,
                    ),
                ),
            ],
        ));
    }
}

/// Scope every request entry point with the same span backend.
#[cfg(feature = "std_hyper")]
pub(crate) async fn instrument_request<F, T>(
    log_trace: &LogTrace,
    backend: &'static str,
    operation: &'static str,
    future: F,
) -> Result<T, crate::ProductOSRequestError>
where
    F: core::future::Future<Output = Result<T, crate::ProductOSRequestError>>,
{
    let future = async {
        let result = future.await;
        // Transport and body failures are reported where their causes are available.
        // Report validation and redirect failures here, including raw requests.
        if let Err(error) = &result {
            use crate::ProductOSRequestError as Error;
            let reason = match error {
                Error::InvalidRequest(_) | Error::InvalidUri(_)
                    if matches!(operation, "request_raw" | "request_stream_raw") =>
                {
                    Some("invalid_request")
                }
                Error::BodyError(_) => Some("invalid_request"),
                Error::Redirect(_) => Some("redirect_failed"),
                Error::HttpsRequired => Some("https_required"),
                Error::Configuration(_) => Some("client_configuration_failed"),
                _ => None,
            };
            if let Some(reason) = reason {
                emit_operation_failed(log_trace, backend, operation, reason);
            }
        }
        result
    };
    #[cfg(feature = "distributed-tracing")]
    {
        use product_os_log_trace::spans::{SpanDescriptor, SpanKind};
        static REQUEST: SpanDescriptor =
            SpanDescriptor::new("product_os.request.request", SpanKind::Client, &[]);
        static STREAM: SpanDescriptor =
            SpanDescriptor::new("product_os.request.request_stream", SpanKind::Client, &[]);
        static RAW: SpanDescriptor =
            SpanDescriptor::new("product_os.request.request_raw", SpanKind::Client, &[]);
        static STREAM_RAW: SpanDescriptor = SpanDescriptor::new(
            "product_os.request.request_stream_raw",
            SpanKind::Client,
            &[],
        );
        let descriptor = match operation {
            "request_stream" => &STREAM,
            "request_raw" => &RAW,
            "request_stream_raw" => &STREAM_RAW,
            _ => &REQUEST,
        };
        product_os_log_trace::opentelemetry::start_span(descriptor)
            .instrument_result(future)
            .await
    }
    #[cfg(not(feature = "distributed-tracing"))]
    {
        future.await
    }
}

/// Reviewed explanations never include URLs, credentials, headers, or response payloads.
fn reason_explanation(reason: &str) -> &'static str {
    match reason {
        "timeout" => "The request exceeded its deadline. Check upstream latency, DNS/connect delays, and the configured timeout.",
        "tls_failed" => "The TLS handshake or certificate validation failed. Check the peer certificate, trust configuration and supported protocol. Certificate and endpoint details are excluded.",
        "connection_failed" => "The client could not establish the upstream connection. Check DNS, proxy reachability, listener availability, and TLS trust or protocol compatibility.",
        "redirect_failed" => "The client could not follow the redirect policy. Check redirect loops, the hop limit, and destination validity.",
        "response_decode_failed" => "The response could not be decoded. Check content encoding, payload completeness, and the expected response format.",
        "body_incomplete" => "The upstream closed before the declared response body was complete. Check upstream termination and HTTP framing; the incomplete response is rejected.",
        "body_read_failed" => "The response body could not be read completely. Check upstream disconnects and transfer framing; the incomplete body is not a successful empty response.",
        "request_send_failed" | "transport_error" => "The request transport failed. Check connection health, proxy behavior, and request/body transfer state.",
        "invalid_request" | "invalid_uri" => "Request construction failed validation. Check URI syntax, HTTP method, headers, and body configuration.",
        "https_required" => "The destination does not meet the client HTTPS policy. Check the request URL and redirect destination.",
        "invalid_redirect_uri" => "The upstream redirect target could not be parsed. Check the upstream Location header and redirect configuration.",
        "invalid_header_name" => "A header name failed HTTP validation and was not applied. Check the configured header-name syntax.",
        "invalid_header_value" => "A header value failed HTTP validation and was not applied. Check prohibited control characters and header encoding.",
        "invalid_header_name_skipped" => "An invalid header name was skipped while applying configuration. Other valid headers remain available.",
        "invalid_header_value_skipped" => "An invalid header value was skipped while applying configuration. Other valid headers remain available.",
        "certificate_parse_failed" => "A configured certificate could not be decoded and was not added. Check certificate encoding and the required trust configuration.",
        "certificate_add_failed" => "A certificate could not be added to the trust store. Check certificate validity and the required trust policy.",
        "certificate_load_failed" => "Some native certificates could not be loaded. Available certificates may still be used; check platform trust-store access.",
        "proxy_configuration_failed" => "Proxy configuration could not be applied. Check the proxy URI and protocol; the requested proxy was not installed.",
        "client_configuration_failed" => "The replacement HTTP client could not be built. Requests are blocked until a successful rebuild. Check TLS, proxy and timeout configuration.",
        "proxy_failed" => "The configured proxy route failed. Check proxy reachability, credentials and negotiation settings.",
        "form_serialization_failed" => "The form body could not be encoded. Check the supplied form structure; the requested body was not installed.",
        "response_build_failed" => "The HTTP response wrapper could not be constructed. Check status and header conversion at the backend boundary.",
        "connection_refused" => "The operating system refused the connection. Check the upstream listener and proxy availability.",
        "connection_reset" => "The connection was reset or aborted. Check upstream and intermediary connection health; transfer may be partial.",
        "network_unreachable" => "The operating system reported that the network or host was unreachable. Check routing and proxy reachability.",
        "connection_permission_denied" => "The operating system denied the connection or I/O operation. Check local network and process permissions.",
        "broken_pipe" => "The peer closed the write path before the operation completed. Check connection lifetime and upstream availability.",
        "unexpected_eof" => "The transport ended unexpectedly. Check upstream termination and HTTP framing; transfer may be partial.",
        _ => "The HTTP client operation could not complete. Inspect the operation category and correlated transport/configuration events for the failing stage.",
    }
}

/// Inspect a bounded typed error chain without exporting error display text.
#[cfg(feature = "std_hyper")]
pub(crate) fn io_failure_reason(
    error: &(dyn core::error::Error + 'static),
) -> Option<&'static str> {
    use std::io::ErrorKind;
    let mut current = Some(error);
    for _ in 0..8 {
        let cause = current?;
        if let Some(error) = cause.downcast_ref::<std::io::Error>() {
            let reason = match error.kind() {
                ErrorKind::ConnectionRefused => Some("connection_refused"),
                ErrorKind::ConnectionReset | ErrorKind::ConnectionAborted => {
                    Some("connection_reset")
                }
                ErrorKind::NetworkUnreachable | ErrorKind::HostUnreachable => {
                    Some("network_unreachable")
                }
                ErrorKind::PermissionDenied => Some("connection_permission_denied"),
                ErrorKind::BrokenPipe => Some("broken_pipe"),
                ErrorKind::UnexpectedEof => Some("unexpected_eof"),
                ErrorKind::TimedOut => Some("timeout"),
                _ => None,
            };
            if reason.is_some() {
                return reason;
            }
        }
        current = cause
            .downcast_ref::<std::io::Error>()
            .and_then(std::io::Error::get_ref)
            .map(|inner| inner as &(dyn core::error::Error + 'static))
            .or_else(|| cause.source());
    }
    None
}

#[cfg(all(test, feature = "std_hyper"))]
mod cause_tests {
    use super::*;

    #[test]
    fn typed_io_causes_are_bounded_and_never_copy_messages() {
        #[derive(Debug)]
        struct Wrapper(std::io::Error);
        impl core::fmt::Display for Wrapper {
            fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
                f.write_str("PRIVATE_SECRET")
            }
        }
        impl core::error::Error for Wrapper {
            fn source(&self) -> Option<&(dyn core::error::Error + 'static)> {
                Some(&self.0)
            }
        }
        for (kind, expected) in [
            (std::io::ErrorKind::ConnectionRefused, "connection_refused"),
            (std::io::ErrorKind::ConnectionReset, "connection_reset"),
            (
                std::io::ErrorKind::NetworkUnreachable,
                "network_unreachable",
            ),
            (
                std::io::ErrorKind::PermissionDenied,
                "connection_permission_denied",
            ),
            (std::io::ErrorKind::BrokenPipe, "broken_pipe"),
            (std::io::ErrorKind::UnexpectedEof, "unexpected_eof"),
            (std::io::ErrorKind::TimedOut, "timeout"),
        ] {
            let error = Wrapper(std::io::Error::new(kind, "PRIVATE_SECRET"));
            assert_eq!(io_failure_reason(&error), Some(expected));
            assert!(!reason_explanation(expected).contains("PRIVATE_SECRET"));
        }
        let nested = std::io::Error::other(std::io::Error::new(
            std::io::ErrorKind::ConnectionRefused,
            "PRIVATE_SECRET",
        ));
        assert_eq!(io_failure_reason(&nested), Some("connection_refused"));
        #[derive(Debug)]
        struct Cycle;
        impl core::fmt::Display for Cycle {
            fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
                f.write_str("cycle")
            }
        }
        impl core::error::Error for Cycle {
            fn source(&self) -> Option<&(dyn core::error::Error + 'static)> {
                Some(self)
            }
        }
        assert_eq!(io_failure_reason(&Cycle), None);
    }
}

#[cfg(feature = "std_hyper")]
pub(crate) fn is_tls_error(error: &(dyn std::error::Error + 'static)) -> bool {
    let mut source = Some(error);
    for _ in 0..8 {
        let Some(current) = source else { break };
        if current.is::<rustls::Error>() {
            return true;
        }
        // An io::Error can wrap another io::Error. Its source() can skip
        // the wrapped value, so inspect get_ref() before following source().
        source = current
            .downcast_ref::<std::io::Error>()
            .and_then(std::io::Error::get_ref)
            .map(|inner| inner as &(dyn std::error::Error + 'static))
            .or_else(|| current.source());
    }
    false
}

static RESPONSE_FIELDS: &[FieldDescriptor] = &[
    FieldDescriptor::code("backend", "HTTP backend category.").required(),
    FieldDescriptor::code("operation", "Request entry point.").required(),
    FieldDescriptor::status_code("status", "Upstream HTTP response status.").required(),
    FieldDescriptor::code_with_values(
        "phase",
        &["headers_received", "body_complete", "body_incomplete"],
        "Headers alone do not imply successful body consumption.",
    )
    .required(),
    FieldDescriptor::duration_ms(
        "duration_ms",
        "Elapsed request time up to the reported phase.",
    )
    .required(),
    FieldDescriptor::code("reason", "HTTP outcome category.").required(),
    FieldDescriptor::explanation("explanation", "Reviewed outcome and next-step guidance.")
        .required(),
    FieldDescriptor::count(
        "byte_count",
        "Response data bytes consumed or yielded before the observed boundary; absent at headers.",
    ),
];
/// An upstream response was received; phase identifies whether the body completed.
pub static RESPONSE_RECEIVED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.request.response.received"), "HTTP response received",
    "After response headers or a complete buffered body; status is not an application-level success assertion.", RESPONSE_FIELDS,
)
    .with_outcome(::product_os_log_trace::EventOutcome::Observed);
/// The upstream returned a 4xx response.
pub static RESPONSE_REJECTED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.request.response.rejected"),
    "Upstream rejected the HTTP request",
    "A 4xx response remains available to the caller and is distinguished from transport failure.",
    RESPONSE_FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Rejected);
/// The upstream returned a 5xx response.
pub static RESPONSE_FAILED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.request.response.failed"),
    "Upstream returned an HTTP server error",
    "A 5xx response remains available to the caller and is distinguished from transport failure.",
    RESPONSE_FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Failed);

/// Emits bounded HTTP outcome details without destinations or payloads.
pub fn emit_response_summary(
    log_trace: &LogTrace,
    backend: &'static str,
    operation: &'static str,
    status: u16,
    phase: &'static str,
    elapsed: core::time::Duration,
    byte_count: Option<u64>,
) {
    let (descriptor, reason, detail) = match status {
        400..=499 => (&RESPONSE_REJECTED, "upstream_rejected", "The upstream returned a client-error status. Check request validity, authorization, rate limits, and the HTTP status; this is not a transport failure."),
        500..=599 => (&RESPONSE_FAILED, "upstream_failed", "The upstream returned a server-error status. Check upstream health and retry policy; this is not a transport failure."),
        300..=399 => (&RESPONSE_RECEIVED, "http_redirect", "The upstream returned a redirect response. Check redirect policy if a final resource response was expected."),
        200..=299 => (&RESPONSE_RECEIVED, "http_success", "The upstream returned a successful HTTP status. The phase identifies whether only headers or the complete body have been received."),
        _ => (&RESPONSE_RECEIVED, "http_other_status", "The upstream returned an HTTP status outside the usual success/error classes. Check the status and response phase."),
    };
    emit_response_fields(
        log_trace, descriptor, backend, operation, status, phase, elapsed, byte_count, reason,
        detail,
    );
}

fn emit_response_fields(
    log_trace: &LogTrace,
    descriptor: &'static EventDescriptor,
    backend: &'static str,
    operation: &'static str,
    status: u16,
    phase: &'static str,
    elapsed: core::time::Duration,
    byte_count: Option<u64>,
    reason: &'static str,
    detail: &'static str,
) {
    let fields = [
        EventField::new("backend", FieldValue::Code(backend)),
        EventField::new("operation", FieldValue::Code(operation)),
        EventField::new("status", FieldValue::StatusCode(status)),
        EventField::new("phase", FieldValue::Code(phase)),
        EventField::new(
            "duration_ms",
            FieldValue::DurationMs(elapsed.as_millis().min(u128::from(u64::MAX)) as u64),
        ),
        EventField::new("reason", FieldValue::Code(reason)),
        EventField::new(
            "explanation",
            FieldValue::Explanation(
                Explanation::from_reviewed(detail).expect("reviewed HTTP outcome"),
            ),
        ),
        EventField::new("byte_count", FieldValue::Count(byte_count.unwrap_or(0))),
    ];
    let _ = log_trace.emit(&Event::new(
        descriptor,
        if byte_count.is_some() {
            &fields
        } else {
            &fields[..7]
        },
    ));
}

/// A streamed response reached end-of-stream.
pub static STREAM_COMPLETED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.request.stream.completed"),
    "Response stream consumed",
    "After observed end-of-stream, with consumed bytes and duration including consumer time.",
    RESPONSE_FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Completed);
/// A streamed response was dropped before observing end-of-stream.
pub static STREAM_CLOSED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.request.stream.closed"), "Response stream closed before completion",
    "Normal early closure or cancellation; does not claim a transport error or a complete response.", RESPONSE_FIELDS,
)
    .with_outcome(::product_os_log_trace::EventOutcome::Interrupted);

/// A response stream failed after yielding zero or more data bytes.
pub static STREAM_FAILED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.request.stream.failed"), "Response stream read failed",
    "After a body read error. The byte count covers data yielded before failure; remote completion is unconfirmed.", RESPONSE_FIELDS,
).with_outcome(::product_os_log_trace::EventOutcome::Failed);

/// Reports stream completion or early closure; HTTP status was reported at headers.
#[cfg(feature = "std_hyper")]
pub(crate) fn emit_stream_end(
    log_trace: &LogTrace,
    backend: &'static str,
    operation: &'static str,
    status: u16,
    elapsed: core::time::Duration,
    byte_count: u64,
    completed: bool,
) {
    let (descriptor, phase, reason, detail) = if completed {
        (&STREAM_COMPLETED, "body_complete", "stream_consumed", "The response stream reached end-of-stream. Duration includes time spent waiting for the consumer to read; HTTP status was reported when headers arrived.")
    } else {
        (&STREAM_CLOSED, "body_incomplete", "stream_closed_early", "The response stream was dropped before end-of-stream was observed. Check intentional early termination or cancellation; this does not establish a transport failure.")
    };
    emit_response_fields(
        log_trace,
        descriptor,
        backend,
        operation,
        status,
        phase,
        elapsed,
        Some(byte_count),
        reason,
        detail,
    );
}

#[cfg(feature = "std_hyper")]
pub(crate) fn emit_stream_failure(
    log_trace: &LogTrace,
    backend: &'static str,
    operation: &'static str,
    status: u16,
    elapsed: core::time::Duration,
    byte_count: u64,
    reason: &'static str,
) {
    let detail = match reason {
        "timeout" => "The response body read timed out. Earlier bytes may have been consumed; inspect upstream progress and timeout settings.",
        "body_incomplete" => "The response ended before the HTTP body was complete. Earlier bytes may have been consumed; check the upstream connection and response framing.",
        "connection_reset" | "network_unreachable" | "connection_permission_denied" | "broken_pipe" | "unexpected_eof" => reason_explanation(reason),
        _ => "The response body read failed. Earlier bytes may have been consumed; inspect transport diagnostics before retrying.",
    };
    emit_response_fields(
        log_trace,
        &STREAM_FAILED,
        backend,
        operation,
        status,
        "body_incomplete",
        elapsed,
        Some(byte_count),
        reason,
        detail,
    );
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
