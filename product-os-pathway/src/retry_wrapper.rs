use crate::{
    execute_retry, AttemptBudget, LocalBoxFuture, Replay, RequestContext, RetryConfig, RetryError,
    SendBoxFuture, Service, ServiceWrapper, Timer,
};
use std::time::Duration;

/// Retry wrapper for local or non-`Send` services.
///
/// Every invocation allocates one boxed orchestration future. Cloned budgets
/// are shared across requests and wrapper applications and do not refill. The
/// replay policy is the caller's assertion of request safety. Place admission
/// or breaker wrappers inside this wrapper to apply them to each attempt. Backoff,
/// cancellation, deadlines and reservations follow [`execute_retry`].
/// Nested retry and hedge wrappers sharing a budget reserve independently, so
/// one downstream call can consume multiple units.
#[derive(Clone, Debug)]
pub struct RetryWrapper<T, P, C, J> {
    timer: T,
    replay: P,
    budget: AttemptBudget,
    config: RetryConfig,
    classify: C,
    jitter: J,
}
impl<T, P, C, J> RetryWrapper<T, P, C, J> {
    /// Configure the timer, replay policy, budget, bounds, classifier and jitter.
    pub fn new(
        timer: T,
        replay: P,
        budget: AttemptBudget,
        config: RetryConfig,
        classify: C,
        jitter: J,
    ) -> Self {
        Self {
            timer,
            replay,
            budget,
            config,
            classify,
            jitter,
        }
    }
}
/// Service produced by [`RetryWrapper`].
#[derive(Clone, Debug)]
pub struct Retry<S, T, P, C, J> {
    inner: S,
    timer: T,
    replay: P,
    budget: AttemptBudget,
    config: RetryConfig,
    classify: C,
    jitter: J,
}
impl<S, T: Clone, P: Clone, C: Clone, J: Clone> ServiceWrapper<S> for RetryWrapper<T, P, C, J> {
    type Service = Retry<S, T, P, C, J>;
    fn wrap(&self, inner: S) -> Self::Service {
        Retry {
            inner,
            timer: self.timer.clone(),
            replay: self.replay.clone(),
            budget: self.budget.clone(),
            config: self.config,
            classify: self.classify.clone(),
            jitter: self.jitter.clone(),
        }
    }
}
impl<Request, S, T, P, C, J> Service<Request> for Retry<S, T, P, C, J>
where
    S: Service<Request>,
    T: Timer,
    P: Replay<Request>,
    C: Fn(&S::Error) -> bool,
    J: Fn(Duration, usize) -> Duration,
{
    type Response = S::Response;
    type Error = RetryError<S::Error>;
    type Future<'a>
        = LocalBoxFuture<'a, Result<Self::Response, Self::Error>>
    where
        Self: 'a,
        Request: 'a;
    fn execute<'a>(&'a self, request: Request, context: &'a RequestContext) -> Self::Future<'a>
    where
        Request: 'a,
    {
        Box::pin(execute_retry(
            &self.inner,
            request,
            context,
            &self.timer,
            &self.budget,
            self.config,
            &self.replay,
            &self.classify,
            &self.jitter,
        ))
    }
}

/// Sendable variant of [`RetryWrapper`], with the same budget and replay semantics.
///
/// The request, inner response, error and futures must be `Send`; the inner service,
/// timer, replay policy, classifier and jitter must be `Sync`.
/// The higher-ranked associated-future bounds may require a `'static` request
/// type; use [`RetryWrapper`] when a borrowed request does not satisfy them.
#[derive(Clone, Debug)]
pub struct SendRetryWrapper<T, P, C, J>(RetryWrapper<T, P, C, J>);
impl<T, P, C, J> SendRetryWrapper<T, P, C, J> {
    /// Configure the timer, replay policy, budget, bounds, classifier and jitter.
    pub fn new(
        timer: T,
        replay: P,
        budget: AttemptBudget,
        config: RetryConfig,
        classify: C,
        jitter: J,
    ) -> Self {
        Self(RetryWrapper::new(
            timer, replay, budget, config, classify, jitter,
        ))
    }
}
/// Service produced by [`SendRetryWrapper`].
#[derive(Clone, Debug)]
pub struct SendRetry<S, T, P, C, J>(Retry<S, T, P, C, J>);
impl<S, T: Clone, P: Clone, C: Clone, J: Clone> ServiceWrapper<S> for SendRetryWrapper<T, P, C, J> {
    type Service = SendRetry<S, T, P, C, J>;
    fn wrap(&self, inner: S) -> Self::Service {
        SendRetry(self.0.wrap(inner))
    }
}
impl<Request, S, T, P, C, J> Service<Request> for SendRetry<S, T, P, C, J>
where
    Request: Send,
    S: Service<Request> + Sync,
    S::Error: Send,
    S::Response: Send,
    for<'a> S::Future<'a>: Send,
    T: Timer + Sync,
    for<'a> T::Sleep<'a>: Send,
    P: Replay<Request> + Sync,
    C: Fn(&S::Error) -> bool + Sync,
    J: Fn(Duration, usize) -> Duration + Sync,
{
    type Response = S::Response;
    type Error = RetryError<S::Error>;
    type Future<'a>
        = SendBoxFuture<'a, Result<Self::Response, Self::Error>>
    where
        Self: 'a,
        Request: 'a;
    fn execute<'a>(&'a self, request: Request, context: &'a RequestContext) -> Self::Future<'a>
    where
        Request: 'a,
    {
        let retry = &self.0;
        Box::pin(execute_retry(
            &retry.inner,
            request,
            context,
            &retry.timer,
            &retry.budget,
            retry.config,
            &retry.replay,
            &retry.classify,
            &retry.jitter,
        ))
    }
}
