//! Axum router wrapper
//!
//! Wraps axum::Router to provide the AxumRouter implementation

use core::mem;
use std::collections::BTreeMap;
use std::prelude::v1::*;
use std::sync::Arc;

use axum::{
    body::Body,
    handler::Handler,
    response::IntoResponse,
    routing::{any, delete, get, head, options, patch, post, put, trace, MethodRouter},
    Router,
};

use crate::{BoxError, Bytes, HeaderMap, HeaderName, HeaderValue, Method, Request, Response};

use crate::default_headers::DefaultHeadersLayer;
use crate::service_wrapper::{WrapperLayer, WrapperService};
use crate::{Layer, Service, ServiceBuilder};

// Axum 0.8.8 routes CONNECT through its OPTIONS slot. Use a guarded
// fallback so CONNECT remains usable without changing the dependency.
fn connect_route<H, T, S>(handler: H) -> MethodRouter<S>
where
    H: Handler<T, S>,
    T: 'static,
    S: Clone + Send + Sync + 'static,
{
    async fn only_connect(
        request: axum::extract::Request,
        next: axum::middleware::Next,
    ) -> axum::response::Response {
        if request.method() == Method::CONNECT.to_http_method() {
            next.run(request).await
        } else {
            axum::http::StatusCode::METHOD_NOT_ALLOWED.into_response()
        }
    }
    any(handler).layer(axum::middleware::from_fn(only_connect))
}

/// Axum-based router implementation
pub struct AxumRouter<S = ()> {
    router: Router<S>,
    state: S,
    middleware: Vec<Arc<dyn Fn(Router<S>) -> Router<S> + Send + Sync>>,
    log_trace: Option<product_os_log_trace::LogTrace>,
}

impl<S: Clone> Clone for AxumRouter<S> {
    fn clone(&self) -> Self {
        Self {
            router: self.router.clone(),
            state: self.state.clone(),
            middleware: self.middleware.clone(),
            log_trace: self.log_trace.clone(),
        }
    }
}

impl AxumRouter<()> {
    /// Create a new stateless Axum router
    pub fn new() -> Self {
        Self::new_with_state(())
    }

    /// Wraps a finalized stateless Axum router in the Product OS router abstraction.
    ///
    /// Framework-specific integrations should perform this conversion at their boundary so
    /// callers can continue to compose and serve the router through Product OS APIs.
    pub fn from_axum_router(router: Router) -> Self {
        Self {
            router,
            state: (),
            middleware: Vec::new(),
            log_trace: None,
        }
    }
}

impl Default for AxumRouter<()> {
    fn default() -> Self {
        Self::new()
    }
}

