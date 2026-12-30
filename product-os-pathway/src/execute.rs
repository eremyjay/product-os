use crate::{
    service_fn, AdmissionError, AdmissionPolicy, Cancelled, ConcurrencyLimit, ExecutionError,
    Priority, PriorityConcurrencyLimit, RequestContext, Service, Timer,
};
use std::{
    convert::Infallible,
    future::{poll_fn, Future},
    pin::Pin,
    task::{Context, Poll},
    time::Instant,
};

fn poll_controls<E, F: Future<Output = ()>>(
    cancelled: Pin<&mut Option<Cancelled<'_>>>,
    deadline: Pin<&mut Option<F>>,
    deadline_at: Option<Instant>,
    cx: &mut Context<'_>,
) -> Poll<ExecutionError<E>> {
    if let Some(cancelled) = cancelled.as_pin_mut() {
        if cancelled.poll(cx).is_ready() {
            return Poll::Ready(ExecutionError::Cancelled);
        }
    }
    if deadline_at.is_some_and(|at| Instant::now() >= at) {
        return Poll::Ready(ExecutionError::DeadlineExceeded);
    }
    if let Some(deadline) = deadline.as_pin_mut() {
        if deadline.poll(cx).is_ready() {
            return Poll::Ready(ExecutionError::DeadlineExceeded);
        }
    }
    Poll::Pending
}

// Match `execute_with_context`'s control checks around a lazily created timer.
pub(crate) async fn sleep_until_with_context<T: Timer>(
    context: &RequestContext,
    timer: &T,
    until: Instant,
) -> Result<(), ExecutionError<Infallible>> {
    if context.is_cancelled() {
        return Err(ExecutionError::Cancelled);
    }
    if context.is_expired_at(Instant::now()) {
        return Err(ExecutionError::DeadlineExceeded);
    }
    let deadline_at = context.deadline();
    let mut cancelled = std::pin::pin!(context.cancellation().map(|token| token.cancelled()));
    let mut deadline = std::pin::pin!(deadline_at.map(|at| timer.sleep_until(at)));
    poll_fn(
        |cx| match poll_controls(cancelled.as_mut(), deadline.as_mut(), deadline_at, cx) {
            Poll::Ready(error) => Poll::Ready(Err(error)),
            Poll::Pending => Poll::Ready(Ok(())),
        },
    )
    .await?;
    let mut sleep = std::pin::pin!(None::<T::Sleep<'_>>);
    poll_fn(|cx| {
        if let Poll::Ready(error) =
            poll_controls(cancelled.as_mut(), deadline.as_mut(), deadline_at, cx)
        {
            return Poll::Ready(Err(error));
        }
        if sleep.as_mut().as_pin_mut().is_none() {
            sleep.as_mut().set(Some(timer.sleep_until(until)));
        }
        sleep
            .as_mut()
            .as_pin_mut()
            .expect("backoff timer initialized")
            .poll(cx)
            .map(Ok)
    })
    .await
}

/// Execute a service while observing the context's cancellation and deadline.
///
/// Cancellation is checked first, then the deadline, then the service. This
/// ordering applies when multiple outcomes are ready on the same poll. A
/// cancellation or deadline observed before invocation prevents the service
/// from being called. Dropping the returned future drops local work, but cannot
/// guarantee that remote work stops. The deadline covers this service future,
/// not any separately consumed streaming response body.
pub async fn execute_with_context<'a, S, Request, T>(
    service: &'a S,
    request: Request,
    context: &'a RequestContext,
    timer: &'a T,
) -> Result<S::Response, ExecutionError<S::Error>>
where
    S: Service<Request>,
    Request: 'a,
    T: Timer,
{
    if context.is_cancelled() {
        return Err(ExecutionError::Cancelled);
    }
    if context.is_expired_at(Instant::now()) {
        return Err(ExecutionError::DeadlineExceeded);
    }
    let deadline_at = context.deadline();
    let mut cancelled = std::pin::pin!(context.cancellation().map(|token| token.cancelled()));
    let mut deadline = std::pin::pin!(deadline_at.map(|at| timer.sleep_until(at)));

    // Check both controls before constructing a service future, avoiding
    // invocation when the context is already finished.
    poll_fn(
        |cx| match poll_controls(cancelled.as_mut(), deadline.as_mut(), deadline_at, cx) {
            Poll::Ready(error) => Poll::Ready(Err(error)),
            Poll::Pending => Poll::Ready(Ok(())),
        },
    )
    .await?;

    let mut future = std::pin::pin!(service.execute(request, context));
    poll_fn(|cx| {
        if let Poll::Ready(error) =
            poll_controls(cancelled.as_mut(), deadline.as_mut(), deadline_at, cx)
        {
            return Poll::Ready(Err(error));
        }
        future
            .as_mut()
            .poll(cx)
            .map(|result| result.map_err(ExecutionError::Inner))
    })
    .await
}

