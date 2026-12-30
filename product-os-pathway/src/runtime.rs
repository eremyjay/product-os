use std::{future::Future, time::Instant};

/// Supplies wakeable monotonic timers without selecting a runtime in the core.
pub trait Timer {
    /// Future that completes at or after the requested deadline.
    type Sleep<'a>: Future<Output = ()> + 'a
    where
        Self: 'a;

    /// Create a timer that wakes when the deadline has elapsed.
    fn sleep_until(&self, deadline: Instant) -> Self::Sleep<'_>;
}

/// Failure of a spawned task.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TaskError {
    /// The runtime cancelled the task.
    Cancelled,
    /// The task panicked.
    Panicked,
}

impl std::fmt::Display for TaskError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Cancelled => "task cancelled",
            Self::Panicked => "task panicked",
        })
    }
}

impl std::error::Error for TaskError {}

/// Spawns owned, sendable work on a runtime.
pub trait Spawn {
    /// Spawn a task and return a future for its result.
    ///
    /// Work and its output must satisfy the runtime's thread and lifetime
    /// requirements. Dropping the returned handle may detach the task; consult
    /// the implementation's documentation.
    fn spawn<F>(
        &self,
        future: F,
    ) -> impl Future<Output = Result<F::Output, TaskError>> + Send + 'static
    where
        F: Future + Send + 'static,
        F::Output: Send + 'static;
}

/// Tokio timer and task integration.
///
/// Methods must be called from an active Tokio runtime. Dropping a spawned
/// task's returned handle detaches the task rather than cancelling it.
#[cfg(feature = "tokio-runtime")]
#[derive(Clone, Copy, Debug, Default)]
pub struct TokioRuntime;

#[cfg(feature = "tokio-runtime")]
impl Timer for TokioRuntime {
    type Sleep<'a> = tokio::time::Sleep;

    fn sleep_until(&self, deadline: Instant) -> Self::Sleep<'_> {
        tokio::time::sleep_until(tokio::time::Instant::from_std(deadline))
    }
}

#[cfg(feature = "tokio-runtime")]
impl Spawn for TokioRuntime {
    fn spawn<F>(
        &self,
        future: F,
    ) -> impl Future<Output = Result<F::Output, TaskError>> + Send + 'static
    where
        F: Future + Send + 'static,
        F::Output: Send + 'static,
    {
        let handle = tokio::spawn(future);
        async move {
            handle.await.map_err(|error| {
                if error.is_cancelled() {
                    TaskError::Cancelled
                } else {
                    TaskError::Panicked
                }
            })
        }
    }
}
