#![cfg(feature = "tower-compat")]

use product_os_pathway::{
    compat::tower::{
        FromTower, FromTowerFactory, LocalFromTower, LocalFromTowerFactory, LocalToTower, ToTower,
        TowerLayer,
    },
    service_fn, service_fn_with_context, MetadataBuilder, RequestContext, Service, ServiceWrapper,
};
use std::{
    convert::Infallible,
    future::{ready, Future, Ready},
    pin::Pin,
    rc::Rc,
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Arc,
    },
    task::{Context, Poll, Wake, Waker},
};
use tower::{Service as TowerService, ServiceExt};

struct Noop;
impl Wake for Noop {
    fn wake(self: Arc<Self>) {}
}
fn waker() -> Waker {
    Waker::from(Arc::new(Noop))
}

struct Reserved {
    reserved: bool,
    calls: Arc<AtomicUsize>,
}
impl Clone for Reserved {
    fn clone(&self) -> Self {
        Self {
            reserved: false,
            calls: self.calls.clone(),
        }
    }
}
impl TowerService<u32> for Reserved {
    type Response = u32;
    type Error = &'static str;
    type Future = Ready<Result<u32, &'static str>>;
    fn poll_ready(&mut self, _: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        self.reserved = true;
        Poll::Ready(Ok(()))
    }
    fn call(&mut self, request: u32) -> Self::Future {
        assert!(
            std::mem::take(&mut self.reserved),
            "call must use the reserved instance"
        );
        self.calls.fetch_add(1, Ordering::SeqCst);
        ready(Ok(request + 1))
    }
}

#[tokio::test]
async fn readiness_is_consumed_by_the_same_instance_across_adapter_clones() {
    let calls = Arc::new(AtomicUsize::new(0));
    let adapter = FromTower::new(Reserved {
        reserved: false,
        calls: calls.clone(),
    });
    let clone = adapter.clone();
    let context = RequestContext::new();
    assert_eq!(adapter.execute(1, &context).await, Ok(2));
    assert_eq!(clone.execute(2, &context).await, Ok(3));
    assert_eq!(calls.load(Ordering::SeqCst), 2);
}

struct Waiting {
    ready: Arc<AtomicBool>,
    calls: Arc<AtomicUsize>,
}
impl TowerService<()> for Waiting {
    type Response = ();
    type Error = &'static str;
    type Future = Ready<Result<(), &'static str>>;
    fn poll_ready(&mut self, _: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        if self.ready.load(Ordering::SeqCst) {
            Poll::Ready(Ok(()))
        } else {
            Poll::Pending
        }
    }
    fn call(&mut self, _: ()) -> Self::Future {
        self.calls.fetch_add(1, Ordering::SeqCst);
        ready(Ok(()))
    }
}

#[tokio::test]
async fn cancelling_readiness_releases_the_driver_for_the_next_call() {
    let available = Arc::new(AtomicBool::new(false));
    let calls = Arc::new(AtomicUsize::new(0));
    let adapter = FromTower::new(Waiting {
        ready: available.clone(),
        calls: calls.clone(),
    });
    let context = RequestContext::new();
    let mut first = adapter.execute((), &context);
    let waker = waker();
    let mut cx = Context::from_waker(&waker);
    assert!(first.as_mut().poll(&mut cx).is_pending());
    drop(first);
    available.store(true, Ordering::SeqCst);
    assert_eq!(adapter.execute((), &context).await, Ok(()));
    assert_eq!(calls.load(Ordering::SeqCst), 1);
}

