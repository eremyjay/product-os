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
    /// Apply a Tower layer to every method in this router.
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
