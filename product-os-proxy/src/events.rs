//! Stable proxy lifecycle and operation event descriptors.
//!
//! The proxy reports bounded categories only. The embedding application owns
//! levels, messages, filtering, and output.

use product_os_log_trace::{
    Event, EventCode, EventDescriptor, EventField, Explanation, FieldDescriptor, FieldValue,
    LogTrace,
};

const LIFECYCLE_STAGES: &[&str] = &[
    "ca_load",
    "ca_trust",
    "server_start",
    "server_runtime",
    "server_stop",
    "listener_accept",
    "connection_serve",
    "connection_drain",
    "tor_init",
    "vpn_init",
    "service_registration",
];
const FAILURE_REASONS: &[&str] = &["failed", "early_exit", "timed_out", "unavailable"];
const OPERATION_STAGES: &[&str] = &[
    "request_body",
    "http_forward",
    "response_read",
    "connect_upgrade",
    "connect_tunnel",
    "tls_config",
    "tls_handshake",
    "websocket_upgrade",
    "websocket_forward",
    "relay_dispatch",
    "tor_dispatch",
    "middleware",
    "certificate",
];
const HTTP_METHODS: &[&str] = &[
    "GET", "HEAD", "POST", "PUT", "DELETE", "CONNECT", "OPTIONS", "PATCH", "OTHER",
];
const HTTP_PROTOCOLS: &[&str] = &["HTTP_09", "HTTP_10", "HTTP_11", "HTTP_2", "HTTP_3", "OTHER"];
const WEBSOCKET_DIRECTIONS: &[&str] = &["client_to_upstream", "upstream_to_client"];

const FAILURE_FIELDS: &[FieldDescriptor] = &[
    FieldDescriptor::duration_ms("duration_ms", "Elapsed local wait when measured."),
    FieldDescriptor::duration_ms("timeout_ms", "Configured wait limit when applicable."),
    FieldDescriptor::code(
        "cause_reason",
        "Typed operating-system cause when available.",
    ),
    FieldDescriptor::explanation(
        "cause_explanation",
        "Reviewed cause-specific checks without raw error text.",
    ),
    FieldDescriptor::explanation("explanation", "Reviewed outcome and cause hints.").required(),
    FieldDescriptor::code_with_values(
        "stage",
        LIFECYCLE_STAGES,
        "Fixed proxy lifecycle stage where the failure occurred.",
    )
    .required(),
    FieldDescriptor::code_with_values(
        "reason",
        FAILURE_REASONS,
        "Safe failure category; raw errors and network identifiers are excluded.",
    )
    .required(),
];

/// A proxy lifecycle operation failed.
pub static LIFECYCLE_FAILED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.proxy.lifecycle.failed"),
    "Proxy lifecycle operation failed",
    "When proxy startup, shutdown, trust setup, or connection management fails.",
    FAILURE_FIELDS,
)
    .with_outcome(::product_os_log_trace::EventOutcome::Failed);

/// A proxy lifecycle operation completed with a degraded or unavailable feature.
pub static LIFECYCLE_DEGRADED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.proxy.lifecycle.degraded"),
    "Proxy lifecycle operation is degraded",
    "When an optional proxy capability or startup trust check is unavailable.",
    FAILURE_FIELDS,
)
    .with_outcome(::product_os_log_trace::EventOutcome::Degraded);

/// Proxy startup completed.
pub static LIFECYCLE_STARTED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.proxy.lifecycle.started"),
    "Proxy startup completed",
    "After the proxy listener has bound and begun accepting connections.",
    &[
        FieldDescriptor::code("reason", "Observed lifecycle result.").required(),
        FieldDescriptor::explanation("explanation", "Lifecycle confirmation limits.").required(),
    ],
)
    .with_outcome(::product_os_log_trace::EventOutcome::Started);

/// Proxy shutdown completed.
pub static LIFECYCLE_STOPPED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.proxy.lifecycle.stopped"),
    "Proxy shutdown completed",
    "After the proxy listener and active connections have stopped.",
    &[
        FieldDescriptor::count(
            "connections_at_drain_start",
            "Tracked connection tasks still active when draining began.",
        )
        .required(),
        FieldDescriptor::duration_ms("drain_duration_ms", "Elapsed local connection-drain wait.")
            .required(),
        FieldDescriptor::code("reason", "Observed lifecycle result.").required(),
        FieldDescriptor::explanation("explanation", "Lifecycle confirmation limits.").required(),
    ],
)
    .with_outcome(::product_os_log_trace::EventOutcome::Completed);

