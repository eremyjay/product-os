use crate::{
    execute_with_context, Cancelled, ExecutionError, LocalBoxFuture, RequestContext, SendBoxFuture,
    Service, ServiceWrapper, Timer,
};
use pin_project_lite::pin_project;
use std::{
    future::Future,
    pin::Pin,
    task::{Context, Poll},
    time::{Duration, Instant},
};

/// Wrapper enforcing the context's cancellation and absolute deadline.
///
/// Its scope is the inner service future, including any wrappers registered
/// inside it, but not a streaming response body consumed after that future.
/// A timer is created when the service is called with a live deadline, so the
/// timer implementation's runtime requirements apply at that point.
#[derive(Clone, Debug)]
pub struct DeadlineWrapper<T> {
    timer: T,
}
impl<T> DeadlineWrapper<T> {
    /// Create a deadline wrapper with the given timer.
    pub fn new(timer: T) -> Self {
        Self { timer }
    }
}
impl<S, T: Clone> ServiceWrapper<S> for DeadlineWrapper<T> {
    type Service = Deadline<S, T>;
    fn wrap(&self, inner: S) -> Self::Service {
        Deadline {
            inner,
            timer: self.timer.clone(),
        }
    }
}

/// Service produced by [`DeadlineWrapper`].
#[derive(Clone)]
pub struct Deadline<S, T> {
    inner: S,
    timer: T,
}

pin_project! {
    /// Future that enforces a context deadline around an inner service.
    pub struct DeadlineFuture<'a, Request, S, T>
    where Request: 'a, S: Service<Request>, S: 'a, T: Timer, T: 'a {
        service: &'a S,
        request: Option<Request>,
        context: &'a RequestContext,
        finished: bool,
        #[pin]
        cancelled: Option<Cancelled<'a>>,
        #[pin]
        timer: Option<T::Sleep<'a>>,
        #[pin]
        future: Option<S::Future<'a>>,
    }
}

impl<'a, Request: 'a, S: Service<Request> + 'a, T: Timer + 'a> Future
    for DeadlineFuture<'a, Request, S, T>
{
    type Output = Result<S::Response, ExecutionError<S::Error>>;

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        let mut this = self.project();
        assert!(!*this.finished, "deadline future polled after completion");
        if let Some(cancelled) = this.cancelled.as_mut().as_pin_mut() {
            if cancelled.poll(cx).is_ready() {
                this.future.set(None);
                this.timer.set(None);
                this.cancelled.set(None);
                this.request.take();
                *this.finished = true;
                return Poll::Ready(Err(ExecutionError::Cancelled));
            }
        }
        if this.context.is_expired_at(Instant::now()) {
            this.future.set(None);
            this.timer.set(None);
            this.cancelled.set(None);
            this.request.take();
            *this.finished = true;
            return Poll::Ready(Err(ExecutionError::DeadlineExceeded));
        }
        if let Some(timer) = this.timer.as_mut().as_pin_mut() {
            if timer.poll(cx).is_ready() {
                this.future.set(None);
                this.timer.set(None);
                this.cancelled.set(None);
                this.request.take();
                *this.finished = true;
                return Poll::Ready(Err(ExecutionError::DeadlineExceeded));
            }
        }
        if this.future.as_mut().as_pin_mut().is_none() {
            let request = this
                .request
                .take()
                .expect("deadline future polled after completion");
            this.future
                .set(Some(this.service.execute(request, this.context)));
        }
        let result = this
            .future
            .as_mut()
            .as_pin_mut()
            .expect("inner future initialized")
            .poll(cx);
        match result {
            Poll::Pending => Poll::Pending,
            Poll::Ready(result) => {
                this.future.set(None);
                this.timer.set(None);
                this.cancelled.set(None);
                *this.finished = true;
                Poll::Ready(result.map_err(ExecutionError::Inner))
            }
        }
    }
}

impl<Request, S, T> Service<Request> for Deadline<S, T>
where
    S: Service<Request>,
    T: Timer,
{
    type Response = S::Response;
    type Error = ExecutionError<S::Error>;
    type Future<'a>
        = DeadlineFuture<'a, Request, S, T>
    where
        Self: 'a,
        Request: 'a;

    fn execute<'a>(&'a self, request: Request, context: &'a RequestContext) -> Self::Future<'a>
    where
        Request: 'a,
    {
        // Avoid constructing a timer outside its runtime for an already-finished context.
        let timer = if context.is_cancelled() || context.is_expired_at(Instant::now()) {
            None
        } else {
            context.deadline().map(|at| self.timer.sleep_until(at))
        };
        DeadlineFuture {
            service: &self.inner,
            request: Some(request),
            context,
            finished: false,
            cancelled: context.cancellation().map(|token| token.cancelled()),
            timer,
            future: None,
        }
    }
}

