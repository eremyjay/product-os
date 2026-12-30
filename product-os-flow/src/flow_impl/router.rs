//! Router implementation
//!
//! Main router struct that wraps a method-aware radix tree and provides the
//! full routing API including middleware pipeline, fallback handlers, default
//! headers, and CORS support.

#[cfg(feature = "tower-compat")]
use futures_util::lock::Mutex;
use std::collections::BTreeMap;
use std::convert::Infallible;
use std::future::Future;
use std::pin::Pin;
use std::prelude::v1::*;
use std::sync::Arc;
use std::task::{Context, Poll};

#[cfg(feature = "tower-cors")]
use tower::Layer as _;
#[cfg(feature = "tower-compat")]
use tower::Service;
#[cfg(any(any(), feature = "tower-cors"))]
use tower::ServiceExt;

use super::core::body::{Body, Response};
use crate::{HeaderName, HeaderValue, Request, StatusCode};
use product_os_request::Method;

use super::core::{Handler, RadixTree};

type HandlerFn<S> =
    Arc<dyn Fn(Request<Body>, S) -> Pin<Box<dyn Future<Output = Response> + Send>> + Send + Sync>;

/// Shared only between the tracing layer and the registered endpoint.
#[derive(Clone, Default)]
pub(crate) struct RouteCapture(Arc<std::sync::OnceLock<Arc<str>>>);

impl RouteCapture {
    pub(crate) fn get(&self) -> Option<&str> {
        self.0.get().map(AsRef::as_ref)
    }
}

fn with_registered_route<S: 'static>(path: &str, handler: HandlerFn<S>) -> HandlerFn<S> {
    if product_os_log_trace::RouteTemplate::new(path).is_none() {
        return handler;
    }
    let route: Arc<str> = Arc::from(path);
    Arc::new(move |request, state| {
        if let Some(capture) = request.extensions().get::<RouteCapture>() {
            let _ = capture.0.set(route.clone());
        }
        handler(request, state)
    })
}

fn generated_error(allowed: Option<HeaderValue>) -> Response {
    if let Some(allowed) = allowed {
        product_os_http::Response::builder()
            .status(StatusCode::METHOD_NOT_ALLOWED)
            .header("allow", allowed)
            .body(Body::empty())
            .unwrap()
    } else {
        product_os_http::Response::builder()
            .status(StatusCode::NOT_FOUND)
            .body(Body::empty())
            .unwrap()
    }
}

fn apply_default_headers(response: &mut Response, headers: &[(HeaderName, HeaderValue)]) {
    for (name, value) in headers {
        if !response.headers().contains_key(name) {
            response.headers_mut().insert(name.clone(), value.clone());
        }
    }
}

/// Path parameters stored in request extensions. Router-produced values refer
/// to the retained URI and share their names with the registered route.
#[derive(Clone, Debug)]
pub struct PathParams {
    inner: PathParamsInner,
}

#[derive(Clone, Debug)]
enum PathParamsInner {
    Owned(smallvec::SmallVec<[(String, String); 1]>),
    #[cfg(feature = "borrowed-captures")]
    Inline {
        names: Arc<[String]>,
        value: smallvec::SmallVec<[u8; 24]>,
    },
    #[cfg(feature = "borrowed-captures")]
    Captured {
        names: Arc<[String]>,
        uri: product_os_http::Uri,
        ranges: smallvec::SmallVec<[std::ops::Range<usize>; 4]>,
    },
}

impl From<Vec<(String, String)>> for PathParams {
    fn from(params: Vec<(String, String)>) -> Self {
        Self {
            inner: PathParamsInner::Owned(smallvec::SmallVec::from_vec(params)),
        }
    }
}

impl PathParams {
    #[cfg(feature = "borrowed-captures")]
    fn captured(uri: &product_os_http::Uri, names: Arc<[String]>, values: &[&str]) -> Self {
        // Short single captures fit inline and avoid cloning the URI.
        if let [value] = values {
            if value.len() <= 24 {
                return Self {
                    inner: PathParamsInner::Inline {
                        names,
                        value: smallvec::SmallVec::from_slice(value.as_bytes()),
                    },
                };
            }
        }
        let path = uri.path();
        let base = path.as_ptr() as usize;
        let ranges = values
            .iter()
            .map(|value| {
                let start = (value.as_ptr() as usize)
                    .checked_sub(base)
                    .expect("capture outside path");
                let end = start.checked_add(value.len()).expect("capture overflow");
                assert!(path.get(start..end).is_some(), "capture outside path");
                start..end
            })
            .collect();
        Self {
            inner: PathParamsInner::Captured {
                names,
                uri: uri.clone(),
                ranges,
            },
        }
    }

