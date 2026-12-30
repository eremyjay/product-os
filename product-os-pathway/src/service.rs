use crate::RequestContext;
use std::{future::Future, marker::PhantomData};

/// Executes a request using a context, without requiring a particular runtime.
///
/// The returned future may borrow the service and context for the duration of
/// the call. This trait does not require `Send`, `Sync`, or `'static`; callers
/// spawning a task must satisfy the bounds of their chosen runtime.
///
/// The generic associated future makes this trait unsuitable as a trait
/// object. Use [`crate::BoxService`] for local type erasure or
/// [`crate::SendBoxService`] when the service and its futures must be sendable.
pub trait Service<Request> {
    /// Successful response type.
    type Response;
    /// Service-specific failure type.
    type Error;
    /// Future returned by an invocation.
    type Future<'a>: Future<Output = Result<Self::Response, Self::Error>> + 'a
    where
        Self: 'a,
        Request: 'a;

    /// Start executing a request. Dropping the future cancels local polling;
    /// remote work may require its own cancellation mechanism.
    fn execute<'a>(&'a self, request: Request, context: &'a RequestContext) -> Self::Future<'a>
    where
        Request: 'a;
}

/// An adapter for functions returning an owned future.
///
/// The function receives the request. It does not inspect the context; use a
/// custom [`Service`] implementation when the future needs to borrow it.
pub struct FnService<F, Fut> {
    function: F,
    marker: PhantomData<fn() -> Fut>,
}

impl<F: Clone, Fut> Clone for FnService<F, Fut> {
    fn clone(&self) -> Self {
        Self {
            function: self.function.clone(),
            marker: PhantomData,
        }
    }
}

/// Adapt a function returning a future into a service.
pub fn service_fn<F, Fut>(function: F) -> FnService<F, Fut> {
    FnService {
        function,
        marker: PhantomData,
    }
}

impl<Request, F, Fut, Response, Error> Service<Request> for FnService<F, Fut>
where
    F: Fn(Request) -> Fut,
    Fut: Future<Output = Result<Response, Error>>,
{
    type Response = Response;
    type Error = Error;
    type Future<'a>
        = Fut
    where
        Self: 'a,
        Request: 'a;

    fn execute<'a>(&'a self, request: Request, _context: &'a RequestContext) -> Self::Future<'a>
    where
        Request: 'a,
    {
        (self.function)(request)
    }
}

/// Function adapter receiving an owned clone of the request context.
///
/// The clone shares its cancellation scope and immutable metadata. The future
/// does not borrow the per-call context, but need not be `Send` or `'static`.
pub struct ContextFnService<F, Fut> {
    function: F,
    marker: PhantomData<fn() -> Fut>,
}

impl<F: Clone, Fut> Clone for ContextFnService<F, Fut> {
    fn clone(&self) -> Self {
        Self {
            function: self.function.clone(),
            marker: PhantomData,
        }
    }
}

/// Adapt a function receiving the request and a cloned context into a service.
pub fn service_fn_with_context<F, Fut>(function: F) -> ContextFnService<F, Fut> {
    ContextFnService {
        function,
        marker: PhantomData,
    }
}

impl<Request, F, Fut, Response, Error> Service<Request> for ContextFnService<F, Fut>
where
    F: Fn(Request, RequestContext) -> Fut,
    Fut: Future<Output = Result<Response, Error>>,
{
    type Response = Response;
    type Error = Error;
    type Future<'a>
        = Fut
    where
        Self: 'a,
        Request: 'a;

    fn execute<'a>(&'a self, request: Request, context: &'a RequestContext) -> Self::Future<'a>
    where
        Request: 'a,
    {
        (self.function)(request, context.clone())
    }
}