const OPERATION_FIELDS: &[FieldDescriptor] = &[
    FieldDescriptor::explanation("explanation", "Reviewed outcome and cause hints.").required(),
    FieldDescriptor::code_with_values(
        "stage",
        OPERATION_STAGES,
        "Fixed network operation stage where the issue occurred.",
    )
    .required(),
    FieldDescriptor::code_with_values(
        "reason",
        FAILURE_REASONS,
        "Safe failure category; raw errors and network identifiers are excluded.",
    )
    .required(),
    FieldDescriptor::code_with_values(
        "direction",
        WEBSOCKET_DIRECTIONS,
        "Optional fixed WebSocket forwarding direction.",
    ),
    FieldDescriptor::boolean(
        "internal",
        "Whether the WebSocket is an internal browser automation connection.",
    ),
];

/// A proxy network operation failed.
pub static OPERATION_FAILED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.proxy.operation.failed"),
    "Proxy network operation failed",
    "When an HTTP, CONNECT, WebSocket, relay, Tor, TLS, or middleware operation fails.",
    OPERATION_FIELDS,
)
    .with_outcome(::product_os_log_trace::EventOutcome::Failed);

/// A proxy network operation degraded or was rejected.
pub static OPERATION_DEGRADED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.proxy.operation.degraded"),
    "Proxy network operation degraded",
    "When an optional path, peer, or policy check causes a bounded fallback or rejection.",
    OPERATION_FIELDS,
)
    .with_outcome(::product_os_log_trace::EventOutcome::Degraded);

#[cfg(feature = "relay")]
const OPERATION_COMPLETED_FIELDS: &[FieldDescriptor] = &[
    FieldDescriptor::code("reason", "Observed local outcome.").required(),
    FieldDescriptor::explanation("explanation", "Reviewed outcome and cause hints.").required(),
    FieldDescriptor::code_with_values(
        "stage",
        OPERATION_STAGES,
        "Fixed network operation stage that completed.",
    )
    .required(),
    FieldDescriptor::duration_ms("duration_ms", "Elapsed operation time in milliseconds.")
        .required(),
];

/// A measured proxy network operation completed successfully.
#[cfg(feature = "relay")]
pub static OPERATION_COMPLETED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.proxy.operation.completed"),
    "Proxy network operation completed",
    "When the relay dispatch completes successfully and its elapsed time is measured.",
    OPERATION_COMPLETED_FIELDS,
)
    .with_outcome(::product_os_log_trace::EventOutcome::Completed);

const REQUEST_COMPLETED_FIELDS: &[FieldDescriptor] = &[
    FieldDescriptor::code("reason", "Observed local outcome.").required(),
    FieldDescriptor::explanation("explanation", "Reviewed outcome and cause hints.").required(),
    FieldDescriptor::code_with_values(
        "method",
        HTTP_METHODS,
        "Normalized standard HTTP method; unknown methods are represented as OTHER.",
    )
    .required(),
    FieldDescriptor::code_with_values(
        "protocol",
        HTTP_PROTOCOLS,
        "HTTP protocol version without request path or authority.",
    )
    .required(),
    FieldDescriptor::status_code("status", "HTTP status returned by the proxy.").required(),
    FieldDescriptor::duration_ms("duration_ms", "Elapsed proxy request time in milliseconds.")
        .required(),
];

/// Optional timing for local proxy processing phases.
pub static REQUEST_PHASE_RETURNED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.proxy.request.phase_returned"),
    "Proxy request phase returned",
    "Measures a local middleware or forwarding boundary. It does not measure downstream socket delivery or internal transport retries.",
    &[
        FieldDescriptor::code_with_values(
            "stage",
            &["request_middleware", "upstream_forward", "response_middleware"],
            "Local processing boundary.",
        ).required(),
        FieldDescriptor::duration_ms("duration_ms", "Elapsed time within this boundary.").required(),
    ],
)
.with_outcome(::product_os_log_trace::EventOutcome::Observed);

pub(crate) fn phase_start(trace: &LogTrace) -> Option<std::time::Instant> {
    trace.enabled(&REQUEST_PHASE_RETURNED, product_os_log_trace::DetailLevel::Diagnostic)
        .then(std::time::Instant::now)
}

