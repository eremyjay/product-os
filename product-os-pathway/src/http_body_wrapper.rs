use crate::{
    limit_wrapper::admission_error, Acquire, AdmissionPolicy, ConcurrencyLimit, ExecutionError,
    Permit, PermitBody, RequestContext, Service, ServiceWrapper,
};
use http::Response;
use http_body::Body;
use pin_project_lite::pin_project;
use std::{
    future::Future,
    pin::Pin,
    task::{Context, Poll},
};

/// Acquire capacity before execution and retain it through the HTTP response body.
///
/// Unlike [`crate::ConcurrencyWrapper`], this wrapper transfers the permit to the
/// returned body. Place a deadline wrapper outside it to cover admission and the
/// service future; body consumption needs a separate timeout or cancellation
/// policy. An empty body releases capacity as soon as it is returned.
#[derive(Clone, Debug)]
pub struct BodyConcurrencyWrapper {
    limit: ConcurrencyLimit,
    weight: usize,
    policy: AdmissionPolicy,
}
impl BodyConcurrencyWrapper {
    /// Construct a weighted waiting or rejecting body-scoped wrapper.
    pub fn new(limit: ConcurrencyLimit, weight: usize, policy: AdmissionPolicy) -> Self {
        Self {
            limit,
            weight,
            policy,
        }
    }
}
impl<S> ServiceWrapper<S> for BodyConcurrencyWrapper {
    type Service = BodyConcurrency<S>;
    fn wrap(&self, inner: S) -> Self::Service {
        BodyConcurrency {
            inner,
            limit: self.limit.clone(),
            weight: self.weight,
            policy: self.policy,
        }
    }
}

/// Service produced by [`BodyConcurrencyWrapper`].
#[derive(Clone)]
pub struct BodyConcurrency<S> {
    inner: S,
    limit: ConcurrencyLimit,
    weight: usize,
    policy: AdmissionPolicy,
}

pin_project! {
    /// Future that transfers its permit to the response body on success.
    pub struct BodyConcurrencyFuture<'a, Request, S>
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
        // Drop in-flight work before returning capacity on cancellation.
        permit: Option<Permit>,
    }
}

impl<'a, Request: 'a, B: Body, S: Service<Request, Response = Response<B>> + 'a> Future
    for BodyConcurrencyFuture<'a, Request, S>
{
    type Output = Result<Response<PermitBody<B>>, ExecutionError<S::Error>>;

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        let mut this = self.project();
        assert!(
            !*this.finished,
            "body concurrency future polled after completion"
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
                *this.finished = true;
                let permit = this.permit.take().expect("permit held during execution");
                Poll::Ready(match result {
                    Ok(response) => Ok(response.map(|body| PermitBody::new(body, permit))),
                    Err(error) => {
                        drop(permit);
                        Err(ExecutionError::Inner(error))
                    }
                })
            }
        }
    }
}

impl<Request, B: Body, S: Service<Request, Response = Response<B>>> Service<Request>
    for BodyConcurrency<S>
{
    type Response = Response<PermitBody<B>>;
    type Error = ExecutionError<S::Error>;
    type Future<'a>
        = BodyConcurrencyFuture<'a, Request, S>
    where
        Self: 'a,
        Request: 'a;

    fn execute<'a>(&'a self, request: Request, context: &'a RequestContext) -> Self::Future<'a>
    where
        Request: 'a,
    {
        BodyConcurrencyFuture {
            service: &self.inner,
            limit: &self.limit,
            request: Some(request),
            context,
            weight: self.weight,
            policy: self.policy,
            finished: false,
            acquire: match self.policy {
                AdmissionPolicy::Wait => Some(self.limit.acquire(self.weight)),
                AdmissionPolicy::Reject => None,
            },
            future: None,
            permit: None,
        }
    }
}
