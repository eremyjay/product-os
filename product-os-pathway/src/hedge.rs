use crate::{
    execute_with_context, AttemptBudget, ExecutionError, Replay, RequestContext, Service, Timer,
};
use std::{
    future::{poll_fn, Future},
    task::Poll,
    time::{Duration, Instant},
};

/// Result of a hedged execution when no attempt succeeded.
#[derive(Debug, Eq, PartialEq)]
pub enum HedgeError<E> {
    /// Cancellation, deadline, admission or a single service failure.
    Execution(ExecutionError<E>),
    /// Both attempts returned service errors, in primary and hedge order.
    Both {
        /// Error from the primary attempt.
        primary: E,
        /// Error from the hedge attempt.
        hedge: E,
    },
    /// No reservation was available for the initial attempt.
    BudgetExhausted,
    /// The hedge delay could not be represented by the monotonic clock.
    DelayOverflow,
}

enum First<T, E> {
    Result(Result<T, ExecutionError<E>>),
    Delay,
}
enum Winner<T, E> {
    Primary(Result<T, ExecutionError<E>>),
    Hedge(Result<T, ExecutionError<E>>),
}

/// Execute one primary and, when explicitly replayable, at most one hedge.
///
/// A backup starts after `delay`, or immediately if the primary reports a
/// service error first. The first successful response wins; after one service
/// error the other attempt is allowed to complete. If both fail, both errors
/// are returned in primary/hedge order. Context cancellation and deadlines end
/// local polling. At a simultaneous primary completion and delay, the primary
/// wins; after both start, the primary is polled first on a tie.
///
/// Both attempts reserve from the same non-refilling budget as retries. If no
/// hedge reservation is available, the primary continues alone. The replay
/// policy is the caller's explicit assertion that duplicating the request is
/// safe, including idempotency and body semantics. `NeverReplay` disables the
/// hedge. The loser is dropped locally; remote work may need separate
/// cancellation. No task is spawned and responses do not cover later streaming
/// body consumption.
pub async fn execute_hedged<S, Request, T, P>(
    service: &S,
    request: Request,
    context: &RequestContext,
    timer: &T,
    budget: &AttemptBudget,
    delay: Duration,
    replay: &P,
) -> Result<S::Response, HedgeError<S::Error>>
where
    S: Service<Request>,
    T: Timer,
    P: Replay<Request>,
{
    if context.is_cancelled() {
        return Err(HedgeError::Execution(ExecutionError::Cancelled));
    }
    if context.is_expired_at(Instant::now()) {
        return Err(HedgeError::Execution(ExecutionError::DeadlineExceeded));
    }
    let backup = replay.replay(&request);
    let until = if backup.is_some() {
        Some(
            Instant::now()
                .checked_add(delay)
                .ok_or(HedgeError::DelayOverflow)?,
        )
    } else {
        None
    };
    if !budget.try_reserve() {
        return Err(HedgeError::BudgetExhausted);
    }
    let mut primary = std::pin::pin!(execute_with_context(service, request, context, timer));
    let Some(backup) = backup else {
        return primary.await.map_err(HedgeError::Execution);
    };
    let first = {
        let mut sleep = std::pin::pin!(timer.sleep_until(until.expect("backup has delay")));
        poll_fn(|cx| {
            if let Poll::Ready(result) = primary.as_mut().poll(cx) {
                return Poll::Ready(First::Result(result));
            }
            if sleep.as_mut().poll(cx).is_ready() {
                return Poll::Ready(First::Delay);
            }
            Poll::Pending
        })
        .await
    };
    match first {
        First::Result(Ok(response)) => Ok(response),
        First::Result(Err(ExecutionError::Inner(primary_error))) => {
            if !budget.try_reserve() {
                return Err(HedgeError::Execution(ExecutionError::Inner(primary_error)));
            }
            match execute_with_context(service, backup, context, timer).await {
                Ok(response) => Ok(response),
                Err(ExecutionError::Inner(hedge)) => Err(HedgeError::Both {
                    primary: primary_error,
                    hedge,
                }),
                Err(error) => Err(HedgeError::Execution(error)),
            }
        }
        First::Result(Err(error)) => Err(HedgeError::Execution(error)),
        First::Delay => {
            if !budget.try_reserve() {
                return primary.await.map_err(HedgeError::Execution);
            }
            let mut hedge = std::pin::pin!(execute_with_context(service, backup, context, timer));
            let winner = poll_fn(|cx| {
                if let Poll::Ready(result) = primary.as_mut().poll(cx) {
                    return Poll::Ready(Winner::Primary(result));
                }
                if let Poll::Ready(result) = hedge.as_mut().poll(cx) {
                    return Poll::Ready(Winner::Hedge(result));
                }
                Poll::Pending
            })
            .await;
            match winner {
                Winner::Primary(Ok(response)) | Winner::Hedge(Ok(response)) => Ok(response),
                Winner::Primary(Err(ExecutionError::Inner(primary_error))) => match hedge.await {
                    Ok(response) => Ok(response),
                    Err(ExecutionError::Inner(hedge)) => Err(HedgeError::Both {
                        primary: primary_error,
                        hedge,
                    }),
                    Err(error) => Err(HedgeError::Execution(error)),
                },
                Winner::Hedge(Err(ExecutionError::Inner(hedge_error))) => match primary.await {
                    Ok(response) => Ok(response),
                    Err(ExecutionError::Inner(primary)) => Err(HedgeError::Both {
                        primary,
                        hedge: hedge_error,
                    }),
                    Err(error) => Err(HedgeError::Execution(error)),
                },
                Winner::Primary(Err(error)) | Winner::Hedge(Err(error)) => {
                    Err(HedgeError::Execution(error))
                }
            }
        }
    }
}