pub(crate) fn phase_returned(trace: &LogTrace, stage: &'static str, started: Option<std::time::Instant>) {
    let Some(started) = started else { return; };
    let fields = [
        EventField::new("stage", FieldValue::Code(stage)),
        EventField::new("duration_ms", FieldValue::DurationMs(started.elapsed().as_millis().min(u64::MAX as u128) as u64)),
    ];
    let _ = trace.emit(&Event::new(&REQUEST_PHASE_RETURNED, &fields));
}

/// A downstream proxy request received an HTTP response or upgrade acknowledgement.
pub static REQUEST_COMPLETED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.proxy.request.completed"),
    "Proxy request completed",
    "After the proxy returns the immediate downstream response or upgrade acknowledgement.",
    REQUEST_COMPLETED_FIELDS,
)
    .with_outcome(::product_os_log_trace::EventOutcome::Completed);

/// Immediate response carried a 4xx status, regardless of whether proxy or upstream produced it.
pub static REQUEST_REJECTED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.proxy.request.rejected"),
    "Proxy request returned client error",
    "Immediate client-error response; does not identify the rejecting component.",
    REQUEST_COMPLETED_FIELDS,
)
    .with_outcome(::product_os_log_trace::EventOutcome::Rejected);
/// Immediate response carried a 5xx status.
pub static REQUEST_FAILED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.proxy.request.failed"),
    "Proxy request returned server error",
    "Immediate server-error response; detailed stage events provide additional causes.",
    REQUEST_COMPLETED_FIELDS,
)
    .with_outcome(::product_os_log_trace::EventOutcome::Failed);
/// Immediate response carried a status outside the standard classes.
pub static REQUEST_UNEXPECTED_STATUS: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.proxy.request.unexpected_status"),
    "Proxy request returned unexpected status",
    "Immediate response outside 100 through 599; protocol handling requires inspection.",
    REQUEST_COMPLETED_FIELDS,
)
    .with_outcome(::product_os_log_trace::EventOutcome::Failed);

/// Closed set of proxy lifecycle stages.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[allow(dead_code)] // Some stages are compiled only with optional proxy features.
pub(crate) enum LifecycleStage {
    CaLoad,
    CaTrust,
    ServerStart,
    ServerRuntime,
    ServerStop,
    ListenerAccept,
    ConnectionServe,
    ConnectionDrain,
    TorInit,
    VpnInit,
    ServiceRegistration,
}

impl LifecycleStage {
    const fn code(self) -> &'static str {
        match self {
            Self::CaLoad => "ca_load",
            Self::CaTrust => "ca_trust",
            Self::ServerStart => "server_start",
            Self::ServerRuntime => "server_runtime",
            Self::ServerStop => "server_stop",
            Self::ListenerAccept => "listener_accept",
            Self::ConnectionServe => "connection_serve",
            Self::ConnectionDrain => "connection_drain",
            Self::TorInit => "tor_init",
            Self::VpnInit => "vpn_init",
            Self::ServiceRegistration => "service_registration",
        }
    }
}

/// Closed set of safe proxy failure reasons.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum FailureReason {
    Failed,
    EarlyExit,
    TimedOut,
    Unavailable,
}

/// Closed set of proxy network operation stages.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[allow(dead_code)]
pub(crate) enum OperationStage {
    RequestBody,
    HttpForward,
    ResponseRead,
    ConnectUpgrade,
    ConnectTunnel,
    TlsConfig,
    TlsHandshake,
    WebSocketUpgrade,
    WebSocketForward,
    RelayDispatch,
    TorDispatch,
    Middleware,
    Certificate,
}

impl OperationStage {
    const fn code(self) -> &'static str {
        match self {
            Self::RequestBody => "request_body",
            Self::HttpForward => "http_forward",
            Self::ResponseRead => "response_read",
            Self::ConnectUpgrade => "connect_upgrade",
            Self::ConnectTunnel => "connect_tunnel",
            Self::TlsConfig => "tls_config",
            Self::TlsHandshake => "tls_handshake",
            Self::WebSocketUpgrade => "websocket_upgrade",
            Self::WebSocketForward => "websocket_forward",
            Self::RelayDispatch => "relay_dispatch",
            Self::TorDispatch => "tor_dispatch",
            Self::Middleware => "middleware",
            Self::Certificate => "certificate",
        }
    }
}

