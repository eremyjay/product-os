//! Stable structured event descriptors emitted by Product OS Server.

use product_os_log_trace::FieldDescriptor;
use product_os_log_trace::{
    Event, EventCode, EventDescriptor, EventField, Explanation, FieldValue, Identifier, LogTrace,
};

static LIFECYCLE_FIELDS: &[FieldDescriptor] = &[
    FieldDescriptor::code("reason", "Producer-owned scenario reason.").required(),
    FieldDescriptor::explanation(
        "explanation",
        "Reviewed explanation of the observed boundary.",
    )
    .required(),
    FieldDescriptor::code("stage", "Observed lifecycle stage.").required(),
    FieldDescriptor::code(
        "outcome",
        "Outcome at this boundary, not end-to-end delivery.",
    )
    .required(),
];

static STREAM_FAILURE_FIELDS: &[FieldDescriptor] = &[
    FieldDescriptor::code("reason", "Reviewed stream failure category.").required(),
    FieldDescriptor::explanation("explanation", "Meaning of the observed failure.").required(),
    FieldDescriptor::code("stage", "Observed stream operation.").required(),
    FieldDescriptor::code("outcome", "Outcome at the transport boundary.").required(),
    FieldDescriptor::identifier(
        "connection_id",
        "Optional process-local connection identifier.",
    ),
];

static LISTENER_STARTED_FIELDS: &[FieldDescriptor] = &[
    FieldDescriptor::code("reason", "Producer-owned scenario reason.").required(),
    FieldDescriptor::explanation(
        "explanation",
        "Reviewed explanation of the observed boundary.",
    )
    .required(),
    FieldDescriptor::code("stage", "Observed lifecycle stage.").required(),
    FieldDescriptor::code(
        "outcome",
        "Outcome at this boundary, not end-to-end delivery.",
    )
    .required(),
    FieldDescriptor::code("transport", "Static listener transport category."),
    FieldDescriptor::count(
        "port",
        "Configured listener port; zero requests an ephemeral port. Address and interface are omitted.",
    ),
    FieldDescriptor::count(
        "bound_port",
        "Actual listener port after binding, when available.",
    ),
    FieldDescriptor::boolean(
        "with_connect_info",
        "Whether peer connection metadata is attached.",
    ),
];

static SERVER_FAILURE_FIELDS: &[FieldDescriptor] = &[
    FieldDescriptor::code("component", "Static subsystem category.").required(),
    FieldDescriptor::code("operation", "Static operation category.").required(),
    FieldDescriptor::code("reason", "Producer-owned scenario reason.").required(),
    FieldDescriptor::explanation(
        "explanation",
        "Reviewed cause, effect and investigation hints.",
    )
    .required(),
    FieldDescriptor::code("stage", "Observed operation stage.").required(),
    FieldDescriptor::code(
        "outcome",
        "Observed local outcome, not end-to-end readiness.",
    )
    .required(),
];
static SERVER_CONFIGURATION_WARNING_FIELDS: &[FieldDescriptor] = &[
    FieldDescriptor::code("configuration", "Static configuration category.").required(),
    FieldDescriptor::code("reason", "Producer-owned scenario reason.").required(),
    FieldDescriptor::explanation(
        "explanation",
        "Reviewed cause, effect and investigation hints.",
    )
    .required(),
    FieldDescriptor::code("stage", "Observed operation stage.").required(),
    FieldDescriptor::code(
        "outcome",
        "Observed local outcome, not end-to-end readiness.",
    )
    .required(),
];

static FEATURE_NOT_FOUND_FIELDS: &[FieldDescriptor] = &[
    FieldDescriptor::code("reason", "Producer-owned scenario reason.").required(),
    FieldDescriptor::explanation(
        "explanation",
        "Reviewed explanation of the observed boundary.",
    )
    .required(),
    FieldDescriptor::code("stage", "Observed lifecycle stage.").required(),
    FieldDescriptor::code(
        "outcome",
        "Outcome at this boundary, not end-to-end delivery.",
    )
    .required(),
    FieldDescriptor::status_code("status", "Prepared HTTP response status code."),
];

static CONNECTION_FAILURE_FIELDS: &[FieldDescriptor] = &[
    FieldDescriptor::identifier(
        "connection_id",
        "Optional process-local accepted connection identifier.",
    ),
    FieldDescriptor::code("transport", "Listener transport category.").required(),
    FieldDescriptor::code("stage", "Connection lifecycle stage.").required(),
    FieldDescriptor::code("reason", "Classified failure reason.").required(),
    FieldDescriptor::explanation("explanation", "Reviewed connection failure explanation.")
        .required(),
];

static COMMAND_FIELDS: &[FieldDescriptor] = &[
    FieldDescriptor::code("operation", "Command-control operation category.").required(),
    FieldDescriptor::status_code(
        "status",
        "Selected HTTP response status, not delivery confirmation.",
    )
    .required(),
    FieldDescriptor::code("reason", "Reviewed command outcome category.").required(),
    FieldDescriptor::explanation(
        "explanation",
        "Reviewed operation-specific outcome and investigation hints.",
    )
    .required(),
    FieldDescriptor::code("stage", "Observed command processing stage.").required(),
    FieldDescriptor::code(
        "outcome",
        "Observed command decision, not response delivery.",
    )
    .required(),
    FieldDescriptor::duration_ms(
        "deadline_ms",
        "Configured controller lock wait limit when acquisition times out.",
    ),
];

/// Server startup has begun.
pub static SERVER_STARTING: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.server.starting"),
    "Product OS Server is starting its configured listener.",
    "At the beginning of the server start operation.",
    LIFECYCLE_FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Started);

/// A consumer event hook has been injected into a server instance.
pub static LOG_TRACE_ATTACHED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.server.log_trace_attached"),
    "The consumer event hook was attached to a Product OS Server instance.",
    "When set_log_trace replaces the server's no-op hook.",
    LIFECYCLE_FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Succeeded);

/// HTTP listener setup is being started.
pub static HTTP_LISTENER_STARTING: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.server.http_listener_starting"),
    "The Product OS Server HTTP listener is starting.",
    "At the beginning of create_http_server.",
    LIFECYCLE_FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Started);

/// A network listener bound successfully.
pub static LISTENER_STARTED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.server.listener.started"),
    "A Product OS Server network listener bound successfully; serving readiness is not established.",
    "After the TCP or UDP listener successfully binds; only its port and transport are included.",
    LISTENER_STARTED_FIELDS,
)
    .with_outcome(::product_os_log_trace::EventOutcome::Started);

/// A server component operation failed.
pub static OPERATION_FAILED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.server.operation.failed"),
    "A Product OS Server component operation failed.",
    "When a component setup, lifecycle, or startup action cannot complete.",
    SERVER_FAILURE_FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Failed);

/// A server component operation completed successfully.
pub static OPERATION_COMPLETED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.server.operation.completed"),
    "A Product OS Server component operation completed successfully.",
    "When a component setup, lifecycle, or startup action completes.",
    SERVER_FAILURE_FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Completed);

