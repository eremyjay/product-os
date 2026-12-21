//! Custom middleware traits and handlers for Product OS Router.
//!
//! Provides both async and sync middleware abstractions on top of Tower's
//! [`Service`] trait.  Four handler flavours are offered so that middleware
//! authors can choose the combination of async/sync and `BeforeResult` /
//! `BeforeResultBoxBody` that best fits their use-case.

use std::prelude::v1::*;

use std::task::{Context, Poll};

use crate::{HeaderMap, Layer, Method, Request, Response, Service, Uri};
use async_trait::async_trait;
use futures_util::future::BoxFuture;
use product_os_http_body::BodyBytes as Body;
use product_os_request::ProductOSResponse;
use std::sync::Arc;

// ---------------------------------------------------------------------------
// Shared types
// ---------------------------------------------------------------------------

/// Result returned by a middleware's `before` hook.
///
/// `Result` forwards the (possibly modified) request to the inner service.
/// `Bypass` short-circuits the chain and returns the response immediately.
pub enum BeforeResult {
    Result(Request<Body>),
    Bypass(Response<Body>),
}

/// Result returned by a BoxBody middleware's `before` hook.
///
/// Structurally identical to [`BeforeResult`] but used by the BoxBody
/// middleware traits for type-level distinction.
pub enum BeforeResultBoxBody {
    Result(Request<Body>),
    Bypass(Response<Body>),
}

/// Snapshot of request metadata captured before calling the inner service.
///
/// Passed to `after`, `success`, and `failure` hooks so that middleware can
/// inspect the original request properties alongside the response.
#[derive(Debug, Clone)]
pub struct RequestData {
    pub method: Method,
    pub headers: HeaderMap,
    pub uri: Uri,
}

impl RequestData {
    pub fn new() -> Self {
        Self {
            method: Method::GET,
            headers: Default::default(),
            uri: Default::default(),
        }
    }
}

impl Default for RequestData {
    fn default() -> Self {
        Self::new()
    }
}

/// Marker super-trait for all Product OS middleware.
pub trait ProductOSMiddleware: Send + Sync {}

// ---------------------------------------------------------------------------
// Helper: build RequestData from a request
// ---------------------------------------------------------------------------

fn request_data_from<B>(request: &Request<B>) -> RequestData {
    RequestData {
        method: Method::from_http_method(request.method()),
        headers: request.headers().clone(),
        uri: request.uri().clone(),
    }
}

/// Classify a response status as success (2xx/3xx) or failure (4xx/5xx) and
/// return the result of calling the appropriate hook.
///
/// Shared logic used by all four middleware handler flavours.
fn is_success_status(status: u16) -> bool {
    (200..=399).contains(&status)
}

// ---------------------------------------------------------------------------
// Macros to reduce duplication across the four handler flavours
// ---------------------------------------------------------------------------

/// Generates the Layer, Handler struct, `new` constructor, and `Layer` impl
/// for a given middleware handler type.
macro_rules! impl_middleware_layer_and_handler {
    (
        layer_name: $LayerName:ident,
        handler_name: $HandlerName:ident,
        trait_obj: $TraitObj:ty
    ) => {
        pub struct $LayerName {
            middleware: Arc<$TraitObj>,
        }

        impl<S> Layer<S> for $LayerName {
            type Service = $HandlerName<S>;

            fn layer(&self, inner: S) -> Self::Service {
                $HandlerName::new(inner, self.middleware.clone())
            }
        }

        impl $LayerName {
            pub fn new(middleware: Arc<$TraitObj>) -> Self {
                Self { middleware }
            }
        }

        #[derive(Clone)]
        pub struct $HandlerName<S> {
            inner: S,
            middleware: Arc<$TraitObj>,
        }

        impl<S> $HandlerName<S> {
            pub fn new(inner: S, middleware: Arc<$TraitObj>) -> Self {
                Self { inner, middleware }
            }
        }
    };
}

// ---------------------------------------------------------------------------
// 1. Async middleware (BeforeResult)
// ---------------------------------------------------------------------------

#[async_trait]
pub trait ProductOSMiddlewareAsync: ProductOSMiddleware {
    async fn before(&self, request: Request<Body>) -> BeforeResult;
    async fn after(&self, response: Response<Body>, request_data: RequestData) -> Response<Body>;
    async fn success(&self, response: Response<Body>, request_data: RequestData) -> Response<Body>;
    async fn failure(&self, response: Response<Body>, request_data: RequestData) -> Response<Body>;
    async fn error(&self) -> Response<Body>;