impl<S: Clone + Send + Sync + 'static> AxumRouter<S> {
    /// Take the inner router, replacing it with an empty default
    pub(crate) fn take_router(&mut self) -> Router<S> {
        mem::replace(&mut self.router, Router::new())
    }

    /// Create a new router with the given shared state
    pub fn new_with_state(state: S) -> Self {
        Self {
            router: Router::new().with_state(state.clone()),
            state,
            middleware: Vec::new(),
            log_trace: None,
        }
    }

    /// Build and return the finalized Router with the stored state applied
    pub fn get_router(&self) -> Router {
        let mut router = self.router.clone();
        for layer in self.middleware.iter().rev() {
            router = layer(router);
        }
        let router = router.with_state(self.state.clone());
        let router = router.layer(axum::middleware::from_fn(Self::copy_shared_connect_info));
        let router = if let Some(trace) = self.log_trace.clone() {
            router.layer(axum::middleware::from_fn(move |request, next| {
                super::observability::observe(request, next, trace.clone())
            }))
        } else {
            router
        };
        #[cfg(feature = "distributed-tracing")]
        let router = router.layer(axum::middleware::from_fn(
            crate::distributed_tracing::axum_request,
        ));
        router
    }

    pub(crate) fn set_log_trace(&mut self, trace: product_os_log_trace::LogTrace) {
        self.log_trace = Some(trace);
    }

    async fn copy_shared_connect_info(
        mut request: axum::extract::Request,
        next: axum::middleware::Next,
    ) -> axum::response::Response {
        if let Some(axum::extract::ConnectInfo(peer)) = request
            .extensions()
            .get::<axum::extract::ConnectInfo<crate::_real_std::net::SocketAddr>>()
            .copied()
        {
            request
                .extensions_mut()
                .insert(crate::shared::ConnectInfo(peer));
        }
        next.run(request).await
    }

    pub fn get_state(&self) -> S {
        self.state.clone()
    }

    /// Return a mutable reference to the underlying Router
    pub fn get_router_mut(&mut self) -> &mut Router<S> {
        &mut self.router
    }

    /// Convert path parameters from Express-style to Axum format.
    ///
    /// `:id` becomes `{id}`, `*path` becomes `{*path}` (Axum 0.7+ catch-all syntax).
    pub fn param_to_field(path: &str) -> String {
        crate::route_path::param_to_field(path)
    }

    /// Add a Tower service as a route handler
    pub fn add_service<Z>(&mut self, path: &str, service: Z)
    where
        Z: Service<Request<Body>, Response = Response<Body>, Error = BoxError>
            + Clone
            + Send
            + Sync
            + 'static,
        Z::Response: IntoResponse,
        Z::Future: Send + 'static,
    {
        let wrapper = WrapperService::new(service);
        let path = Self::param_to_field(path);
        self.router = self.take_router().route_service(path.as_str(), wrapper);
    }

    /// Add a Tower middleware layer to the router
    pub fn add_middleware<L, ResBody>(&mut self, middleware: L)
    where
        L: Layer<axum::routing::Route> + Clone + Send + Sync + 'static,
        L::Service:
            Service<Request<Body>, Response = Response<ResBody>> + Clone + Send + Sync + 'static,
        ResBody: axum::body::HttpBody<Data = Bytes> + Send + 'static,
        ResBody::Error: Into<BoxError>,
        <L::Service as Service<Request<Body>>>::Future: Send + 'static,
        <L::Service as Service<Request<Body>>>::Error: Into<BoxError> + 'static,
    {
        let wrapper: WrapperLayer<L, axum::routing::Route, ResBody> = WrapperLayer::new(middleware);
        self.middleware
            .push(Arc::new(move |router| router.layer(wrapper.clone())));
    }

    /// Add a default header to all responses
    pub fn add_default_header(&mut self, header_name: &str, header_value: &str) {
        let mut default_headers = HeaderMap::new();
        default_headers.insert(
            HeaderName::from_bytes(header_name.as_bytes()).unwrap(),
            HeaderValue::from_str(header_value).unwrap(),
        );
        self.add_middleware(DefaultHeadersLayer::new(default_headers));
    }

    /// Add a pre-built MethodRouter at the given path
    pub fn add_route(&mut self, path: &str, service_handler: MethodRouter<S>) {
        let service = ServiceBuilder::new().service(service_handler);
        let path = Self::param_to_field(path);
        self.router = self.take_router().route(path.as_str(), service);
    }

    /// Set a fallback MethodRouter for unmatched routes
    pub fn set_fallback(&mut self, service_handler: MethodRouter<S>) {
        let service = ServiceBuilder::new().service(service_handler);
        self.router = self.take_router().fallback(service);
    }

    /// Add a GET route handler
    pub fn add_get<H, T>(&mut self, path: &str, handler: H)
    where
        H: Handler<T, S>,
        T: 'static,
    {
        let method_router =
            Self::convert_handler_to_method_router(Method::GET, handler, self.state.clone());
        let path = Self::param_to_field(path);
        self.router = self.take_router().route(path.as_str(), method_router);
    }

    /// Add a POST route handler
    pub fn add_post<H, T>(&mut self, path: &str, handler: H)
    where
        H: Handler<T, S>,
        T: 'static,
    {
        let method_router =
            Self::convert_handler_to_method_router(Method::POST, handler, self.state.clone());
        let path = Self::param_to_field(path);
        self.router = self.take_router().route(path.as_str(), method_router);
    }

    /// Add a handler for the given HTTP method and path
    pub fn add_handler<H, T>(&mut self, path: &str, method: Method, handler: H)
    where
        H: Handler<T, S>,
        T: 'static,
    {
        let method_router =
            Self::convert_handler_to_method_router(method, handler, self.state.clone());
        let path = Self::param_to_field(path);
        self.router = self.take_router().route(path.as_str(), method_router);
    }

    /// Replace the router's shared state
    pub fn add_state(&mut self, state: S) {
        self.router = self.take_router().with_state(state);
    }

    /// Set a fallback handler for unmatched routes
    pub fn set_fallback_handler<H, T>(&mut self, handler: H)
    where
        H: Handler<T, S>,
        T: 'static,
    {
        self.router = self
            .take_router()
            .fallback(handler)
            .with_state(self.state.clone());
    }

    /// Add a CORS-enabled handler
    #[cfg(feature = "tower-cors")]
    pub fn add_cors_handler<H, T>(&mut self, path: &str, method: Method, handler: H)
    where
        H: Handler<T, S>,
        T: 'static,
    {
        let method_router = Self::add_cors_method_router(method, handler, self.state.clone());
        let path = Self::param_to_field(path);
        self.router = self.take_router().route(path.as_str(), method_router);
    }

    /// Add a WebSocket handler
    #[cfg(feature = "ws")]
    pub fn add_ws_handler<H, T>(&mut self, path: &str, ws_handler: H)
    where
        H: Handler<T, S>,
        T: 'static,
    {
        let service: MethodRouter<S> =
            Self::convert_handler_to_method_router(Method::GET, ws_handler, self.state.clone());
        let path = Self::param_to_field(path);
        self.router = self.take_router().route(path.as_str(), service);
    }

    /// Add a Server-Sent Events handler
    #[cfg(feature = "sse")]
    pub fn add_sse_handler<H, T>(&mut self, path: &str, sse_handler: H)
    where
        H: Handler<T, S>,
        T: 'static,
    {
        let service: MethodRouter<S> =
            Self::convert_handler_to_method_router(Method::GET, sse_handler, self.state.clone());
        let path = Self::param_to_field(path);
        self.router = self.take_router().route(path.as_str(), service);
    }

    /// Add multiple HTTP method handlers at a single path
    pub fn add_handlers<H, T>(&mut self, path: &str, handlers: BTreeMap<Method, H>)
    where
        H: Handler<T, S>,
        T: 'static,
    {
        let mut method_router: MethodRouter<S> = MethodRouter::new();

        for (method, handler) in handlers {
            method_router = Self::add_handler_to_method_router(method_router, method, handler);
        }

        let path = Self::param_to_field(path);
        self.router = self.take_router().route(path.as_str(), method_router);
    }

    /// Add multiple CORS-enabled HTTP method handlers at a single path
    #[cfg(feature = "tower-cors")]
    pub fn add_cors_handlers<H, T>(&mut self, path: &str, handlers: BTreeMap<Method, H>)
    where
        H: Handler<T, S>,
        T: 'static,
    {
        let mut service: MethodRouter<S> = MethodRouter::new();

        for (method, handler) in handlers {
            service = Self::add_cors_handler_to_method_router(service, method, handler);
        }

        let path = Self::param_to_field(path);
        self.router = self.take_router().route(path.as_str(), service);
    }

    /// Add a global CORS middleware layer
    #[cfg(feature = "tower-cors")]
    pub fn add_cors_middleware(&mut self) {
        self.add_middleware(crate::cors::permissive_layer());
    }

    fn add_handler_to_method_router<H, T>(
        method_router: MethodRouter<S>,
        method: Method,
        handler: H,
    ) -> MethodRouter<S>
    where
        H: Handler<T, S>,
        T: 'static,
    {
        match method {
            Method::GET => method_router.get(handler),
            Method::POST => method_router.post(handler),
            Method::PUT => method_router.put(handler),
            Method::PATCH => method_router.patch(handler),
            Method::DELETE => method_router.delete(handler),
            Method::TRACE => method_router.trace(handler),
            Method::HEAD => method_router.head(handler),
            Method::CONNECT => method_router.merge(connect_route(handler)),
            Method::OPTIONS => method_router.options(handler),
            Method::ANY => method_router.fallback(handler),
        }
    }

    fn convert_handler_to_method_router<H, T>(
        method: Method,
        handler: H,
        state: S,
    ) -> MethodRouter<S>
    where
        H: Handler<T, S>,
        T: 'static,
    {
        match method {
            Method::GET => get(handler).with_state(state),
            Method::POST => post(handler).with_state(state),
            Method::PUT => put(handler).with_state(state),
            Method::PATCH => patch(handler).with_state(state),
            Method::DELETE => delete(handler).with_state(state),
            Method::TRACE => trace(handler).with_state(state),
            Method::HEAD => head(handler).with_state(state),
            Method::CONNECT => connect_route(handler).with_state(state),
            Method::OPTIONS => options(handler).with_state(state),
            Method::ANY => any(handler).with_state(state),
        }
    }

    #[cfg(feature = "tower-cors")]
    fn add_cors_handler_to_method_router<H, T>(
        method_router: MethodRouter<S>,
        method: Method,
        handler: H,
    ) -> MethodRouter<S>
    where
        H: Handler<T, S>,
        T: 'static,
    {
        Self::add_handler_to_method_router(method_router, method, handler)
            .layer(crate::cors::permissive_layer())
    }

    #[cfg(feature = "tower-cors")]
    fn add_cors_method_router<H, T>(method: Method, handler: H, state: S) -> MethodRouter<S>
    where
        H: Handler<T, S>,
        T: 'static,
    {
        Self::convert_handler_to_method_router(method, handler, state)
            .layer(crate::cors::permissive_layer())
    }
}

