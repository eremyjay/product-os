use crate::{
    Acquire, AdmissionError, AdmissionPolicy, ConcurrencyLimit, ExecutionError, Permit,
    RequestContext, Service, ServiceWrapper,
};
use pin_project_lite::pin_project;
use std::{
    future::Future,
    pin::Pin,
    task::{Context, Poll},
};

/// Wrapper that acquires shared weighted concurrency capacity before execution.
///
/// Scope is the inner service future. Place a deadline wrapper outside this wrapper
/// to enforce a deadline while waiting; a deadline wrapper inside it starts only
/// after admission. Response bodies consumed later require their own scope.
#[derive(Clone, Debug)]
pub struct ConcurrencyWrapper {
    limit: ConcurrencyLimit,
    weight: usize,
    policy: AdmissionPolicy,
}
impl ConcurrencyWrapper {
    /// Construct a weighted waiting or rejecting wrapper.
    pub fn new(limit: ConcurrencyLimit, weight: usize, policy: AdmissionPolicy) -> Self {
        Self {
            limit,
            weight,
            policy,
        }
    }
}
impl<S> ServiceWrapper<S> for ConcurrencyWrapper {
    type Service = Concurrency<S>;
    fn wrap(&self, inner: S) -> Self::Service {
        Concurrency {
            inner,
            limit: self.limit.clone(),
            weight: self.weight,
            policy: self.policy,
        }
    }
}

/// Service produced by [`ConcurrencyWrapper`].
#[derive(Clone)]
pub struct Concurrency<S> {
    inner: S,
    limit: ConcurrencyLimit,
    weight: usize,
    policy: AdmissionPolicy,
}

pin_project! {
    /// Future returned by a concurrency-limited service.
    pub struct ConcurrencyFuture<'a, Request, S>
    where Request: 'a, S: Service<Request>, S: 'a {
        service: &'a S,
        limit: &'a ConcurrencyLimit,
        request: Option<Request>,
        context: &'a RequestContext,
        weight: usize,
        policy: AdmissionPolicy,
        finished: bool,
        #[pin]
        acquire: Option<Acquire>,
        #[pin]
        future: Option<S::Future<'a>>,
        // Fields drop in declaration order: inner work must be dropped before
        // its capacity is returned, even when the wrapper itself is dropped.
        permit: Option<Permit>,
    }
}

pub(crate) fn admission_error<E>(error: AdmissionError) -> ExecutionError<E> {
    match error {
        AdmissionError::Overloaded => ExecutionError::Overloaded,
        other => ExecutionError::Admission(other),
    }
}

impl<'a, Request: 'a, S: Service<Request> + 'a> Future for ConcurrencyFuture<'a, Request, S> {
    type Output = Result<S::Response, ExecutionError<S::Error>>;
    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        let mut this = self.project();
        assert!(
            !*this.finished,
            "concurrency future polled after completion"
        );
        if this.permit.is_none() {
            let result = match this.policy {
                AdmissionPolicy::Reject => Poll::Ready(this.limit.try_acquire(*this.weight)),
                AdmissionPolicy::Wait => this
                    .acquire
                    .as_mut()
                    .as_pin_mut()
                    .expect("acquisition exists")
                    .poll(cx),
            };
            match result {
                Poll::Pending => return Poll::Pending,
                Poll::Ready(Err(error)) => {
                    this.acquire.set(None);
                    this.request.take();
                    *this.finished = true;
                    return Poll::Ready(Err(admission_error(error)));
                }
                Poll::Ready(Ok(permit)) => {
                    this.acquire.set(None);
                    *this.permit = Some(permit);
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
                this.permit.take();
                *this.finished = true;
                Poll::Ready(result.map_err(ExecutionError::Inner))
            }
        }
    }
}

impl<Request, S> Service<Request> for Concurrency<S>
where
    S: Service<Request>,
{
    type Response = S::Response;
    type Error = ExecutionError<S::Error>;
    type Future<'a>
        = ConcurrencyFuture<'a, Request, S>
    where
        Self: 'a,
        Request: 'a;
    fn execute<'a>(&'a self, request: Request, context: &'a RequestContext) -> Self::Future<'a>
    where
        Request: 'a,
    {
        ConcurrencyFuture {
            service: &self.inner,
            limit: &self.limit,
            request: Some(request),
            context,
            weight: self.weight,
            policy: self.policy,
            permit: None,
            finished: false,
            acquire: match self.policy {
                AdmissionPolicy::Wait => Some(self.limit.acquire(self.weight)),
                AdmissionPolicy::Reject => None,
            },
            future: None,
        }
    }
}
