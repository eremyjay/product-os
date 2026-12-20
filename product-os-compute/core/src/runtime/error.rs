//! Error types for the compute runtime.

use core::fmt;

/// Failure from a compute device, queue, or kernel operation.
#[derive(Debug)]
pub enum ComputeError {
    /// Operation or backend is not available on this platform or build.
    Unsupported(&'static str),
    /// Caller passed inconsistent sizes or invalid ranges.
    InvalidArgument(&'static str),
    /// NVIDIA CUDA driver or NVRTC reported an error.
    #[cfg(feature = "backend_cuda")]
    Cuda(String),
    /// Apple Metal pipeline or runtime error.
    #[cfg(feature = "backend_metal")]
    Metal(String),
    /// Generic backend message.
    Backend(String),
}

impl fmt::Display for ComputeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ComputeError::Unsupported(s) => write!(f, "unsupported: {s}"),
            ComputeError::InvalidArgument(s) => write!(f, "invalid argument: {s}"),
            #[cfg(feature = "backend_cuda")]
            ComputeError::Cuda(s) => write!(f, "cuda: {s}"),
            #[cfg(feature = "backend_metal")]
            ComputeError::Metal(s) => write!(f, "metal: {s}"),
            ComputeError::Backend(s) => write!(f, "backend: {s}"),
        }
    }
}

impl std::error::Error for ComputeError {}
