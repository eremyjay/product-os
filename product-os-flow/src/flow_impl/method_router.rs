//! A composable method router for native Flow.
use super::core::{
    body::{Body, Response},
    Handler,
};
use crate::Request;
use product_os_request::Method;
use std::{boxed::Box, collections::BTreeMap, future::Future, pin::Pin, sync::Arc};

type Endpoint<S> =
    Arc<dyn Fn(Request<Body>, S) -> Pin<Box<dyn Future<Output = Response> + Send>> + Send + Sync>;

/// Routes several HTTP methods to handlers at the same path.
pub struct MethodRouter<S = ()> {
    pub(super) endpoints: BTreeMap<Method, Endpoint<S>>,
}

impl<S> Clone for MethodRouter<S> {
    fn clone(&self) -> Self {
        Self {
            endpoints: self.endpoints.clone(),
        }
    }
}

impl<S> Default for MethodRouter<S> {
    fn default() -> Self {
        Self::new()
    }
}

impl<S> MethodRouter<S> {
    pub fn new() -> Self {
        Self {
            endpoints: BTreeMap::new(),
        }
    }
}

impl<S: Clone + Send + Sync + 'static> MethodRouter<S> {
    fn on<H, T>(mut self, method: Method, handler: H) -> Self
    where
        H: Handler<T, S>,
        T: 'static,
    {
        let endpoint: Endpoint<S> = Arc::new(move |request, state| {
            let handler = handler.clone();
            Box::pin(async move { handler.call(request, state).await })
        });
        assert!(
            self.endpoints.insert(method, endpoint).is_none(),
            "duplicate method"
        );
        self
    }

    /// Supply the state required by these handlers.
    pub fn with_state<S2: Clone + Send + Sync + 'static>(self, state: S) -> MethodRouter<S2> {
        let endpoints = self
            .endpoints
            .into_iter()
            .map(|(method, endpoint)| {
                let state = state.clone();
                let bound: Endpoint<S2> =
                    Arc::new(move |request, _| endpoint(request, state.clone()));
                (method, bound)
            })
            .collect();
        MethodRouter { endpoints }
    }
}

macro_rules! method_routes {
    ($($name:ident => $method:ident),+ $(,)?) => {$(
        impl<S: Clone + Send + Sync + 'static> MethodRouter<S> {
            pub fn $name<H, T>(self, handler: H) -> Self
            where H: Handler<T, S>, T: 'static {
                self.on(Method::$method, handler)
            }
        }
    )+};
}
method_routes! {
    get => GET, post => POST, put => PUT, patch => PATCH, delete => DELETE,
    head => HEAD, options => OPTIONS, trace => TRACE, any => ANY,
}

impl<S: Clone + Send + Sync + 'static> MethodRouter<S> {
    /// Apply a native Pathway wrapper to each method endpoint.
    ///
    /// An upstream Pathway context is inherited, otherwise the factory creates
    /// a context for that request. The wrapper is cloned per endpoint and
    /// applied per invocation.
    #[cfg(feature = "pathway")]
    pub fn pathway_wrapper<W, F>(mut self, wrapper: W, context_factory: F) -> Self
    where
        W: product_os_pathway::ServiceWrapper<super::router::NextService<S>>
            + Clone
            + Send
            + Sync
            + 'static,
        W::Service: product_os_pathway::Service<
                Request<Body>,
                Response = Response,
                Error = core::convert::Infallible,
            > + Send
            + 'static,
        for<'a> <W::Service as product_os_pathway::Service<Request<Body>>>::Future<'a>: Send,
        F: Fn(&Request<Body>) -> product_os_pathway::RequestContext + Send + Sync + 'static,
    {
        let factory = Arc::new(context_factory);
        for endpoint in self.endpoints.values_mut() {
            let next = endpoint.clone();
            let wrapper = wrapper.clone();
            let factory = factory.clone();
            *endpoint = Arc::new(move |request, state: S| {
                let context = request
                    .extensions()
                    .get::<super::router::PathwayContext>()
                    .map(|context| context.0.clone())
                    .unwrap_or_else(|| factory(&request));
                let service = wrapper.wrap(super::router::NextService {
                    next: next.clone(),
                    state,
                });
                Box::pin(async move {
                    match product_os_pathway::Service::execute(&service, request, &context).await {
                        Ok(response) => response,
                        Err(error) => match error {},
                    }
                })
            });
        }
        self
    }

    /// Apply a Tower layer to every method in this router.
    #[cfg(feature = "tower-compat")]
    pub fn layer<L>(mut self, layer: L) -> Self
    where
        L: tower::Layer<super::router::NextService<S>> + Clone + Send + Sync + 'static,
        L::Service: tower::Service<Request<Body>, Response = Response, Error = core::convert::Infallible>
            + Send
            + 'static,
        <L::Service as tower::Service<Request<Body>>>::Future: Send + 'static,
    {
        use tower::util::ServiceExt;
        for endpoint in self.endpoints.values_mut() {
            let next = endpoint.clone();
            let layer = layer.clone();
            *endpoint = Arc::new(move |request, state: S| {
                let service = super::router::NextService {
                    next: next.clone(),
                    state,
                };
                let service = layer.layer(service);
                Box::pin(async move {
                    match service.oneshot(request).await {
                        Ok(response) => response,
                        Err(error) => match error {},
                    }
                })
            });
        }
        self
    }
}

macro_rules! route_functions {
    ($($name:ident => $method:ident),+ $(,)?) => {$(
        pub fn $name<H, T, S>(handler: H) -> MethodRouter<S>
        where H: Handler<T, S>, T: 'static, S: Clone + Send + Sync + 'static {
            MethodRouter::new().on(Method::$method, handler)
        }
    )+};
}
route_functions! {
    get => GET, post => POST, put => PUT, patch => PATCH, delete => DELETE,
    head => HEAD, options => OPTIONS, trace => TRACE, any => ANY,
}