struct PendingResponse(Arc<AtomicUsize>);
impl Future for PendingResponse {
    type Output = Result<(), &'static str>;
    fn poll(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<Self::Output> {
        Poll::Pending
    }
}
impl Drop for PendingResponse {
    fn drop(&mut self) {
        self.0.fetch_add(1, Ordering::SeqCst);
    }
}
struct InFlight {
    calls: Arc<AtomicUsize>,
    drops: Arc<AtomicUsize>,
}
impl TowerService<()> for InFlight {
    type Response = ();
    type Error = &'static str;
    type Future = PendingResponse;
    fn poll_ready(&mut self, _: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        Poll::Ready(Ok(()))
    }
    fn call(&mut self, _: ()) -> Self::Future {
        self.calls.fetch_add(1, Ordering::SeqCst);
        PendingResponse(self.drops.clone())
    }
}

#[tokio::test]
async fn in_flight_calls_do_not_hold_driver_and_drop_their_response_futures() {
    let calls = Arc::new(AtomicUsize::new(0));
    let drops = Arc::new(AtomicUsize::new(0));
    let adapter = FromTower::new(InFlight {
        calls: calls.clone(),
        drops: drops.clone(),
    });
    let context = RequestContext::new();
    let mut first = adapter.execute((), &context);
    let mut second = adapter.execute((), &context);
    let waker = waker();
    let mut cx = Context::from_waker(&waker);
    assert!(first.as_mut().poll(&mut cx).is_pending());
    assert!(second.as_mut().poll(&mut cx).is_pending());
    assert_eq!(calls.load(Ordering::SeqCst), 2);
    drop(first);
    drop(second);
    assert_eq!(drops.load(Ordering::SeqCst), 2);
}

struct FactoryService {
    live: Arc<AtomicUsize>,
    calls: Arc<AtomicUsize>,
    drops: Arc<AtomicUsize>,
    ready: Arc<AtomicBool>,
    reserved: bool,
}
struct FactoryResponse {
    inner: PendingResponse,
    live: Arc<AtomicUsize>,
}
impl Future for FactoryResponse {
    type Output = Result<(), &'static str>;
    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        Pin::new(&mut self.inner).poll(cx)
    }
}
impl Drop for FactoryResponse {
    fn drop(&mut self) {
        self.live.fetch_sub(1, Ordering::SeqCst);
    }
}
impl Drop for FactoryService {
    fn drop(&mut self) {
        if self.reserved {
            self.live.fetch_sub(1, Ordering::SeqCst);
        }
    }
}
impl TowerService<()> for FactoryService {
    type Response = ();
    type Error = &'static str;
    type Future = FactoryResponse;
    fn poll_ready(&mut self, _: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        if !self.reserved {
            self.reserved = true;
            self.live.fetch_add(1, Ordering::SeqCst);
        }
        if self.ready.load(Ordering::SeqCst) {
            Poll::Ready(Ok(()))
        } else {
            Poll::Pending
        }
    }
    fn call(&mut self, _: ()) -> Self::Future {
        assert!(std::mem::take(&mut self.reserved));
        self.calls.fetch_add(1, Ordering::SeqCst);
        FactoryResponse {
            inner: PendingResponse(self.drops.clone()),
            live: self.live.clone(),
        }
    }
}

