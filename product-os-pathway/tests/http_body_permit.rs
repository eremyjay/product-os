#![cfg(feature = "http-body")]

use http_body::{Body, Frame, SizeHint};
use product_os_pathway::{
    service_fn, AdmissionPolicy, BodyConcurrencyWrapper, ConcurrencyLimit, ExecutionError,
    RequestContext, Service, ServiceWrapper,
};
use std::{
    cell::Cell,
    marker::PhantomPinned,
    pin::Pin,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
    task::{Context, Poll, Waker},
};

#[derive(Clone, Copy)]
enum Mode {
    Complete,
    Trailers,
    EndNone,
    Error,
    Pending,
    Empty,
}

struct TestBody {
    mode: Mode,
    stage: Cell<u8>,
    limit: ConcurrencyLimit,
    drops: Arc<AtomicUsize>,
    _pinned: PhantomPinned,
}
impl Body for TestBody {
    type Data = &'static [u8];
    type Error = &'static str;

    fn poll_frame(
        self: Pin<&mut Self>,
        _: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Self::Data>, Self::Error>>> {
        let this = self.as_ref().get_ref();
        match (this.mode, this.stage.get()) {
            (Mode::Complete, 0) => {
                this.stage.set(1);
                Poll::Ready(Some(Ok(Frame::data(b"one"))))
            }
            (Mode::Complete, 1) => {
                this.stage.set(2);
                Poll::Ready(Some(Ok(Frame::data(b"two"))))
            }
            (Mode::Trailers, 0) | (Mode::EndNone, 0) => {
                this.stage.set(1);
                Poll::Ready(Some(Ok(Frame::data(b"one"))))
            }
            (Mode::Trailers, 1) => {
                this.stage.set(2);
                let mut trailers = http::HeaderMap::new();
                trailers.insert("x-finished", http::HeaderValue::from_static("yes"));
                Poll::Ready(Some(Ok(Frame::trailers(trailers))))
            }
            (Mode::Error, _) => Poll::Ready(Some(Err("body error"))),
            (Mode::Pending, _) => Poll::Pending,
            _ => Poll::Ready(None),
        }
    }

    fn is_end_stream(&self) -> bool {
        matches!(self.mode, Mode::Empty)
            || matches!(self.mode, Mode::Complete | Mode::Trailers) && self.stage.get() == 2
    }

    fn size_hint(&self) -> SizeHint {
        SizeHint::with_exact(6)
    }
}
impl Drop for TestBody {
    fn drop(&mut self) {
        assert_eq!(
            self.limit.available(),
            0,
            "producer must drop before permit"
        );
        self.drops.fetch_add(1, Ordering::SeqCst);
    }
}

#[test]
fn permit_follows_body_completion_error_and_cancellation() {
    for mode in [
        Mode::Complete,
        Mode::Trailers,
        Mode::EndNone,
        Mode::Error,
        Mode::Pending,
        Mode::Empty,
    ] {
        let limit = ConcurrencyLimit::new(1, 0).unwrap();
        let drops = Arc::new(AtomicUsize::new(0));
        let body = TestBody {
            mode,
            stage: Cell::new(0),
            limit: limit.clone(),
            drops: drops.clone(),
            _pinned: PhantomPinned,
        };
        let mut body = Box::pin(limit.try_acquire(1).unwrap().hold_body(body));
        let mut cx = Context::from_waker(Waker::noop());
        if matches!(mode, Mode::Empty) {
            assert_eq!(limit.available(), 1);
            assert!(body.is_end_stream());
        } else {
            assert_eq!(limit.available(), 0);
            assert_eq!(body.size_hint().exact(), Some(6));
            match mode {
                Mode::Complete => {
                    let first = body.as_mut().poll_frame(&mut cx);
                    assert!(matches!(first, Poll::Ready(Some(Ok(_)))));
                    assert_eq!(limit.available(), 0);
                    let last = body.as_mut().poll_frame(&mut cx);
                    assert!(matches!(last, Poll::Ready(Some(Ok(_)))));
                    assert_eq!(limit.available(), 1);
                }
                Mode::Error => {
                    assert!(matches!(
                        body.as_mut().poll_frame(&mut cx),
                        Poll::Ready(Some(Err("body error")))
                    ));
                    assert_eq!(limit.available(), 1);
                }
                Mode::Trailers => {
                    assert!(matches!(
                        body.as_mut().poll_frame(&mut cx),
                        Poll::Ready(Some(Ok(_)))
                    ));
                    assert_eq!(limit.available(), 0);
                    let Poll::Ready(Some(Ok(frame))) = body.as_mut().poll_frame(&mut cx) else {
                        panic!("expected trailers")
                    };
                    assert_eq!(frame.into_trailers().unwrap()["x-finished"], "yes");
                    assert_eq!(limit.available(), 1);
                }
                Mode::EndNone => {
                    assert!(matches!(
                        body.as_mut().poll_frame(&mut cx),
                        Poll::Ready(Some(Ok(_)))
                    ));
                    assert_eq!(limit.available(), 0);
                    assert!(matches!(
                        body.as_mut().poll_frame(&mut cx),
                        Poll::Ready(None)
                    ));
                    assert_eq!(limit.available(), 1);
                }
                Mode::Pending => {
                    assert!(body.as_mut().poll_frame(&mut cx).is_pending());
                    assert_eq!(limit.available(), 0);
                    drop(body);
                    assert_eq!(limit.available(), 1);
                    assert_eq!(drops.load(Ordering::SeqCst), 1);
                    continue;
                }
                Mode::Empty => unreachable!(),
            }
        }
        assert!(body.is_end_stream());
        assert_eq!(body.size_hint().exact(), Some(0));
        assert!(matches!(
            body.as_mut().poll_frame(&mut cx),
            Poll::Ready(None)
        ));
        drop(body);
        assert_eq!(drops.load(Ordering::SeqCst), 1);
    }
}

#[test]
fn body_wrapper_retains_capacity_and_wakes_queued_request() {
    use std::future::{ready, Future};
    use std::task::Wake;
    struct WakeCount(AtomicUsize);
    impl Wake for WakeCount {
        fn wake(self: Arc<Self>) {
            self.0.fetch_add(1, Ordering::SeqCst);
        }
        fn wake_by_ref(self: &Arc<Self>) {
            self.0.fetch_add(1, Ordering::SeqCst);
        }
    }
    let limit = ConcurrencyLimit::new(1, 1).unwrap();
    let drops = Arc::new(AtomicUsize::new(0));
    let service =
        BodyConcurrencyWrapper::new(limit.clone(), 1, AdmissionPolicy::Wait).wrap(service_fn({
            let limit = limit.clone();
            let drops = drops.clone();
            move |()| {
                let body = TestBody {
                    mode: Mode::Complete,
                    stage: Cell::new(0),
                    limit: limit.clone(),
                    drops: drops.clone(),
                    _pinned: PhantomPinned,
                };
                ready(Ok::<_, &'static str>(
                    http::Response::builder()
                        .status(201)
                        .header("x-test", "present")
                        .body(body)
                        .unwrap(),
                ))
            }
        }));
    let context = RequestContext::new();
    let wakes = Arc::new(WakeCount(AtomicUsize::new(0)));
    let waker = Waker::from(wakes.clone());
    let mut cx = Context::from_waker(&waker);
    let mut first = Box::pin(service.execute((), &context));
    let Poll::Ready(Ok(response)) = first.as_mut().poll(&mut cx) else {
        panic!("first request must be admitted")
    };
    assert_eq!(response.status(), 201);
    assert_eq!(response.headers()["x-test"], "present");
    assert_eq!(limit.available(), 0);
    let mut waiting = Box::pin(service.execute((), &context));
    assert!(waiting.as_mut().poll(&mut cx).is_pending());
    assert_eq!(limit.queued(), 1);
    let mut body = Box::pin(response.into_body());
    assert!(matches!(
        body.as_mut().poll_frame(&mut cx),
        Poll::Ready(Some(Ok(_)))
    ));
    assert_eq!(limit.available(), 0);
    assert!(matches!(
        body.as_mut().poll_frame(&mut cx),
        Poll::Ready(Some(Ok(_)))
    ));
    assert!(wakes.0.load(Ordering::SeqCst) > 0);
    let Poll::Ready(Ok(response)) = waiting.as_mut().poll(&mut cx) else {
        panic!("waiter must acquire released capacity")
    };
    assert_eq!(limit.queued(), 0);
    assert_eq!(limit.available(), 0);
    drop(response);
    assert_eq!(limit.available(), 1);
    assert_eq!(drops.load(Ordering::SeqCst), 2);
}