impl FailureReason {
    const fn code(self) -> &'static str {
        match self {
            Self::Failed => "failed",
            Self::EarlyExit => "early_exit",
            Self::TimedOut => "timed_out",
            Self::Unavailable => "unavailable",
        }
    }
}

pub(crate) fn lifecycle_failed(log_trace: &LogTrace, stage: LifecycleStage, reason: FailureReason) {
    emit_lifecycle(log_trace, &LIFECYCLE_FAILED, stage.code(), reason);
}

pub(crate) fn lifecycle_cause_failed(
    trace: &LogTrace,
    stage: LifecycleStage,
    cause: &'static str,
    hint: &'static str,
) {
    let explanation = stage_explanation(stage.code(), FailureReason::Failed);
    let fields = [
        EventField::new("stage", FieldValue::Code(stage.code())),
        EventField::new("reason", FieldValue::Code("failed")),
        explanation_field(&explanation),
        EventField::new("cause_reason", FieldValue::Code(cause)),
        EventField::new(
            "cause_explanation",
            FieldValue::Explanation(Explanation::from_reviewed(hint).expect("reviewed CA cause")),
        ),
    ];
    let _ = trace.emit(&Event::new(&LIFECYCLE_FAILED, &fields));
}

pub(crate) fn certificate_failed(
    trace: &LogTrace,
    stage: LifecycleStage,
    error: &product_os_security::certificates::CertificateError,
) {
    use product_os_security::certificates::CertificateError;
    let (cause, hint) = match error {
        CertificateError::Io(_) => ("ca_io", "Managed CA file I/O failed. Check storage availability and permissions."),
        CertificateError::Parse(_) => ("ca_parse", "Managed CA material could not be parsed or generated. Check certificate and key validity."),
        CertificateError::PartialCaFiles { .. } => ("ca_files_partial", "Only one managed CA file exists. Check the certificate and key pair before restarting."),
        CertificateError::RefuseOverwrite(_) => ("ca_overwrite_refused", "An existing CA file prevented creation. Review the existing material before taking action."),
        CertificateError::InsecureKeyFile(_) => ("ca_key_insecure", "The CA key file failed the regular-file or permission check. Review its ownership and permissions."),
        CertificateError::InsecureStoragePath(_) => ("ca_storage_insecure", "The managed CA storage directory failed its ownership or permission check. Review the storage directory before retrying."),
        CertificateError::PathResolution(_) => ("ca_path_resolution", "The managed CA storage path could not be resolved. Check the configured storage location."),
    };
    lifecycle_cause_failed(trace, stage, cause, hint);
}

/// Preserves a typed listener I/O cause before its public error is converted.
pub(crate) fn lifecycle_io_failed(trace: &LogTrace, stage: LifecycleStage, error: &std::io::Error) {
    use std::io::ErrorKind;
    let (cause, hint) = match error.kind() {
        ErrorKind::AddrInUse => ("address_in_use", "The requested local address is already in use. Check another listener or a concurrent startup; no address value is logged."),
        ErrorKind::AddrNotAvailable => ("address_unavailable", "The requested local address is not available on this host. Check interface configuration and bind selection."),
        ErrorKind::PermissionDenied => ("permission_denied", "The operating system denied the listener operation. Check bind permissions and runtime policy; do not bypass security checks."),
        ErrorKind::ConnectionAborted => ("connection_aborted", "The connection was aborted before the operation completed. The listener may remain usable; this does not prove an upstream failure."),
        ErrorKind::ConnectionReset => ("connection_reset", "The connection was reset. Check peer lifecycle and network state; the exact reset initiator is not established."),
        ErrorKind::Interrupted => ("interrupted", "The operating system interrupted the listener operation. Inspect subsequent attempts; recovery is not confirmed by this event."),
        ErrorKind::WouldBlock => ("would_block", "The operation could not complete immediately. Inspect readiness handling and resource availability before retrying."),
        ErrorKind::TimedOut => ("timed_out", "The operating-system operation timed out. Check peer and listener readiness; timeout does not confirm remote cancellation."),
        ErrorKind::OutOfMemory => ("out_of_memory", "The operating system reported insufficient memory. Check process and system memory pressure."),
        _ => ("io_error", "The listener operation returned another I/O error. More precise raw diagnostics require an approved diagnostic path; addresses and raw errors are omitted."),
    };
    let explanation = stage_explanation(stage.code(), FailureReason::Failed);
    let fields = [
        EventField::new("stage", FieldValue::Code(stage.code())),
        EventField::new("reason", FieldValue::Code("failed")),
        explanation_field(&explanation),
        EventField::new("cause_reason", FieldValue::Code(cause)),
        EventField::new(
            "cause_explanation",
            FieldValue::Explanation(
                Explanation::from_reviewed(hint).expect("reviewed listener cause"),
            ),
        ),
    ];
    let _ = trace.emit(&Event::new(&LIFECYCLE_FAILED, &fields));
}