#[tokio::test]
async fn factory_adapter_releases_readiness_state_and_in_flight_future() {
    let live = Arc::new(AtomicUsize::new(0));
    let calls = Arc::new(AtomicUsize::new(0));
    let drops = Arc::new(AtomicUsize::new(0));
    let ready = Arc::new(AtomicBool::new(false));
    let adapter = FromTowerFactory::new({
        let (live, calls, drops, ready) =
            (live.clone(), calls.clone(), drops.clone(), ready.clone());
        move || FactoryService {
            live: live.clone(),
            calls: calls.clone(),
            drops: drops.clone(),
            ready: ready.clone(),
            reserved: false,
        }
    });
    let context = RequestContext::new();
    let mut first = adapter.execute((), &context);
    let mut second = adapter.execute((), &context);
    let waker = waker();
    let mut cx = Context::from_waker(&waker);
    assert!(first.as_mut().poll(&mut cx).is_pending());
    assert!(second.as_mut().poll(&mut cx).is_pending());
    assert_eq!(live.load(Ordering::SeqCst), 2);
    drop(first);
    assert_eq!(live.load(Ordering::SeqCst), 1);
    ready.store(true, Ordering::SeqCst);
    assert!(second.as_mut().poll(&mut cx).is_pending());
    assert_eq!(live.load(Ordering::SeqCst), 1);
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    drop(second);
    assert_eq!(live.load(Ordering::SeqCst), 0);
    assert_eq!(drops.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn local_factory_adapter_accepts_non_send_state() {
    let value = Rc::new(4);
    let adapter = LocalFromTowerFactory::new(move || {
        let value = value.clone();
        tower::service_fn(move |n: u32| {
            let value = value.clone();
            async move { Ok::<_, Infallible>(n + *value) }
        })
    });
    assert_eq!(adapter.execute(3, &RequestContext::new()).await, Ok(7));
}

struct Failing(bool);
impl TowerService<()> for Failing {
    type Response = ();
    type Error = &'static str;
    type Future = Ready<Result<(), &'static str>>;
    fn poll_ready(&mut self, _: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        if self.0 {
            Poll::Ready(Err("ready"))
        } else {
            Poll::Ready(Ok(()))
        }
    }
    fn call(&mut self, _: ()) -> Self::Future {
        ready(Err("call"))
    }
}
#[tokio::test]
async fn readiness_and_response_errors_are_preserved() {
    let context = RequestContext::new();
    assert_eq!(
        FromTower::new(Failing(true)).execute((), &context).await,
        Err("ready")
    );
    assert_eq!(
        FromTower::new(Failing(false)).execute((), &context).await,
        Err("call")
    );
    assert_eq!(
        FromTowerFactory::new(|| Failing(true))
            .execute((), &context)
            .await,
        Err("ready")
    );
    assert_eq!(
        FromTowerFactory::new(|| Failing(false))
            .execute((), &context)
            .await,
        Err("call")
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn factory_adapter_future_can_be_spawned() {
    let adapter = Arc::new(FromTowerFactory::new(|| {
        tower::service_fn(|n: u32| async move { Ok::<_, Infallible>(n + 1) })
    }));
    let result = tokio::spawn(async move { adapter.execute(41, &RequestContext::new()).await })
        .await
        .unwrap();
    assert_eq!(result, Ok(42));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn upstream_concurrency_limit_wakes_after_in_flight_cancellation() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;
    use tokio::sync::Notify;

    struct ObservePending<S> {
        inner: S,
        pending: Arc<Notify>,
    }
    impl<S: tower::Service<u32>> tower::Service<u32> for ObservePending<S> {
        type Response = S::Response;
        type Error = S::Error;
        type Future = S::Future;

        fn poll_ready(&mut self, cx: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
            let result = self.inner.poll_ready(cx);
            if result.is_pending() {
                self.pending.notify_one();
            }
            result
        }

        fn call(&mut self, request: u32) -> Self::Future {
            self.inner.call(request)
        }
    }

    let entered = Arc::new(Notify::new());
    let pending = Arc::new(Notify::new());
    let calls = Arc::new(AtomicUsize::new(0));
    let upstream = tower::service_fn({
        let entered = entered.clone();
        let calls = calls.clone();
        move |request: u32| {
            let entered = entered.clone();
            let calls = calls.clone();
            async move {
                calls.fetch_add(1, Ordering::SeqCst);
                if request == 1 {
                    entered.notify_one();
                    std::future::pending::<()>().await;
                }
                Ok::<_, Infallible>(request)
            }
        }
    });
    let adapter = Arc::new(FromTower::new(ObservePending {
        inner: tower::limit::ConcurrencyLimit::new(upstream, 1),
        pending: pending.clone(),
    }));
    let first = tokio::spawn({
        let adapter = adapter.clone();
        async move { adapter.execute(1, &RequestContext::new()).await }
    });
    tokio::time::timeout(Duration::from_secs(5), entered.notified())
        .await
        .expect("first request did not enter the service");
    let second = tokio::spawn({
        let adapter = adapter.clone();
        async move { adapter.execute(2, &RequestContext::new()).await }
    });
    tokio::time::timeout(Duration::from_secs(5), pending.notified())
        .await
        .expect("second request did not reach pending readiness");
    assert!(!second.is_finished());
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    first.abort();
    assert!(first.await.unwrap_err().is_cancelled());
    assert_eq!(
        tokio::time::timeout(Duration::from_secs(5), second)
            .await
            .expect("waiting request was not woken")
            .unwrap(),
        Ok(2)
    );
    assert_eq!(calls.load(Ordering::SeqCst), 2);
}

fn context(value: &str) -> RequestContext {
    let mut builder = MetadataBuilder::new(1, 64);
    builder.insert("source", value).unwrap();
    RequestContext::new().with_metadata(builder.build())
}

#[tokio::test(flavor = "multi_thread")]
async fn native_to_tower_uses_the_explicit_factory_and_is_sendable() {
    let native = service_fn_with_context(|request: u32, context: RequestContext| async move {
        assert_eq!(context.metadata().unwrap().get("source"), Some("factory"));
        Ok::<_, &'static str>(request + 1)
    });
    let adapter = ToTower::new(native, |_: &u32| context("factory"));
    let task = tokio::spawn(adapter.oneshot(41));
    assert_eq!(task.await.unwrap(), Ok(42));
}

#[tokio::test]
async fn local_adapters_accept_non_send_services() {
    let value = Rc::new(5u32);
    let tower = tower::service_fn({
        let value = value.clone();
        move |n: u32| {
            let value = value.clone();
            async move { Ok::<_, Infallible>(n + *value) }
        }
    });
    assert_eq!(
        LocalFromTower::new(tower)
            .execute(1, &RequestContext::new())
            .await
            .unwrap(),
        6
    );
    let native = service_fn(move |n: u32| {
        let value = value.clone();
        async move { Ok::<_, Infallible>(n + *value) }
    });
    let adapter = LocalToTower::new(native, |_: &u32| RequestContext::new());
    assert_eq!(adapter.oneshot(2).await.unwrap(), 7);
}

#[tokio::test]
async fn tower_layer_uses_factory_context_and_maps_responses() {
    let native = service_fn_with_context(|n: u32, ctx: RequestContext| async move {
        assert_eq!(ctx.metadata().unwrap().get("source"), Some("inner"));
        Ok::<_, Infallible>(n + 1)
    });
    let layer = tower::util::MapResponseLayer::new(|n: u32| n * 2);
    let service = TowerLayer::new(layer, |_: &u32| context("inner")).wrap(native);
    assert_eq!(service.execute(2, &context("outer")).await.unwrap(), 6);
}

#[tokio::test]
async fn tower_http_cors_preflight_works_through_the_boundary() {
    use http::{header, Method, Request, Response};
    use http_body_util::Empty;
    let native = service_fn(|_: Request<Empty<&'static [u8]>>| async {
        Ok::<_, Infallible>(Response::new(Empty::<&'static [u8]>::new()))
    });
    let layer = tower_http::cors::CorsLayer::permissive();
    let service = TowerLayer::new(layer, |_: &Request<Empty<&'static [u8]>>| {
        RequestContext::new()
    })
    .wrap(native);
    let request = Request::builder()
        .method(Method::OPTIONS)
        .header(header::ORIGIN, "https://example.com")
        .header(header::ACCESS_CONTROL_REQUEST_METHOD, "GET")
        .body(Empty::new())
        .unwrap();
    let response = service
        .execute(request, &RequestContext::new())
        .await
        .unwrap();
    assert_eq!(
        response
            .headers()
            .get(header::ACCESS_CONTROL_ALLOW_ORIGIN)
            .unwrap(),
        "*"
    );
}

#[tokio::test]
async fn tower_http_gzip_compresses_a_response_body() {
    use http::{header, Request, Response};
    use http_body_util::{BodyExt, Empty, Full};
    let native = service_fn(|_: Request<Empty<&'static [u8]>>| async {
        let body = b"a sufficiently long response body that should be compressed; a sufficiently long response body that should be compressed".as_slice();
        Ok::<_, Infallible>(Response::new(Full::new(body)))
    });
    let layer = tower_http::compression::CompressionLayer::new();
    let service = TowerLayer::new(layer, |_: &Request<Empty<&'static [u8]>>| {
        RequestContext::new()
    })
    .wrap(native);
    let request = Request::builder()
        .header(header::ACCEPT_ENCODING, "gzip")
        .body(Empty::new())
        .unwrap();
    let response = service
        .execute(request, &RequestContext::new())
        .await
        .unwrap();
    assert_eq!(
        response.headers().get(header::CONTENT_ENCODING).unwrap(),
        "gzip"
    );
    assert!(!response
        .into_body()
        .collect()
        .await
        .unwrap()
        .to_bytes()
        .is_empty());
}