/// A non-fatal server configuration condition needs operator attention.
pub static CONFIGURATION_WARNING: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.server.configuration.warning"),
    "A server configuration option is unsupported or ignored.",
    "When valid configuration cannot be applied exactly as requested, but startup can continue.",
    SERVER_CONFIGURATION_WARNING_FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Degraded);

/// A request reached Product OS feature dispatch.
pub static FEATURE_REQUESTED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.server.feature.requested"),
    "A request reached command-control feature dispatch.",
    "After required route parameters are present and before controller lookup; path and payload are excluded.",
    LIFECYCLE_FIELDS,
)
    .with_outcome(::product_os_log_trace::EventOutcome::Started);

/// A feature request referenced an unregistered feature.
pub static FEATURE_NOT_FOUND: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.server.feature.not_found"),
    "A feature request referenced an unregistered feature.",
    "After controller lookup does not find the requested feature; the requested path is excluded.",
    FEATURE_NOT_FOUND_FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Rejected);

/// A listener connection failed during a specific lifecycle stage.
pub static CONNECTION_FAILED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.server.connection.failed"),
    "A Product OS Server connection failed before or during request serving.",
    "When accepting, handshaking, preparing, or serving a connection fails; peer addresses and raw errors are excluded.",
    CONNECTION_FAILURE_FIELDS,
)
    .with_outcome(::product_os_log_trace::EventOutcome::Failed);

const TASK_LIFETIME_FIELDS: &[FieldDescriptor] = &[
    FieldDescriptor::identifier(
        "connection_id",
        "Optional process-local connection identifier.",
    ),
    FieldDescriptor::code("transport", "Listener transport category.").required(),
    FieldDescriptor::code("stage", "Observed task boundary.").required(),
    FieldDescriptor::code("reason", "Reviewed task outcome category.").required(),
    FieldDescriptor::code("outcome", "Outcome at the task boundary.").required(),
    FieldDescriptor::explanation("explanation", "Meaning and limits of the task observation.")
        .required(),
    FieldDescriptor::count(
        "active_count",
        "Connection tasks still owned by the listener at observation time.",
    )
    .required(),
    FieldDescriptor::duration_ms("duration_ms", "Elapsed task or listener lifetime.").required(),
];

/// The listener future ended before a graceful drain was observed.
pub static LISTENER_INTERRUPTED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.server.listener.interrupted"),
    "The listener future was dropped.",
    "When the listener stops being polled and is dropped. Connection tasks may continue.",
    TASK_LIFETIME_FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Interrupted);
/// The listener or connection task unwound.
pub static TASK_PANICKED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.server.task.panicked"),
    "A server task unwound.",
    "When a listener or connection task unwinds; panic details are excluded.",
    TASK_LIFETIME_FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Failed);
/// A connection task returned from its serving future.
pub static CONNECTION_TASK_RETURNED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.server.connection.task_returned"),
    "The connection task returned.",
    "After the serving future returns, including early error returns; peer receipt is unconfirmed.",
    TASK_LIFETIME_FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Completed);
/// A connection task was dropped before returning.
pub static CONNECTION_TASK_INTERRUPTED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.server.connection.task_interrupted"),
    "The connection task was dropped.",
    "When a connection task is dropped before the serving future returns.",
    TASK_LIFETIME_FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Interrupted);

const REQUEST_HANDLER_FIELDS: &[FieldDescriptor] = &[
    FieldDescriptor::code("protocol", "Negotiated HTTP version for the request."),
    FieldDescriptor::identifier(
        "connection_id",
        "Optional process-local accepted connection identifier.",
    ),
    FieldDescriptor::code("method", "Allowlisted HTTP method category.").required(),
    FieldDescriptor::status_code("status", "Status of the returned response, when available."),
    FieldDescriptor::code("stage", "Last observed service boundary.").required(),
    FieldDescriptor::code("reason", "Reviewed service outcome category.").required(),
    FieldDescriptor::code("outcome", "Observed service outcome.").required(),
    FieldDescriptor::explanation("explanation", "Meaning and limits of the service outcome.")
        .required(),
    FieldDescriptor::duration_ms(
        "duration_ms",
        "Elapsed service time through response headers.",
    )
    .required(),
];

/// The request service returned response headers.
pub static REQUEST_HANDLER_RETURNED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.server.request_handler.returned"),
    "The request service returned a response.",
    "After the service returns response headers, before response body delivery.",
    REQUEST_HANDLER_FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Completed);
/// The request service returned an HTTP client-error response.
pub static REQUEST_HANDLER_REJECTED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.server.request_handler.rejected"),
    "The request service returned a client-error response.",
    "After the service returns HTTP 4xx. The status alone does not establish the application cause.",
    REQUEST_HANDLER_FIELDS,
).with_outcome(::product_os_log_trace::EventOutcome::Rejected);
/// The request service returned an HTTP server-error response.
pub static REQUEST_HANDLER_RESPONSE_FAILED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.server.request_handler.response_failed"),
    "The request service returned a server-error response.",
    "After the service returns HTTP 5xx. The underlying application cause remains with the producer.",
    REQUEST_HANDLER_FIELDS,
).with_outcome(::product_os_log_trace::EventOutcome::Failed);
/// The request service returned an error.
pub static REQUEST_HANDLER_FAILED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.server.request_handler.failed"),
    "The request service returned an error.",
    "When the service returns an error before response headers.",
    REQUEST_HANDLER_FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Failed);
/// The request service future was dropped before returning.
pub static REQUEST_HANDLER_INTERRUPTED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.server.request_handler.interrupted"),
    "Request service observation ended early.",
    "When the service future is dropped before response headers are observed.",
    REQUEST_HANDLER_FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Interrupted);
/// The request service unwound.
pub static REQUEST_HANDLER_PANICKED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.server.request_handler.panicked"),
    "The request service unwound.",
    "When the service call or its future unwinds before returning response headers.",
    REQUEST_HANDLER_FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Failed);

const REQUEST_BODY_FIELDS: &[FieldDescriptor] = &[
    FieldDescriptor::code("protocol", "Negotiated HTTP version for the request."),
    FieldDescriptor::identifier(
        "connection_id",
        "Optional process-local accepted connection identifier.",
    ),
    FieldDescriptor::code("method", "Allowlisted HTTP method category.").required(),
    FieldDescriptor::code("stage", "Observed server boundary.").required(),
    FieldDescriptor::code("reason", "Reviewed body outcome category.").required(),
    FieldDescriptor::code("outcome", "Outcome at the request body boundary.").required(),
    FieldDescriptor::explanation("explanation", "Meaning and limits of body observation.")
        .required(),
    FieldDescriptor::count("byte_count", "Data bytes yielded to the request consumer.").required(),
    FieldDescriptor::count(
        "frame_count",
        "Data and trailer frames yielded to the request consumer.",
    )
    .required(),
    FieldDescriptor::duration_ms("duration_ms", "Elapsed body observation time.").required(),
];

