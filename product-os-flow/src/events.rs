//! Stable operational event points for the Flow router and servers.
use product_os_log_trace::{
    Event, EventCode, EventDescriptor, EventField, Explanation, FieldDescriptor, FieldValue,
    LogTrace,
};

const REQUEST_FIELDS: &[FieldDescriptor] = &[
    FieldDescriptor::route_template(
        "route_template",
        "Pattern registered with the router when matched.",
    ),
    FieldDescriptor::code("method", "Allowlisted HTTP method category.").required(),
    FieldDescriptor::status_code("status", "Returned HTTP response status.").required(),
    FieldDescriptor::duration_ms(
        "duration_ms",
        "Time until response headers returned, not body delivery.",
    )
    .required(),
    FieldDescriptor::code("stage", "Observed request boundary.").required(),
    FieldDescriptor::code("reason", "HTTP response class.").required(),
    FieldDescriptor::code("outcome", "Observed response outcome.").required(),
    FieldDescriptor::explanation(
        "explanation",
        "What the returned response establishes and investigation guidance.",
    )
    .required(),
];
const REQUEST_INTERRUPTED_FIELDS: &[FieldDescriptor] = &[
    FieldDescriptor::route_template(
        "route_template",
        "Pattern registered with the router when matched.",
    ),
    FieldDescriptor::code("method", "Allowlisted HTTP method category.").required(),
    FieldDescriptor::duration_ms("duration_ms", "Elapsed time since service call.").required(),
    FieldDescriptor::code("stage", "Last observed service or future boundary.").required(),
    FieldDescriptor::code("reason", "Why request observation ended.").required(),
    FieldDescriptor::code("outcome", "Unconfirmed response outcome.").required(),
    FieldDescriptor::explanation("explanation", "Limits of cancellation or unwind knowledge.")
        .required(),
];
const SERVER_STARTED_FIELDS: &[FieldDescriptor] = &[
    FieldDescriptor::code("backend", "Selected server backend.").required(),
    FieldDescriptor::count("worker_count", "Requested worker count, not ready workers.").required(),
    FieldDescriptor::code("stage", "Observed startup boundary.").required(),
    FieldDescriptor::code("reason", "Startup request reason.").required(),
    FieldDescriptor::code("outcome", "Startup request outcome.").required(),
    FieldDescriptor::explanation("explanation", "Readiness limits of this observation.").required(),
];
const SERVER_FAILURE_FIELDS: &[FieldDescriptor] = &[
    FieldDescriptor::code("backend", "Server backend category.").required(),
    FieldDescriptor::code("stage", "Server lifecycle stage category.").required(),
    FieldDescriptor::code("reason", "Allowlisted internal failure category.").required(),
    FieldDescriptor::code("outcome", "Failed operation outcome.").required(),
    FieldDescriptor::explanation("explanation", "Reviewed failure explanation and guidance.")
        .required(),
];

/// A response returned, without proof of body delivery or business success.
pub const REQUEST_COMPLETED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.router.request.completed"),
    "Router response returned",
    "After a wrapped Flow service returns a response outside HTTP 4xx/5xx.",
    REQUEST_FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Completed);
/// A request returned a client-error response.
pub const REQUEST_REJECTED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.router.request.rejected"), "Router client-error response returned",
    "After a wrapped Flow service returns HTTP 4xx; exact application cause remains with its producer.", REQUEST_FIELDS)
    .with_outcome(::product_os_log_trace::EventOutcome::Rejected);
/// A request returned a server-error response.
pub const REQUEST_FAILED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.router.request.failed"),
    "Router server-error response returned",
    "After a wrapped Flow service returns HTTP 5xx; no raw request or error text is included.",
    REQUEST_FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Failed);
/// A response outside standard status classes was returned.
pub const REQUEST_UNEXPECTED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.router.request.unexpected"),
    "Router nonstandard response returned",
    "After a wrapped Flow service returns a nonstandard HTTP response class.",
    REQUEST_FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Failed);
/// A called request was dropped before a response was observed.
pub const REQUEST_INTERRUPTED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.router.request.interrupted"),
    "Router response outcome unconfirmed",
    "When a response future is dropped, including before first poll after Service::call.",
    REQUEST_INTERRUPTED_FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Interrupted);
/// A request call or polled response future unwound.
pub const REQUEST_PANICKED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.router.request.panicked"),
    "Router request unwound",
    "During request panic unwinding; aborts and process termination are not observed.",
    REQUEST_INTERRUPTED_FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Failed);