    pub fn len(&self) -> usize {
        match &self.inner {
            PathParamsInner::Owned(params) => params.len(),
            #[cfg(feature = "borrowed-captures")]
            PathParamsInner::Inline { .. } => 1,
            #[cfg(feature = "borrowed-captures")]
            PathParamsInner::Captured { ranges, .. } => ranges.len(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn get(&self, index: usize) -> Option<(&str, &str)> {
        match &self.inner {
            PathParamsInner::Owned(params) => {
                params.get(index).map(|(k, v)| (k.as_str(), v.as_str()))
            }
            #[cfg(feature = "borrowed-captures")]
            PathParamsInner::Inline { names, value } => Some((
                names.get(index)?.as_str(),
                std::str::from_utf8(value).expect("valid path capture"),
            )),
            #[cfg(feature = "borrowed-captures")]
            PathParamsInner::Captured { names, uri, ranges } => Some((
                names.get(index)?.as_str(),
                uri.path().get(ranges.get(index)?.clone())?,
            )),
        }
    }

    pub fn iter(&self) -> impl ExactSizeIterator<Item = (&str, &str)> + '_ {
        (0..self.len()).map(|index| self.get(index).expect("valid path capture"))
    }

    /// Materialize owned pairs for callers that need to retain them separately.
    pub fn to_vec(&self) -> Vec<(String, String)> {
        self.iter()
            .map(|(key, value)| (key.to_owned(), value.to_owned()))
            .collect()
    }
}

/// Middleware closure type: takes a request and a "next" callback, returns a response.
type MiddlewareFn<S> = Arc<
    dyn Fn(
            Request<Body>,
            S,
            Arc<
                dyn Fn(Request<Body>, S) -> Pin<Box<dyn Future<Output = Response> + Send>>
                    + Send
                    + Sync,
            >,
        ) -> Pin<Box<dyn Future<Output = Response> + Send>>
        + Send
        + Sync,
>;

#[derive(Clone)]
struct Continuation<S> {
    next: HandlerFn<S>,
    state: S,
}

#[cfg(feature = "pathway")]
#[derive(Clone)]
pub(super) struct PathwayContext(pub(super) product_os_pathway::RequestContext);

/// Native Pathway continuation for Flow wrappers.
///
/// The request must be the one supplied by Flow to the middleware. Calling the
/// continuation forwards the supplied context to downstream Pathway wrappers
/// and services. Replacing the request without preserving its extensions loses
/// Flow's continuation and returns an internal-server-error response.
#[cfg(feature = "pathway")]
pub struct PathwayNext<S>(std::marker::PhantomData<fn() -> S>);

#[cfg(feature = "pathway")]
impl<S> Clone for PathwayNext<S> {
    fn clone(&self) -> Self {
        Self(std::marker::PhantomData)
    }
}

/// Deferred execution of a native wrapper continuation.
#[cfg(feature = "pathway")]
#[pin_project::pin_project]
pub struct PathwayNextFuture<S> {
    request: Option<Request<Body>>,
    continuation: Option<Continuation<S>>,
    future: Option<Pin<Box<dyn Future<Output = Response> + Send>>>,
    finished: bool,
}

#[cfg(all(test, feature = "pathway"))]
mod pathway_next_future_tests {
    use super::*;
    use product_os_pathway::{RequestContext, Service};
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn continuation_starts_on_poll_and_pending_work_drops_on_cancel() {
        struct Guard(Arc<AtomicUsize>);
        impl Drop for Guard {
            fn drop(&mut self) {
                self.0.fetch_add(1, Ordering::SeqCst);
            }
        }
        let starts = Arc::new(AtomicUsize::new(0));
        let drops = Arc::new(AtomicUsize::new(0));
        let next: HandlerFn<()> = {
            let starts = starts.clone();
            let drops = drops.clone();
            Arc::new(move |_, ()| {
                starts.fetch_add(1, Ordering::SeqCst);
                let guard = Guard(drops.clone());
                Box::pin(async move {
                    let _guard = guard;
                    std::future::pending::<Response>().await
                })
            })
        };
        let request = || {
            let mut request = Request::new(Body::empty());
            request.extensions_mut().insert(Continuation {
                next: next.clone(),
                state: (),
            });
            request
        };
        let service = PathwayNext::<()>(std::marker::PhantomData);
        let context = RequestContext::new();
        drop(service.execute(request(), &context));
        assert_eq!(starts.load(Ordering::SeqCst), 0);
        let mut future = Box::pin(service.execute(request(), &context));
        let mut cx = Context::from_waker(std::task::Waker::noop());
        assert!(future.as_mut().poll(&mut cx).is_pending());
        assert_eq!(starts.load(Ordering::SeqCst), 1);
        drop(future);
        assert_eq!(drops.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn missing_continuation_returns_internal_error() {
        let service = PathwayNext::<()>(std::marker::PhantomData);
        let context = RequestContext::new();
        let mut future = Box::pin(service.execute(Request::new(Body::empty()), &context));
        let mut cx = Context::from_waker(std::task::Waker::noop());
        match future.as_mut().poll(&mut cx) {
            Poll::Ready(Ok(response)) => {
                assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR)
            }
            _ => panic!("missing continuation should fail immediately"),
        }
    }
}

#[cfg(feature = "pathway")]
impl<S> Future for PathwayNextFuture<S> {
    type Output = Result<Response, Infallible>;

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        let this = self.project();
        assert!(!*this.finished, "continuation polled after completion");
        if this.future.is_none() {
            match (this.continuation.take(), this.request.take()) {
                (Some(continuation), Some(request)) => {
                    *this.future = Some((continuation.next)(request, continuation.state));
                }
                _ => {
                    *this.finished = true;
                    return Poll::Ready(Ok(product_os_http::Response::builder()
                        .status(StatusCode::INTERNAL_SERVER_ERROR)
                        .body(Body::empty())
                        .unwrap()));
                }
            }
        }
        match this
            .future
            .as_mut()
            .expect("continuation initialized")
            .as_mut()
            .poll(cx)
        {
            Poll::Pending => Poll::Pending,
            Poll::Ready(response) => {
                this.future.take();
                *this.finished = true;
                Poll::Ready(Ok(response))
            }
        }
    }
}

#[cfg(feature = "pathway")]
impl<S: Clone + Send + Sync + 'static> product_os_pathway::Service<Request<Body>>
    for PathwayNext<S>
{
    type Response = Response;
    type Error = Infallible;
    type Future<'a> = PathwayNextFuture<S>;

    fn execute<'a>(
        &'a self,
        mut request: Request<Body>,
        context: &'a product_os_pathway::RequestContext,
    ) -> Self::Future<'a>
    where
        Request<Body>: 'a,
    {
        let continuation = request.extensions_mut().remove::<Continuation<S>>();
        request
            .extensions_mut()
            .insert(PathwayContext(context.clone()));
        PathwayNextFuture {
            request: Some(request),
            continuation,
            future: None,
            finished: false,
        }
    }
}

#[derive(Clone)]
struct DispatchHandler<S>(HandlerFn<S>);

// Poll readiness and call under the same lock. The lock is released before
// awaiting the response, so independent requests can remain in flight.
#[cfg(feature = "tower-compat")]
async fn call_ready<Z>(service: Arc<Mutex<Z>>, request: Request<Body>) -> Response
where
    Z: Service<Request<Body>, Response = Response, Error = Infallible> + Send,
    Z::Future: Send,
{
    let future = {
        let mut service = service.lock().await;
        match std::future::poll_fn(|cx| service.poll_ready(cx)).await {
            Ok(()) => service.call(request),
            Err(error) => match error {},
        }
    };
    match future.await {
        Ok(response) => response,
        Err(error) => match error {},
    }
}

/// Adapter that wraps the Flow middleware "next" callback as a `tower::Service`.
///
/// This allows Tower `Layer`s to wrap the next handler in the pipeline,
/// bridging the gap between Tower's service model and Flow's closure-based
/// middleware chain.
pub struct NextService<S> {
    pub(super) next: Arc<
        dyn Fn(Request<Body>, S) -> Pin<Box<dyn Future<Output = Response> + Send>> + Send + Sync,
    >,
    pub(super) state: S,
}

impl<S: Clone + Send + Sync + 'static> Clone for NextService<S> {
    fn clone(&self) -> Self {
        Self {
            next: self.next.clone(),
            state: self.state.clone(),
        }
    }
}

