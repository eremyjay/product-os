//! Error types for `product-os-jobs`.

use thiserror::Error;

/// Result alias for the crate.
pub type Result<T> = std::result::Result<T, JobsError>;

/// Errors produced by scheduling and orchestration components.
#[derive(Debug, Error)]
pub enum JobsError {
    /// Returned when a configuration or schedule definition is invalid.
    #[error("invalid schedule: {0}")]
    InvalidSchedule(String),
    /// Returned when a requested resource cannot be found.
    #[error("not found: {0}")]
    NotFound(String),
    /// Returned when a backend operation fails.
    #[error("backend error: {0}")]
    Backend(String),
    /// Returned when dispatching a job fails.
    #[error("dispatch error: {0}")]
    Dispatch(String),
    /// Returned when the queue is at capacity.
    #[error("queue full: {0}")]
    QueueFull(String),
    /// Returned when a duplicate idempotent submission is detected.
    #[error("duplicate submission: {0}")]
    DuplicateSubmission(String),
}