/// Legacy event code retained; emitted before backend run, not proof of readiness.
pub const SERVER_STARTED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.router.server.started"), "Router server startup requested",
    "Before backend run or worker spawn. This does not establish listener binding or ready workers.", SERVER_STARTED_FIELDS)
    .with_outcome(::product_os_log_trace::EventOutcome::Started);
/// A Flow server operation failed with a safe reason category.
pub const SERVER_OPERATION_FAILED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.router.server.operation.failed"),
    "Router server operation failed",
    "For accept, runtime bridge, or server startup failures.",
    SERVER_FAILURE_FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Failed);

fn explanation(text: &'static str) -> FieldValue<'static> {
    FieldValue::Explanation(Explanation::from_reviewed(text).expect("reviewed router explanation"))
}

/// Emits the response class; duration does not measure streaming body delivery.
pub fn emit_request_completed(
    trace: &LogTrace,
    method: &'static str,
    status: u16,
    duration_ms: u64,
) {
    emit_request_completed_with_route(trace, method, status, duration_ms, None);
}

pub(crate) fn emit_request_completed_with_route(
    trace: &LogTrace,
    method: &'static str,
    status: u16,
    duration_ms: u64,
    route: Option<&str>,
) {
    let (descriptor, reason, outcome, detail) = match status {
        100..=199 => (&REQUEST_COMPLETED, "http_informational", "response_returned", "An informational response returned. A final response or protocol upgrade completion is not established."),
        200..=299 => (&REQUEST_COMPLETED, "http_success", "response_returned", "A successful HTTP response returned. Body delivery and application-side durable effects are not established by this event."),
        300..=399 => (&REQUEST_COMPLETED, "http_redirection", "response_returned", "A redirect or conditional response returned. This does not establish that the client followed a redirect or received a response body."),
        400..=499 => (&REQUEST_REJECTED, "http_client_error", "rejected", "The service returned a client-error status. Inspect application validation, authorization, routing or rate-limit events for the actual cause; the status alone does not identify it."),
        500..=599 => (&REQUEST_FAILED, "http_server_error", "failed", "The service returned a server-error status. Inspect application and dependency events for the actual cause; response body delivery and recovery are unconfirmed."),
        _ => (&REQUEST_UNEXPECTED, "http_nonstandard_status", "response_returned", "A status outside the standard HTTP response classes returned. Check the handler or protocol adapter; no success is inferred."),
    };
    let mut fields = vec![
        EventField::new("method", FieldValue::Code(method)),
        EventField::new("status", FieldValue::StatusCode(status)),
        EventField::new("duration_ms", FieldValue::DurationMs(duration_ms)),
        EventField::new("stage", FieldValue::Code("response_returned")),
        EventField::new("reason", FieldValue::Code(reason)),
        EventField::new("outcome", FieldValue::Code(outcome)),
        EventField::new("explanation", explanation(detail)),
    ];
    if let Some(route) = route.and_then(product_os_log_trace::RouteTemplate::new) {
        fields.push(EventField::new(
            "route_template",
            FieldValue::RouteTemplate(route),
        ));
    }
    let _ = trace.emit(&Event::new(descriptor, &fields));
}

pub(crate) fn emit_request_interrupted(
    trace: &LogTrace,
    method: &'static str,
    stage: &'static str,
    duration_ms: u64,
    panicked: bool,
    route: Option<&str>,
) {
    let mut fields = vec![
        EventField::new("method", FieldValue::Code(method)),
        EventField::new("duration_ms", FieldValue::DurationMs(duration_ms)),
        EventField::new("stage", FieldValue::Code(stage)),
        EventField::new(
            "reason",
            FieldValue::Code(if panicked {
                "panic_unwind"
            } else {
                "future_dropped"
            }),
        ),
        EventField::new("outcome", FieldValue::Code("unconfirmed")),
        EventField::new(
            "explanation",
            explanation(if panicked {
                "The service call or response future unwound before returning a response. Application effects may be partial; inspect handler and dependency events before retrying. Panic payloads are excluded."
            } else {
                "The called request's future was dropped before a response was observed. Caller cancellation, timeout or task shutdown may cause this; client disconnect and rollback are not established. Application effects may be partial."
            }),
        ),
    ];
    if let Some(route) = route.and_then(product_os_log_trace::RouteTemplate::new) {
        fields.push(EventField::new(
            "route_template",
            FieldValue::RouteTemplate(route),
        ));
    }
    let descriptor = if panicked {
        &REQUEST_PANICKED
    } else {
        &REQUEST_INTERRUPTED
    };
    let _ = trace.emit(&Event::new(descriptor, &fields));
}

/// Emits the legacy startup code at the pre-run boundary, without claiming readiness.
pub fn emit_server_started(trace: &LogTrace, backend: &'static str, workers: usize) {
    let fields = [
        EventField::new("backend", FieldValue::Code(backend)),
        EventField::new("worker_count", FieldValue::Count(workers as u64)),
        EventField::new("stage", FieldValue::Code("before_backend_run")),
        EventField::new("reason", FieldValue::Code("startup_requested")),
        EventField::new("outcome", FieldValue::Code("requested")),
        EventField::new("explanation", explanation("Startup was requested with this backend and worker count. Listener binding, worker creation and readiness have not been established; inspect subsequent runtime events.")),
    ];
    let _ = trace.emit(&Event::new(&SERVER_STARTED, &fields));
}

/// Emits a server failure without exporting arbitrary error payloads.
pub fn emit_server_failed(
    trace: &LogTrace,
    backend: &'static str,
    stage: &'static str,
    reason: &'static str,
) {
    let detail = match reason {
        "address_in_use" => "The requested socket address is already in use. Check competing listeners and address reuse configuration.",
        "address_unavailable" => "The requested address is not available on this host. Check interface addresses and bind configuration.",
        "permission_denied" => "The operating system denied the operation. Check socket or process permissions without disabling security controls.",
        "io_timeout" => "The I/O operation timed out. Check resource pressure, connectivity and the recorded stage before retrying.",
        "connection_reset" => "The peer or network reset the connection. Inspect peer lifecycle and connection handling; the raw error is excluded.",
        "connection_aborted" => "The connection was aborted during the recorded operation. Check peer lifecycle and listener health.",
        "resource_exhausted" => "The operating system could not allocate memory or another required resource. Check process and system resource limits.",
        "invalid_input" => "The operating system rejected an operation parameter. Check runtime and socket configuration.",
        "io_failed" => "An I/O operation failed with an unclassified kind. Inspect backend health and the recorded stage; raw OS messages are excluded.",
        "unsupported_backend_feature" => "The selected backend feature is unavailable on this platform or kernel. Check supported runtime features and select a compatible backend.",
        "backend_setup_failed" => "Backend runtime setup failed. Check backend availability and runtime configuration; the backend only supplied opaque text, which is excluded.",
        "affinity_failed" => "CPU affinity setup failed. Check the permitted CPU set and platform support; opaque affinity text is excluded.",
        "buffer_registration_failed" => "Kernel buffer registration failed. Check supported backend features and memory limits; opaque backend text is excluded.",
        "unsupported_platform" => "The selected backend is unsupported on this platform. Use a supported backend; native io_uring and thread-per-core reuse-port implementations require Linux.",
        "cpu_core_detection_failed" => "No usable CPU core list was detected. Check platform support and available CPU affinity information before starting workers.",
        "worker_panicked" => "A worker thread unwound. Its effects and cleanup are unconfirmed; inspect preceding worker events. The panic payload is excluded.",
        _ => match stage {
            "listener_initialize" | "listener_convert" | "accept_loop" => "A listener operation failed. Check address availability, permissions and socket resource limits; this legacy category does not retain the underlying I/O kind.",
            "worker_spawn" | "runtime_initialize" => "Worker or runtime initialization failed. Check thread and process resource limits; this legacy category does not retain the underlying I/O kind.",
            "connection_bridge" => "The accepted connection could not be converted for the runtime. Check backend and stream compatibility; this category does not retain the underlying cause.",
            _ => "A server operation failed at the recorded stage. This legacy category does not retain its underlying cause; inspect adjacent backend events.",
        },
    };
    let fields = [
        EventField::new("backend", FieldValue::Code(backend)),
        EventField::new("stage", FieldValue::Code(stage)),
        EventField::new("reason", FieldValue::Code(reason)),
        EventField::new("outcome", FieldValue::Code("failed")),
        EventField::new("explanation", explanation(detail)),
    ];
    let _ = trace.emit(&Event::new(&SERVER_OPERATION_FAILED, &fields));
}

/// Complete producer manifest for consumer policy coverage.
pub const ALL: &[&EventDescriptor] = &[
    &REQUEST_COMPLETED,
    &REQUEST_REJECTED,
    &REQUEST_UNEXPECTED,
    &REQUEST_FAILED,
    &REQUEST_INTERRUPTED,
    &REQUEST_PANICKED,
    &SERVER_STARTED,
    &SERVER_OPERATION_FAILED,
    &CONNECTION_CLOSED,
    &CONNECTION_DEGRADED,
    &CONNECTION_FAILED,
    &CONNECTION_INTERRUPTED,
    &CONNECTION_PANICKED,
];

extern crate std as real_std;
/// Classifies actual I/O errors without formatting their potentially sensitive payloads.
pub fn emit_server_io_failed(
    trace: &LogTrace,
    backend: &'static str,
    stage: &'static str,
    error: &real_std::io::Error,
) {
    use real_std::io::ErrorKind;
    let reason = match error.kind() {
        ErrorKind::AddrInUse => "address_in_use",
        ErrorKind::AddrNotAvailable => "address_unavailable",
        ErrorKind::PermissionDenied => "permission_denied",
        ErrorKind::TimedOut => "io_timeout",
        ErrorKind::ConnectionReset => "connection_reset",
        ErrorKind::ConnectionAborted => "connection_aborted",
        ErrorKind::OutOfMemory => "resource_exhausted",
        ErrorKind::InvalidInput => "invalid_input",
        _ => "io_failed",
    };
    emit_server_failed(trace, backend, stage, reason);
}

#[cfg(any(
    any(feature = "tower-perf-native", feature = "perf-native"),
    any(feature = "tower-perf-portable", feature = "perf-portable")
))]
pub(crate) fn emit_runtime_failed(
    trace: &LogTrace,
    backend: &'static str,
    stage: &'static str,
    error: &product_os_io_uring::Error,
) {
    use product_os_io_uring::Error;
    let reason = match error {
        Error::Io(error) | Error::Listen(error) => {
            return emit_server_io_failed(trace, backend, stage, error)
        }
        Error::UnsupportedFeature { .. } => "unsupported_backend_feature",
        Error::BackendSetup(_) => "backend_setup_failed",
        Error::Affinity(_) => "affinity_failed",
        Error::WorkerPanic => "worker_panicked",
        Error::BufferRegister(_) => "buffer_registration_failed",
    };
    emit_server_failed(trace, backend, stage, reason);
}