#[cfg(feature = "tower-compat")]
impl<S: Clone + Send + Sync + 'static> tower::Service<Request<Body>> for NextService<S> {
    type Response = Response;
    type Error = Infallible;
    type Future = Pin<Box<dyn Future<Output = Result<Response, Infallible>> + Send>>;

    fn poll_ready(&mut self, _cx: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        Poll::Ready(Ok(()))
    }

    fn call(&mut self, req: Request<Body>) -> Self::Future {
        let next = self.next.clone();
        let state = self.state.clone();
        Box::pin(async move { Ok(next(req, state).await) })
    }
}

#[cfg(feature = "pathway")]
impl<S: Clone + Send + Sync + 'static> product_os_pathway::Service<Request<Body>>
    for NextService<S>
{
    type Response = Response;
    type Error = Infallible;
    type Future<'a>
        = product_os_pathway::SendBoxFuture<'a, Result<Response, Infallible>>
    where
        Self: 'a,
        Request<Body>: 'a;

    fn execute<'a>(
        &'a self,
        mut request: Request<Body>,
        context: &'a product_os_pathway::RequestContext,
    ) -> Self::Future<'a>
    where
        Request<Body>: 'a,
    {
        request
            .extensions_mut()
            .insert(PathwayContext(context.clone()));
        let next = self.next.clone();
        let state = self.state.clone();
        Box::pin(async move { Ok(next(request, state).await) })
    }
}

/// WebSocket handler callback type used for native Flow WS support.
#[cfg(all(feature = "ws", not(any())))]
pub type WsHandlerCallback =
    Arc<dyn Fn(super::ws::WebSocket) -> Pin<Box<dyn Future<Output = ()> + Send>> + Send + Sync>;

/// Router implementation
pub struct Router<S = ()> {
    inner: Arc<RouterInner<S>>,
}

#[derive(Clone)]
struct RouterInner<S> {
    tree: Arc<RadixTree<HandlerFn<S>>>,
    state: Arc<S>,
    fallback: Option<HandlerFn<S>>,
    default_headers: Arc<Vec<(HeaderName, HeaderValue)>>,
    middleware_stack: Arc<Vec<MiddlewareFn<S>>>,
    middleware_pipeline: Option<HandlerFn<S>>,
    #[cfg(all(feature = "ws", not(any())))]
    ws_tree: Arc<RadixTree<WsHandlerCallback>>,
}

impl Router<()> {
    pub fn new() -> Self {
        Self::new_with_state(())
    }
}

impl Default for Router<()> {
    fn default() -> Self {
        Self::new()
    }
}