/// Request consumption reached end-of-stream.
pub static REQUEST_BODY_COMPLETED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.server.request_body.completed"),
    "Request body reached end-of-stream.",
    "When the request consumer reaches end-of-stream or the body is empty.",
    REQUEST_BODY_FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Completed);
/// A request body frame returned an error or polling unwound.
pub static REQUEST_BODY_FAILED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.server.request_body.failed"),
    "Request body observation failed.",
    "When a request body frame fails or polling unwinds after any previously consumed frames.",
    REQUEST_BODY_FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Failed);
/// Request consumption ended before end-of-stream.
pub static REQUEST_BODY_INTERRUPTED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.server.request_body.interrupted"),
    "Request body was dropped before end-of-stream.",
    "When the request consumer drops the body before end-of-stream is observed.",
    REQUEST_BODY_FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Interrupted);

const RESPONSE_BODY_FIELDS: &[FieldDescriptor] = &[
    FieldDescriptor::code("protocol", "Negotiated HTTP version for the request."),
    FieldDescriptor::identifier(
        "connection_id",
        "Optional process-local accepted connection identifier.",
    ),
    FieldDescriptor::code("method", "Allowlisted HTTP method category.").required(),
    FieldDescriptor::status_code("status", "Response status selected by the handler.").required(),
    FieldDescriptor::code("stage", "Observed server boundary.").required(),
    FieldDescriptor::code("reason", "Reviewed body outcome category.").required(),
    FieldDescriptor::code("outcome", "Outcome at the server body boundary.").required(),
    FieldDescriptor::explanation("explanation", "Meaning and limits of body observation.")
        .required(),
    FieldDescriptor::count("byte_count", "Data bytes yielded to the HTTP server.").required(),
    FieldDescriptor::count(
        "frame_count",
        "Data and trailer frames yielded to the HTTP server.",
    )
    .required(),
    FieldDescriptor::duration_ms("duration_ms", "Elapsed body observation time.").required(),
];

const UPGRADE_FIELDS: &[FieldDescriptor] = &[
    FieldDescriptor::code("protocol", "Negotiated HTTP version for the request."),
    FieldDescriptor::identifier(
        "connection_id",
        "Optional process-local accepted connection identifier.",
    ),
    FieldDescriptor::code("transport", "Allowlisted server transport.").required(),
    FieldDescriptor::code("stage", "Observed upgrade or handler stage.").required(),
    FieldDescriptor::code("reason", "Reviewed upgrade outcome category.").required(),
    FieldDescriptor::code("outcome", "Observed outcome at this boundary.").required(),
    FieldDescriptor::explanation(
        "explanation",
        "Meaning and limits of the upgrade observation.",
    )
    .required(),
    FieldDescriptor::duration_ms("duration_ms", "Elapsed time since upgrade preparation.")
        .required(),
];

/// The native WebSocket handshake yielded a stream to the handler.
pub static UPGRADE_ESTABLISHED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.server.upgrade.established"),
    "A native WebSocket stream was established.",
    "After the upgrade future yields a stream, before invoking the handler.",
    UPGRADE_FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Succeeded);
/// The native WebSocket handler returned.
pub static UPGRADE_RETURNED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.server.upgrade.returned"),
    "The native WebSocket handler returned.",
    "After the handler returns, without confirmation of peer receipt or close handshake.",
    UPGRADE_FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Completed);
/// Native WebSocket preparation or handshake failed.
pub static UPGRADE_FAILED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.server.upgrade.failed"),
    "A native WebSocket upgrade failed.",
    "When preparation or the handshake future returns an error before stream handoff.",
    UPGRADE_FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Failed);
/// A native WebSocket upgrade task was dropped.
pub static UPGRADE_INTERRUPTED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.server.upgrade.interrupted"),
    "A native WebSocket upgrade task was interrupted.",
    "When the task is dropped before its handshake or handler returns.",
    UPGRADE_FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Interrupted);
/// A native WebSocket upgrade task unwound.
pub static UPGRADE_PANICKED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.server.upgrade.panicked"),
    "A native WebSocket upgrade task unwound.",
    "When preparation, handshake or handler unwinds. Panic details are excluded.",
    UPGRADE_FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Failed);

/// The server observed end-of-stream or a response without an expected body.
pub static RESPONSE_BODY_COMPLETED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.server.response_body.completed"),
    "Response body finished at the server boundary.",
    "After end-of-stream or when the method or status does not require a body; client receipt is unconfirmed.",
    RESPONSE_BODY_FIELDS,
).with_outcome(::product_os_log_trace::EventOutcome::Completed);

/// The response body returned an error or polling unwound.
pub static RESPONSE_BODY_FAILED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.server.response_body.failed"),
    "Response body observation failed.",
    "After a body frame fails or polling unwinds. Earlier frames may have been handed to the server; network delivery is unconfirmed.",
    RESPONSE_BODY_FIELDS,
).with_outcome(::product_os_log_trace::EventOutcome::Failed);

/// The response body was dropped before end-of-stream was observed.
pub static RESPONSE_BODY_INTERRUPTED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.server.response_body.interrupted"),
    "Response body observation ended early.",
    "When the body is dropped before end-of-stream; cancellation or an unused body may explain this outcome.",
    RESPONSE_BODY_FIELDS,
).with_outcome(::product_os_log_trace::EventOutcome::Interrupted);

