use crate::AdmissionError;
use std::{error::Error, fmt};

/// Framework failures and a service's own error without mandatory boxing.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ExecutionError<E> {
    /// The cancellation scope was cancelled.
    Cancelled,
    /// A configured deadline elapsed.
    DeadlineExceeded,
    /// Admission rejected the request due to resource limits.
    Overloaded,
    /// Admission failed for another reason, such as closure or invalid weight.
    Admission(AdmissionError),
    /// The underlying service returned an error.
    Inner(E),
}

impl<E> ExecutionError<E> {
    /// Convert only the service-specific error.
    pub fn map_inner<F>(self, f: impl FnOnce(E) -> F) -> ExecutionError<F> {
        match self {
            Self::Cancelled => ExecutionError::Cancelled,
            Self::DeadlineExceeded => ExecutionError::DeadlineExceeded,
            Self::Overloaded => ExecutionError::Overloaded,
            Self::Admission(error) => ExecutionError::Admission(error),
            Self::Inner(error) => ExecutionError::Inner(f(error)),
        }
    }
}

impl<E: fmt::Display> fmt::Display for ExecutionError<E> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Cancelled => f.write_str("execution cancelled"),
            Self::DeadlineExceeded => f.write_str("deadline exceeded"),
            Self::Overloaded => f.write_str("admission rejected"),
            Self::Admission(error) => write!(f, "admission failed: {error}"),
            Self::Inner(error) => write!(f, "service failed: {error}"),
        }
    }
}

impl<E: Error + 'static> Error for ExecutionError<E> {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Admission(error) => Some(error),
            Self::Inner(error) => Some(error),
            _ => None,
        }
    }
}