impl AxumRouter<()> {
    /// Add a Tower service as a route handler without state
    pub fn add_service_no_state<Z>(&mut self, path: &str, service: Z)
    where
        Z: Service<Request<Body>, Response = Response<Body>, Error = BoxError>
            + Clone
            + Send
            + Sync
            + 'static,
        Z::Future: Send + 'static,
    {
        let wrapper = WrapperService::new(service);
        let path = Self::param_to_field(path);
        self.router = self.take_router().route_service(path.as_str(), wrapper);
    }

    /// Add a Tower middleware layer without state
    pub fn add_middleware_no_state<L, ResBody>(&mut self, middleware: L)
    where
        L: Layer<axum::routing::Route> + Clone + Send + Sync + 'static,
        L::Service:
            Service<Request<Body>, Response = Response<ResBody>> + Clone + Send + Sync + 'static,
        ResBody: axum::body::HttpBody<Data = Bytes> + Send + 'static,
        ResBody::Error: Into<BoxError>,
        <L::Service as Service<Request<Body>>>::Future: Send + 'static,
        <L::Service as Service<Request<Body>>>::Error: Into<BoxError> + 'static,
    {
        let wrapper: WrapperLayer<L, axum::routing::Route, ResBody> = WrapperLayer::new(middleware);
        self.router = self.take_router().layer(wrapper)
    }