    async fn before_product_os_response(&self, request: Request<Body>) -> BeforeResult;
    async fn after_product_os_response(
        &self,
        response: ProductOSResponse<Body>,
        request_data: RequestData,
    ) -> Response<Body>;
}

impl_middleware_layer_and_handler!(
    layer_name: MiddlewareHandlerAsyncLayer,
    handler_name: MiddlewareHandlerAsync,
    trait_obj: dyn ProductOSMiddlewareAsync
);

impl<S> Service<Request<Body>> for MiddlewareHandlerAsync<S>
where
    S: Service<Request<Body>, Response = Response<Body>> + Send + Clone + 'static,
    S::Future: Send + 'static,
    <S as Service<Request<Body>>>::Error: std::marker::Send,
{
    type Response = S::Response;
    type Error = S::Error;
    type Future = BoxFuture<'static, Result<Self::Response, Self::Error>>;

    fn poll_ready(&mut self, cx: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        self.inner.poll_ready(cx)
    }

    fn call(&mut self, request: Request<Body>) -> Self::Future {
        let middleware = self.middleware.clone();
        let mut inner = self.inner.clone();

        Box::pin(async move {
            match middleware.before(request).await {
                BeforeResult::Result(request) => {
                    let request_data = request_data_from(&request);

                    match inner.call(request).await {
                        Ok(response) => {
                            let response = middleware.after(response, request_data.clone()).await;
                            if is_success_status(response.status().as_u16()) {
                                Ok(middleware.success(response, request_data).await)
                            } else {
                                Ok(middleware.failure(response, request_data).await)
                            }
                        }
                        Err(_) => Ok(middleware.error().await),
                    }
                }
                BeforeResult::Bypass(response) => Ok(response),
            }
        })
    }
}

// ---------------------------------------------------------------------------
// 2. Sync middleware (BeforeResult)
// ---------------------------------------------------------------------------

pub trait ProductOSMiddlewareSync: ProductOSMiddleware {
    fn before(&self, request: Request<Body>) -> BeforeResult;
    fn after(&self, response: Response<Body>, request_data: RequestData) -> Response<Body>;
    fn success(&self, response: Response<Body>, request_data: RequestData) -> Response<Body>;
    fn failure(&self, response: Response<Body>, request_data: RequestData) -> Response<Body>;
    fn error(&self) -> Response<Body>;

    fn before_product_os_response(&self, request: Request<Body>) -> BeforeResult;
    fn after_product_os_response(
        &self,
        response: ProductOSResponse<Body>,
        request_data: RequestData,
    ) -> Response<Body>;
}

impl_middleware_layer_and_handler!(
    layer_name: MiddlewareHandlerLayer,
    handler_name: MiddlewareHandler,
    trait_obj: dyn ProductOSMiddlewareSync
);

impl<S> Service<Request<Body>> for MiddlewareHandler<S>
where
    S: Service<Request<Body>, Response = Response<Body>> + Send + 'static,
    S::Future: Send + 'static,
    <S as Service<Request<Body>>>::Error: std::marker::Send,
{
    type Response = S::Response;
    type Error = S::Error;
    type Future = BoxFuture<'static, Result<Self::Response, Self::Error>>;

    fn poll_ready(&mut self, cx: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        self.inner.poll_ready(cx)
    }

    fn call(&mut self, request: Request<Body>) -> Self::Future {
        let middleware = self.middleware.clone();

        match middleware.before(request) {
            BeforeResult::Result(request) => {
                let request_data = request_data_from(&request);
                let inner_fut = self.inner.call(request);

                Box::pin(async move {
                    match inner_fut.await {
                        Ok(response) => {
                            let response = middleware.after(response, request_data.clone());
                            if is_success_status(response.status().as_u16()) {
                                Ok(middleware.success(response, request_data))
                            } else {
                                Ok(middleware.failure(response, request_data))
                            }
                        }
                        Err(_) => Ok(middleware.error()),
                    }
                })
            }
            BeforeResult::Bypass(response) => Box::pin(async move { Ok(response) }),
        }
    }
}

// ---------------------------------------------------------------------------
// 3. Async BoxBody middleware (BeforeResultBoxBody)
// ---------------------------------------------------------------------------

