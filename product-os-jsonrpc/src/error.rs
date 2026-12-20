//! Error types for JSON-RPC transport and dispatch.

use thiserror::Error;

/// Errors from JSON-RPC read/write/dispatch.
#[derive(Debug, Error)]
pub enum JsonRpcError {
    /// I/O failure on stdin/stdout or child process pipes.
    #[error("io: {0}")]
    Io(#[from] std::io::Error),

    /// JSON parse/serialize failure.
    #[error("json: {0}")]
    Json(#[from] serde_json::Error),

    /// A framing failure with a bounded machine-readable cause.
    #[error("invalid framing: {0:?}")]
    Framing(FramingFailure),

    /// Invalid message shape or framing.
    #[error("{0}")]
    InvalidMessage(String),

    /// Peer closed the connection unexpectedly.
    #[error("unexpected eof")]
    UnexpectedEof,

    /// The peer returned a JSON-RPC error response. This is a completed response, not a
    /// transport failure, so callers must not treat it as a replay signal.
    #[error("remote JSON-RPC error (code {code:?}): {message}")]
    RemoteResponse {
        /// Error code supplied by the peer, when valid.
        code: Option<i64>,
        /// Human-readable error message supplied by the peer.
        message: String,
    },

    /// Child process spawn or communication failure.
    #[error("{0}")]
    Client(String),
}

impl JsonRpcError {
    /// Whether a failed request may have lost its connection after it was written.
    ///
    /// This does not mean replay is safe by itself: callers must also know that the
    /// operation is read-only or otherwise idempotent.
    pub fn is_connection_failure(&self) -> bool {
        match self {
            Self::UnexpectedEof => true,
            Self::Io(error) => matches!(
                error.kind(),
                std::io::ErrorKind::BrokenPipe
                    | std::io::ErrorKind::ConnectionAborted
                    | std::io::ErrorKind::ConnectionReset
                    | std::io::ErrorKind::NotConnected
                    | std::io::ErrorKind::TimedOut
                    | std::io::ErrorKind::Interrupted
                    | std::io::ErrorKind::UnexpectedEof
            ),
            Self::Framing(FramingFailure::TruncatedHeaders) => true,
            Self::Framing(_)
            | Self::Json(_)
            | Self::InvalidMessage(_)
            | Self::RemoteResponse { .. }
            | Self::Client(_) => false,
        }
    }
}

/// Convenience result type for JSON-RPC operations.
pub type Result<T> = std::result::Result<T, JsonRpcError>;

/// Stable framing causes; never contains peer-provided header or body text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FramingFailure {
    /// Frame bytes are not UTF-8.
    InvalidUtf8,
    /// Content-Length cannot be parsed.
    InvalidContentLength,
    /// Total headers exceed the bound.
    HeaderTooLarge,
    /// Declared message length exceeds the bound.
    MessageTooLarge,
    /// An individual framing line exceeds its bound.
    LineTooLarge,
    /// Input ended before headers were complete.
    TruncatedHeaders,
}

impl JsonRpcError {
    /// Reviewed operational reason and explanation, excluding error payloads.
    pub fn diagnostic_detail(&self) -> (&'static str, &'static str) {
        use std::io::ErrorKind;
        match self {
            Self::Framing(kind) => match kind {
                FramingFailure::InvalidUtf8 => ("invalid_utf8", "The frame is not valid UTF-8; verify the peer encoding."),
                FramingFailure::InvalidContentLength => ("invalid_content_length", "The Content-Length header is not a valid byte count; inspect the peer framing implementation."),
                FramingFailure::HeaderTooLarge => ("header_limit_exceeded", "Frame headers exceed the configured limit; reduce header size."),
                FramingFailure::MessageTooLarge => ("message_limit_exceeded", "The declared body exceeds the message limit; reduce or split the request."),
                FramingFailure::LineTooLarge => ("line_limit_exceeded", "A framing line exceeds its size limit; check framing mode and payload size."),
                FramingFailure::TruncatedHeaders => ("truncated_headers", "The peer closed input before completing frame headers; inspect peer shutdown or interruption."),
            },
            Self::UnexpectedEof => ("unexpected_eof", "The peer closed input before the expected response or frame completed."),
            Self::Io(error) => match error.kind() {
                ErrorKind::UnexpectedEof => ("truncated_frame", "Input ended before the declared frame body completed; inspect peer termination and Content-Length calculation."),
                ErrorKind::BrokenPipe | ErrorKind::ConnectionReset | ErrorKind::ConnectionAborted => ("peer_disconnected", "The peer disconnected during transport I/O; inspect peer lifecycle before considering a safe retry."),
                ErrorKind::TimedOut => ("io_timeout", "Transport I/O exceeded its deadline; inspect peer responsiveness."),
                ErrorKind::PermissionDenied => ("io_permission_denied", "Transport access was denied; check pipe and process permissions."),
                ErrorKind::InvalidData => ("invalid_transport_data", "Transport data could not be decoded; verify peer framing and encoding."),
                _ => ("io_failed", "Transport I/O failed; inspect the process and pipe lifecycle."),
            },
            Self::Json(_) => ("json_conversion_failed", "JSON parsing or serialization failed; verify the protocol envelope and data types."),
            Self::InvalidMessage(_) => ("invalid_message", "The protocol message shape is invalid; verify JSON-RPC version, identifiers, and required fields."),
            Self::RemoteResponse { code, .. } => protocol_diagnostic(*code),
            Self::Client(_) => ("client_failed", "The client process or communication setup failed; inspect process launch and transport configuration."),
        }
    }
}

/// Classify only numeric protocol codes; peer messages and error data are excluded.
pub fn protocol_diagnostic(code: Option<i64>) -> (&'static str, &'static str) {
    match code {
        Some(-32700) => ("malformed_json", "The peer could not parse JSON; verify serialization and framing."),
        Some(-32600) => ("invalid_envelope", "The JSON-RPC envelope is invalid; verify version and required fields."),
        Some(-32601) => ("method_not_found", "The requested method is unavailable; check negotiated capabilities and method selection."),
        Some(-32602) => ("invalid_params", "Method parameters were rejected; check the method schema and required arguments."),
        Some(-32603) => ("handler_internal_error", "The handler reported an internal failure; inspect the handler implementation and its dependency diagnostics."),
        Some(-32099..=-32000) => ("server_error", "The handler reported a server-defined error; inspect the corresponding domain diagnostics."),
        _ => ("protocol_error", "The handler returned a protocol error; consult the domain error contract."),
    }
}
