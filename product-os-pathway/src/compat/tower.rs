//! Tower interoperability with explicit readiness and context semantics.
use crate::{LocalBoxFuture, RequestContext, SendBoxFuture, Service, ServiceWrapper};
use std::{
    future::poll_fn,
    rc::Rc,
    sync::Arc,
    task::{Context, Poll},
};
use tokio::sync::Mutex;
use tower_service::Service as TowerService;

/// Drives one shared Tower service instance exclusively through readiness and call.
///
/// Clones share the exact instance. The mutex is held while waiting for
/// `poll_ready` and until `call` is invoked on that same instance; it is then
/// released while the response future runs. Dropping a waiting or in-flight
/// call drops its local future. The Tower service owns any resources retained
/// internally after a cancelled readiness poll. The native context is not
/// automatically interpreted; apply context controls outside this adapter.
/// Each call allocates one boxed future. This variant requires sendable work.
pub struct FromTower<S> {
    inner: Arc<Mutex<S>>,
}

impl<S> FromTower<S> {
    /// Wrap a Tower service in an exclusive shared driver.
    pub fn new(service: S) -> Self {
        Self {
            inner: Arc::new(Mutex::new(service)),
        }
    }
}
impl<S> Clone for FromTower<S> {
    fn clone(&self) -> Self {
        Self {
            inner: self.inner.clone(),
        }
    }
}

impl<Request, S> Service<Request> for FromTower<S>
where
    Request: Send,
    S: TowerService<Request> + Send,
    S::Future: Send,
    S::Response: 'static,
    S::Error: 'static,
{
    type Response = S::Response;
    type Error = S::Error;
    type Future<'a>
        = SendBoxFuture<'a, Result<S::Response, S::Error>>
    where
        Self: 'a,
        Request: 'a;

    fn execute<'a>(&'a self, request: Request, _: &'a RequestContext) -> Self::Future<'a>
    where
        Request: 'a,
    {
        Box::pin(async move {
            let future = {
                let mut service = self.inner.lock().await;
                poll_fn(|cx| service.poll_ready(cx)).await?;
                service.call(request)
            };
            future.await
        })
    }
}

/// Local counterpart to [`FromTower`] for non-`Send` services and futures.
///
/// It has the same instance, cancellation, context and allocation semantics;
/// clones share the service on one thread and its futures are not `Send`.
pub struct LocalFromTower<S> {
    inner: Rc<Mutex<S>>,
}
impl<S> LocalFromTower<S> {
    /// Wrap a local Tower service in an exclusive driver.
    pub fn new(service: S) -> Self {
        Self {
            inner: Rc::new(Mutex::new(service)),
        }
    }
}
impl<S> Clone for LocalFromTower<S> {
    fn clone(&self) -> Self {
        Self {
            inner: self.inner.clone(),
        }
    }
}
impl<Request, S> Service<Request> for LocalFromTower<S>
where
    S: TowerService<Request>,
    S::Response: 'static,
    S::Error: 'static,
{
    type Response = S::Response;
    type Error = S::Error;
    type Future<'a>
        = LocalBoxFuture<'a, Result<S::Response, S::Error>>
    where
        Self: 'a,
        Request: 'a;
    fn execute<'a>(&'a self, request: Request, _: &'a RequestContext) -> Self::Future<'a>
    where
        Request: 'a,
    {
        Box::pin(async move {
            let future = {
                let mut service = self.inner.lock().await;
                poll_fn(|cx| service.poll_ready(cx)).await?;
                service.call(request)
            };
            future.await
        })
    }
}

/// Creates a fresh Tower service for each call, isolating readiness cancellation.
///
/// The service is dropped if readiness is cancelled or fails, and after `call`
/// returns its owned response future. Dropping an in-flight call drops that
/// future. This releases resources owned by those values according to their
/// destructors; resources delegated elsewhere remain the provider's concern.
/// The factory must share any limits or state that should span calls. There is
/// no implicit concurrency bound. The native context is not interpreted.
/// Each call allocates one boxed future.
pub struct FromTowerFactory<F> {
    factory: F,
}
impl<F> FromTowerFactory<F> {
    /// Construct an adapter with a per-call service factory.
    pub fn new(factory: F) -> Self {
        Self { factory }
    }
}
impl<F: Clone> Clone for FromTowerFactory<F> {
    fn clone(&self) -> Self {
        Self::new(self.factory.clone())
    }
}
impl<Request, S, F> Service<Request> for FromTowerFactory<F>
where
    Request: Send,
    F: Fn() -> S + Sync,
    S: TowerService<Request> + Send,
    S::Future: Send,
    S::Response: 'static,
    S::Error: 'static,
{
    type Response = S::Response;
    type Error = S::Error;
    type Future<'a>
        = SendBoxFuture<'a, Result<S::Response, S::Error>>
    where
        Self: 'a,
        Request: 'a;

    fn execute<'a>(&'a self, request: Request, _: &'a RequestContext) -> Self::Future<'a>
    where
        Request: 'a,
    {
        Box::pin(async move {
            let future = {
                let mut service = (self.factory)();
                poll_fn(|cx| service.poll_ready(cx)).await?;
                service.call(request)
            };
            future.await
        })
    }
}