const CONNECTION_FIELDS: &[FieldDescriptor] = &[
    FieldDescriptor::code("backend", "Serving backend category.").required(),
    FieldDescriptor::code("stage", "Observed connection driver boundary.").required(),
    FieldDescriptor::code("reason", "Reviewed connection outcome category.").required(),
    FieldDescriptor::code(
        "outcome",
        "Connection driver outcome, not application durability.",
    )
    .required(),
    FieldDescriptor::explanation(
        "explanation",
        "Meaning and investigation guidance for this outcome.",
    )
    .required(),
    FieldDescriptor::duration_ms("duration_ms", "Elapsed connection driver time.").required(),
    FieldDescriptor::code(
        "cause_reason",
        "Recognized underlying I/O cause, if present.",
    ),
    FieldDescriptor::explanation("cause_explanation", "Reviewed underlying I/O guidance."),
    FieldDescriptor::count(
        "cause_depth",
        "Number of error nodes inspected, including the root.",
    ),
    FieldDescriptor::boolean(
        "cause_truncated",
        "Whether further error sources were omitted by the depth bound.",
    ),
];

/// Hyper's driver returned successfully; upgraded streams can outlive it.
pub const CONNECTION_CLOSED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.router.connection.closed"), "Router connection driver returned",
    "After successful driver completion; does not establish durable effects or upgraded-stream completion.", CONNECTION_FIELDS)
    .with_outcome(::product_os_log_trace::EventOutcome::Completed);