/// Acquire concurrency capacity and execute under one context and deadline.
///
/// Cancellation, deadline, admission failure, and service failure are checked
/// in that order when observed together. Queue waiting and service execution
/// share the same deadline. The permit covers the service future, not later
/// consumption of a streaming body. Dropping this future removes a queued
/// waiter or releases its acquired permit.
pub async fn execute_admitted<'a, S, Request, T>(
    service: &'a S,
    request: Request,
    context: &'a RequestContext,
    timer: &'a T,
    limit: &'a ConcurrencyLimit,
    weight: usize,
    policy: AdmissionPolicy,
) -> Result<S::Response, ExecutionError<S::Error>>
where
    S: Service<Request>,
    Request: 'a,
    T: Timer,
{
    let admission = service_fn(|()| async move {
        match policy {
            AdmissionPolicy::Wait => limit.acquire(weight).await,
            AdmissionPolicy::Reject => limit.try_acquire(weight),
        }
    });
    let permit = execute_with_context(&admission, (), context, timer)
        .await
        .map_err(|error| match error {
            ExecutionError::Cancelled => ExecutionError::Cancelled,
            ExecutionError::DeadlineExceeded => ExecutionError::DeadlineExceeded,
            ExecutionError::Overloaded | ExecutionError::Inner(AdmissionError::Overloaded) => {
                ExecutionError::Overloaded
            }
            ExecutionError::Admission(error) | ExecutionError::Inner(error) => {
                ExecutionError::Admission(error)
            }
        })?;
    permit
        .scope(execute_with_context(service, request, context, timer))
        .await
}

/// Acquire a weighted priority permit and execute under one context deadline.
///
/// Queue selection uses the supplied priority and context deadline. A timer or
/// cancellation observed while waiting drops the queued acquisition. The
/// permit covers the service future, not later response-body consumption.
#[allow(clippy::too_many_arguments)] // Mirrors execute_admitted with one priority argument.
pub async fn execute_priority_admitted<'a, S, Request, T>(
    service: &'a S,
    request: Request,
    context: &'a RequestContext,
    timer: &'a T,
    limit: &'a PriorityConcurrencyLimit,
    priority: Priority,
    weight: usize,
    policy: AdmissionPolicy,
) -> Result<S::Response, ExecutionError<S::Error>>
where
    S: Service<Request>,
    Request: 'a,
    T: Timer,
{
    let deadline = context.deadline();
    let admission = service_fn(|()| async move {
        match policy {
            AdmissionPolicy::Wait => limit.acquire(priority, weight, deadline).await,
            AdmissionPolicy::Reject => limit.try_acquire(priority, weight),
        }
    });
    let permit = execute_with_context(&admission, (), context, timer)
        .await
        .map_err(|error| match error {
            ExecutionError::Cancelled => ExecutionError::Cancelled,
            ExecutionError::DeadlineExceeded => ExecutionError::DeadlineExceeded,
            ExecutionError::Overloaded | ExecutionError::Inner(AdmissionError::Overloaded) => {
                ExecutionError::Overloaded
            }
            ExecutionError::Admission(error) | ExecutionError::Inner(error) => {
                ExecutionError::Admission(error)
            }
        })?;
    permit
        .scope(execute_with_context(service, request, context, timer))
        .await
}
