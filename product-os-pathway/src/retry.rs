use crate::{
    execute::sleep_until_with_context, execute_with_context, ExecutionError, RequestContext,
    Service, Timer,
};
use std::{
    fmt,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
    time::{Duration, Instant},
};

/// A shared, non-refilling budget for attempts, including initial calls.
///
/// Clones share one atomic counter. Reserving is irreversible, including when
/// cancellation occurs before a reserved attempt invokes its service. This
/// conservative accounting bounds amplification across concurrent executions.
#[derive(Clone, Debug)]
pub struct AttemptBudget {
    remaining: Arc<AtomicUsize>,
}
impl AttemptBudget {
    /// Create a budget containing at most `attempts` reservations.
    pub fn new(attempts: usize) -> Self {
        Self {
            remaining: Arc::new(AtomicUsize::new(attempts)),
        }
    }
    /// Reserve one attempt, returning false when exhausted.
    pub fn try_reserve(&self) -> bool {
        self.remaining
            .fetch_update(Ordering::AcqRel, Ordering::Acquire, |n| n.checked_sub(1))
            .is_ok()
    }
    /// Number of reservations remaining at the instant of this observation.
    pub fn remaining(&self) -> usize {
        self.remaining.load(Ordering::Acquire)
    }
}

/// Explicitly decides whether a request can be reproduced for another attempt.
/// Implementations must only return a request when replay is safe for the
/// application, including its idempotency and body semantics.
pub trait Replay<Request> {
    /// Construct a replay before the current request is consumed, or decline.
    fn replay(&self, request: &Request) -> Option<Request>;
}
impl<Request, F: Fn(&Request) -> Option<Request>> Replay<Request> for F {
    fn replay(&self, request: &Request) -> Option<Request> {
        self(request)
    }
}
/// Replay policy that always declines, suitable for unsafe or unknown requests.
#[derive(Clone, Copy, Debug, Default)]
pub struct NeverReplay;
impl<Request> Replay<Request> for NeverReplay {
    fn replay(&self, _: &Request) -> Option<Request> {
        None
    }
}

/// Per-execution attempt and exponential backoff bounds.
#[derive(Clone, Copy, Debug)]
pub struct RetryConfig {
    max_attempts: usize,
    initial_backoff: Duration,
    max_backoff: Duration,
}
impl RetryConfig {
    /// Create a configuration. `max_attempts` includes the initial call.
    pub fn new(
        max_attempts: usize,
        initial_backoff: Duration,
        max_backoff: Duration,
    ) -> Result<Self, RetryConfigError> {
        if max_attempts == 0 || initial_backoff > max_backoff {
            return Err(RetryConfigError);
        }
        Ok(Self {
            max_attempts,
            initial_backoff,
            max_backoff,
        })
    }
}
/// Invalid retry configuration.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RetryConfigError;
impl fmt::Display for RetryConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("retry attempts must be positive and initial backoff must not exceed maximum")
    }
}
impl std::error::Error for RetryConfigError {}

/// Outcome of retry orchestration.
#[derive(Debug, Eq, PartialEq)]
pub enum RetryError<E> {
    /// Context or service failure; the final service error is preserved.
    Execution(ExecutionError<E>),
    /// No attempt reservation was available. The previous error, if any, is retained.
    BudgetExhausted {
        /// Last retryable service error.
        last_error: Option<E>,
    },
    /// The backoff deadline could not be represented by the monotonic clock.
    BackoffOverflow {
        /// Last retryable service error.
        last_error: E,
    },
}

/// Execute bounded sequential attempts with explicit replay and error policies.
///
/// `jitter` receives the exponential backoff and the completed attempt count;
/// its output is capped at the configured maximum. Supply independent entropy
/// when randomized jitter is required. The same context covers each attempt and
/// backoff, with cancellation and deadline taking precedence over completion.
/// A replay is prepared before the current request is consumed; it is discarded
/// on success, non-retryable errors, or exhausted per-call attempts. No work is
/// spawned. Dropping the returned future drops the active attempt or sleep.
#[allow(clippy::too_many_arguments)]
pub async fn execute_retry<S, Request, T, P, C, J>(
    service: &S,
    mut request: Request,
    context: &RequestContext,
    timer: &T,
    budget: &AttemptBudget,
    config: RetryConfig,
    replay: &P,
    should_retry: C,
    jitter: J,
) -> Result<S::Response, RetryError<S::Error>>
where
    S: Service<Request>,
    T: Timer,
    P: Replay<Request>,
    C: Fn(&S::Error) -> bool,
    J: Fn(Duration, usize) -> Duration,
{
    let mut last_error = None;
    let mut backoff = config.initial_backoff;
    for attempt in 1..=config.max_attempts {
        if context.is_cancelled() {
            return Err(RetryError::Execution(ExecutionError::Cancelled));
        }
        if context.is_expired_at(Instant::now()) {
            return Err(RetryError::Execution(ExecutionError::DeadlineExceeded));
        }
        if !budget.try_reserve() {
            return Err(RetryError::BudgetExhausted { last_error });
        }
        let next = if attempt < config.max_attempts {
            replay.replay(&request)
        } else {
            None
        };
        match execute_with_context(service, request, context, timer).await {
            Ok(response) => return Ok(response),
            Err(ExecutionError::Inner(error)) => {
                let Some(next_request) = next.filter(|_| should_retry(&error)) else {
                    return Err(RetryError::Execution(ExecutionError::Inner(error)));
                };
                if budget.remaining() == 0 {
                    return Err(RetryError::BudgetExhausted {
                        last_error: Some(error),
                    });
                }
                let delay = jitter(backoff, attempt).min(config.max_backoff);
                let Some(until) = Instant::now().checked_add(delay) else {
                    return Err(RetryError::BackoffOverflow { last_error: error });
                };
                match sleep_until_with_context(context, timer, until).await {
                    Ok(()) => {}
                    Err(ExecutionError::Cancelled) => {
                        return Err(RetryError::Execution(ExecutionError::Cancelled))
                    }
                    Err(ExecutionError::DeadlineExceeded) => {
                        return Err(RetryError::Execution(ExecutionError::DeadlineExceeded))
                    }
                    Err(ExecutionError::Overloaded) => {
                        return Err(RetryError::Execution(ExecutionError::Overloaded))
                    }
                    Err(ExecutionError::Admission(error)) => {
                        return Err(RetryError::Execution(ExecutionError::Admission(error)))
                    }
                    Err(ExecutionError::Inner(never)) => match never {},
                }
                request = next_request;
                last_error = Some(error);
                backoff = backoff.saturating_mul(2).min(config.max_backoff);
            }
            Err(error) => return Err(RetryError::Execution(error)),
        }
    }
    unreachable!("positive retry bound always returns on the final attempt")
}