    /// Add a default header without state
    pub fn add_default_header_no_state(&mut self, header_name: &str, header_value: &str) {
        let mut default_headers = HeaderMap::new();
        default_headers.insert(
            HeaderName::from_bytes(header_name.as_bytes()).unwrap(),
            HeaderValue::from_str(header_value).unwrap(),
        );

        self.add_middleware_no_state(DefaultHeadersLayer::new(default_headers));
    }

    /// Add a pre-built MethodRouter without state
    pub fn add_route_no_state(&mut self, path: &str, service_handler: MethodRouter) {
        let service = ServiceBuilder::new().service(service_handler);
        let path = Self::param_to_field(path);
        self.router = self.take_router().route(path.as_str(), service);
    }

    /// Set a fallback MethodRouter without state
    pub fn set_fallback_no_state(&mut self, service_handler: MethodRouter) {
        let service = ServiceBuilder::new().service(service_handler);
        self.router = self.take_router().fallback(service);
    }

    /// Add a GET route handler without state
    pub fn add_get_no_state<H, T>(&mut self, path: &str, handler: H)
    where
        H: Handler<T, ()>,
        T: 'static,
    {
        let method_router = AxumRouter::convert_handler_to_method_router(Method::GET, handler, ());
        let path = Self::param_to_field(path);
        self.router = self.take_router().route(path.as_str(), method_router);
    }

