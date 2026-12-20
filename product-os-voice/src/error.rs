//! Error types for voice synthesis operations.

use std::io;

/// Errors that can occur during voice synthesis or engine operations.
#[derive(Debug, thiserror::Error)]
pub enum VoiceError {
    /// The requested audio format is not supported by the backend.
    #[error("unsupported format: {0}")]
    UnsupportedFormat(String),

    /// An option or parameter was invalid.
    #[error("invalid option: {0}")]
    InvalidOption(String),

    /// Synthesis failed (backend-specific message).
    #[error("synthesis failed: {0}")]
    SynthesisFailed(String),

    /// A backend or engine reported an error.
    #[error("backend error: {0}")]
    BackendError(String),

    /// I/O error (e.g. spawning process, reading output).
    #[error("io error: {0}")]
    Io(#[from] io::Error),

    /// The requested engine name is unknown or not enabled.
    #[error("unknown or disabled engine: {0}")]
    UnknownEngine(String),
}
