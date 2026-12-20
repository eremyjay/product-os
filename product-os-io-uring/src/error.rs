//! Structured errors for `product-os-io-uring`.

use std::fmt;

/// Crate-wide error type.
#[derive(Debug)]
pub enum Error {
    /// Requested feature is unavailable on this platform or kernel.
    UnsupportedFeature {
        /// Short feature name (e.g. `"sqpoll"`, `"io_uring"`).
        feature: &'static str,
        /// Human-readable reason.
        reason: &'static str,
    },
    /// Failed to construct or start a backend runtime.
    BackendSetup(String),
    /// Failed to bind or listen.
    Listen(std::io::Error),
    /// CPU affinity operation failed.
    Affinity(String),
    /// A worker thread panicked.
    WorkerPanic,
    /// Underlying I/O error.
    Io(std::io::Error),
    /// Kernel buffer registration failed.
    BufferRegister(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnsupportedFeature { feature, reason } => {
                write!(f, "unsupported feature `{feature}`: {reason}")
            }
            Self::BackendSetup(msg) => write!(f, "backend setup failed: {msg}"),
            Self::Listen(err) => write!(f, "listen failed: {err}"),
            Self::Affinity(msg) => write!(f, "affinity failed: {msg}"),
            Self::WorkerPanic => write!(f, "worker thread panicked"),
            Self::Io(err) => write!(f, "io error: {err}"),
            Self::BufferRegister(msg) => write!(f, "buffer registration failed: {msg}"),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Listen(err) | Self::Io(err) => Some(err),
            _ => None,
        }
    }
}

impl From<std::io::Error> for Error {
    fn from(value: std::io::Error) -> Self {
        Self::Io(value)
    }
}

/// Convenient result alias.
pub type Result<T> = std::result::Result<T, Error>;