impl<S: Clone + Send + Sync + 'static> Router<S> {
    pub fn new_with_state(state: S) -> Self {
        Self {
            inner: Arc::new(RouterInner {
                tree: Arc::new(RadixTree::new()),
                state: Arc::new(state),
                fallback: None,
                default_headers: Arc::new(Vec::new()),
                middleware_stack: Arc::new(Vec::new()),
                middleware_pipeline: None,
                #[cfg(all(feature = "ws", not(any())))]
                ws_tree: Arc::new(RadixTree::new()),
            }),
        }
    }

    fn push_middleware(&mut self, middleware: MiddlewareFn<S>) {
        Arc::make_mut(&mut Arc::make_mut(&mut self.inner).middleware_stack).push(middleware);
        let mut next: HandlerFn<S> = Arc::new(|mut request, state| {
            let handler = request.extensions_mut().remove::<DispatchHandler<S>>();
            Box::pin(async move {
                match handler {
                    Some(handler) => (handler.0)(request, state).await,
                    None => product_os_http::Response::builder()
                        .status(StatusCode::INTERNAL_SERVER_ERROR)
                        .body(Body::empty())
                        .unwrap(),
                }
            })
        });
        for middleware in self.inner.middleware_stack.iter().rev() {
            let inner = next;
            let middleware = middleware.clone();
            next = Arc::new(move |request, state| middleware(request, state, inner.clone()));
        }
        Arc::make_mut(&mut self.inner).middleware_pipeline = Some(next);
    }

    /// Convert Express-style path parameters to the brace-style form used by the router.
    ///
    /// `:id` becomes `{id}`, `*path` becomes `{*path}`
    pub fn param_to_field(path: &str) -> String {
        crate::route_path::param_to_field(path)
    }

    /// Build the optional contiguous route index before accepting requests.
    /// Any subsequent route registration invalidates the index.
    #[cfg(feature = "compiled-routes")]
    pub fn prepare_routes(&self) {
        self.inner.tree.prepare();
    }

    pub fn get_router(&self) -> Self {
        self.clone()
    }

    pub fn get_router_mut(&mut self) -> &mut Self {
        self
    }

    // ========================================================================
    // Handler registration
    // ========================================================================

    fn register_handler<H, T>(&mut self, path: &str, method: Method, handler: H)
    where
        H: Handler<T, S> + Send + Sync + 'static,
        T: 'static,
    {
        let path = Self::param_to_field(path);
        let handler_fn: HandlerFn<S> =
            Arc::new(move |req: Request<Body>, state: S| handler.clone().call_boxed(req, state));
        let handler_fn = with_registered_route(&path, handler_fn);
        Arc::make_mut(&mut Arc::make_mut(&mut self.inner).tree)
            .insert_with_method(&path, method, handler_fn);
    }

    pub fn add_get<H, T>(&mut self, path: &str, handler: H)
    where
        H: Handler<T, S> + Send + Sync + 'static,
        T: 'static,
    {
        self.register_handler(path, Method::GET, handler);
    }

    pub fn add_post<H, T>(&mut self, path: &str, handler: H)
    where
        H: Handler<T, S> + Send + Sync + 'static,
        T: 'static,
    {
        self.register_handler(path, Method::POST, handler);
    }

    pub fn add_handler<H, T>(&mut self, path: &str, method: Method, handler: H)
    where
        H: Handler<T, S> + Send + Sync + 'static,
        T: 'static,
    {
        self.register_handler(path, method, handler);
    }

    pub fn add_handlers<H, T>(&mut self, path: &str, handlers: BTreeMap<Method, H>)
    where
        H: Handler<T, S> + Send + Sync + 'static,
        T: 'static,
    {
        for (method, handler) in handlers {
            self.register_handler(path, method, handler);
        }
    }

    // ========================================================================
    // CORS handlers
    // ========================================================================

    pub fn add_cors_handler<H, T>(&mut self, path: &str, method: Method, handler: H)
    where
        H: Handler<T, S> + Send + Sync + 'static,
        T: 'static,
    {
        self.register_cors_handler(path, method, handler);
        self.upsert_cors_options(path);
    }

    pub fn add_cors_handlers<H, T>(&mut self, path: &str, handlers: BTreeMap<Method, H>)
    where
        H: Handler<T, S> + Send + Sync + 'static,
        T: 'static,
    {
        for (method, handler) in handlers {
            self.register_cors_handler(path, method, handler);
        }
        self.upsert_cors_options(path);
    }

    fn register_cors_handler<H, T>(&mut self, path: &str, method: Method, handler: H)
    where
        H: Handler<T, S> + Send + Sync + 'static,
        T: 'static,
    {
        let path = Self::param_to_field(path);
        let handler_fn: HandlerFn<S> =
            Arc::new(move |req: Request<Body>, state: S| handler.clone().call_boxed(req, state));
        Arc::make_mut(&mut Arc::make_mut(&mut self.inner).tree).insert_with_method(
            &path,
            method,
            with_registered_route(&path, Self::wrap_cors(handler_fn)),
        );
    }

    fn upsert_cors_options(&mut self, path: &str) {
        let converted = Self::param_to_field(path);
        let mut allowed: Vec<_> = self
            .inner
            .tree
            .methods_for_path(&converted)
            .unwrap_or_default()
            .iter()
            .filter(|method| **method != Method::ANY)
            .map(|method| method.to_http_method().as_str().to_owned())
            .collect();
        allowed.sort();
        let allowed = allowed.join(", ");
        let options_handler: HandlerFn<S> = Arc::new(move |_req, _state| {
            let allowed = allowed.clone();
            Box::pin(async move {
                product_os_http::Response::builder()
                    .status(StatusCode::METHOD_NOT_ALLOWED)
                    .header("allow", allowed)
                    .body(Body::empty())
                    .unwrap()
            }) as Pin<Box<dyn Future<Output = Response> + Send>>
        });
        Arc::make_mut(&mut Arc::make_mut(&mut self.inner).tree).insert_with_method(
            &converted,
            Method::OPTIONS,
            with_registered_route(&converted, Self::wrap_cors(options_handler)),
        );
    }

    #[cfg(feature = "tower-cors")]
    fn wrap_cors(handler: HandlerFn<S>) -> HandlerFn<S> {
        let cors = crate::cors::permissive_layer();
        Arc::new(move |request, state| {
            let handler = handler.clone();
            let cors = cors.clone();
            Box::pin(async move {
                let service = tower::service_fn(move |request| {
                    let handler = handler.clone();
                    let state = state.clone();
                    async move { Ok::<_, Infallible>(handler(request, state).await) }
                });
                match cors.layer(service).oneshot(request).await {
                    Ok(response) => response,
                    Err(error) => match error {},
                }
            }) as Pin<Box<dyn Future<Output = Response> + Send>>
        })
    }

    #[cfg(not(feature = "tower-cors"))]
    fn wrap_cors(handler: HandlerFn<S>) -> HandlerFn<S> {
        handler
    }

    #[cfg(feature = "tower-cors")]
    pub fn add_cors_middleware(&mut self) {
        self.add_middleware(crate::cors::permissive_layer());
    }

    // ========================================================================
    // Services and middleware
    // ========================================================================

    #[cfg(feature = "tower-compat")]
    pub fn add_service<Z>(&mut self, path: &str, service: Z)
    where
        Z: tower::Service<Request<Body>, Response = Response, Error = Infallible>
            + Clone
            + Send
            + Sync
            + 'static,
        Z::Future: Send + 'static,
    {
        let path = Self::param_to_field(path);
        let service = Arc::new(Mutex::new(service));
        let handler_fn: HandlerFn<S> = Arc::new(move |req, _state| {
            let service = service.clone();
            Box::pin(async move { call_ready(service, req).await })
        });
        Arc::make_mut(&mut Arc::make_mut(&mut self.inner).tree).insert_with_method(
            &path,
            Method::ANY,
            with_registered_route(&path, handler_fn),
        );
    }

    /// Register a Pathway service directly as a route.
    ///
    /// The service inherits an upstream Pathway wrapper context, or the
    /// factory creates one when none exists. Context deadlines and cancellation
    /// are descriptive unless the service enforces them. Flow
    /// shares the service across calls and drops the execution future when a
    /// request is cancelled. This registration does not require Tower
    /// readiness; Flow's other routing and middleware paths may still use Tower.
    #[cfg(feature = "pathway")]
    pub fn add_pathway_service<Z, F>(&mut self, path: &str, service: Z, context_factory: F)
    where
        Z: product_os_pathway::Service<Request<Body>, Response = Response, Error = Infallible>
            + Send
            + Sync
            + 'static,
        for<'a> Z::Future<'a>: Send,
        F: Fn(&Request<Body>) -> product_os_pathway::RequestContext + Send + Sync + 'static,
    {
        self.add_pathway_service_for_method(path, Method::ANY, service, context_factory);
    }

    /// Register a Pathway service for one method, or [`Method::ANY`] as a wildcard.
    ///
    /// Context inheritance and service ownership match [`Self::add_pathway_service`].
    /// Multiple methods may be registered on the same route; unmatched methods
    /// follow the router's normal method-not-allowed behavior.
    #[cfg(feature = "pathway")]
    pub fn add_pathway_service_for_method<Z, F>(
        &mut self,
        path: &str,
        method: Method,
        service: Z,
        context_factory: F,
    ) where
        Z: product_os_pathway::Service<Request<Body>, Response = Response, Error = Infallible>
            + Send
            + Sync
            + 'static,
        for<'a> Z::Future<'a>: Send,
        F: Fn(&Request<Body>) -> product_os_pathway::RequestContext + Send + Sync + 'static,
    {
        let path = Self::param_to_field(path);
        let service = Arc::new(service);
        let factory = Arc::new(context_factory);
        let handler_fn: HandlerFn<S> = Arc::new(move |request, _state| {
            let service = service.clone();
            let context = request
                .extensions()
                .get::<PathwayContext>()
                .map(|context| context.0.clone())
                .unwrap_or_else(|| factory(&request));
            Box::pin(async move {
                match product_os_pathway::Service::execute(service.as_ref(), request, &context)
                    .await
                {
                    Ok(response) => response,
                    Err(never) => match never {},
                }
            })
        });
        Arc::make_mut(&mut Arc::make_mut(&mut self.inner).tree).insert_with_method(
            &path,
            method,
            with_registered_route(&path, handler_fn),
        );
    }

    /// Register a native Pathway wrapper in Flow's middleware pipeline.
    ///
    /// Registration order is outermost first. The first Pathway wrapper on a
    /// request creates a context with its factory; later Pathway wrappers and
    /// registered Pathway services inherit that context. Calling [`PathwayNext`]
    /// with a child context forwards that child. The factory is not consulted
    /// when a context was already supplied by an earlier Pathway wrapper.
    /// Context deadlines and cancellation require explicit enforcement by the
    /// configured wrappers. The wrapper and service are shared between requests;
    /// no Tower readiness reservation is made at this native boundary.
    #[cfg(feature = "pathway")]
    pub fn add_pathway_wrapper<W, F>(&mut self, wrapper: W, context_factory: F)
    where
        W: product_os_pathway::ServiceWrapper<PathwayNext<S>>,
        W::Service: product_os_pathway::Service<Request<Body>, Response = Response, Error = Infallible>
            + Send
            + Sync
            + 'static,
        for<'a> <W::Service as product_os_pathway::Service<Request<Body>>>::Future<'a>: Send,
        F: Fn(&Request<Body>) -> product_os_pathway::RequestContext + Send + Sync + 'static,
    {
        let service = Arc::new(wrapper.wrap(PathwayNext(std::marker::PhantomData)));
        let factory = Arc::new(context_factory);
        let middleware: MiddlewareFn<S> = Arc::new(move |mut request, state, next| {
            let context = request
                .extensions()
                .get::<PathwayContext>()
                .map(|context| context.0.clone())
                .unwrap_or_else(|| factory(&request));
            request
                .extensions_mut()
                .insert(PathwayContext(context.clone()));
            request
                .extensions_mut()
                .insert(Continuation { next, state });
            let service = service.clone();
            Box::pin(async move {
                match product_os_pathway::Service::execute(service.as_ref(), request, &context)
                    .await
                {
                    Ok(response) => response,
                    Err(never) => match never {},
                }
            })
        });
        self.push_middleware(middleware);
    }

    #[cfg(feature = "tower-compat")]
    pub fn add_middleware<L>(&mut self, layer: L)
    where
        L: tower::Layer<NextService<S>> + Clone + Send + Sync + 'static,
        L::Service: tower::Service<Request<Body>, Response = Response, Error = Infallible>
            + Clone
            + Send
            + Sync
            + 'static,
        <L::Service as tower::Service<Request<Body>>>::Future: Send + 'static,
    {
        let next_svc = NextService {
            next: Arc::new(|mut request, _state| {
                Box::pin(async move {
                    match request.extensions_mut().remove::<Continuation<S>>() {
                        Some(continuation) => {
                            (continuation.next)(request, continuation.state).await
                        }
                        None => product_os_http::Response::builder()
                            .status(500)
                            .body(Body::empty())
                            .unwrap(),
                    }
                })
            }),
            state: self.get_state(),
        };
        let layered = Arc::new(Mutex::new(layer.layer(next_svc)));
        let mw: MiddlewareFn<S> = Arc::new(move |mut req, state, next| {
            req.extensions_mut().insert(Continuation { next, state });
            let layered = layered.clone();
            Box::pin(async move { call_ready(layered, req).await })
        });
        self.push_middleware(mw);
    }

    /// Insert a value into request extensions for all subsequent handlers.
    pub fn add_extension<T: Clone + Send + Sync + 'static>(&mut self, value: T) {
        let mw: MiddlewareFn<S> = Arc::new(move |mut req, state, next| {
            let val = value.clone();
            Box::pin(async move {
                req.extensions_mut().insert(val);
                // Preserve the state clone performed by NextService while
                // avoiding its extra boxed future for this built-in layer.
                next(req, state.clone()).await
            }) as Pin<Box<dyn Future<Output = Response> + Send>>
        });
        self.push_middleware(mw);
    }

    pub fn add_default_header(&mut self, header_name: &str, header_value: &str) {
        if let (Ok(name), Ok(value)) = (
            header_name.parse::<HeaderName>(),
            header_value.parse::<HeaderValue>(),
        ) {
            Arc::make_mut(&mut Arc::make_mut(&mut self.inner).default_headers).push((name, value));
        }
    }

    /// Register a method router at a path.
    pub fn add_route(&mut self, path: &str, method_router: super::method_router::MethodRouter<S>) {
        let path = Self::param_to_field(path);
        for (method, endpoint) in method_router.endpoints {
            Arc::make_mut(&mut Arc::make_mut(&mut self.inner).tree).insert_with_method(
                &path,
                method,
                with_registered_route(&path, endpoint),
            );
        }
    }

    pub fn add_state(&mut self, state: S) {
        Arc::make_mut(&mut self.inner).state = Arc::new(state);
    }

    pub fn get_state(&self) -> S {
        self.inner.state.as_ref().clone()
    }

    // ========================================================================
    // WebSocket / SSE
    // ========================================================================

    #[cfg(all(feature = "ws", any()))]
    pub fn add_ws_handler<H, T>(&mut self, path: &str, handler: H)
    where
        H: Handler<T, S> + Send + Sync + 'static,
        T: 'static,
    {
        self.register_handler(path, Method::GET, handler);
    }

    #[cfg(all(feature = "ws", not(any())))]
    pub fn add_ws_handler<H, T>(&mut self, path: &str, handler: H)
    where
        H: Handler<T, S>,
        T: 'static,
    {
        self.register_handler(path, Method::GET, handler.clone());
        self.register_handler(path, Method::CONNECT, handler);
    }

    /// Register a native Flow WebSocket handler.
    ///
    /// The handler receives a `WebSocket` after the HTTP upgrade has been
    /// performed by the server layer. The path is stored in a separate map
    /// so the server can intercept upgrade requests before body conversion.
    #[cfg(all(feature = "ws", not(any())))]
    pub fn add_ws_callback<F, Fut>(&mut self, path: &str, handler: F)
    where
        F: Fn(super::ws::WebSocket) -> Fut + Send + Sync + Clone + 'static,
        Fut: Future<Output = ()> + Send + 'static,
    {
        let converted = Self::param_to_field(path);
        let callback: WsHandlerCallback = Arc::new(move |ws| {
            let h = handler.clone();
            Box::pin(async move { h(ws).await }) as Pin<Box<dyn Future<Output = ()> + Send>>
        });
        Arc::make_mut(&mut Arc::make_mut(&mut self.inner).ws_tree)
            .insert(&converted, callback.clone());
        // Both HTTP upgrades and extended CONNECT pass through middleware.
        let handler: HandlerFn<S> = Arc::new(move |request, _state| {
            let callback = callback.clone();
            Box::pin(async move {
                match request.extensions().get::<super::ws::Http3Upgrade>() {
                    Some(upgrade) => upgrade.accept(callback),
                    None => product_os_http::Response::builder()
                        .status(StatusCode::BAD_REQUEST)
                        .body(Body::empty())
                        .unwrap(),
                }
            })
        });
        Arc::make_mut(&mut Arc::make_mut(&mut self.inner).tree).insert_with_method(
            &converted,
            Method::CONNECT,
            handler,
        );
    }

    /// Look up a native WebSocket handler for the given path.
    ///
    /// Called by the server layer before body conversion to intercept
    /// upgrade requests. Uses radix tree matching so path parameters work.
    #[cfg(all(feature = "ws", not(any())))]
    pub fn lookup_ws_handler(&mut self, path: &str) -> Option<WsHandlerCallback> {
        self.inner
            .ws_tree
            .lookup_with_method_shared(path, &Method::GET)
            .map(|(handler, _params)| handler)
    }

    #[cfg(feature = "sse")]
    pub fn add_sse_handler<H, T>(&mut self, path: &str, handler: H)
    where
        H: Handler<T, S> + Send + Sync + 'static,
        T: 'static,
    {
        self.register_handler(path, Method::GET, handler);
    }

    // ========================================================================
    // Fallback
    // ========================================================================

    /// Set a fallback with method-specific handlers.
    pub fn set_fallback(&mut self, router: super::method_router::MethodRouter<S>) {
        let endpoints = router.endpoints;
        Arc::make_mut(&mut self.inner).fallback = Some(Arc::new(move |request, state| {
            let method = Method::from_http_method(request.method());
            let endpoint = endpoints
                .get(&method)
                .or_else(|| {
                    if method == Method::HEAD {
                        endpoints.get(&Method::GET)
                    } else {
                        None
                    }
                })
                .or_else(|| endpoints.get(&Method::ANY))
                .cloned();
            Box::pin(async move {
                match endpoint {
                    Some(endpoint) => endpoint(request, state).await,
                    None => product_os_http::Response::builder()
                        .status(405)
                        .body(Body::empty())
                        .unwrap(),
                }
            })
        }));
    }

    pub fn set_fallback_handler<H, T>(&mut self, handler: H)
    where
        H: Handler<T, S> + Send + Sync + 'static,
        T: 'static,
    {
        Arc::make_mut(&mut self.inner).fallback =
            Some(Arc::new(move |req: Request<Body>, state: S| {
                handler.clone().call_boxed(req, state)
            }));
    }

    // ========================================================================
    // Stateless variants
    // ========================================================================

    #[cfg(feature = "tower-compat")]
    pub fn add_service_no_state<Z>(&mut self, path: &str, service: Z)
    where
        Z: tower::Service<Request<Body>, Response = Response, Error = Infallible>
            + Clone
            + Send
            + Sync
            + 'static,
        Z::Future: Send + 'static,
    {
        self.add_service(path, service);
    }

    #[cfg(feature = "tower-compat")]
    pub fn add_middleware_no_state<L>(&mut self, middleware: L)
    where
        L: tower::Layer<NextService<S>> + Clone + Send + Sync + 'static,
        L::Service: tower::Service<Request<Body>, Response = Response, Error = Infallible>
            + Clone
            + Send
            + Sync
            + 'static,
        <L::Service as tower::Service<Request<Body>>>::Future: Send + 'static,
    {
        self.add_middleware(middleware);
    }

    pub fn add_default_header_no_state(&mut self, header_name: &str, header_value: &str) {
        self.add_default_header(header_name, header_value);
    }

    pub fn add_route_no_state(
        &mut self,
        path: &str,
        method_router: super::method_router::MethodRouter<S>,
    ) {
        self.add_route(path, method_router);
    }

    #[cfg(feature = "tower-cors")]
    pub fn add_cors_middleware_no_state(&mut self) {
        self.add_cors_middleware();
    }

    pub fn not_implemented() -> Response {
        product_os_http::Response::builder()
            .status(StatusCode::NOT_IMPLEMENTED.as_u16())
            .header("content-type", "application/json")
            .body(Body::from("{}"))
            .unwrap()
    }
}

