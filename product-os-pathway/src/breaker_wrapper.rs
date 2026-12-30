use crate::{
    BreakerPermit, BreakerRejection, CircuitBreaker, RequestContext, Service, ServiceWrapper,
};
use pin_project_lite::pin_project;
use std::{
    future::Future,
    pin::Pin,
    task::{Context, Poll},
};

/// The effect of a completed call on the breaker.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BreakerOutcome {
    /// Count the result as a success.
    Success,
    /// Count the result as a failure.
    Failure,
    /// Do not count the result, while releasing any probe slot.
    Ignore,
}

/// An open circuit or an error from the wrapped service.
#[derive(Debug, Eq, PartialEq)]
pub enum BreakerExecutionError<E> {
    /// The breaker rejected admission.
    Rejected(BreakerRejection),
    /// The wrapped service failed.
    Inner(E),
}

/// Wrap a service with a shared circuit breaker and explicit result classifier.
///
/// The classifier receives the completed inner result before it is returned.
/// Dropped futures and panics are neutral. Admission happens on the first poll.
/// The breaker covers the service future, not a response body consumed later.
#[derive(Clone, Debug)]
pub struct CircuitBreakerWrapper<C> {
    breaker: CircuitBreaker,
    classify: C,
}
impl<C> CircuitBreakerWrapper<C> {
    /// Use the supplied shared breaker and classifier.
    pub fn new(breaker: CircuitBreaker, classify: C) -> Self {
        Self { breaker, classify }
    }
}
impl<S, C: Clone> ServiceWrapper<S> for CircuitBreakerWrapper<C> {
    type Service = CircuitBreakerService<S, C>;
    fn wrap(&self, inner: S) -> Self::Service {
        CircuitBreakerService {
            inner,
            breaker: self.breaker.clone(),
            classify: self.classify.clone(),
        }
    }
}

/// Service wrapped by [`CircuitBreakerWrapper`].
#[derive(Clone, Debug)]
pub struct CircuitBreakerService<S, C> {
    inner: S,
    breaker: CircuitBreaker,
    classify: C,
}

pin_project! {
    /// The in-flight breaker admission and service execution.
    pub struct CircuitBreakerFuture<'a, Request, S, C>
    where Request: 'a, S: Service<Request>, S: 'a, C: 'a {
        service: &'a S,
        breaker: &'a CircuitBreaker,
        classify: &'a C,
        request: Option<Request>,
        context: &'a RequestContext,
        finished: bool,
        #[pin]
        future: Option<S::Future<'a>>,
        // Drop the inner future before returning its probe slot.
        permit: Option<BreakerPermit>,
    }
}
impl<'a, Request: 'a, S, C> Future for CircuitBreakerFuture<'a, Request, S, C>
where
    S: Service<Request> + 'a,
    C: Fn(&Result<S::Response, S::Error>) -> BreakerOutcome + 'a,
{
    type Output = Result<S::Response, BreakerExecutionError<S::Error>>;
    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        let mut this = self.project();
        assert!(!*this.finished, "breaker future polled after completion");
        if this.permit.is_none() {
            match this.breaker.try_acquire() {
                Ok(permit) => *this.permit = Some(permit),
                Err(error) => {
                    this.request.take();
                    *this.finished = true;
                    return Poll::Ready(Err(BreakerExecutionError::Rejected(error)));
                }
            }
            this.future.set(Some(this.service.execute(
                this.request.take().expect("request available"),
                this.context,
            )));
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
                let outcome = (this.classify)(&result);
                this.future.set(None);
                let permit = this.permit.take().expect("breaker permit held");
                match outcome {
                    BreakerOutcome::Success => permit.success(),
                    BreakerOutcome::Failure => permit.failure(),
                    BreakerOutcome::Ignore => drop(permit),
                }
                *this.finished = true;
                Poll::Ready(result.map_err(BreakerExecutionError::Inner))
            }
        }
    }
}
impl<Request, S, C> Service<Request> for CircuitBreakerService<S, C>
where
    S: Service<Request>,
    C: Fn(&Result<S::Response, S::Error>) -> BreakerOutcome,
{
    type Response = S::Response;
    type Error = BreakerExecutionError<S::Error>;
    type Future<'a>
        = CircuitBreakerFuture<'a, Request, S, C>
    where
        Self: 'a,
        Request: 'a;
    fn execute<'a>(&'a self, request: Request, context: &'a RequestContext) -> Self::Future<'a>
    where
        Request: 'a,
    {
        CircuitBreakerFuture {
            service: &self.inner,
            breaker: &self.breaker,
            classify: &self.classify,
            request: Some(request),
            context,
            finished: false,
            future: None,
            permit: None,
        }
    }
}