pub(crate) fn lifecycle_degraded(
    log_trace: &LogTrace,
    stage: LifecycleStage,
    reason: FailureReason,
) {
    emit_lifecycle(log_trace, &LIFECYCLE_DEGRADED, stage.code(), reason);
}

pub(crate) fn lifecycle_started(log_trace: &LogTrace) {
    let fields = [
        EventField::new("reason", FieldValue::Code("listener_started")),
        detail("listener_started"),
    ];
    let _ = log_trace.emit(&Event::new(&LIFECYCLE_STARTED, &fields));
}

pub(crate) fn lifecycle_stopped(
    log_trace: &LogTrace,
    connections_at_drain_start: u64,
    drain_duration_ms: u64,
) {
    let fields = [
        EventField::new(
            "connections_at_drain_start",
            FieldValue::Count(connections_at_drain_start),
        ),
        EventField::new(
            "drain_duration_ms",
            FieldValue::DurationMs(drain_duration_ms),
        ),
        EventField::new("reason", FieldValue::Code("listener_stopped")),
        detail("listener_stopped"),
    ];
    let _ = log_trace.emit(&Event::new(&LIFECYCLE_STOPPED, &fields));
}

pub(crate) fn stop_wait_timeout(trace: &LogTrace, duration_ms: u64, timeout_ms: u64) {
    let explanation = stage_explanation("server_stop", FailureReason::TimedOut);
    let fields = [
        EventField::new("stage", FieldValue::Code("server_stop")),
        EventField::new("reason", FieldValue::Code("timed_out")),
        explanation_field(&explanation),
        EventField::new("duration_ms", FieldValue::DurationMs(duration_ms)),
        EventField::new("timeout_ms", FieldValue::DurationMs(timeout_ms)),
    ];
    let _ = trace.emit(&Event::new(&LIFECYCLE_FAILED, &fields));
}

pub(crate) fn operation_failed(log_trace: &LogTrace, stage: OperationStage, reason: FailureReason) {
    emit_lifecycle(log_trace, &OPERATION_FAILED, stage.code(), reason);
}

pub(crate) fn websocket_forward_failed(
    log_trace: &LogTrace,
    direction: &'static str,
    internal: bool,
) {
    let explanation = stage_explanation("websocket_forward", FailureReason::Failed);
    let fields = [
        explanation_field(&explanation),
        EventField::new(
            "stage",
            FieldValue::Code(OperationStage::WebSocketForward.code()),
        ),
        EventField::new("reason", FieldValue::Code(FailureReason::Failed.code())),
        EventField::new("direction", FieldValue::Code(direction)),
        EventField::new("internal", FieldValue::Bool(internal)),
    ];
    let _ = log_trace.emit(&Event::new(&OPERATION_FAILED, &fields));
}

pub(crate) fn operation_degraded(
    log_trace: &LogTrace,
    stage: OperationStage,
    reason: FailureReason,
) {
    emit_lifecycle(log_trace, &OPERATION_DEGRADED, stage.code(), reason);
}

#[cfg(feature = "relay")]
pub(crate) fn operation_completed(log_trace: &LogTrace, stage: OperationStage, duration_ms: u64) {
    let fields = [
        EventField::new("reason", FieldValue::Code("dispatch_returned")),
        detail("dispatch_returned"),
        EventField::new("stage", FieldValue::Code(stage.code())),
        EventField::new("duration_ms", FieldValue::DurationMs(duration_ms)),
    ];
    let _ = log_trace.emit(&Event::new(&OPERATION_COMPLETED, &fields));
}