// ============================================================================
// Stateless-only methods (for Router<()>)
// ============================================================================

impl Router<()> {
    pub fn add_get_no_state<H, T>(&mut self, path: &str, handler: H)
    where
        H: Handler<T, ()> + Send + Sync + 'static,
        T: 'static,
    {
        self.add_get(path, handler);
    }

    pub fn add_post_no_state<H, T>(&mut self, path: &str, handler: H)
    where
        H: Handler<T, ()> + Send + Sync + 'static,
        T: 'static,
    {
        self.add_post(path, handler);
    }

    pub fn add_handler_no_state<H, T>(&mut self, path: &str, method: Method, handler: H)
    where
        H: Handler<T, ()> + Send + Sync + 'static,
        T: 'static,
    {
        self.add_handler(path, method, handler);
    }

    pub fn add_cors_handler_no_state<H, T>(&mut self, path: &str, method: Method, handler: H)
    where
        H: Handler<T, ()> + Send + Sync + 'static,
        T: 'static,
    {
        self.add_cors_handler(path, method, handler);
    }

    #[cfg(all(feature = "ws", any()))]
    pub fn add_ws_handler_no_state<H, T>(&mut self, path: &str, handler: H)
    where
        H: Handler<T, ()> + Send + Sync + 'static,
        T: 'static,
    {
        self.add_ws_handler(path, handler);
    }

