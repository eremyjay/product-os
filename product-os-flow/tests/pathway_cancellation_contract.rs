#![cfg(feature = "tower-compat")]

use product_os_flow::{Body, Request, Response, Router};
use std::{
    convert::Infallible,
    future::{ready, Future, Ready},
    pin::Pin,
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Arc,
    },
    task::{Context, Poll},
};
use tower::{Service, ServiceExt};

struct WakeCounter(AtomicUsize);

impl futures::task::ArcWake for WakeCounter {
    fn wake_by_ref(arc_self: &Arc<Self>) {
        arc_self.0.fetch_add(1, Ordering::SeqCst);
    }
}

struct ReservingService {
    ready: Arc<AtomicBool>,
    calls: Arc<AtomicUsize>,
    reserved: bool,
}

// Readiness belongs to an instance; cloning must not copy its reservation.
impl Clone for ReservingService {
    fn clone(&self) -> Self {
        Self {
            ready: self.ready.clone(),
            calls: self.calls.clone(),
            reserved: false,
        }
    }
}

impl Service<Request<Body>> for ReservingService {
    type Response = Response<Body>;
    type Error = Infallible;
    type Future = Ready<Result<Self::Response, Self::Error>>;

    fn poll_ready(&mut self, _: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        if self.ready.load(Ordering::SeqCst) {
            self.reserved = true;
            Poll::Ready(Ok(()))
        } else {
            Poll::Pending
        }
    }

    fn call(&mut self, _: Request<Body>) -> Self::Future {
        assert!(
            std::mem::take(&mut self.reserved),
            "called unreserved instance"
        );
        self.calls.fetch_add(1, Ordering::SeqCst);
        ready(Ok(Response::new(Body::empty())))
    }
}

fn request() -> Request<Body> {
    Request::builder()
        .uri("/service")
        .body(Body::empty())
        .unwrap()
}

#[test]
fn dropping_readiness_waiter_releases_shared_service_and_calls_reserved_instance() {
    let ready = Arc::new(AtomicBool::new(false));
    let calls = Arc::new(AtomicUsize::new(0));
    let mut router = Router::new();
    router.add_service(
        "/service",
        ReservingService {
            ready: ready.clone(),
            calls: calls.clone(),
            reserved: false,
        },
    );
    let mut first = Box::pin(router.clone().oneshot(request()));
    let mut second = Box::pin(router.oneshot(request()));
    let mut first_cx = Context::from_waker(futures::task::noop_waker_ref());
    let wake_counter = Arc::new(WakeCounter(AtomicUsize::new(0)));
    let waker = futures::task::waker_ref(&wake_counter);
    let mut second_cx = Context::from_waker(&waker);
    assert!(first.as_mut().poll(&mut first_cx).is_pending());
    assert!(second.as_mut().poll(&mut second_cx).is_pending());
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    ready.store(true, Ordering::SeqCst);
    drop(first);
    assert!(
        wake_counter.0.load(Ordering::SeqCst) > 0,
        "waiting request was not woken"
    );
    assert!(matches!(
        second.as_mut().poll(&mut second_cx),
        Poll::Ready(Ok(_))
    ));
    assert_eq!(calls.load(Ordering::SeqCst), 1);
}

#[derive(Default)]
struct ReadinessSignal {
    ready: AtomicBool,
    waker: futures::task::AtomicWaker,
}

#[derive(Clone)]
struct SignaledService(Arc<ReadinessSignal>);

impl Service<Request<Body>> for SignaledService {
    type Response = Response<Body>;
    type Error = Infallible;
    type Future = Ready<Result<Self::Response, Self::Error>>;

    fn poll_ready(&mut self, cx: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        self.0.waker.register(cx.waker());
        if self.0.ready.load(Ordering::Acquire) {
            Poll::Ready(Ok(()))
        } else {
            Poll::Pending
        }
    }

    fn call(&mut self, _: Request<Body>) -> Self::Future {
        ready(Ok(Response::new(Body::empty())))
    }
}

#[test]
fn pending_service_readiness_wakes_request_when_capacity_returns() {
    let signal = Arc::new(ReadinessSignal::default());
    let mut router = Router::new();
    router.add_service("/service", SignaledService(signal.clone()));
    let mut response = Box::pin(router.oneshot(request()));
    let wake_counter = Arc::new(WakeCounter(AtomicUsize::new(0)));
    let waker = futures::task::waker_ref(&wake_counter);
    let mut cx = Context::from_waker(&waker);
    assert!(response.as_mut().poll(&mut cx).is_pending());
    signal.ready.store(true, Ordering::Release);
    signal.waker.wake();
    assert!(wake_counter.0.load(Ordering::SeqCst) > 0);
    assert!(matches!(
        response.as_mut().poll(&mut cx),
        Poll::Ready(Ok(_))
    ));
}

#[derive(Clone)]
struct PendingService(Arc<AtomicUsize>);

struct PendingResponse(Arc<AtomicUsize>);

impl Future for PendingResponse {
    type Output = Result<Response<Body>, Infallible>;

    fn poll(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<Self::Output> {
        Poll::Pending
    }
}

impl Drop for PendingResponse {
    fn drop(&mut self) {
        self.0.fetch_add(1, Ordering::SeqCst);
    }
}

impl Service<Request<Body>> for PendingService {
    type Response = Response<Body>;
    type Error = Infallible;
    type Future = PendingResponse;

    fn poll_ready(&mut self, _: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        Poll::Ready(Ok(()))
    }

    fn call(&mut self, _: Request<Body>) -> Self::Future {
        PendingResponse(self.0.clone())
    }
}

#[test]
fn dropping_request_drops_in_flight_service_future() {
    let drops = Arc::new(AtomicUsize::new(0));
    let mut router = Router::new();
    router.add_service("/service", PendingService(drops.clone()));
    let mut response = Box::pin(router.clone().oneshot(request()));
    let mut other_response = Box::pin(router.oneshot(request()));
    let mut cx = Context::from_waker(futures::task::noop_waker_ref());
    assert!(response.as_mut().poll(&mut cx).is_pending());
    assert!(other_response.as_mut().poll(&mut cx).is_pending());
    assert_eq!(drops.load(Ordering::SeqCst), 0);
    drop(response);
    assert_eq!(drops.load(Ordering::SeqCst), 1);
    drop(other_response);
    assert_eq!(
        drops.load(Ordering::SeqCst),
        2,
        "second call was blocked behind first response"
    );
}