/// An expected protocol or peer-side interruption prevented normal completion.
pub const CONNECTION_DEGRADED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.router.connection.degraded"), "Router connection serving ended early",
    "For recognized parsing, incomplete-message, timeout and peer I/O categories; exact peer intent is unknown.", CONNECTION_FIELDS)
    .with_outcome(::product_os_log_trace::EventOutcome::Degraded);
/// An application, runtime or unclassified I/O/protocol error stopped serving.
pub const CONNECTION_FAILED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.router.connection.failed"), "Router connection serving failed",
    "For unexpected connection-driver errors, with bounded typed source inspection and no raw error text.", CONNECTION_FIELDS)
    .with_outcome(::product_os_log_trace::EventOutcome::Failed);
/// A polled connection driver was dropped before returning.
pub const CONNECTION_INTERRUPTED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.router.connection.interrupted"),
    "Router connection outcome unconfirmed",
    "On driver-future drop; does not identify client disconnect, rollback or shutdown intent.",
    CONNECTION_FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Interrupted);
/// Connection serving unwound before returning a result.
pub const CONNECTION_PANICKED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.router.connection.panicked"), "Router connection serving unwound",
    "During panic unwinding; payloads are excluded and aborts/process termination are not observable.", CONNECTION_FIELDS)
    .with_outcome(::product_os_log_trace::EventOutcome::Failed);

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