#[async_trait]
pub trait ProductOSMiddlewareBoxBodyAsync: ProductOSMiddleware {
    async fn before(&self, request: Request<Body>) -> BeforeResultBoxBody;
    async fn after(&self, response: Response<Body>, request_data: RequestData) -> Response<Body>;
    async fn success(&self, response: Response<Body>, request_data: RequestData) -> Response<Body>;
    async fn failure(&self, response: Response<Body>, request_data: RequestData) -> Response<Body>;
    async fn error(&self) -> Response<Body>;
}

impl_middleware_layer_and_handler!(
    layer_name: MiddlewareHandlerBoxBodyAsyncLayer,
    handler_name: MiddlewareHandlerBoxBodyAsync,
    trait_obj: dyn ProductOSMiddlewareBoxBodyAsync
);

impl<S> Service<Request<Body>> for MiddlewareHandlerBoxBodyAsync<S>
where
    S: Service<Request<Body>, Response = Response<Body>> + Send + Clone + 'static,
    S::Future: Send + 'static,
    <S as Service<Request<Body>>>::Error: std::marker::Send,
{
    type Response = S::Response;
    type Error = S::Error;
    type Future = BoxFuture<'static, Result<Self::Response, Self::Error>>;

    fn poll_ready(&mut self, cx: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        self.inner.poll_ready(cx)
    }

    fn call(&mut self, request: Request<Body>) -> Self::Future {
        let middleware = self.middleware.clone();
        let mut inner = self.inner.clone();

        Box::pin(async move {
            match middleware.before(request).await {
                BeforeResultBoxBody::Result(request) => {
                    let request_data = request_data_from(&request);

                    match inner.call(request).await {
                        Ok(response) => {
                            let response = middleware.after(response, request_data.clone()).await;
                            if is_success_status(response.status().as_u16()) {
                                Ok(middleware.success(response, request_data).await)
                            } else {
                                Ok(middleware.failure(response, request_data).await)
                            }
                        }
                        Err(_) => Ok(middleware.error().await),
                    }
                }
                BeforeResultBoxBody::Bypass(response) => Ok(response),
            }
        })
    }
}

// ---------------------------------------------------------------------------
// 4. Sync BoxBody middleware (BeforeResultBoxBody)
// ---------------------------------------------------------------------------

pub trait ProductOSMiddlewareBoxBody: ProductOSMiddleware {
    fn before(&self, request: Request<Body>) -> BeforeResultBoxBody;
    fn after(&self, response: Response<Body>, request_data: RequestData) -> Response<Body>;
    fn success(&self, response: Response<Body>, request_data: RequestData) -> Response<Body>;
    fn failure(&self, response: Response<Body>, request_data: RequestData) -> Response<Body>;
    fn error(&self) -> Response<Body>;
}

impl_middleware_layer_and_handler!(
    layer_name: MiddlewareHandlerBoxBodyLayer,
    handler_name: MiddlewareHandlerBoxBody,
    trait_obj: dyn ProductOSMiddlewareBoxBody
);

impl<S> Service<Request<Body>> for MiddlewareHandlerBoxBody<S>
where
    S: Service<Request<Body>, Response = Response<Body>> + Send + 'static,
    S::Future: Send + 'static,
    <S as Service<Request<Body>>>::Error: std::marker::Send,
{
    type Response = S::Response;
    type Error = S::Error;
    type Future = BoxFuture<'static, Result<Self::Response, Self::Error>>;

    fn poll_ready(&mut self, cx: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        self.inner.poll_ready(cx)
    }

    fn call(&mut self, request: Request<Body>) -> Self::Future {
        let middleware = self.middleware.clone();

        match middleware.before(request) {
            BeforeResultBoxBody::Result(request) => {
                let request_data = request_data_from(&request);
                let inner_fut = self.inner.call(request);

                Box::pin(async move {
                    match inner_fut.await {
                        Ok(response) => {
                            let response = middleware.after(response, request_data.clone());
                            if is_success_status(response.status().as_u16()) {
                                Ok(middleware.success(response, request_data))
                            } else {
                                Ok(middleware.failure(response, request_data))
                            }
                        }
                        Err(_) => Ok(middleware.error()),
                    }
                })
            }
            BeforeResultBoxBody::Bypass(response) => Box::pin(async move { Ok(response) }),
        }
    }
}