    #[cfg(all(feature = "ws", not(any())))]
    pub fn add_ws_handler_no_state<H, T>(&mut self, path: &str, handler: H)
    where
        H: Handler<T, ()>,
        T: 'static,
    {
        self.add_ws_handler(path, handler);
    }

    #[cfg(feature = "sse")]
    pub fn add_sse_handler_no_state<H, T>(&mut self, path: &str, handler: H)
    where
        H: Handler<T, ()> + Send + Sync + 'static,
        T: 'static,
    {
        self.add_sse_handler(path, handler);
    }

    pub fn add_handlers_no_state<H, T>(&mut self, path: &str, handlers: BTreeMap<Method, H>)
    where
        H: Handler<T, ()> + Send + Sync + 'static,
        T: 'static,
    {
        self.add_handlers(path, handlers);
    }

    pub fn add_cors_handlers_no_state<H, T>(&mut self, path: &str, handlers: BTreeMap<Method, H>)
    where
        H: Handler<T, ()> + Send + Sync + 'static,
        T: 'static,
    {
        self.add_cors_handlers(path, handlers);
    }

    pub fn set_fallback_handler_no_state<H, T>(&mut self, handler: H)
    where
        H: Handler<T, ()> + Send + Sync + 'static,
        T: 'static,
    {
        self.set_fallback_handler(handler);
    }
}

