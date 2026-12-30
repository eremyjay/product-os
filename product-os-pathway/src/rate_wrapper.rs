use crate::{
    FixedWindow, RateError, RateOutcome, RequestContext, Service, ServiceWrapper, TokenBucket,
};
use pin_project_lite::pin_project;
use std::{
    future::Future,
    pin::Pin,
    task::{Context, Poll},
    time::Duration,
};

/// Non-blocking weighted rate admission used by [`RateLimitWrapper`].
pub trait RateControl {
    /// Deduct `cost` or return a rejection with a retry estimate.
    fn try_acquire(&self, cost: u64) -> Result<RateOutcome, RateError>;
}
impl RateControl for FixedWindow {
    fn try_acquire(&self, cost: u64) -> Result<RateOutcome, RateError> {
        FixedWindow::try_acquire(self, cost)
    }
}
impl RateControl for TokenBucket {
    fn try_acquire(&self, cost: u64) -> Result<RateOutcome, RateError> {
        TokenBucket::try_acquire(self, cost)
    }
}

/// Failure from rate admission or the inner service.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RateExecutionError<E> {
    /// Capacity is unavailable; a missing delay exceeds `Duration`'s range.
    Limited { retry_after: Option<Duration> },
    /// Rate configuration or clock error.
    Rate(RateError),
    /// The inner service failed after the charge.
    Inner(E),
}
impl<E: std::fmt::Display> std::fmt::Display for RateExecutionError<E> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Limited { .. } => f.write_str("rate limit exceeded"),
            Self::Rate(error) => write!(f, "rate control failed: {error}"),
            Self::Inner(error) => write!(f, "service failed: {error}"),
        }
    }
}
impl<E: std::error::Error + 'static> std::error::Error for RateExecutionError<E> {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Rate(error) => Some(error),
            Self::Inner(error) => Some(error),
            Self::Limited { .. } => None,
        }
    }
}

/// Reject-only rate wrapper with a fixed cost per request.
///
/// A charge occurs once, on first poll, before invoking the inner service. It
/// is not refunded if later work fails or is cancelled. ServiceWrapper position determines
/// whether a downstream concurrency rejection consumes rate capacity.
#[derive(Clone, Debug)]
pub struct RateLimitWrapper<R> {
    rate: R,
    cost: u64,
}
impl<R> RateLimitWrapper<R> {
    /// Construct a wrapper using the given rate control and request cost.
    pub fn new(rate: R, cost: u64) -> Self {
        Self { rate, cost }
    }
}
impl<S, R: Clone> ServiceWrapper<S> for RateLimitWrapper<R> {
    type Service = RateLimit<S, R>;
    fn wrap(&self, inner: S) -> Self::Service {
        RateLimit {
            inner,
            rate: self.rate.clone(),
            cost: self.cost,
        }
    }
}

/// Service produced by [`RateLimitWrapper`].
#[derive(Clone)]
pub struct RateLimit<S, R> {
    inner: S,
    rate: R,
    cost: u64,
}

pin_project! {
    /// Future returned by a rate-limited service.
    pub struct RateLimitFuture<'a, Request, S, R>
    where Request: 'a, S: Service<Request>, S: 'a, R: RateControl, R: 'a {
        service: &'a S,
        rate: &'a R,
        request: Option<Request>,
        context: &'a RequestContext,
        cost: u64,
        charged: bool,
        finished: bool,
        #[pin]
        future: Option<S::Future<'a>>,
    }
}

impl<'a, Request: 'a, S: Service<Request> + 'a, R: RateControl + 'a> Future
    for RateLimitFuture<'a, Request, S, R>
{
    type Output = Result<S::Response, RateExecutionError<S::Error>>;

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        let mut this = self.project();
        assert!(!*this.finished, "rate future polled after completion");
        if !*this.charged {
            match this.rate.try_acquire(*this.cost) {
                Ok(RateOutcome::Granted { .. }) => *this.charged = true,
                Ok(RateOutcome::Limited { retry_after }) => {
                    this.request.take();
                    *this.finished = true;
                    return Poll::Ready(Err(RateExecutionError::Limited { retry_after }));
                }
                Err(error) => {
                    this.request.take();
                    *this.finished = true;
                    return Poll::Ready(Err(RateExecutionError::Rate(error)));
                }
            }
        }
        if this.future.as_mut().as_pin_mut().is_none() {
            let request = this
                .request
                .take()
                .expect("request available before invocation");
            this.future
                .set(Some(this.service.execute(request, this.context)));
        }
        match this
            .future
            .as_mut()
            .as_pin_mut()
            .expect("inner future initialized")
            .poll(cx)
        {
            Poll::Pending => Poll::Pending,
            Poll::Ready(result) => {
                this.future.set(None);
                *this.finished = true;
                Poll::Ready(result.map_err(RateExecutionError::Inner))
            }
        }
    }
}

impl<Request, S, R> Service<Request> for RateLimit<S, R>
where
    S: Service<Request>,
    R: RateControl,
{
    type Response = S::Response;
    type Error = RateExecutionError<S::Error>;
    type Future<'a>
        = RateLimitFuture<'a, Request, S, R>
    where
        Self: 'a,
        Request: 'a;
    fn execute<'a>(&'a self, request: Request, context: &'a RequestContext) -> Self::Future<'a>
    where
        Request: 'a,
    {
        RateLimitFuture {
            service: &self.inner,
            rate: &self.rate,
            request: Some(request),
            context,
            cost: self.cost,
            charged: false,
            finished: false,
            future: None,
        }
    }
}
