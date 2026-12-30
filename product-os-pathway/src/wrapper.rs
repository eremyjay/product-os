use crate::{RequestContext, SendBoxFuture, Service};
use pin_project_lite::pin_project;
use std::{
    convert::Infallible,
    future::Future,
    marker::PhantomData,
    pin::Pin,
    task::{Context, Poll},
};

/// Convert inner service errors into successful responses.
///
/// Recovery is explicit: callers decide which response represents each error,
/// including cancellation or deadline errors emitted by inner wrappers. The
/// mapper runs only after an error and does not allocate by itself.
#[derive(Clone, Debug)]
pub struct RecoverWrapper<F>(F);

/// Construct an error-to-response wrapper.
pub fn recover<F>(map: F) -> RecoverWrapper<F> {
    RecoverWrapper(map)
}

impl<S, F: Clone> ServiceWrapper<S> for RecoverWrapper<F> {
    type Service = Recover<S, F>;
    fn wrap(&self, inner: S) -> Self::Service {
        Recover {
            inner,
            map: self.0.clone(),
        }
    }
}

/// Service produced by [`recover`].
#[derive(Clone)]
pub struct Recover<S, F> {
    inner: S,
    map: F,
}

pin_project! {
    /// Future returned by a recovery service.
    pub struct RecoverFuture<'a, Fut, F> { #[pin] future: Fut, map: &'a F }
}

impl<Fut, F, T, E> Future for RecoverFuture<'_, Fut, F>
where
    Fut: Future<Output = Result<T, E>>,
    F: Fn(E) -> T,
{
    type Output = Result<T, Infallible>;
    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        let this = self.project();
        this.future
            .poll(cx)
            .map(|result| Ok(result.unwrap_or_else(this.map)))
    }
}

impl<Request, S, F> Service<Request> for Recover<S, F>
where
    S: Service<Request>,
    F: Fn(S::Error) -> S::Response,
{
    type Response = S::Response;
    type Error = Infallible;
    type Future<'a>
        = RecoverFuture<'a, S::Future<'a>, F>
    where
        Self: 'a,
        Request: 'a;
    fn execute<'a>(&'a self, request: Request, context: &'a RequestContext) -> Self::Future<'a>
    where
        Request: 'a,
    {
        RecoverFuture {
            future: self.inner.execute(request, context),
            map: &self.map,
        }
    }
}

/// Wrap an inner service with a composable service.
pub trait ServiceWrapper<S> {
    /// The wrapped service.
    type Service;
    /// Apply this wrapper to an inner service.
    fn wrap(&self, inner: S) -> Self::Service;
}

/// A wrapper that returns its inner service unchanged.
#[derive(Clone, Copy, Debug, Default)]
pub struct Identity;
impl<S> ServiceWrapper<S> for Identity {
    type Service = S;
    fn wrap(&self, inner: S) -> S {
        inner
    }
}

/// A pair of wrappers, with `outer` receiving each request first.
#[derive(Clone, Debug)]
pub struct WrapperStack<Outer, Inner> {
    outer: Outer,
    inner: Inner,
}
impl<Outer, Inner> WrapperStack<Outer, Inner> {
    /// Create a stack with explicit outer and inner wrappers.
    pub fn new(outer: Outer, inner: Inner) -> Self {
        Self { outer, inner }
    }
}
impl<S, Outer, Inner> ServiceWrapper<S> for WrapperStack<Outer, Inner>
where
    Inner: ServiceWrapper<S>,
    Outer: ServiceWrapper<Inner::Service>,
{
    type Service = Outer::Service;
    fn wrap(&self, service: S) -> Self::Service {
        self.outer.wrap(self.inner.wrap(service))
    }
}

/// Builds a static stack. Wrappers registered first are outermost.
///
/// Requests travel in registration order; responses and errors travel in
/// reverse order. A wrapper that returns early prevents inner wrappers from running.
#[derive(Clone, Debug)]
pub struct ServiceBuilder<W = Identity> {
    wrapper: W,
}
impl ServiceBuilder<Identity> {
    /// Begin with an empty stack.
    pub fn new() -> Self {
        Self { wrapper: Identity }
    }
}
impl Default for ServiceBuilder<Identity> {
    fn default() -> Self {
        Self::new()
    }
}
impl<W> ServiceBuilder<W> {
    /// Append a wrapper inside all previously registered wrappers.
    pub fn wrap<N>(self, wrapper: N) -> ServiceBuilder<WrapperStack<W, N>> {
        ServiceBuilder {
            wrapper: WrapperStack::new(self.wrapper, wrapper),
        }
    }
    /// Apply the stack to a service.
    pub fn build<S>(&self, service: S) -> W::Service
    where
        W: ServiceWrapper<S>,
    {
        self.wrapper.wrap(service)
    }
}