pub(crate) fn request_completed(
    log_trace: &LogTrace,
    method: &'static str,
    protocol: &'static str,
    status: u16,
    duration_ms: u64,
) {
    let reason = match status {
        100..=199 => "http_informational",
        200..=299 => "http_success",
        300..=399 => "http_redirect",
        400..=499 => "http_client_error",
        500..=599 => "http_server_error",
        _ => "http_status_other",
    };
    let fields = [
        EventField::new("reason", FieldValue::Code(reason)),
        detail(reason),
        EventField::new("method", FieldValue::Code(method)),
        EventField::new("protocol", FieldValue::Code(protocol)),
        EventField::new("status", FieldValue::StatusCode(status)),
        EventField::new("duration_ms", FieldValue::DurationMs(duration_ms)),
    ];
    let descriptor = match status {
        100..=399 => &REQUEST_COMPLETED,
        400..=499 => &REQUEST_REJECTED,
        500..=599 => &REQUEST_FAILED,
        _ => &REQUEST_UNEXPECTED_STATUS,
    };
    let _ = log_trace.emit(&Event::new(descriptor, &fields));
}

fn emit_lifecycle(
    log_trace: &LogTrace,
    descriptor: &'static EventDescriptor,
    stage: &'static str,
    reason: FailureReason,
) {
    let explanation = stage_explanation(stage, reason);
    let fields = [
        explanation_field(&explanation),
        EventField::new("stage", FieldValue::Code(stage)),
        EventField::new("reason", FieldValue::Code(reason.code())),
    ];
    let _ = log_trace.emit(&Event::new(descriptor, &fields));
}

/// Every descriptor compiled into this proxy feature set.
#[cfg(feature = "relay")]
pub const ALL: &[&EventDescriptor] = &[
    &REQUEST_PHASE_RETURNED,
    &LIFECYCLE_FAILED,
    &LIFECYCLE_DEGRADED,
    &LIFECYCLE_STARTED,
    &LIFECYCLE_STOPPED,
    &OPERATION_FAILED,
    &OPERATION_DEGRADED,
    &OPERATION_COMPLETED,
    &REQUEST_COMPLETED,
    &REQUEST_REJECTED,
    &REQUEST_FAILED,
    &REQUEST_UNEXPECTED_STATUS,
];

/// Every descriptor compiled into this proxy feature set.
#[cfg(not(feature = "relay"))]
pub const ALL: &[&EventDescriptor] = &[
    &REQUEST_PHASE_RETURNED,
    &LIFECYCLE_FAILED,
    &LIFECYCLE_DEGRADED,
    &LIFECYCLE_STARTED,
    &LIFECYCLE_STOPPED,
    &OPERATION_FAILED,
    &OPERATION_DEGRADED,
    &REQUEST_COMPLETED,
    &REQUEST_REJECTED,
    &REQUEST_FAILED,
    &REQUEST_UNEXPECTED_STATUS,
];