#[test]
fn body_wrapper_rejects_and_releases_on_inner_error_or_dropped_execution() {
    use std::future::{pending, ready, Future};
    let limit = ConcurrencyLimit::new(1, 1).unwrap();
    let calls = Arc::new(AtomicUsize::new(0));
    let service =
        BodyConcurrencyWrapper::new(limit.clone(), 1, AdmissionPolicy::Reject).wrap(service_fn({
            let calls = calls.clone();
            move |()| {
                calls.fetch_add(1, Ordering::SeqCst);
                ready(Err::<http::Response<TestBody>, _>("inner"))
            }
        }));
    let context = RequestContext::new();
    let mut cx = Context::from_waker(Waker::noop());
    let held = limit.try_acquire(1).unwrap();
    let mut rejected = Box::pin(service.execute((), &context));
    assert!(matches!(
        rejected.as_mut().poll(&mut cx),
        Poll::Ready(Err(ExecutionError::Overloaded))
    ));
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    drop(held);
    let mut failed = Box::pin(service.execute((), &context));
    assert!(matches!(
        failed.as_mut().poll(&mut cx),
        Poll::Ready(Err(ExecutionError::Inner("inner")))
    ));
    assert_eq!(limit.available(), 1);

    struct Guard(ConcurrencyLimit, Arc<AtomicUsize>);
    impl Drop for Guard {
        fn drop(&mut self) {
            assert_eq!(self.0.available(), 0);
            self.1.fetch_add(1, Ordering::SeqCst);
        }
    }
    let drops = Arc::new(AtomicUsize::new(0));
    let pending_service = BodyConcurrencyWrapper::new(limit.clone(), 1, AdmissionPolicy::Wait)
        .wrap(service_fn({
            let limit = limit.clone();
            let drops = drops.clone();
            move |()| {
                let guard = Guard(limit.clone(), drops.clone());
                async move {
                    let _guard = guard;
                    pending::<Result<http::Response<TestBody>, &'static str>>().await
                }
            }
        }));
    let mut running = Box::pin(pending_service.execute((), &context));
    assert!(running.as_mut().poll(&mut cx).is_pending());
    assert_eq!(limit.available(), 0);
    let mut waiting = Box::pin(pending_service.execute((), &context));
    assert!(waiting.as_mut().poll(&mut cx).is_pending());
    assert_eq!(limit.queued(), 1);
    drop(waiting);
    assert_eq!(limit.queued(), 0);
    drop(running);
    assert_eq!(limit.available(), 1);
    assert_eq!(drops.load(Ordering::SeqCst), 1);
}
