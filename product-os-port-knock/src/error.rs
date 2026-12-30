//! Error types used by port-knock configuration, authentication, and runtime.

use std::path::PathBuf;

/// Result type for this crate.
pub type Result<T> = std::result::Result<T, Error>;

/// Errors returned by the port-knock service.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// Configuration failed validation.
    #[error("invalid configuration: {0}")]
    InvalidConfig(String),
    /// Configuration or state-file IO failed.
    #[error("I/O error at {path}: {source}")]
    Io {
        /// File or directory involved in the operation.
        path: PathBuf,
        /// Underlying I/O error.
        #[source]
        source: std::io::Error,
    },
    /// A durable state file could not be decoded.
    #[error("state file is corrupt: {0}")]
    CorruptState(String),
    /// The durable replay store reached its configured capacity.
    #[error("replay store is full")]
    ReplayStoreFull,
    /// Authentication failed without exposing a detailed reason to a caller.
    #[error("authentication failed")]
    Authentication,
    /// A credential's secret could not be loaded safely.
    #[error("credential secret is invalid: {0}")]
    InvalidSecret(String),
    /// A required platform facility is not present.
    #[error("required platform facility is unavailable: {0}")]
    Unavailable(String),
    /// The daemon or a state-maintenance command already owns the state lock.
    #[error("port-knock daemon state is currently locked")]
    AlreadyRunning,
    /// The requested firewall operation failed.
    #[error("firewall operation failed: {0}")]
    Firewall(String),
    /// An external command could not be started or completed successfully.
    #[error("command {program} failed: {details}")]
    Command {
        /// Program invoked.
        program: String,
        /// Exit status or spawn failure.
        details: String,
    },
}

impl Error {
    /// Create an I/O error with its associated path.
    pub fn io(path: impl Into<PathBuf>, source: std::io::Error) -> Self {
        Self::Io {
            path: path.into(),
            source,
        }
    }
}