fn explanation_field(text: &str) -> EventField<'_> {
    EventField::new(
        "explanation",
        FieldValue::Explanation(
            Explanation::from_reviewed(text).expect("reviewed proxy explanation"),
        ),
    )
}
fn detail(reason: &str) -> EventField<'static> {
    explanation_field(match reason {
        "listener_started" => "Proxy listener startup returned. Upstream reachability, trust acceptance and successful end-to-end forwarding are not confirmed.",
        "listener_stopped" => "The accept loop ended and tracked connection tasks drained. The count is active tasks at drain entry, not lifetime traffic. Detached upgrade/tunnel tasks and upstream side effects are not confirmed stopped or rolled back.",
        "dispatch_returned" => "Relay dispatch returned successfully after the measured wait. This does not confirm downstream body delivery or application-level success.",
        "http_informational" => "The proxy returned an informational response or upgrade acknowledgment. Subsequent upgraded-stream traffic and completion remain unconfirmed.",
        "http_success" => "The proxy returned a successful-class immediate HTTP response. Full body delivery and application-level effects are not confirmed.",
        "http_redirect" => "The proxy returned a redirect-class response. Following the redirect and reaching its destination are not confirmed.",
        "http_client_error" => "The proxy returned a client-error-class response. Inspect the status and related stage failures; this class alone does not identify whether the proxy or upstream produced it.",
        "http_server_error" => "The proxy returned a server-error-class response. Inspect related stage failures and upstream health; status alone does not establish the underlying cause.",
        _ => "The proxy returned a response outside the standard status classes. Inspect the status and caller protocol handling; body delivery is unconfirmed.",
    })
}
fn stage_explanation(stage: &str, reason: FailureReason) -> String {
    let outcome = match reason {
        FailureReason::Failed => "The stage failed; earlier partial work may remain.",
        FailureReason::EarlyExit => {
            "The stage exited earlier than expected; completion is unconfirmed."
        }
        FailureReason::TimedOut => {
            "The stage exceeded its wait; underlying work may still be active."
        }
        FailureReason::Unavailable => {
            "The stage or capability was unavailable; no recovery is confirmed."
        }
    };
    let hint = match stage {
        "ca_load" => "Check managed CA configuration and certificate and key availability without relaxing trust checks.",
        "ca_trust" => "Check managed CA trust installation and platform trust support; do not bypass verification.",
        "server_start" | "listener_accept" => "Check listener binding, local resource limits and runtime readiness.",
        "server_runtime" | "connection_serve" => "Check connection lifecycle and runtime health; a dropped connection may leave request effects uncertain.",
        "server_stop" | "connection_drain" => "Check active connections and shutdown deadlines; remote work may outlive local draining.",
        "tor_init" | "tor_dispatch" => "Check Tor configuration and bootstrap/connectivity state; no alternate route is implied.",
        "vpn_init" => "Check VPN configuration, executable availability and tunnel readiness; no working tunnel is confirmed.",
        "service_registration" => "Check service registry configuration and registration ordering.",
        "request_body" => "Check body read/framing and peer disconnects; received data may be partial.",
        "http_forward" | "response_read" => "Check upstream connectivity and response framing; upstream processing may have occurred before this failure.",
        "connect_upgrade" | "connect_tunnel" => "Check CONNECT upgrade and tunnel connectivity; acknowledgment is not a completed tunnel transfer.",
        "tls_config" | "tls_handshake" | "certificate" => "Check permitted certificate/key configuration, trust and handshake compatibility without relaxing the cryptography policy.",
        "websocket_upgrade" | "websocket_forward" => "Check upgrade negotiation and both peers' connection states; messages may have been partially forwarded.",
        "relay_dispatch" => "Check relay availability, route selection and session state; request effects may be unknown.",
        "middleware" => "Check middleware configuration and the preceding operation; this category does not preserve a more specific cause.",
        _ => "The specific cause is not retained by this category.",
    };
    format!("{outcome} {hint}")
}