/// Emits a failure with reviewed scenario detail. Underlying erased errors are
/// not reconstructed from raw strings; inspect lower-level events for more detail.
pub fn emit_operation_failed(
    log_trace: &LogTrace,
    component: &'static str,
    operation: &'static str,
    reason: &'static str,
) {
    let (outcome, explanation) = match (operation, reason) {
        ("listener_drain", "deadline_exceeded") => (
            "connection_tasks_aborted",
            "The listener drain deadline elapsed. Remaining tracked connection tasks were aborted and joined. Upgraded application tasks and peer receipt are unconfirmed.",
        ),
        ("listener_drain", "task_join_failed") => (
            "task_join_failed",
            "A tracked connection task failed to join during listener drain. Inspect the task outcome events; upgraded application tasks and peer receipt are unconfirmed.",
        ),
        ("executor_context", "context_acquisition_failed") => (
            "context_unavailable",
            "Default executor context acquisition returned an error. Check runtime initialization and the selected executor; the constructor will retain its existing failure behavior. No task readiness is established.",
        ),
        ("executor_context", "context_unwound") => (
            "context_unconfirmed",
            "Default executor context acquisition unwound before returning. A Tokio constructor outside an entered runtime can trigger this; inspect runtime entry and executor setup. The panic continues unchanged and its payload is excluded.",
        ),
        ("parse_security", "invalid_json") => (
            "configuration_ignored",
            "Security configuration could not deserialize into the expected schema. The constructor continues without applying security middleware from that configuration; check field names and value types.",
        ),
        ("parse_command_control", "invalid_json") => (
            "configuration_unavailable",
            "Command-control configuration could not deserialize into the expected schema. This parse returns no configuration; controller setup or a later start operation may be skipped or fail. Check field names and value types.",
        ),
        ("parse_store", "invalid_json") => (
            "configuration_unavailable",
            "Store configuration could not deserialize into the expected schema. The constructor has no parsed store configuration for controller setup; check backend definitions, field names and value types.",
        ),
        ("key_value_create", "configuration_error") => (
            "setup_failed",
            "Key-value store construction failed and the dependent controller setup branch is skipped. Check backend configuration and enabled features; the underlying error was not retained at this boundary.",
        ),
        ("relational_create", "configuration_error") => (
            "setup_failed",
            "Relational store construction failed and the dependent controller setup branch is skipped. Check backend configuration and enabled features; earlier key-value setup may already have occurred.",
        ),
        ("key_value_connect", "backend_error") => (
            "connection_unconfirmed",
            "Key-value connect returned an error. Check backend availability, credentials and configuration using lower-level store events; this event does not classify the underlying error, prove rollback or stop all subsequent constructor work.",
        ),
        ("relational_connect", "backend_error") => (
            "connection_unconfirmed",
            "Relational connect returned an error. Check backend availability, credentials and configuration using lower-level store events; this event does not establish rollback or imply that all subsequent controller construction stopped.",
        ),
        ("shutdown_signal_wait", "runtime_error") => (
            "signal_unobserved",
            "Waiting for the shutdown signal returned an error. Inspect runtime signal registration and operating-system support; no shutdown signal or completed resource drain is established by this event.",
        ),
        (_, "task_spawn_error") => (
            "spawn_unconfirmed",
            "The executor rejected the reported task-spawn operation. Check executor availability and runtime configuration; the task is not confirmed running and earlier listeners or initialization effects may remain.",
        ),
        (_, "listener_error") => (
            "listener_failed",
            "The listener future returned an error. Inspect preceding connection and setup events for the bind, TLS or serving cause; this boundary erases that error and does not prove rollback of other listeners.",
        ),
        (_, "not_available") => (
            "unavailable",
            "The reported execution context was unavailable. Inspect runtime setup and the caller's fallback behavior; this event does not establish recovery.",
        ),
        _ => (
            "failed",
            "The reported component operation failed. Its underlying cause is not classified at this boundary; inspect operation-specific events and configuration. Earlier effects may remain.",
        ),
    };
    emit_lifecycle(
        log_trace,
        &OPERATION_FAILED,
        reason,
        explanation,
        operation,
        outcome,
        &[
            EventField::new("component", FieldValue::Code(component)),
            EventField::new("operation", FieldValue::Code(operation)),
        ],
    );
}

/// An HTTP/3 stream failed at the transport adapter boundary.
pub static HTTP3_STREAM_FAILED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.server.http3.stream_failed"),
    "An HTTP/3 stream failed at the transport boundary.",
    "The HTTP/3 adapter could not complete a stream operation. Client receipt and application effects remain unconfirmed.",
    STREAM_FAILURE_FIELDS,
).with_outcome(::product_os_log_trace::EventOutcome::Failed);

/// Reports a setup failure using the store's reviewed cause classification.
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

/// Reports failure to register or wait for the controller shutdown signal.
#[cfg(all(feature = "controller", feature = "executor_tokio"))]
pub(crate) fn emit_shutdown_signal_failed(log_trace: &LogTrace, error: &std::io::Error) {
    use std::io::ErrorKind;
    let (reason, detail) = match error.kind() {
        ErrorKind::PermissionDenied => (
            "permission_denied",
            "The operating system denied shutdown-signal registration or waiting. No signal was observed; inspect host permissions and runtime setup.",
        ),
        ErrorKind::Unsupported => (
            "unsupported",
            "Shutdown-signal handling is unsupported in this environment. No signal was observed; inspect platform and runtime support.",
        ),
        ErrorKind::Interrupted => (
            "interrupted",
            "The shutdown-signal wait was interrupted by an operating-system error. A shutdown signal and resource drain remain unconfirmed.",
        ),
        _ => (
            "runtime_error",
            "Waiting for the shutdown signal returned an error. Inspect runtime signal registration and operating-system support; no signal or completed resource drain is established.",
        ),
    };
    emit_lifecycle(
        log_trace,
        &OPERATION_FAILED,
        reason,
        detail,
        "shutdown_signal_wait",
        "signal_unobserved",
        &[
            EventField::new("component", FieldValue::Code("server")),
            EventField::new("operation", FieldValue::Code("shutdown_signal_wait")),
        ],
    );
}

/// Emits a completion at its actual local boundary.
pub fn emit_operation_completed(
    log_trace: &LogTrace,
    component: &'static str,
    operation: &'static str,
) {
    let (reason, outcome, explanation) = match operation {
        "listener_accept_loop" => (
            "accept_loop_entered",
            "accept_loop_entered",
            "The bound listener entered its accept loop and is about to wait for a connection. TLS negotiation, request handling and application dependencies remain unverified.",
        ),
        "listener_drain" => (
            "tasks_joined",
            "drained",
            "The listener stopped accepting and all tracked connection tasks were joined. Upgraded application tasks and peer receipt are unconfirmed.",
        ),
        "executor_context" => (
            "context_acquired",
            "acquired",
            "Default executor context acquisition returned successfully. This confirms only the context lookup or creation, not that listener or controller tasks have started.",
        ),
        "feature_added" | "mutable_feature_added" => (
            "registration_returned",
            "registered",
            "The controller's feature registration call returned after updating local registry/router state. Request execution, durable registration and remote propagation are not established here.",
        ),
        "service_added" | "mutable_service_added" => (
            "registration_returned",
            "registered",
            "The controller's service registration call returned after local setup. Service readiness, durable registration and remote propagation are not established here.",
        ),
        "csrf_middleware_enabled" => (
            "middleware_added",
            "configured",
            "The CSRF middleware layer was added to the router because configuration enabled it. This is configuration evidence, not proof that a particular request passed validation.",
        ),
        "controller_initialized" => (
            "controller_constructed",
            "initialized",
            "The controller was constructed and its local router extension was installed where supported. Its background loop and dependencies are not proven healthy or running by this event.",
        ),
        "shutdown_signal_received" => (
            "signal_received",
            "signal_received",
            "The shutdown-signal wait completed successfully. Listener draining, controller termination and durable flush completion are not established by receipt of the signal.",
        ),
        "key_value_connect" => (
            "connect_returned",
            "connected",
            "Key-value connect returned success for the configured backend. Backend-specific events determine retention and durability; a sink or in-memory backend does not establish durable external storage.",
        ),
        "relational_connect" => (
            "connect_returned",
            "connected",
            "Relational connect returned success for the configured backend. This does not establish all migrations, query health, future availability or durable writes; inspect backend-specific events.",
        ),
        _ => (
            "operation_returned",
            "completed",
            "The reported component operation returned success. Operation-specific readiness, durability and remote effects are not established by this event.",
        ),
    };
    emit_lifecycle(
        log_trace,
        &OPERATION_COMPLETED,
        reason,
        explanation,
        operation,
        outcome,
        &[
            EventField::new("component", FieldValue::Code(component)),
            EventField::new("operation", FieldValue::Code(operation)),
        ],
    );
}

