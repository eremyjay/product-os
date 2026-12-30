use crate::{
    execute_hedged, AttemptBudget, HedgeError, LocalBoxFuture, Replay, RequestContext,
    SendBoxFuture, Service, ServiceWrapper, Timer,
};
use std::time::Duration;

/// Opt-in hedging wrapper for local or non-`Send` services.
///
/// Each execution allocates one boxed orchestration future. The cloned budget
/// is shared across wrapper applications and requests and does not refill. The
/// replay policy explicitly asserts that each duplicated request is safe.
/// Place a concurrency or breaker wrapper inside this wrapper to apply it to each
/// attempt. Context cancellation, deadline and loser-drop behavior are the same
/// as [`execute_hedged`]; no task is spawned.
#[derive(Clone, Debug)]
pub struct HedgeWrapper<T, P> {
    timer: T,
    replay: P,
    budget: AttemptBudget,
    delay: Duration,
}
impl<T, P> HedgeWrapper<T, P> {
    /// Configure a timer, replay policy, shared attempt budget and hedge delay.
    pub fn new(timer: T, replay: P, budget: AttemptBudget, delay: Duration) -> Self {
        Self {
            timer,
            replay,
            budget,
            delay,
        }
    }
}
/// Service produced by [`HedgeWrapper`].
#[derive(Clone, Debug)]
pub struct Hedge<S, T, P> {
    inner: S,
    timer: T,
    replay: P,
    budget: AttemptBudget,
    delay: Duration,
}
impl<S, T: Clone, P: Clone> ServiceWrapper<S> for HedgeWrapper<T, P> {
    type Service = Hedge<S, T, P>;
    fn wrap(&self, inner: S) -> Self::Service {
        Hedge {
            inner,
            timer: self.timer.clone(),
            replay: self.replay.clone(),
            budget: self.budget.clone(),
            delay: self.delay,
        }
    }
}
impl<Request, S, T, P> Service<Request> for Hedge<S, T, P>
where
    S: Service<Request>,
    T: Timer,
    P: Replay<Request>,
{
    type Response = S::Response;
    type Error = HedgeError<S::Error>;
    type Future<'a>
        = LocalBoxFuture<'a, Result<Self::Response, Self::Error>>
    where
        Self: 'a,
        Request: 'a;
    fn execute<'a>(&'a self, request: Request, context: &'a RequestContext) -> Self::Future<'a>
    where
        Request: 'a,
    {
        Box::pin(execute_hedged(
            &self.inner,
            request,
            context,
            &self.timer,
            &self.budget,
            self.delay,
            &self.replay,
        ))
    }
}

/// Sendable variant of [`HedgeWrapper`], for executors requiring `Send` futures.
///
/// It has the same budget, replay and allocation semantics as [`HedgeWrapper`].
/// Its service implementation requires a `Send` request, response, error,
/// inner future and timer sleep, and `Sync` service, timer and replay policy.
/// The higher-ranked associated-future bounds may require a `'static` request
/// type; use [`HedgeWrapper`] when a borrowed request does not satisfy them.
#[derive(Clone, Debug)]
pub struct SendHedgeWrapper<T, P>(HedgeWrapper<T, P>);
impl<T, P> SendHedgeWrapper<T, P> {
    /// Configure a timer, replay policy, shared attempt budget and hedge delay.
    pub fn new(timer: T, replay: P, budget: AttemptBudget, delay: Duration) -> Self {
        Self(HedgeWrapper::new(timer, replay, budget, delay))
    }
}
/// Service produced by [`SendHedgeWrapper`].
#[derive(Clone, Debug)]
pub struct SendHedge<S, T, P>(Hedge<S, T, P>);
impl<S, T: Clone, P: Clone> ServiceWrapper<S> for SendHedgeWrapper<T, P> {
    type Service = SendHedge<S, T, P>;
    fn wrap(&self, inner: S) -> Self::Service {
        SendHedge(self.0.wrap(inner))
    }
}
impl<Request, S, T, P> Service<Request> for SendHedge<S, T, P>
where
    Request: Send,
    S: Service<Request> + Sync,
    S::Error: Send,
    S::Response: Send,
    for<'a> S::Future<'a>: Send,
    T: Timer + Sync,
    for<'a> T::Sleep<'a>: Send,
    P: Replay<Request> + Sync,
{
    type Response = S::Response;
    type Error = HedgeError<S::Error>;
    type Future<'a>
        = SendBoxFuture<'a, Result<Self::Response, Self::Error>>
    where
        Self: 'a,
        Request: 'a;
    fn execute<'a>(&'a self, request: Request, context: &'a RequestContext) -> Self::Future<'a>
    where
        Request: 'a,
    {
        let hedge = &self.0;
        Box::pin(execute_hedged(
            &hedge.inner,
            request,
            context,
            &hedge.timer,
            &hedge.budget,
            hedge.delay,
            &hedge.replay,
        ))
    }
}