#[cfg(test)]
mod diagnostic_tests {
    use super::*;
    use std::sync::Mutex;
    #[test]
    fn phase_timing_is_optional_and_validates() {
        struct Disabled;
        impl product_os_log_trace::EventHook for Disabled {
            fn enabled(&self, _: &EventDescriptor, _: product_os_log_trace::DetailLevel) -> bool {
                false
            }
            fn emit(&self, _: &Event<'_>) -> Result<(), product_os_log_trace::EmitError> {
                panic!("disabled phase emitted");
            }
        }
        let disabled = LogTrace::from_static(&Disabled);
        assert!(phase_start(&disabled).is_none());
        phase_returned(&disabled, "request_middleware", None);
        let capture = Box::leak(Box::new(Capture::default()));
        let trace = LogTrace::from_static(capture);
        phase_returned(&trace, "upstream_forward", phase_start(&trace));
        assert_eq!(*capture.0.lock().unwrap(), 1);
    }
    #[derive(Default)]
    struct Capture(Mutex<usize>);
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
                let required = event
                    .descriptor
                    .fields
                    .iter()
                    .any(|field| field.key == omitted.key && field.required);
                assert_eq!(
                    Event::new(event.descriptor, &fields).validate().is_err(),
                    required
                );
            }
            for field in event.fields {
                if let FieldValue::Explanation(value) = field.value {
                    assert!(!value.as_str().contains("specific cause is not retained"));
                    assert!(!value.as_str().is_empty());
                    assert!(!value.as_str().contains("PRIVATE_"));
                }
            }
            *self.0.lock().unwrap() += 1;
            Ok(())
        }
    }
    #[test]
    fn diagnostic_proxy_response_status_selects_distinct_codes() {
        #[derive(Default)]
        struct Codes(Mutex<Vec<String>>);
        impl product_os_log_trace::EventHook for Codes {
            fn emit(&self, event: &Event<'_>) -> Result<(), product_os_log_trace::EmitError> {
                event.validate().unwrap();
                self.0
                    .lock()
                    .unwrap()
                    .push(event.descriptor.code.as_str().to_string());
                Ok(())
            }
        }
        let capture = Box::leak(Box::new(Codes::default()));
        let trace = LogTrace::from_static(capture);
        for (status, code) in [
            (101, "completed"),
            (200, "completed"),
            (399, "completed"),
            (400, "rejected"),
            (499, "rejected"),
            (500, "failed"),
            (599, "failed"),
            (600, "unexpected_status"),
        ] {
            request_completed(&trace, "GET", "HTTP_11", status, 1);
            assert_eq!(
                capture.0.lock().unwrap().last().unwrap(),
                &format!("product_os.proxy.request.{code}")
            );
        }
        assert_eq!(
            capture.0.lock().unwrap().len(),
            8,
            "one record per immediate response"
        );
    }

    #[test]
    fn diagnostic_proxy_real_address_in_use_cause() {
        #[derive(Default)]
        struct Causes(Mutex<Vec<String>>);
        impl product_os_log_trace::EventHook for Causes {
            fn emit(&self, event: &Event<'_>) -> Result<(), product_os_log_trace::EmitError> {
                event.validate().unwrap();
                for field in event.fields {
                    if let FieldValue::Code(value) = field.value {
                        self.0.lock().unwrap().push(value.into());
                    }
                }
                Ok(())
            }
        }
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let error = std::net::TcpListener::bind(address).unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::AddrInUse);
        let capture = Box::leak(Box::new(Causes::default()));
        lifecycle_io_failed(
            &LogTrace::from_static(capture),
            LifecycleStage::ServerStart,
            &error,
        );
        let values = capture.0.lock().unwrap();
        assert!(values.iter().any(|value| value == "address_in_use"));
        assert!(values.iter().any(|value| value == "server_start"));
        assert!(!values.join(" ").contains(&address.to_string()));
    }

    #[test]
    fn diagnostic_proxy_all_stage_explanations_and_outcomes() {
        let capture = Box::leak(Box::new(Capture::default()));
        let trace = LogTrace::from_static(capture);
        for reason in [
            FailureReason::Failed,
            FailureReason::EarlyExit,
            FailureReason::TimedOut,
            FailureReason::Unavailable,
        ] {
            for stage in LIFECYCLE_STAGES {
                emit_lifecycle(&trace, &LIFECYCLE_FAILED, stage, reason);
                emit_lifecycle(&trace, &LIFECYCLE_DEGRADED, stage, reason);
            }
            for stage in OPERATION_STAGES {
                emit_lifecycle(&trace, &OPERATION_FAILED, stage, reason);
                emit_lifecycle(&trace, &OPERATION_DEGRADED, stage, reason);
            }
        }
        for kind in [
            std::io::ErrorKind::AddrInUse,
            std::io::ErrorKind::AddrNotAvailable,
            std::io::ErrorKind::PermissionDenied,
            std::io::ErrorKind::ConnectionAborted,
            std::io::ErrorKind::ConnectionReset,
            std::io::ErrorKind::Interrupted,
            std::io::ErrorKind::WouldBlock,
            std::io::ErrorKind::TimedOut,
            std::io::ErrorKind::OutOfMemory,
            std::io::ErrorKind::Other,
        ] {
            lifecycle_io_failed(
                &trace,
                LifecycleStage::ListenerAccept,
                &std::io::Error::new(kind, "PRIVATE_ADDRESS_AND_ERROR"),
            );
        }
        lifecycle_started(&trace);
        lifecycle_stopped(&trace, 0, 0);
        lifecycle_stopped(&trace, 3, 52);
        stop_wait_timeout(&trace, 30004, 30000);
        websocket_forward_failed(&trace, "client_to_upstream", true);
        websocket_forward_failed(&trace, "upstream_to_client", false);
        for status in [101, 200, 302, 403, 502, 700] {
            request_completed(&trace, "GET", "HTTP_11", status, 10);
        }
        #[cfg(feature = "relay")]
        operation_completed(&trace, OperationStage::RelayDispatch, 12);
        for descriptor in ALL {
            for key in ["reason", "explanation"] {
                assert!(descriptor
                    .fields
                    .iter()
                    .any(|field| field.key == key && field.required));
            }
        }
        assert!(*capture.0.lock().unwrap() >= 194);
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
