//! Error types for the product-os-daemon crate.
//!
//! Provides a unified [`DaemonError`] enum covering all failure modes:
//! I/O errors, serialization issues, job lifecycle errors, connection
//! failures, timeout, and internal errors.

use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// Stable error codes used over the wire between daemon and client.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DaemonErrorCode {
    /// An I/O error occurred.
    IoError,
    /// A serialization or deserialization error occurred.
    SerializationError,
    /// The requested job was not found.
    JobNotFound,
    /// No handler is registered for the given job type.
    HandlerNotFound,
    /// Failed to connect to the daemon socket.
    ConnectionFailed,
    /// The daemon is not currently running.
    DaemonNotRunning,
    /// A daemon is already running.
    AlreadyRunning,
    /// The daemon is shutting down and not accepting more work.
    ShuttingDown,
    /// An operation timed out.
    Timeout,
    /// A job was cancelled.
    Cancelled,
    /// An internal error occurred.
    Internal,
}

/// Unified error type for all daemon operations.
#[derive(Debug)]
pub enum DaemonError {
    /// An I/O error occurred (file system, socket, etc.).
    IoError(std::io::Error),

    /// A serialization or deserialization error occurred.
    SerializationError(serde_json::Error),

    /// The requested job was not found.
    JobNotFound(uuid::Uuid),

    /// No handler is registered for the given job type.
    HandlerNotFound(String),

    /// Failed to connect to the daemon socket.
    ConnectionFailed(String),

    /// The daemon is not currently running.
    DaemonNotRunning,

    /// A daemon is already running (e.g., PID file exists with live process).
    AlreadyRunning,

    /// The daemon is shutting down and cannot accept more work.
    ShuttingDown,

    /// An operation timed out.
    Timeout(String),

    /// A job was cancelled.
    Cancelled(Option<Uuid>),

    /// An internal error with a descriptive message.
    Internal(String),
}

impl std::fmt::Display for DaemonError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::IoError(e) => write!(f, "I/O error: {}", e),
            Self::SerializationError(e) => write!(f, "Serialization error: {}", e),
            Self::JobNotFound(id) => write!(f, "Job not found: {}", id),
            Self::HandlerNotFound(t) => write!(f, "No handler for job type: {}", t),
            Self::ConnectionFailed(msg) => write!(f, "Connection failed: {}", msg),
            Self::DaemonNotRunning => write!(f, "Daemon is not running"),
            Self::AlreadyRunning => write!(f, "Daemon is already running"),
            Self::ShuttingDown => write!(f, "Daemon is shutting down"),
            Self::Timeout(msg) => write!(f, "Timeout: {}", msg),
            Self::Cancelled(Some(id)) => write!(f, "Job cancelled: {}", id),
            Self::Cancelled(None) => write!(f, "Job cancelled"),
            Self::Internal(msg) => write!(f, "Internal error: {}", msg),
        }
    }
}

impl std::error::Error for DaemonError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::IoError(e) => Some(e),
            Self::SerializationError(e) => Some(e),
            _ => None,
        }
    }
}

impl From<std::io::Error> for DaemonError {
    fn from(err: std::io::Error) -> Self {
        Self::IoError(err)
    }
}

impl From<serde_json::Error> for DaemonError {
    fn from(err: serde_json::Error) -> Self {
        Self::SerializationError(err)
    }
}

impl DaemonError {
    /// Stable wire error code for this error.
    pub fn code(&self) -> DaemonErrorCode {
        match self {
            Self::IoError(_) => DaemonErrorCode::IoError,
            Self::SerializationError(_) => DaemonErrorCode::SerializationError,
            Self::JobNotFound(_) => DaemonErrorCode::JobNotFound,
            Self::HandlerNotFound(_) => DaemonErrorCode::HandlerNotFound,
            Self::ConnectionFailed(_) => DaemonErrorCode::ConnectionFailed,
            Self::DaemonNotRunning => DaemonErrorCode::DaemonNotRunning,
            Self::AlreadyRunning => DaemonErrorCode::AlreadyRunning,
            Self::ShuttingDown => DaemonErrorCode::ShuttingDown,
            Self::Timeout(_) => DaemonErrorCode::Timeout,
            Self::Cancelled(_) => DaemonErrorCode::Cancelled,
            Self::Internal(_) => DaemonErrorCode::Internal,
        }
    }

    /// Optional job id associated with this error.
    pub fn job_id(&self) -> Option<Uuid> {
        match self {
            Self::JobNotFound(job_id) => Some(*job_id),
            Self::Cancelled(job_id) => *job_id,
            _ => None,
        }
    }

    /// Optional job type associated with this error.
    pub fn job_type(&self) -> Option<&str> {
        match self {
            Self::HandlerNotFound(job_type) => Some(job_type.as_str()),
            _ => None,
        }
    }

    /// Human-readable message for this error.
    pub fn message(&self) -> String {
        self.to_string()
    }

    /// Reconstruct a typed local error from a structured daemon response.
    pub fn from_remote(
        code: DaemonErrorCode,
        message: String,
        job_id: Option<Uuid>,
        job_type: Option<String>,
    ) -> Self {
        match code {
            DaemonErrorCode::IoError => Self::Internal(message),
            DaemonErrorCode::SerializationError => Self::Internal(message),
            DaemonErrorCode::JobNotFound => Self::JobNotFound(job_id.unwrap_or_else(Uuid::nil)),
            DaemonErrorCode::HandlerNotFound => {
                Self::HandlerNotFound(job_type.unwrap_or(message.clone()))
            }
            DaemonErrorCode::ConnectionFailed => Self::ConnectionFailed(message),
            DaemonErrorCode::DaemonNotRunning => Self::DaemonNotRunning,
            DaemonErrorCode::AlreadyRunning => Self::AlreadyRunning,
            DaemonErrorCode::ShuttingDown => Self::ShuttingDown,
            DaemonErrorCode::Timeout => Self::Timeout(message),
            DaemonErrorCode::Cancelled => Self::Cancelled(job_id),
            DaemonErrorCode::Internal => Self::Internal(message),
        }
    }
}

/// Convenience type alias for `Result<T, DaemonError>`.
pub type Result<T> = std::result::Result<T, DaemonError>;