/// Wrapper applying a relative timeout and any earlier parent deadline.
///
/// Timeout starts when the returned future is first polled. Its scope covers
/// inner wrappers and the service future, not a body consumed after the response.
/// This local implementation allocates one boxed future per call and does not
/// promise `Send`; response and error types must be `'static`. Use
/// [`DeadlineWrapper`] for static composition.
#[derive(Clone, Debug)]
pub struct TimeoutWrapper<T> {
    timer: T,
    timeout: Duration,
}
impl<T> TimeoutWrapper<T> {
    /// Create a relative timeout wrapper.
    pub fn new(timer: T, timeout: Duration) -> Self {
        Self { timer, timeout }
    }
}
impl<S, T: Clone> ServiceWrapper<S> for TimeoutWrapper<T> {
    type Service = Timeout<S, T>;
    fn wrap(&self, inner: S) -> Self::Service {
        Timeout {
            inner,
            timer: self.timer.clone(),
            timeout: self.timeout,
        }
    }
}

/// Service produced by [`TimeoutWrapper`].
#[derive(Clone)]
pub struct Timeout<S, T> {
    inner: S,
    timer: T,
    timeout: Duration,
}

/// Relative-timeout failure, including unrepresentable deadline arithmetic.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TimeoutError<E> {
    /// Adding the timeout overflowed and no earlier parent deadline exists.
    DeadlineOverflow,
    /// Cancellation, expiry, admission or inner-service failure.
    Execution(ExecutionError<E>),
}
impl<E: std::fmt::Display> std::fmt::Display for TimeoutError<E> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::DeadlineOverflow => f.write_str("timeout deadline overflowed"),
            Self::Execution(error) => error.fmt(f),
        }
    }
}
impl<E: std::error::Error + 'static> std::error::Error for TimeoutError<E> {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Execution(error) => Some(error),
            Self::DeadlineOverflow => None,
        }
    }
}
impl<Request, S, T> Service<Request> for Timeout<S, T>
where
    S: Service<Request>,
    S::Response: 'static,
    S::Error: 'static,
    T: Timer,
{
    type Response = S::Response;
    type Error = TimeoutError<S::Error>;
    type Future<'a>
        = LocalBoxFuture<'a, Result<S::Response, TimeoutError<S::Error>>>
    where
        Self: 'a,
        Request: 'a;

    fn execute<'a>(&'a self, request: Request, context: &'a RequestContext) -> Self::Future<'a>
    where
        Request: 'a,
    {
        Box::pin(run_timeout(
            &self.inner,
            request,
            context,
            &self.timer,
            self.timeout,
        ))
    }
}

async fn run_timeout<'a, Request: 'a, S: Service<Request>, T: Timer>(
    inner: &'a S,
    request: Request,
    context: &'a RequestContext,
    timer: &'a T,
    timeout: Duration,
) -> Result<S::Response, TimeoutError<S::Error>> {
    if context.is_cancelled() {
        return Err(TimeoutError::Execution(ExecutionError::Cancelled));
    }
    let now = Instant::now();
    if context.is_expired_at(now) {
        return Err(TimeoutError::Execution(ExecutionError::DeadlineExceeded));
    }
    let deadline = match now.checked_add(timeout) {
        Some(deadline) => Some(deadline),
        None if context.deadline().is_some() => None,
        None => return Err(TimeoutError::DeadlineOverflow),
    };
    let child = context.child(deadline);
    execute_with_context(inner, request, &child, timer)
        .await
        .map_err(TimeoutError::Execution)
}

/// Relative timeout wrapper whose boxed future is `Send`.
///
/// This has the same scope and deadline behavior as [`TimeoutWrapper`], with
/// additional sendability and `'static` bounds on its service and timer.
#[derive(Clone, Debug)]
pub struct SendTimeoutWrapper<T> {
    timer: T,
    timeout: Duration,
}
impl<T> SendTimeoutWrapper<T> {
    /// Create a sendable relative timeout wrapper.
    pub fn new(timer: T, timeout: Duration) -> Self {
        Self { timer, timeout }
    }
}
impl<S, T: Clone> ServiceWrapper<S> for SendTimeoutWrapper<T> {
    type Service = SendTimeout<S, T>;
    fn wrap(&self, inner: S) -> Self::Service {
        SendTimeout {
            inner,
            timer: self.timer.clone(),
            timeout: self.timeout,
        }
    }
}

/// Service produced by [`SendTimeoutWrapper`].
#[derive(Clone)]
pub struct SendTimeout<S, T> {
    inner: S,
    timer: T,
    timeout: Duration,
}
impl<Request, S, T> Service<Request> for SendTimeout<S, T>
where
    Request: Send + 'static,
    S: Service<Request> + Sync + 'static,
    S::Response: 'static,
    S::Error: 'static,
    T: Timer + Sync + 'static,
    for<'a> S::Future<'a>: Send,
    for<'a> T::Sleep<'a>: Send,
{
    type Response = S::Response;
    type Error = TimeoutError<S::Error>;
    type Future<'a>
        = SendBoxFuture<'a, Result<S::Response, TimeoutError<S::Error>>>
    where
        Self: 'a,
        Request: 'a;
    fn execute<'a>(&'a self, request: Request, context: &'a RequestContext) -> Self::Future<'a>
    where
        Request: 'a,
    {
        Box::pin(run_timeout(
            &self.inner,
            request,
            context,
            &self.timer,
            self.timeout,
        ))
    }
}