/// Emits the effect of a configuration option that cannot be honored.
pub fn emit_configuration_warning(
    log_trace: &LogTrace,
    configuration: &'static str,
    reason: &'static str,
) {
    let (outcome, explanation) = match reason {
        "deflate_unsupported" => (
            "option_ignored",
            "Deflate compression was requested but this Flow compression path does not support it. That option is ignored while other configured compression behavior can continue; select a supported encoding if required.",
        ),
        "tls_feature_disabled" => (
            "listener_skipped",
            "HTTPS listener setup was requested in a build without the TLS feature. This branch does not start the requested listener even though its method can return success; enable the required feature and verify a later bind event.",
        ),
        "tokio_executor_disabled" => (
            "listener_skipped",
            "HTTP listener setup was requested in a build without the Tokio executor feature. This branch skips the requested listener and returns success; use a supported executor build and verify listener binding.",
        ),
        _ => (
            "configuration_degraded",
            "The reported configuration option could not be honored. Inspect the configured feature and subsequent setup events; this warning does not establish readiness.",
        ),
    };
    emit_lifecycle(
        log_trace,
        &CONFIGURATION_WARNING,
        reason,
        explanation,
        "configuration",
        outcome,
        &[EventField::new(
            "configuration",
            FieldValue::Code(configuration),
        )],
    );
}

/// An omitted executor selects the default-context path; it is not a failure.
pub static DEFAULT_EXECUTOR_REQUESTED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.server.executor.default_requested"),
    "Default executor context acquisition was requested.",
    "Before context_sync when the constructor receives no explicit executor; acquisition may still fail.",
    LIFECYCLE_FIELDS,
)
    .with_outcome(::product_os_log_trace::EventOutcome::Started);
/// Records default-context selection before attempting runtime acquisition.
pub fn emit_default_executor_requested(log_trace: &LogTrace) {
    emit_lifecycle(
        log_trace,
        &DEFAULT_EXECUTOR_REQUESTED,
        "executor_not_supplied",
        "No explicit executor was supplied, so the constructor will request the default runtime context. This is an expected selection; successful acquisition and task readiness have not yet been observed.",
        "executor_context",
        "fallback_requested",
        &[],
    );
}