    /// Add a POST route handler without state
    pub fn add_post_no_state<H, T>(&mut self, path: &str, handler: H)
    where
        H: Handler<T, ()>,
        T: 'static,
    {
        let method_router = AxumRouter::convert_handler_to_method_router(Method::POST, handler, ());
        let path = Self::param_to_field(path);
        self.router = self.take_router().route(path.as_str(), method_router);
    }

    /// Add a handler for the given HTTP method without state
    pub fn add_handler_no_state<H, T>(&mut self, path: &str, method: Method, handler: H)
    where
        H: Handler<T, ()>,
        T: 'static,
    {
        let method_router = AxumRouter::convert_handler_to_method_router(method, handler, ());
        let path = Self::param_to_field(path);
        self.router = self.take_router().route(path.as_str(), method_router);
    }

    /// Set a fallback handler without state
    pub fn set_fallback_handler_no_state<H, T>(&mut self, handler: H)
    where
        H: Handler<T, ()>,
        T: 'static,
    {
        self.router = self.take_router().fallback(handler).with_state(());
    }

    /// Add a CORS-enabled handler without state
    #[cfg(feature = "tower-cors")]
    pub fn add_cors_handler_no_state<H, T>(&mut self, path: &str, method: Method, handler: H)
    where
        H: Handler<T, ()>,
        T: 'static,
    {
        let method_router = AxumRouter::add_cors_method_router(method, handler, ());
        let path = Self::param_to_field(path);
        self.router = self.take_router().route(path.as_str(), method_router);
    }

    /// Add a WebSocket handler without state
    #[cfg(feature = "ws")]
    pub fn add_ws_handler_no_state<H, T>(&mut self, path: &str, ws_handler: H)
    where
        H: Handler<T, ()>,
        T: 'static,
    {
        let service: MethodRouter =
            AxumRouter::convert_handler_to_method_router(Method::GET, ws_handler, ());
        let path = Self::param_to_field(path);
        self.router = self.take_router().route(path.as_str(), service);
    }

    /// Add a Server-Sent Events handler without state
    #[cfg(feature = "sse")]
    pub fn add_sse_handler_no_state<H, T>(&mut self, path: &str, sse_handler: H)
    where
        H: Handler<T, ()>,
        T: 'static,
    {
        let service: MethodRouter =
            AxumRouter::convert_handler_to_method_router(Method::GET, sse_handler, ());
        let path = Self::param_to_field(path);
        self.router = self.take_router().route(path.as_str(), service);
    }

    /// Add multiple HTTP method handlers without state
    pub fn add_handlers_no_state<H, T>(&mut self, path: &str, handlers: BTreeMap<Method, H>)
    where
        H: Handler<T, ()>,
        T: 'static,
    {
        let mut method_router: MethodRouter = MethodRouter::new();

        for (method, handler) in handlers {
            method_router =
                AxumRouter::add_handler_to_method_router(method_router, method, handler);
        }

        let path = Self::param_to_field(path);
        self.router = self.take_router().route(path.as_str(), method_router);
    }

    /// Add a global CORS middleware without state
    #[cfg(feature = "tower-cors")]
    pub fn add_cors_middleware_no_state(&mut self) {
        self.add_middleware_no_state(crate::cors::permissive_layer());
    }

    /// Add multiple CORS-enabled HTTP method handlers without state
    #[cfg(feature = "tower-cors")]
    pub fn add_cors_handlers_no_state<H, T>(&mut self, path: &str, handlers: BTreeMap<Method, H>)
    where
        H: Handler<T, ()>,
        T: 'static,
    {
        let mut service: MethodRouter = MethodRouter::new();

        for (method, handler) in handlers {
            service = AxumRouter::add_cors_handler_to_method_router(service, method, handler);
        }

        let path = Self::param_to_field(path);
        self.router = self.take_router().route(path.as_str(), service);
    }
}
