use product_os_backend_contract::{app, AppState};
use product_os_routing::backend::{ProductOSRouter, Request, StatusCode};
use std::{
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc, Mutex,
    },
    task::{Context, Poll, Waker},
    time::Duration,
};
use tower::{Layer, Service, ServiceExt};

#[derive(Clone)]
struct ReadinessLayer(Arc<AtomicUsize>);

struct ReadinessService<S> {
    inner: S,
    ready: bool,
    calls: Arc<AtomicUsize>,
}

impl<S: Clone> Clone for ReadinessService<S> {
    fn clone(&self) -> Self {
        Self {
            inner: self.inner.clone(),
            ready: false,
            calls: self.calls.clone(),
        }
    }
}

impl<S> Layer<S> for ReadinessLayer {
    type Service = ReadinessService<S>;
    fn layer(&self, inner: S) -> Self::Service {
        ReadinessService {
            inner,
            ready: false,
            calls: self.0.clone(),
        }
    }
}

impl<S, R> Service<R> for ReadinessService<S>
where
    S: Service<R>,
{
    type Response = S::Response;
    type Error = S::Error;
    type Future = S::Future;

    fn poll_ready(&mut self, cx: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        let result = self.inner.poll_ready(cx);
        self.ready = matches!(&result, Poll::Ready(Ok(())));
        result
    }

    fn call(&mut self, request: R) -> Self::Future {
        assert!(self.ready, "middleware called before poll_ready");
        self.ready = false;
        self.calls.fetch_add(1, Ordering::SeqCst);
        self.inner.call(request)
    }
}

#[tokio::test]
async fn middleware_respects_tower_readiness_across_clones() {
    let calls = Arc::new(AtomicUsize::new(0));
    let mut router = app(AppState::default());
    router.add_backend_middleware(ReadinessLayer(calls.clone()));
    let service = router.into_service();
    for _ in 0..3 {
        let response = service
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/stream")
                    .body(product_os_routing::shared::Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
    }
    assert_eq!(calls.load(Ordering::SeqCst), 3);
}

#[tokio::test]
async fn concurrent_requests_do_not_hold_the_readiness_lock_during_handler_work() {
    let barrier = Arc::new(tokio::sync::Barrier::new(2));
    let mut router = ProductOSRouter::new();
    let handler_barrier = barrier.clone();
    router.add_backend_get("/concurrent", move || {
        let barrier = handler_barrier.clone();
        async move {
            barrier.wait().await;
            StatusCode::OK
        }
    });
    router.add_backend_middleware(ReadinessLayer(Arc::new(AtomicUsize::new(0))));
    let service = router.into_service();
    let first = service.clone().oneshot(request("/concurrent"));
    let second = service.oneshot(request("/concurrent"));
    let (first, second) = tokio::time::timeout(Duration::from_secs(2), async {
        tokio::join!(first, second)
    })
    .await
    .expect("router serialized handler futures while holding readiness state");
    assert_eq!(first.unwrap().status(), StatusCode::OK);
    assert_eq!(second.unwrap().status(), StatusCode::OK);
}

#[derive(Default)]
struct Gate {
    open: std::sync::atomic::AtomicBool,
    polls: tokio::sync::Notify,
    waker: Mutex<Option<Waker>>,
    calls: AtomicUsize,
}

#[derive(Clone)]
struct GateLayer(Arc<Gate>);

struct GateService<S> {
    inner: S,
    gate: Arc<Gate>,
}

impl<S: Clone> Clone for GateService<S> {
    fn clone(&self) -> Self {
        Self {
            inner: self.inner.clone(),
            gate: self.gate.clone(),
        }
    }
}

impl<S> Layer<S> for GateLayer {
    type Service = GateService<S>;

    fn layer(&self, inner: S) -> Self::Service {
        GateService {
            inner,
            gate: self.0.clone(),
        }
    }
}

impl<S, R> Service<R> for GateService<S>
where
    S: Service<R>,
{
    type Response = S::Response;
    type Error = S::Error;
    type Future = S::Future;

    fn poll_ready(&mut self, cx: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        if !self.gate.open.load(Ordering::SeqCst) {
            *self.gate.waker.lock().unwrap() = Some(cx.waker().clone());
            self.gate.polls.notify_one();
            return Poll::Pending;
        }
        self.inner.poll_ready(cx)
    }

    fn call(&mut self, request: R) -> Self::Future {
        assert!(self.gate.open.load(Ordering::SeqCst));
        self.gate.calls.fetch_add(1, Ordering::SeqCst);
        self.inner.call(request)
    }
}

fn request(path: &str) -> product_os_routing::shared::Request {
    Request::builder()
        .uri(path)
        .body(product_os_routing::shared::Body::empty())
        .unwrap()
}

#[tokio::test]
async fn pending_readiness_and_cancellation_release_the_service_for_next_request() {
    let gate = Arc::new(Gate::default());
    let handlers = Arc::new(AtomicUsize::new(0));
    let mut router = ProductOSRouter::new();
    let handler_calls = handlers.clone();
    router.add_backend_get("/", move || {
        let calls = handler_calls.clone();
        async move {
            calls.fetch_add(1, Ordering::SeqCst);
            StatusCode::OK
        }
    });
    router.add_backend_middleware(GateLayer(gate.clone()));
    let service = router.into_service();

    let pending = tokio::spawn(service.clone().oneshot(request("/")));
    tokio::time::timeout(Duration::from_secs(2), gate.polls.notified())
        .await
        .expect("middleware readiness was not polled");
    assert_eq!(gate.calls.load(Ordering::SeqCst), 0);
    assert_eq!(handlers.load(Ordering::SeqCst), 0);
    pending.abort();
    assert!(pending.await.unwrap_err().is_cancelled());

    gate.open.store(true, Ordering::SeqCst);
    if let Some(waker) = gate.waker.lock().unwrap().take() {
        waker.wake();
    }
    let response = tokio::time::timeout(Duration::from_secs(2), service.oneshot(request("/")))
        .await
        .expect("canceled readiness poll left the service locked")
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(gate.calls.load(Ordering::SeqCst), 1);
    assert_eq!(handlers.load(Ordering::SeqCst), 1);
}