/// A wrapper constructed from a wrapping function.
#[derive(Clone, Debug)]
pub struct FnWrapper<F>(F);
/// Adapt a synchronous service-wrapping function into a wrapper.
pub fn wrapper_fn<F>(function: F) -> FnWrapper<F> {
    FnWrapper(function)
}
impl<S, F, Wrapped> ServiceWrapper<S> for FnWrapper<F>
where
    F: Fn(S) -> Wrapped,
{
    type Service = Wrapped;
    fn wrap(&self, inner: S) -> Wrapped {
        (self.0)(inner)
    }
}

/// A dynamically allocated future that need not be `Send`.
pub type LocalBoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + 'a>>;

/// Wrapper for a function that may call, skip, or wrap its inner service.
///
/// This explicit local boundary boxes one future per call. Implement [`ServiceWrapper`]
/// directly for statically composed or sendable wrappers. Response and error
/// types at this boundary must be `'static`.
#[derive(Clone, Debug)]
pub struct FromFnWrapper<F>(F);

/// Create a function wrapper with access to the request, context and inner service.
pub fn from_fn<F>(function: F) -> FromFnWrapper<F> {
    FromFnWrapper(function)
}

impl<S, F: Clone> ServiceWrapper<S> for FromFnWrapper<F> {
    type Service = FromFnService<S, F>;
    fn wrap(&self, inner: S) -> Self::Service {
        FromFnService {
            inner,
            function: self.0.clone(),
        }
    }
}

/// Service produced by [`from_fn`].
pub struct FromFnService<S, F> {
    inner: S,
    function: F,
}

impl<S: Clone, F: Clone> Clone for FromFnService<S, F> {
    fn clone(&self) -> Self {
        Self {
            inner: self.inner.clone(),
            function: self.function.clone(),
        }
    }
}

impl<Request, S, F, Response, Error> Service<Request> for FromFnService<S, F>
where
    Response: 'static,
    Error: 'static,
    F: for<'a> Fn(
        Request,
        &'a RequestContext,
        &'a S,
    ) -> LocalBoxFuture<'a, Result<Response, Error>>,
{
    type Response = Response;
    type Error = Error;
    type Future<'a>
        = LocalBoxFuture<'a, Result<Response, Error>>
    where
        Self: 'a,
        Request: 'a;

    fn execute<'a>(&'a self, request: Request, context: &'a RequestContext) -> Self::Future<'a>
    where
        Request: 'a,
    {
        (self.function)(request, context, &self.inner)
    }
}

/// Function wrapper whose per-call future is explicitly boxed and `Send`.
#[derive(Clone, Debug)]
pub struct SendFromFnWrapper<F>(F);

/// Create a sendable boxed function wrapper.
pub fn send_from_fn<F>(function: F) -> SendFromFnWrapper<F> {
    SendFromFnWrapper(function)
}

impl<S, F: Clone> ServiceWrapper<S> for SendFromFnWrapper<F> {
    type Service = SendFromFnService<S, F>;
    fn wrap(&self, inner: S) -> Self::Service {
        SendFromFnService {
            inner,
            function: self.0.clone(),
        }
    }
}

/// Service produced by [`send_from_fn`].
#[derive(Clone)]
pub struct SendFromFnService<S, F> {
    inner: S,
    function: F,
}

impl<Request, S, F, Response: 'static, Error: 'static> Service<Request> for SendFromFnService<S, F>
where
    F: for<'a> Fn(Request, &'a RequestContext, &'a S) -> SendBoxFuture<'a, Result<Response, Error>>,
{
    type Response = Response;
    type Error = Error;
    type Future<'a>
        = SendBoxFuture<'a, Result<Response, Error>>
    where
        Self: 'a,
        Request: 'a;
    fn execute<'a>(&'a self, request: Request, context: &'a RequestContext) -> Self::Future<'a>
    where
        Request: 'a,
    {
        (self.function)(request, context, &self.inner)
    }
}

/// Wrapper that synchronously transforms each request.
pub struct MapRequestWrapper<F, Output> {
    map: F,
    marker: PhantomData<fn() -> Output>,
}
impl<F: Clone, Output> Clone for MapRequestWrapper<F, Output> {
    fn clone(&self) -> Self {
        Self {
            map: self.map.clone(),
            marker: PhantomData,
        }
    }
}
/// Construct a request-mapping wrapper.
pub fn map_request<F, Request, Output>(map: F) -> MapRequestWrapper<F, Output>
where
    F: Fn(Request) -> Output,
{
    MapRequestWrapper {
        map,
        marker: PhantomData,
    }
}
impl<S, F: Clone, Output> ServiceWrapper<S> for MapRequestWrapper<F, Output> {
    type Service = MapRequest<S, F, Output>;
    fn wrap(&self, inner: S) -> Self::Service {
        MapRequest {
            inner,
            map: self.map.clone(),
            marker: PhantomData,
        }
    }
}
/// Service produced by [`map_request`].
pub struct MapRequest<S, F, Output> {
    inner: S,
    map: F,
    marker: PhantomData<fn() -> Output>,
}
impl<S: Clone, F: Clone, Output> Clone for MapRequest<S, F, Output> {
    fn clone(&self) -> Self {
        Self {
            inner: self.inner.clone(),
            map: self.map.clone(),
            marker: PhantomData,
        }
    }
}
impl<Request, NextRequest, S, F> Service<Request> for MapRequest<S, F, NextRequest>
where
    S: Service<NextRequest>,
    F: Fn(Request) -> NextRequest,
{
    type Response = S::Response;
    type Error = S::Error;
    type Future<'a>
        = S::Future<'a>
    where
        Self: 'a,
        Request: 'a;
    fn execute<'a>(&'a self, request: Request, context: &'a RequestContext) -> Self::Future<'a>
    where
        Request: 'a,
    {
        self.inner.execute((self.map)(request), context)
    }
}