fn emit_lifecycle(
    log_trace: &LogTrace,
    descriptor: &'static EventDescriptor,
    reason: &'static str,
    explanation: &'static str,
    stage: &'static str,
    outcome: &'static str,
    extra: &[EventField<'_>],
) {
    let mut fields = extra.to_vec();
    fields.extend([
        EventField::new("reason", FieldValue::Code(reason)),
        EventField::new(
            "explanation",
            FieldValue::Explanation(
                Explanation::from_reviewed(explanation).expect("reviewed server explanation"),
            ),
        ),
        EventField::new("stage", FieldValue::Code(stage)),
        EventField::new("outcome", FieldValue::Code(outcome)),
    ]);
    crate::unwind_observation::emit(log_trace, &Event::new(descriptor, &fields));
}

#[cfg(feature = "http3")]
pub(crate) fn emit_http3_stream_failed(
    trace: &LogTrace,
    connection: Option<Identifier>,
    stage: &'static str,
) {
    let mut fields = alloc::vec![];
    if let Some(id) = connection {
        fields.push(EventField::new("connection_id", FieldValue::Identifier(id)));
    }
    emit_lifecycle(
        trace,
        &HTTP3_STREAM_FAILED,
        "stream_operation_failed",
        "The HTTP/3 adapter could not complete the reported stream operation. Response delivery and application effects remain unconfirmed.",
        stage,
        "failed",
        &fields,
    );
}

/// Startup was requested; listener readiness has not been observed.
pub fn emit_server_starting(log_trace: &LogTrace) {
    emit_lifecycle(
        log_trace,
        &SERVER_STARTING,
        "startup_requested",
        "Server startup was requested. Configuration, listener binding and serving may still fail; this event does not establish readiness.",
        "startup",
        "requested",
        &[],
    );
}

/// The supplied hook has been assigned; downstream sink delivery is not verified.
pub fn emit_log_trace_attached(log_trace: &LogTrace) {
    emit_lifecycle(
        log_trace,
        &LOG_TRACE_ATTACHED,
        "hook_assigned",
        "The supplied event hook was assigned to this server. Filtering, sink configuration and delivery remain consumer-owned; attachment does not prove persistence.",
        "hook_configuration",
        "assigned",
        &[],
    );
}

/// HTTP setup began before configuration and listener binding.
pub fn emit_http_listener_starting(log_trace: &LogTrace) {
    emit_lifecycle(
        log_trace,
        &HTTP_LISTENER_STARTING,
        "listener_setup_requested",
        "HTTP listener setup began before router preparation and binding. Check subsequent bind or setup failures if no listener-bound event follows.",
        "listener_setup",
        "requested",
        &[],
    );
}

/// Emits a feature-dispatch request point without route parameters or payloads.
pub fn emit_feature_requested(log_trace: &LogTrace) {
    emit_lifecycle(
        log_trace,
        &FEATURE_REQUESTED,
        "dispatch_entered",
        "Required route parameters were available and feature dispatch was entered. Controller lookup and handler execution have not yet completed.",
        "feature_lookup",
        "entered",
        &[],
    );
}

/// Emits an unknown-feature result without the requested path.
pub fn emit_feature_not_found(log_trace: &LogTrace) {
    emit_lifecycle(
        log_trace,
        &FEATURE_NOT_FOUND,
        "feature_unregistered",
        "Controller lookup found no registered feature. Check feature registration and route configuration; a 404 response is prepared, but client delivery is not observed here.",
        "feature_lookup",
        "not_found",
        &[EventField::new("status", FieldValue::StatusCode(404))],
    );
}

/// Emits a safe server connection failure event without socket/error details.
pub fn emit_connection_failed(
    log_trace: &LogTrace,
    transport: &'static str,
    stage: &'static str,
    reason: &'static str,
) {
    emit_connection_failed_for_connection(log_trace, None, transport, stage, reason);
}

/// Reports an accepted connection failure with its optional process-local ID.
pub fn emit_connection_failed_for_connection(
    log_trace: &LogTrace,
    connection_id: Option<Identifier>,
    transport: &'static str,
    stage: &'static str,
    reason: &'static str,
) {
    let explanation = match reason {
        "configuration_error" => {
            "TLS configuration could not be constructed; check certificate and restricted provider configuration."
        }
        "protocol_error" => "The connection protocol failed while serving a request.",
        "service_error" => "The router service could not be prepared for this connection.",
        "runtime_unavailable" => "The configured executor could not run the connection task.",
        "io_error" if stage == "bind" => {
            "The listener could not bind; check port availability and listener permissions."
        }
        "io_error" if stage == "accept" => {
            "The listener could not accept a connection; inspect operating-system resource availability."
        }
        _ => {
            "The connection could not complete the reported lifecycle stage; inspect its reason and transport."
        }
    };
    emit_connection_failed_explained_for_connection(
        log_trace,
        connection_id,
        transport,
        stage,
        reason,
        Explanation::from_reviewed(explanation).expect("static connection explanation is valid"),
    );
}

/// Emits a connection failure with a producer-reviewed explanation of its cause.
/// Do not pass raw upstream errors or peer addresses in the explanation.
pub fn emit_connection_failed_explained(
    log_trace: &LogTrace,
    transport: &'static str,
    stage: &'static str,
    reason: &'static str,
    explanation: Explanation<'_>,
) {
    emit_connection_failed_explained_for_connection(
        log_trace,
        None,
        transport,
        stage,
        reason,
        explanation,
    );
}

/// Classifies a TLS handshake failure by its stable I/O kind without exposing
/// the peer, certificate, or raw operating-system error text.
#[cfg(feature = "executor_tokio")]
pub fn emit_tls_handshake_failed(
    log_trace: &LogTrace,
    connection_id: Option<Identifier>,
    transport: &'static str,
    error: &std::io::Error,
) {
    use std::io::ErrorKind;
    let (reason, detail) = match error.kind() {
        ErrorKind::UnexpectedEof | ErrorKind::ConnectionAborted | ErrorKind::ConnectionReset => (
            "peer_disconnected",
            "The peer disconnected before TLS negotiation completed. Request handling did not begin.",
        ),
        ErrorKind::TimedOut => (
            "timed_out",
            "The TLS handshake exceeded the transport timeout. Check peer responsiveness and configured timeouts.",
        ),
        ErrorKind::InvalidData => (
            "invalid_tls_data",
            "TLS negotiation rejected invalid protocol or peer-authentication data. Verification bypasses are not applied.",
        ),
        ErrorKind::Interrupted => (
            "interrupted",
            "The TLS handshake was interrupted before negotiation completed.",
        ),
        _ => (
            "tls_handshake_error",
            "TLS negotiation failed before request handling. Inspect the configured protocol and peer diagnostics.",
        ),
    };
    emit_connection_failed_explained_for_connection(
        log_trace,
        connection_id,
        transport,
        "tls_handshake",
        reason,
        Explanation::from_reviewed(detail).expect("static TLS explanation is valid"),
    );
}

fn emit_connection_failed_explained_for_connection(
    log_trace: &LogTrace,
    connection_id: Option<Identifier>,
    transport: &'static str,
    stage: &'static str,
    reason: &'static str,
    explanation: Explanation<'_>,
) {
    let fields = [
        EventField::new("transport", FieldValue::Code(transport)),
        EventField::new("stage", FieldValue::Code(stage)),
        EventField::new("reason", FieldValue::Code(reason)),
        EventField::new("explanation", FieldValue::Explanation(explanation)),
        EventField::new(
            "connection_id",
            FieldValue::Identifier(connection_id.unwrap_or(Identifier([0; 16]))),
        ),
    ];
    let fields = &fields[..if connection_id.is_some() { 5 } else { 4 }];
    crate::unwind_observation::emit(log_trace, &Event::new(&CONNECTION_FAILED, fields));
}

/// Reports a serving failure using bounded typed causes, excluding raw errors.
#[cfg(feature = "executor_tokio")]
pub(crate) fn emit_connection_serve_failed(
    log_trace: &LogTrace,
    connection_id: Option<Identifier>,
    transport: &'static str,
    error: &(dyn std::error::Error + 'static),
) {
    let (reason, detail) = connection_serve_failure_detail(error);
    emit_connection_failed_explained_for_connection(
        log_trace,
        connection_id,
        transport,
        "serve",
        reason,
        Explanation::from_reviewed(detail).expect("static serving explanation is valid"),
    );
}

#[cfg(feature = "executor_tokio")]
fn connection_serve_failure_detail(
    error: &(dyn std::error::Error + 'static),
) -> (&'static str, &'static str) {
    let mut current = Some(error);
    let mut protocol_detail = None;
    for _ in 0..8 {
        let Some(cause) = current else { break };
        if let Some(error) = cause.downcast_ref::<std::io::Error>() {
            use std::io::ErrorKind;
            return match error.kind() {
                ErrorKind::ConnectionReset | ErrorKind::ConnectionAborted | ErrorKind::BrokenPipe => (
                    "peer_disconnected",
                    "The connection was reset, aborted or closed while serving. Earlier application effects and response delivery are unconfirmed.",
                ),
                ErrorKind::UnexpectedEof => (
                    "unexpected_eof",
                    "The transport ended before expected data was received. Earlier application effects may be partial.",
                ),
                ErrorKind::TimedOut => (
                    "timed_out",
                    "A transport operation timed out while serving the connection. Inspect timeout configuration and peer responsiveness.",
                ),
                ErrorKind::Interrupted => (
                    "interrupted",
                    "A transport operation was interrupted while serving. Response delivery and application effects are unconfirmed.",
                ),
                ErrorKind::PermissionDenied => (
                    "permission_denied",
                    "The operating system denied a transport operation while serving. Check host permissions and policy.",
                ),
                _ => (
                    "io_error",
                    "A transport I/O operation failed while serving. Inspect host transport diagnostics; raw error text is excluded.",
                ),
            };
        }
        if let Some(error) = cause.downcast_ref::<hyper::Error>() {
            protocol_detail = Some(if error.is_timeout() {
                ("timed_out", "The HTTP connection timed out while serving. Check header or transport timeout settings.")
            } else if error.is_parse() {
                ("invalid_http", "The HTTP parser rejected a message. Check protocol compatibility and request limits.")
            } else if error.is_incomplete_message() {
                ("incomplete_message", "The connection closed before an HTTP message completed. Response delivery is unconfirmed.")
            } else if error.is_canceled() || error.is_closed() {
                ("channel_closed", "An HTTP connection channel was cancelled or closed. Application effects and delivery are unconfirmed.")
            } else if error.is_user() {
                ("service_error", "The HTTP service or body returned an error. Inspect preceding service and body events for the cause.")
            } else if error.is_shutdown() {
                ("shutdown_error", "The transport failed during shutdown. Peer receipt and resource drain are unconfirmed.")
            } else {
                ("protocol_error", "The HTTP connection failed while serving. Inspect preceding transport events for additional cause information.")
            });
        }
        current = cause.source();
    }
    protocol_detail.unwrap_or((
        "connection_error",
        "The connection failed while serving without an identified HTTP or I/O cause. Response delivery and application effects are unconfirmed.",
    ))
}

/// Reports a listener I/O failure using its actual error kind, without raw text.
#[cfg(feature = "executor_tokio")]
pub fn emit_connection_io_failed(
    log_trace: &LogTrace,
    transport: &'static str,
    stage: &'static str,
    error: &std::io::Error,
) {
    use std::io::ErrorKind;
    let (reason, explanation) = match error.kind() {
        ErrorKind::AddrInUse => (
            "address_in_use",
            "The requested listener address is already in use; check for another listener on the configured port.",
        ),
        ErrorKind::AddrNotAvailable => (
            "address_unavailable",
            "The requested address is unavailable on this host; check the configured interface.",
        ),
        ErrorKind::PermissionDenied => (
            "permission_denied",
            "The operating system denied this socket operation; check listener permissions and policy.",
        ),
        ErrorKind::ConnectionRefused => (
            "connection_refused",
            "The remote endpoint refused the connection.",
        ),
        ErrorKind::ConnectionReset => (
            "connection_reset",
            "The peer reset the connection before the operation completed.",
        ),
        ErrorKind::ConnectionAborted => (
            "connection_aborted",
            "The connection was aborted before the operation completed.",
        ),
        ErrorKind::TimedOut => ("timed_out", "The socket operation exceeded its timeout."),
        ErrorKind::WouldBlock => (
            "would_block",
            "The socket is not ready for this operation yet.",
        ),
        ErrorKind::Interrupted => (
            "interrupted",
            "The socket operation was interrupted before completing.",
        ),
        ErrorKind::UnexpectedEof => (
            "unexpected_eof",
            "The transport ended before the expected data was received.",
        ),
        ErrorKind::InvalidInput => (
            "invalid_input",
            "The socket operation received an invalid configuration or argument.",
        ),
        _ => (
            "io_error",
            "The operating system could not complete the socket operation at the reported stage.",
        ),
    };
    emit_connection_failed_explained(
        log_trace,
        transport,
        stage,
        reason,
        Explanation::from_reviewed(explanation).expect("static I/O explanation is valid"),
    );
}

/// Emits a listener-start event without publishing the bind address.
pub fn emit_listener_started(
    log_trace: &LogTrace,
    transport: &'static str,
    port: u16,
    with_connect_info: bool,
) {
    emit_listener_bound(log_trace, transport, port, None, with_connect_info);
}

fn emit_listener_bound(
    log_trace: &LogTrace,
    transport: &'static str,
    port: u16,
    bound_port: Option<u16>,
    with_connect_info: bool,
) {
    let mut fields = alloc::vec![
        EventField::new("transport", FieldValue::Code(transport)),
        EventField::new("port", FieldValue::Count(u64::from(port))),
        EventField::new("with_connect_info", FieldValue::Bool(with_connect_info)),
    ];
    if let Some(port) = bound_port {
        fields.push(EventField::new(
            "bound_port",
            FieldValue::Count(u64::from(port)),
        ));
    }
    emit_lifecycle(
        log_trace,
        &LISTENER_STARTED,
        "listener_bound",
        "TCP listener binding succeeded. Port is the configured value and bound_port is the actual port when available. Accepting tasks, TLS handshakes and request handling are unconfirmed.",
        "bind",
        "bound",
        &fields,
    );
}

#[cfg(feature = "http3")]
pub(crate) fn emit_http3_bound(trace: &LogTrace, port: u16) {
    emit_lifecycle(
        trace,
        &LISTENER_STARTED,
        "listener_bound",
        "The HTTP/3 UDP endpoint bound successfully. External reachability and client negotiation remain unconfirmed.",
        "bind",
        "bound",
        &[
            EventField::new("transport", FieldValue::Code("http3")),
            EventField::new("port", FieldValue::Count(u64::from(port))),
            EventField::new("bound_port", FieldValue::Count(u64::from(port))),
        ],
    );
}

#[cfg(all(
    feature = "executor_tokio",
    any(feature = "framework_axum", feature = "framework_flow")
))]
pub(crate) fn emit_bound_listener(
    log_trace: &LogTrace,
    transport: &'static str,
    port: u16,
    with_connect_info: bool,
    listener: &tokio::net::TcpListener,
) {
    let bound_port = match listener.local_addr() {
        Ok(address) => Some(address.port()),
        Err(error) => {
            emit_connection_io_failed(log_trace, transport, "local_address", &error);
            None
        }
    };
    emit_listener_bound(log_trace, transport, port, bound_port, with_connect_info);
}

