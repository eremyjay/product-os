//! FFI-safe error type for the models facade.

use std::fmt;

/// Error from the models FFI facade (string message for FFI).
#[derive(Debug)]
#[cfg_attr(feature = "ffi", derive(uniffi::Error))]
pub enum ModelsFfiError {
    /// Load failed (model path, format, or backend).
    Load {
        /// Human-readable error message.
        message: String,
    },
    /// Inference or generation failed.
    Inference {
        /// Human-readable error message.
        message: String,
    },
    /// Unsupported format, backend, or operation.
    Unsupported {
        /// Human-readable error message.
        message: String,
    },
    /// Generic failure (backend or invalid input).
    Failed {
        /// Human-readable error message.
        message: String,
    },
}

impl fmt::Display for ModelsFfiError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ModelsFfiError::Load { message } => write!(f, "Load: {}", message),
            ModelsFfiError::Inference { message } => write!(f, "Inference: {}", message),
            ModelsFfiError::Unsupported { message } => write!(f, "Unsupported: {}", message),
            ModelsFfiError::Failed { message } => write!(f, "{}", message),
        }
    }
}

impl std::error::Error for ModelsFfiError {}
