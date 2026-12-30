use crate::{LocalBoxFuture, RequestContext, Service, ServiceWrapper};
use std::{future::Future, marker::PhantomData, pin::Pin};

/// A dynamically allocated, sendable future.
pub type SendBoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

trait Erased<Request, Response, Error> {
    fn call<'a>(
        &'a self,
        request: Request,
        context: &'a RequestContext,
    ) -> LocalBoxFuture<'a, Result<Response, Error>>
    where
        Request: 'a;
}

impl<Request, Response: 'static, Error: 'static, S> Erased<Request, Response, Error> for S
where
    S: Service<Request, Response = Response, Error = Error>,
{
    fn call<'a>(
        &'a self,
        request: Request,
        context: &'a RequestContext,
    ) -> LocalBoxFuture<'a, Result<Response, Error>>
    where
        Request: 'a,
    {
        Box::pin(self.execute(request, context))
    }
}

/// A local type-erased service with one future allocation per call.
///
/// The stored service and response/error types must be `'static`, but each
/// returned future may borrow this service and the supplied context. This
/// boundary does not promise `Send` or `Sync`.
pub struct BoxService<Request, Response, Error> {
    inner: Box<dyn Erased<Request, Response, Error>>,
}

impl<Request, Response: 'static, Error: 'static> BoxService<Request, Response, Error> {
    /// Erase a concrete local service.
    pub fn new<S>(service: S) -> Self
    where
        S: Service<Request, Response = Response, Error = Error> + 'static,
    {
        Self {
            inner: Box::new(service),
        }
    }
}

impl<Request, Response: 'static, Error: 'static> Service<Request>
    for BoxService<Request, Response, Error>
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
        self.inner.call(request, context)
    }
}

/// Wrapper that introduces a local type-erased service boundary.
pub struct BoxWrapper<Request, Response, Error>(
    PhantomData<fn(Request) -> Result<Response, Error>>,
);
impl<Request, Response, Error> BoxWrapper<Request, Response, Error> {
    /// Create a local boxing wrapper.
    pub fn new() -> Self {
        Self(PhantomData)
    }
}
impl<Request, Response, Error> Default for BoxWrapper<Request, Response, Error> {
    fn default() -> Self {
        Self::new()
    }
}
impl<S, Request, Response: 'static, Error: 'static> ServiceWrapper<S>
    for BoxWrapper<Request, Response, Error>
where
    S: Service<Request, Response = Response, Error = Error> + 'static,
{
    type Service = BoxService<Request, Response, Error>;
    fn wrap(&self, inner: S) -> Self::Service {
        BoxService::new(inner)
    }
}

trait ErasedSend<Request, Response, Error>: Send + Sync {
    fn call<'a>(
        &'a self,
        request: Request,
        context: &'a RequestContext,
    ) -> SendBoxFuture<'a, Result<Response, Error>>
    where
        Request: 'a;
}

impl<Request: 'static, Response: 'static, Error: 'static, S> ErasedSend<Request, Response, Error>
    for S
where
    S: Service<Request, Response = Response, Error = Error> + Send + Sync + 'static,
    for<'a> S::Future<'a>: Send,
{
    fn call<'a>(
        &'a self,
        request: Request,
        context: &'a RequestContext,
    ) -> SendBoxFuture<'a, Result<Response, Error>>
    where
        Request: 'a,
    {
        Box::pin(self.execute(request, context))
    }
}

/// A type-erased `Send + Sync` service with a sendable future per call.
///
/// Input, response and error types must be `'static`; the service and each
/// produced future must meet the sendability bounds. Spawning still requires
/// the task to own its service, request, and context for the task lifetime.
pub struct SendBoxService<Request, Response, Error> {
    inner: Box<dyn ErasedSend<Request, Response, Error>>,
}
impl<Request: 'static, Response: 'static, Error: 'static> SendBoxService<Request, Response, Error> {
    /// Erase a concrete sendable service.
    pub fn new<S>(service: S) -> Self
    where
        S: Service<Request, Response = Response, Error = Error> + Send + Sync + 'static,
        for<'a> S::Future<'a>: Send,
    {
        Self {
            inner: Box::new(service),
        }
    }
}
impl<Request: 'static, Response: 'static, Error: 'static> Service<Request>
    for SendBoxService<Request, Response, Error>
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
        self.inner.call(request, context)
    }
}

/// Wrapper that introduces a sendable type-erased service boundary.
pub struct SendBoxWrapper<Request, Response, Error>(
    PhantomData<fn(Request) -> Result<Response, Error>>,
);
impl<Request, Response, Error> SendBoxWrapper<Request, Response, Error> {
    /// Create a sendable boxing wrapper.
    pub fn new() -> Self {
        Self(PhantomData)
    }
}
impl<Request, Response, Error> Default for SendBoxWrapper<Request, Response, Error> {
    fn default() -> Self {
        Self::new()
    }
}
impl<S, Request: 'static, Response: 'static, Error: 'static> ServiceWrapper<S>
    for SendBoxWrapper<Request, Response, Error>
where
    S: Service<Request, Response = Response, Error = Error> + Send + Sync + 'static,
    for<'a> S::Future<'a>: Send,
{
    type Service = SendBoxService<Request, Response, Error>;
    fn wrap(&self, inner: S) -> Self::Service {
        SendBoxService::new(inner)
    }
}