/// A command-control endpoint completed successfully.
pub static COMMAND_COMPLETED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.server.command.completed"),
    "A command-control endpoint completed successfully.",
    "When a command-control endpoint selects a successful response, before response construction and delivery; payloads and credentials are excluded.",
    COMMAND_FIELDS,
)
    .with_outcome(::product_os_log_trace::EventOutcome::Completed);

/// A command-control endpoint rejected a request.
pub static COMMAND_REJECTED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.server.command.rejected"),
    "A command-control endpoint rejected a request.",
    "When a command-control endpoint selects a client rejection, before response construction and delivery; request payloads and credentials are excluded.",
    COMMAND_FIELDS,
)
    .with_outcome(::product_os_log_trace::EventOutcome::Rejected);

/// A command-control endpoint encountered a temporary or internal failure.
pub static COMMAND_FAILED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.server.command.failed"),
    "A command-control endpoint encountered a failure.",
    "When a command-control endpoint selects a temporary or internal failure, before response construction and delivery; request payloads and credentials are excluded.",
    COMMAND_FIELDS,
)
    .with_outcome(::product_os_log_trace::EventOutcome::Failed);

/// Complete producer descriptor manifest for consumer policy coverage.
pub const ALL: &[&EventDescriptor] = &[
    &SERVER_STARTING,
    &DEFAULT_EXECUTOR_REQUESTED,
    &LOG_TRACE_ATTACHED,
    &HTTP_LISTENER_STARTING,
    &LISTENER_STARTED,
    &OPERATION_FAILED,
    &OPERATION_COMPLETED,
    &CONFIGURATION_WARNING,
    &FEATURE_REQUESTED,
    &FEATURE_NOT_FOUND,
    &CONNECTION_FAILED,
    &HTTP3_STREAM_FAILED,
    &LISTENER_INTERRUPTED,
    &TASK_PANICKED,
    &CONNECTION_TASK_RETURNED,
    &CONNECTION_TASK_INTERRUPTED,
    &REQUEST_HANDLER_RETURNED,
    &REQUEST_HANDLER_REJECTED,
    &REQUEST_HANDLER_RESPONSE_FAILED,
    &REQUEST_HANDLER_FAILED,
    &REQUEST_HANDLER_INTERRUPTED,
    &REQUEST_HANDLER_PANICKED,
    &REQUEST_BODY_COMPLETED,
    &REQUEST_BODY_FAILED,
    &REQUEST_BODY_INTERRUPTED,
    &RESPONSE_BODY_COMPLETED,
    &RESPONSE_BODY_FAILED,
    &RESPONSE_BODY_INTERRUPTED,
    &UPGRADE_ESTABLISHED,
    &UPGRADE_RETURNED,
    &UPGRADE_FAILED,
    &UPGRADE_INTERRUPTED,
    &UPGRADE_PANICKED,
    &COMMAND_COMPLETED,
    &COMMAND_REJECTED,
    &COMMAND_FAILED,
];