// ============================================================================
// Clone
// ============================================================================

impl<S> Clone for Router<S> {
    fn clone(&self) -> Self {
        Self {
            inner: self.inner.clone(),
        }
    }
}

// ============================================================================
// Tower Service impl
// ============================================================================

/// The router's response future. Common requests reuse the handler future
/// directly, without allocating an additional future around it.
pub struct RouterFuture {
    inner: RouterFutureInner,
    head: bool,
}

enum RouterFutureInner {
    Ready(Option<Response>),
    Handler {
        future: Pin<Box<dyn Future<Output = Response> + Send>>,
        headers: Option<Arc<Vec<(HeaderName, HeaderValue)>>>,
    },
    #[cfg(feature = "distributed-tracing")]
    Boxed(Pin<Box<dyn Future<Output = Result<Response, Infallible>> + Send>>),
}

impl RouterFuture {
    fn ready(response: Response) -> Self {
        Self {
            inner: RouterFutureInner::Ready(Some(response)),
            head: false,
        }
    }

    fn handler(
        future: Pin<Box<dyn Future<Output = Response> + Send>>,
        headers: Option<Arc<Vec<(HeaderName, HeaderValue)>>>,
    ) -> Self {
        Self {
            inner: RouterFutureInner::Handler { future, headers },
            head: false,
        }
    }
}

impl Future for RouterFuture {
    type Output = Result<Response, Infallible>;

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        let this = self.get_mut();
        let mut response = match &mut this.inner {
            RouterFutureInner::Ready(response) => response.take().expect("polled after completion"),
            RouterFutureInner::Handler { future, headers } => {
                let mut response = std::task::ready!(future.as_mut().poll(cx));
                if let Some(headers) = headers {
                    apply_default_headers(&mut response, headers);
                }
                response
            }
            #[cfg(feature = "distributed-tracing")]
            RouterFutureInner::Boxed(future) => match std::task::ready!(future.as_mut().poll(cx)) {
                Ok(response) => response,
                Err(error) => match error {},
            },
        };
        if this.head {
            use product_os_http_body::Body as HttpBody;
            if !response.headers().contains_key("content-length") {
                if let Some(size) = response.body().size_hint().exact() {
                    response
                        .headers_mut()
                        .insert("content-length", HeaderValue::from(size));
                }
            }
            response = response.map(|_| Body::empty());
        }
        Poll::Ready(Ok(response))
    }
}

#[cfg(feature = "tower-compat")]
impl<S> Service<Request<Body>> for Router<S>
where
    S: Clone + Send + Sync + 'static,
{
    type Response = Response;
    type Error = Infallible;
    type Future = RouterFuture;

    fn poll_ready(&mut self, _cx: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        Poll::Ready(Ok(()))
    }

    fn call(&mut self, req: Request<Body>) -> Self::Future {
        self.dispatch(req)
    }
}

