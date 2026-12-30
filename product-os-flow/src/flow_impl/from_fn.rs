//! Function wrapper using the same extractor and Next pattern as the router facade.
use super::core::{
    body::{Body, Response},
    FromRequestParts, IntoResponse,
};
use crate::Request;
#[cfg(feature = "tower-compat")]
use std::task::{Context, Poll};
use std::{boxed::Box, future::Future, marker::PhantomData, pin::Pin, sync::Arc};
#[cfg(feature = "tower-compat")]
use tower::{Layer, Service, ServiceExt};

type NextFn =
    Arc<dyn Fn(Request<Body>) -> Pin<Box<dyn Future<Output = Response> + Send>> + Send + Sync>;

/// Continue to the next middleware or handler.
pub struct Next(NextFn);
impl Next {
    pub async fn run(self, request: Request<Body>) -> Response {
        (self.0)(request).await
    }
}

pub trait MiddlewareFn<T, S>: Clone + Send + Sync + 'static {
    fn run(
        self,
        request: Request<Body>,
        state: S,
        next: Next,
    ) -> Pin<Box<dyn Future<Output = Response> + Send>>;
}

macro_rules! middleware_fn {
    ($($arg:ident),* $(,)?) => {
        #[allow(non_snake_case)]
        impl<F, Fut, R, S, $($arg,)*> MiddlewareFn<($($arg,)*), S> for F
        where
            F: FnOnce($($arg,)* Request<Body>, Next) -> Fut + Clone + Send + Sync + 'static,
            Fut: Future<Output = R> + Send + 'static,
            R: IntoResponse + 'static,
            S: Clone + Send + Sync + 'static,
            $($arg: FromRequestParts<S> + Send + 'static,)*
        {
            fn run(self, request: Request<Body>, state: S, next: Next)
                -> Pin<Box<dyn Future<Output = Response> + Send>> {
                Box::pin(async move {
                    let (mut parts, body) = request.into_parts();
                    $(let $arg = match $arg::from_request_parts(&mut parts, &state).await {
                        Ok(value) => value,
                        Err(rejection) => return rejection.into_response(),
                    };)*
                    self($($arg,)* Request::from_parts(parts, body), next).await.into_response()
                })
            }
        }
    };
}
impl<F, Fut, R, S> MiddlewareFn<(), S> for F
where
    F: FnOnce(Request<Body>, Next) -> Fut + Clone + Send + Sync + 'static,
    Fut: Future<Output = R> + Send + 'static,
    R: IntoResponse + 'static,
    S: Clone + Send + Sync + 'static,
{
    fn run(
        self,
        request: Request<Body>,
        _state: S,
        next: Next,
    ) -> Pin<Box<dyn Future<Output = Response> + Send>> {
        Box::pin(async move { self(request, next).await.into_response() })
    }
}

middleware_fn!(A);
middleware_fn!(A, B);
middleware_fn!(A, B, C);
middleware_fn!(A, B, C, D);

/// A middleware layer built from an async function.
pub struct FromFnLayer<F, T, S> {
    function: F,
    state: S,
    marker: PhantomData<fn() -> T>,
}
impl<F: Clone, T, S: Clone> Clone for FromFnLayer<F, T, S> {
    fn clone(&self) -> Self {
        Self {
            function: self.function.clone(),
            state: self.state.clone(),
            marker: PhantomData,
        }
    }
}

/// Create middleware without application state.
pub fn from_fn<F, T>(function: F) -> FromFnLayer<F, T, ()> {
    from_fn_with_state((), function)
}

/// Create middleware with its own extractor state.
pub fn from_fn_with_state<F, T, S>(state: S, function: F) -> FromFnLayer<F, T, S> {
    FromFnLayer {
        function,
        state,
        marker: PhantomData,
    }
}

#[cfg(feature = "tower-compat")]
impl<F: Clone, T, S: Clone, I> Layer<I> for FromFnLayer<F, T, S> {
    type Service = FromFnService<F, T, S, I>;
    fn layer(&self, inner: I) -> Self::Service {
        FromFnService {
            function: self.function.clone(),
            state: self.state.clone(),
            inner,
            marker: PhantomData,
        }
    }
}

#[cfg(feature = "pathway")]
impl<F: Clone, T, S: Clone, I> product_os_pathway::ServiceWrapper<I> for FromFnLayer<F, T, S> {
    type Service = FromFnService<F, T, S, I>;
    fn wrap(&self, inner: I) -> Self::Service {
        FromFnService {
            function: self.function.clone(),
            state: self.state.clone(),
            inner,
            marker: PhantomData,
        }
    }
}

pub struct FromFnService<F, T, S, I> {
    function: F,
    state: S,
    inner: I,
    marker: PhantomData<fn() -> T>,
}

impl<F: Clone, T, S: Clone, I: Clone> Clone for FromFnService<F, T, S, I> {
    fn clone(&self) -> Self {
        Self {
            function: self.function.clone(),
            state: self.state.clone(),
            inner: self.inner.clone(),
            marker: PhantomData,
        }
    }
}

#[cfg(feature = "tower-compat")]
impl<F, T, S, I> Service<Request<Body>> for FromFnService<F, T, S, I>
where
    F: MiddlewareFn<T, S>,
    S: Clone + Send + Sync + 'static,
    I: Service<Request<Body>, Response = Response, Error = core::convert::Infallible>
        + Clone
        + Send
        + Sync
        + 'static,
    I::Future: Send + 'static,
{
    type Response = Response;
    type Error = core::convert::Infallible;
    type Future = Pin<Box<dyn Future<Output = Result<Response, Self::Error>> + Send>>;
    fn poll_ready(&mut self, _: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        Poll::Ready(Ok(()))
    }
    fn call(&mut self, request: Request<Body>) -> Self::Future {
        let inner = self.inner.clone();
        let next = Next(Arc::new(move |request| {
            let inner = inner.clone();
            Box::pin(async move {
                match inner.oneshot(request).await {
                    Ok(response) => response,
                    Err(error) => match error {},
                }
            })
        }));
        let function = self.function.clone();
        let state = self.state.clone();
        Box::pin(async move { Ok(function.run(request, state, next).await) })
    }
}

#[cfg(feature = "pathway")]
impl<F, T, S, I> product_os_pathway::Service<Request<Body>> for FromFnService<F, T, S, I>
where
    F: MiddlewareFn<T, S>,
    S: Clone + Send + Sync + 'static,
    I: product_os_pathway::Service<
            Request<Body>,
            Response = Response,
            Error = core::convert::Infallible,
        > + Clone
        + Send
        + Sync
        + 'static,
    for<'a> I::Future<'a>: Send,
{
    type Response = Response;
    type Error = core::convert::Infallible;
    type Future<'a>
        = product_os_pathway::SendBoxFuture<'a, Result<Response, Self::Error>>
    where
        Self: 'a,
        Request<Body>: 'a;
    fn execute<'a>(
        &'a self,
        request: Request<Body>,
        context: &'a product_os_pathway::RequestContext,
    ) -> Self::Future<'a>
    where
        Request<Body>: 'a,
    {
        let inner = self.inner.clone();
        let context = context.clone();
        let next = Next(Arc::new(move |request| {
            let inner = inner.clone();
            let context = context.clone();
            Box::pin(async move {
                match product_os_pathway::Service::execute(&inner, request, &context).await {
                    Ok(response) => response,
                    Err(error) => match error {},
                }
            })
        }));
        let function = self.function.clone();
        let state = self.state.clone();
        Box::pin(async move { Ok(function.run(request, state, next).await) })
    }
}