/// Reports a command decision before response construction/delivery. Categories and
/// explanations must remain producer-owned; never pass credentials or error text.
pub fn emit_command_outcome(
    log_trace: &LogTrace,
    context: product_os_log_trace::EventContext,
    operation: &'static str,
    status: u16,
    reason: Option<&'static str>,
    lock_deadline_ms: Option<u64>,
) {
    let success = (200..300).contains(&status);
    let reason = reason.unwrap_or(if success {
        "operation_completed"
    } else {
        "failure_unspecified"
    });
    let (stage, explanation) = match reason {
        "response_serialization_failed" => (
            "response_serialization",
            "The command operation returned, but its response could not be serialized. Earlier key registration or registry changes may remain. Check the response schema before retrying; client delivery is unconfirmed.",
        ),
        "controller_busy" => (
            "controller_lock",
            "The controller lock was not acquired within its configured wait limit. The handler did not enter the locked operation; inspect concurrent controller work or long lock holds. A 504 response is selected, not yet delivered.",
        ),
        "invalid_key_exchange_message" => (
            "exchange_validation",
            "The exchange message failed version, ML-KEM-768 algorithm, required identifier/session/public-key, or ciphertext-absence validation. Check the client exchange format; this decision precedes encapsulation.",
        ),
        "ml_kem_encapsulation_failed" => (
            "key_encapsulation",
            "ML-KEM-768 encapsulation or channel-key derivation returned an error. Check peer public-key encoding and the security provider; this event does not distinguish the underlying security error or prove rollback.",
        ),
        "identifier_conflict" => (
            "key_lookup",
            "A channel key already exists for the requested association. The handler selected a conflict response before attempting a new encapsulation; check exchange sequencing without disclosing the association or key.",
        ),
        "authentication_denied" => (
            "authentication",
            "Command verification failed. Check credential provisioning and signed request inputs; the handler did not proceed to its authenticated operation. This event does not distinguish missing keys, malformed verification data or verification mismatch.",
        ),
        "operation_completed" => match operation {
            "auth_exchange" => (
                "key_exchange",
                "ML-KEM-768 encapsulation returned ciphertext after channel-key registration. A success response is selected; peer receipt, response serialization fidelity and durable key storage are not established here.",
            ),
            "status_alive" => (
                "authenticated_status",
                "Command authentication succeeded and an alive response was selected. This confirms this handler's authenticated branch, not health of every service or delivery to the caller.",
            ),
            "status_ping" => (
                "authenticated_status",
                "Command authentication succeeded and local status serialization was attempted. A success response is selected; the existing empty-object serialization fallback and client delivery are not verified here.",
            ),
            "status_announce" => (
                "registry_update",
                "Command authentication succeeded and the local node upsert returned. A success response is selected; durable storage, propagation, response serialization fidelity and caller receipt are not established here.",
            ),
            _ => (
                "response_selection",
                "The handler selected a successful HTTP status. Operation-specific effects and client delivery are not established by this event.",
            ),
        },
        _ => (
            "response_selection",
            "The handler selected an unsuccessful HTTP status with the reported reason. Its underlying cause is not classified here; inspect the corresponding controller operation and request lifecycle.",
        ),
    };
    let (descriptor, outcome) = if success {
        (&COMMAND_COMPLETED, "success_selected")
    } else if (400..500).contains(&status) {
        (&COMMAND_REJECTED, "rejection_selected")
    } else {
        (&COMMAND_FAILED, "failure_selected")
    };
    let mut fields = [
        EventField::new("operation", FieldValue::Code(operation)),
        EventField::new("status", FieldValue::StatusCode(status)),
        EventField::new("reason", FieldValue::Code(reason)),
        EventField::new(
            "explanation",
            FieldValue::Explanation(
                Explanation::from_reviewed(explanation).expect("reviewed command explanation"),
            ),
        ),
        EventField::new("stage", FieldValue::Code(stage)),
        EventField::new("outcome", FieldValue::Code(outcome)),
    ]
    .to_vec();
    if reason == "controller_busy" {
        if let Some(deadline) = lock_deadline_ms {
            fields.push(EventField::new(
                "deadline_ms",
                FieldValue::DurationMs(deadline),
            ));
        }
    }
    crate::unwind_observation::emit(
        log_trace,
        &Event::new(descriptor, &fields).with_context(context),
    );
}

/// Observe synchronous context lookup without catching or replacing its panic.
pub(crate) fn acquire_default_executor<T, E>(
    log_trace: &LogTrace,
    acquire: impl FnOnce() -> Result<T, E>,
) -> Result<T, E> {
    emit_default_executor_requested(log_trace);
    struct Observation<'a> {
        trace: &'a LogTrace,
        active: bool,
    }
    impl Drop for Observation<'_> {
        fn drop(&mut self) {
            if self.active {
                emit_operation_failed(self.trace, "server", "executor_context", "context_unwound");
            }
        }
    }
    let mut observation = Observation {
        trace: log_trace,
        active: true,
    };
    let result = acquire();
    // Disarm before dispatch: a consumer-hook panic is not a context-lookup panic.
    observation.active = false;
    match &result {
        Ok(_) => emit_operation_completed(log_trace, "server", "executor_context"),
        Err(_) => emit_operation_failed(
            log_trace,
            "server",
            "executor_context",
            "context_acquisition_failed",
        ),
    }
    result
}

#[cfg(test)]
mod context_diagnostic_tests {
    use super::*;
    use product_os_log_trace::{EmitError, EventHook};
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

    #[test]
    #[cfg(feature = "executor_tokio")]
    fn serving_failure_preserves_nested_io_kind_without_error_text() {
        #[derive(Debug)]
        struct Wrapped(std::io::Error);
        impl std::fmt::Display for Wrapped {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("PRIVATE_WRAPPER")
            }
        }
        impl std::error::Error for Wrapped {
            fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
                Some(&self.0)
            }
        }
        let error = Wrapped(std::io::Error::new(
            std::io::ErrorKind::ConnectionReset,
            "PRIVATE_PEER",
        ));
        let (reason, detail) = connection_serve_failure_detail(&error);
        assert_eq!(reason, "peer_disconnected");
        assert!(!detail.contains("PRIVATE"));
        assert_eq!(
            connection_serve_failure_detail(&std::fmt::Error).0,
            "connection_error"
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