/// Wrapper that transforms successful responses.
#[derive(Clone, Debug)]
pub struct MapResponseWrapper<F>(F);
/// Construct a successful-response mapping wrapper.
///
/// The mapper is cloned into each returned future. Use shared interior state
/// such as `Rc<Cell<_>>` or `Arc<Mutex<_>>` when state should persist across
/// calls.
pub fn map_response<F>(map: F) -> MapResponseWrapper<F> {
    MapResponseWrapper(map)
}
impl<S, F: Clone> ServiceWrapper<S> for MapResponseWrapper<F> {
    type Service = MapResponse<S, F>;
    fn wrap(&self, inner: S) -> Self::Service {
        MapResponse {
            inner,
            map: self.0.clone(),
        }
    }
}
/// Service produced by [`map_response`].
#[derive(Clone)]
pub struct MapResponse<S, F> {
    inner: S,
    map: F,
}
pin_project! {
    /// Future returned by a response-mapping service.
    pub struct MapResponseFuture<'a, Fut, F> {
        #[pin]
        future: Fut,
        map: F,
        _marker: PhantomData<&'a ()>,
    }
}
impl<Fut, F, Input, Output, E> Future for MapResponseFuture<'_, Fut, F>
where
    Fut: Future<Output = Result<Input, E>>,
    F: Fn(Input) -> Output,
{
    type Output = Result<Output, E>;
    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        let this = self.project();
        this.future.poll(cx).map(|result| result.map(this.map))
    }
}
impl<Request, S, F, Output> Service<Request> for MapResponse<S, F>
where
    S: Service<Request>,
    F: Fn(S::Response) -> Output + Clone,
{
    type Response = Output;
    type Error = S::Error;
    type Future<'a>
        = MapResponseFuture<'a, S::Future<'a>, F>
    where
        Self: 'a,
        Request: 'a;
    fn execute<'a>(&'a self, request: Request, context: &'a RequestContext) -> Self::Future<'a>
    where
        Request: 'a,
    {
        MapResponseFuture {
            future: self.inner.execute(request, context),
            map: self.map.clone(),
            _marker: PhantomData,
        }
    }
}

/// Wrapper that transforms service errors.
#[derive(Clone, Debug)]
pub struct MapErrorWrapper<F>(F);
/// Construct an error-mapping wrapper.
pub fn map_error<F>(map: F) -> MapErrorWrapper<F> {
    MapErrorWrapper(map)
}
impl<S, F: Clone> ServiceWrapper<S> for MapErrorWrapper<F> {
    type Service = MapError<S, F>;
    fn wrap(&self, inner: S) -> Self::Service {
        MapError {
            inner,
            map: self.0.clone(),
        }
    }
}
/// Service produced by [`map_error`].
#[derive(Clone)]
pub struct MapError<S, F> {
    inner: S,
    map: F,
}
pin_project! {
    /// Future returned by an error-mapping service.
    pub struct MapErrorFuture<'a, Fut, F> { #[pin] future: Fut, map: &'a F }
}
impl<Fut, F, T, Input, Output> Future for MapErrorFuture<'_, Fut, F>
where
    Fut: Future<Output = Result<T, Input>>,
    F: Fn(Input) -> Output,
{
    type Output = Result<T, Output>;
    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        let this = self.project();
        this.future.poll(cx).map(|result| result.map_err(this.map))
    }
}
impl<Request, S, F, Output> Service<Request> for MapError<S, F>
where
    S: Service<Request>,
    F: Fn(S::Error) -> Output,
{
    type Response = S::Response;
    type Error = Output;
    type Future<'a>
        = MapErrorFuture<'a, S::Future<'a>, F>
    where
        Self: 'a,
        Request: 'a;
    fn execute<'a>(&'a self, request: Request, context: &'a RequestContext) -> Self::Future<'a>
    where
        Request: 'a,
    {
        MapErrorFuture {
            future: self.inner.execute(request, context),
            map: &self.map,
        }
    }
}
