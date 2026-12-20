//! Typed errors emitted by relay contracts.

use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Stable machine-readable relay error codes.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RelayErrorCode {
    /// JSON could not be decoded.
    MalformedFrame,
    /// The frame exceeds its configured maximum.
    FrameTooLarge,
    /// The protocol version is not supported.
    UnsupportedVersion,
    /// The message type or payload is invalid.
    InvalidMessage,
    /// A policy denied the requested action.
    PolicyDenied,
    /// A token could not be verified or its claims are unacceptable.
    InvalidToken,
    /// A requested capability is unavailable.
    CapabilityDenied,
    /// The caller was not authenticated for the requested operation.
    Unauthorized,
    /// The requested client does not exist in the caller's scope.
    ClientNotFound,
    /// The client was revoked and cannot enroll or receive work.
    ClientRevoked,
    /// The client has no remaining work capacity.
    ClientAtCapacity,
    /// No eligible relay client is available; no direct fallback was attempted.
    ClientUnavailable,
    /// A route or stream exceeded a configured deadline.
    Timeout,
    /// A client or stream exceeded a quota.
    QuotaExceeded,
    /// Stream credit, ordering, or lifecycle validation failed.
    StreamError,
    /// A stream exceeded an applicable transfer limit.
    SizeLimitExceeded,
}

/// A typed relay contract error.
#[derive(Clone, Debug, Error, Eq, PartialEq)]
#[error("{code:?}: {message}")]
pub struct RelayError {
    /// Stable code suitable for a wire error message.
    pub code: RelayErrorCode,
    /// Human-readable diagnostic, safe to return to a client.
    pub message: String,
}

impl From<crate::turn::TurnStunError> for RelayError {
    fn from(error: crate::turn::TurnStunError) -> Self {
        let code = match error {
            crate::turn::TurnStunError::Invalid(_) => RelayErrorCode::InvalidToken,
            crate::turn::TurnStunError::Unavailable(_) => {
                RelayErrorCode::ClientUnavailable
            }
        };
        RelayError::new(code, error.to_string())
    }
}

impl RelayError {
    /// Creates an error with the supplied code and message.
    pub fn new(code: RelayErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }
}