/// Local, non-`Send` counterpart to [`FromTowerFactory`].
pub struct LocalFromTowerFactory<F> {
    factory: F,
}
impl<F> LocalFromTowerFactory<F> {
    /// Construct an adapter with a per-call service factory.
    pub fn new(factory: F) -> Self {
        Self { factory }
    }
}
impl<F: Clone> Clone for LocalFromTowerFactory<F> {
    fn clone(&self) -> Self {
        Self::new(self.factory.clone())
    }
}
impl<Request, S, F> Service<Request> for LocalFromTowerFactory<F>
where
    F: Fn() -> S,
    S: TowerService<Request>,
    S::Response: 'static,
    S::Error: 'static,
{
    type Response = S::Response;
    type Error = S::Error;
    type Future<'a>
        = LocalBoxFuture<'a, Result<S::Response, S::Error>>
    where
        Self: 'a,
        Request: 'a;

    fn execute<'a>(&'a self, request: Request, _: &'a RequestContext) -> Self::Future<'a>
    where
        Request: 'a,
    {
        Box::pin(async move {
            let future = {
                let mut service = (self.factory)();
                poll_fn(|cx| service.poll_ready(cx)).await?;
                service.call(request)
            };
            future.await
        })
    }
}

/// Exposes a native service as a Tower service using a context factory.
///
/// `poll_ready` always reports ready: native admission and errors occur during
/// the returned call future, not as a Tower readiness reservation. Calls share
/// the native service via `Arc`; each call creates an owned context and boxes
/// one sendable, `'static` future. Dropping that future cancels local polling.
pub struct ToTower<S, F> {
    service: Arc<S>,
    context_factory: F,
}
impl<S, F> ToTower<S, F> {
    /// Wrap a native service and a per-request context factory.
    pub fn new(service: S, context_factory: F) -> Self {
        Self {
            service: Arc::new(service),
            context_factory,
        }
    }
}
impl<S, F: Clone> Clone for ToTower<S, F> {
    fn clone(&self) -> Self {
        Self {
            service: self.service.clone(),
            context_factory: self.context_factory.clone(),
        }
    }
}
impl<Request, S, F> TowerService<Request> for ToTower<S, F>
where
    Request: Send + 'static,
    S: Service<Request> + Send + Sync + 'static,
    S::Response: 'static,
    S::Error: 'static,
    for<'a> S::Future<'a>: Send,
    F: FnMut(&Request) -> RequestContext,
{
    type Response = S::Response;
    type Error = S::Error;
    type Future = SendBoxFuture<'static, Result<S::Response, S::Error>>;

    fn poll_ready(&mut self, _: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        Poll::Ready(Ok(()))
    }

    fn call(&mut self, request: Request) -> Self::Future {
        let context = (self.context_factory)(&request);
        let service = self.service.clone();
        Box::pin(async move { service.execute(request, &context).await })
    }
}

/// Local native-to-Tower boundary for non-`Send` services or futures.
///
/// Calls share an `Rc` service, create contexts through the provided factory,
/// and allocate one owned local future. Readiness is always immediately ready.
pub struct LocalToTower<S, F> {
    service: Rc<S>,
    context_factory: F,
}
impl<S, F> LocalToTower<S, F> {
    /// Wrap a local native service and a per-request context factory.
    pub fn new(service: S, context_factory: F) -> Self {
        Self {
            service: Rc::new(service),
            context_factory,
        }
    }
}
impl<S, F: Clone> Clone for LocalToTower<S, F> {
    fn clone(&self) -> Self {
        Self {
            service: self.service.clone(),
            context_factory: self.context_factory.clone(),
        }
    }
}
impl<Request, S, F> TowerService<Request> for LocalToTower<S, F>
where
    Request: 'static,
    S: Service<Request> + 'static,
    S::Response: 'static,
    S::Error: 'static,
    F: FnMut(&Request) -> RequestContext,
{
    type Response = S::Response;
    type Error = S::Error;
    type Future = LocalBoxFuture<'static, Result<S::Response, S::Error>>;

    fn poll_ready(&mut self, _: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        Poll::Ready(Ok(()))
    }

    fn call(&mut self, request: Request) -> Self::Future {
        let context = (self.context_factory)(&request);
        let service = self.service.clone();
        Box::pin(async move { service.execute(request, &context).await })
    }
}

/// Applies a Tower layer to a native service through the sendable adapters.
///
/// The outer native context is not forwarded through Tower: the factory creates
/// the context used by the inner native service. Both boundaries box futures;
/// the Tower-to-native side serializes readiness and call on one instance.
#[derive(Clone, Debug)]
pub struct TowerLayer<L, F> {
    layer: L,
    context_factory: F,
}
impl<L, F> TowerLayer<L, F> {
    /// Configure the Tower layer and its explicit inner context factory.
    pub fn new(layer: L, context_factory: F) -> Self {
        Self {
            layer,
            context_factory,
        }
    }
}
impl<S, L, F: Clone> ServiceWrapper<S> for TowerLayer<L, F>
where
    L: tower_layer::Layer<ToTower<S, F>>,
{
    type Service = FromTower<L::Service>;
    fn wrap(&self, inner: S) -> Self::Service {
        FromTower::new(
            self.layer
                .layer(ToTower::new(inner, self.context_factory.clone())),
        )
    }
}