#[cfg(feature = "pathway")]
impl<S: Clone + Send + Sync + 'static> product_os_pathway::Service<Request<Body>> for Router<S> {
    type Response = Response;
    type Error = Infallible;
    type Future<'a>
        = RouterFuture
    where
        Self: 'a,
        Request<Body>: 'a;

    fn execute<'a>(
        &'a self,
        mut request: Request<Body>,
        context: &'a product_os_pathway::RequestContext,
    ) -> Self::Future<'a>
    where
        Request<Body>: 'a,
    {
        request
            .extensions_mut()
            .insert(PathwayContext(context.clone()));
        self.dispatch(request)
    }
}

impl<S: Clone + Send + Sync + 'static> Router<S> {
    fn dispatch(&self, mut req: Request<Body>) -> RouterFuture {
        #[cfg(feature = "distributed-tracing")]
        let span = if req.extensions().get::<crate::IngressSpanOwned>().is_some() {
            None
        } else {
            let span =
                crate::distributed_tracing::request_span(req.method().as_str(), req.headers());
            if span.is_some() {
                req.extensions_mut().insert(crate::IngressSpanOwned);
            }
            span
        };
        let head = req.method() == product_os_http::Method::HEAD;
        let dispatch = || -> RouterFuture {
            let method = Method::from_http_method(req.method());
            let middleware_pipeline = self.inner.middleware_pipeline.clone();

            #[cfg(all(feature = "ws", not(any())))]
            let socket_match: Option<(HandlerFn<S>, Vec<(String, String)>)> = if req.method()
                == product_os_http::Method::GET
                && req.extensions().get::<super::ws::Http3Upgrade>().is_some()
            {
                self.inner
                    .ws_tree
                    .lookup_with_method_shared(req.uri().path(), &Method::GET)
                    .map(|(callback, params)| {
                        let handler = Arc::new(move |request: Request<Body>, _state: S| {
                            let callback = callback.clone();
                            Box::pin(async move {
                                match request.extensions().get::<super::ws::Http3Upgrade>() {
                                    Some(upgrade) => upgrade.accept(callback),
                                    None => product_os_http::Response::builder()
                                        .status(StatusCode::BAD_REQUEST)
                                        .body(Body::empty())
                                        .unwrap(),
                                }
                            })
                                as Pin<Box<dyn Future<Output = Response> + Send>>
                        }) as HandlerFn<S>;
                        (handler, params)
                    })
            } else {
                None
            };
            #[cfg(not(all(feature = "ws", not(any()))))]
            let socket_match: Option<(HandlerFn<S>, Vec<(String, String)>)> = None;
            let (handler_fn, params, allowed) = match socket_match {
                Some((handler, params)) => (Some(handler), Some(PathParams::from(params)), None),
                None => {
                    let (matched, allowed) = self.inner.tree.resolve(req.uri().path(), &method);
                    match matched {
                        Some((handler, names, values)) => {
                            let params = names.map(|names| {
                                #[cfg(feature = "borrowed-captures")]
                                {
                                    PathParams::captured(req.uri(), names.clone(), &values)
                                }
                                #[cfg(not(feature = "borrowed-captures"))]
                                {
                                    PathParams {
                                        inner: PathParamsInner::Owned(
                                            names
                                                .iter()
                                                .cloned()
                                                .zip(values.iter().map(|value| (*value).to_owned()))
                                                .collect(),
                                        ),
                                    }
                                }
                            });
                            (Some(handler), params, allowed)
                        }
                        None => (None, None, allowed),
                    }
                }
            };
            if let Some(params) = params.filter(|params| !params.is_empty()) {
                req.extensions_mut().insert(params);
            }
            let handler_fn = handler_fn.or_else(|| {
                if allowed.is_none() {
                    self.inner.fallback.clone()
                } else {
                    None
                }
            });

            // Without middleware, generated responses need no synthetic handler.
            if handler_fn.is_none() && middleware_pipeline.is_none() {
                let mut response = generated_error(allowed);
                apply_default_headers(&mut response, &self.inner.default_headers);
                return RouterFuture::ready(response);
            }

            let handler_fn = handler_fn.or_else(|| {
                let response = generated_error(allowed);
                let status = response.status();
                let headers = response.headers().clone();
                let handler: HandlerFn<S> = Arc::new(move |_, _| {
                    let headers = headers.clone();
                    Box::pin(async move {
                        let mut response = product_os_http::Response::new(Body::empty());
                        *response.status_mut() = status;
                        *response.headers_mut() = headers;
                        response
                    })
                });
                Some(handler)
            });

            match handler_fn {
                Some(handler) => {
                    let state = self.get_state();
                    let default_headers = (!self.inner.default_headers.is_empty())
                        .then(|| self.inner.default_headers.clone());
                    let final_handler = if let Some(pipeline) = middleware_pipeline {
                        req.extensions_mut().insert(DispatchHandler(handler));
                        pipeline
                    } else {
                        handler
                    };
                    RouterFuture::handler(final_handler(req, state), default_headers)
                }
                None => {
                    let mut response = product_os_http::Response::builder()
                        .status(StatusCode::NOT_FOUND)
                        .body(Body::empty())
                        .unwrap();
                    apply_default_headers(&mut response, &self.inner.default_headers);
                    RouterFuture::ready(response)
                }
            }
        };
        #[cfg(feature = "distributed-tracing")]
        let future = match &span {
            Some(span) => span.in_scope(dispatch),
            None => dispatch(),
        };
        #[cfg(not(feature = "distributed-tracing"))]
        let future = dispatch();
        #[cfg(feature = "distributed-tracing")]
        let mut future = RouterFuture {
            inner: RouterFutureInner::Boxed(Box::pin(async move {
                let result = match &span {
                    Some(span) => span.scope_future(future).await,
                    None => future.await,
                };
                match (result, span) {
                    (Ok(response), Some(span)) => Ok(
                        crate::distributed_tracing::observe_flow_response(response, span, head),
                    ),
                    (result, _) => result,
                }
            })),
            head: false,
        };
        #[cfg(not(feature = "distributed-tracing"))]
        let mut future = future;
        future.head = head;
        future
    }
}
