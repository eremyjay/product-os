use product_os_pathway::{
    AdmissionPolicy, CancellationToken, ConcurrencyLimit, ConcurrencyWrapper, DeadlineWrapper,
    ExecutionError, LocalBoxFuture, RequestContext, Service, ServiceBuilder, ServiceWrapper,
    TimeoutError, TimeoutWrapper, Timer,
};
use std::{
    convert::Infallible,
    future::{ready, Future, Ready},
    pin::Pin,
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Arc, Mutex,
    },
    task::{Context, Poll, Wake, Waker},
    time::{Duration, Instant},
};

#[derive(Default)]
struct Signal {
    ready: AtomicBool,
    created: AtomicUsize,
    waker: Mutex<Option<Waker>>,
}
impl Signal {
    fn fire(&self) {
        self.ready.store(true, Ordering::Release);
        let waker = self.waker.lock().unwrap().take();
        if let Some(waker) = waker {
            waker.wake();
        }
    }
}

#[derive(Clone, Default)]
struct FakeTimer(Arc<Signal>);
struct FakeSleep(Arc<Signal>);
impl Future for FakeSleep {
    type Output = ();
    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<()> {
        *self.0.waker.lock().unwrap() = Some(cx.waker().clone());
        if self.0.ready.load(Ordering::Acquire) {
            Poll::Ready(())
        } else {
            Poll::Pending
        }
    }
}
impl Timer for FakeTimer {
    type Sleep<'a> = FakeSleep;
    fn sleep_until(&self, _: Instant) -> Self::Sleep<'_> {
        self.0.created.fetch_add(1, Ordering::SeqCst);
        FakeSleep(self.0.clone())
    }
}

struct CountHandler(Arc<AtomicUsize>);
impl Service<u32> for CountHandler {
    type Response = u32;
    type Error = Infallible;
    type Future<'a> = Ready<Result<u32, Infallible>>;
    fn execute<'a>(&'a self, value: u32, _: &'a RequestContext) -> Self::Future<'a>
    where
        u32: 'a,
    {
        self.0.fetch_add(1, Ordering::SeqCst);
        ready(Ok(value))
    }
}

#[derive(Clone)]
struct GateWrapper(Arc<Signal>);
struct Gate<S> {
    inner: S,
    signal: Arc<Signal>,
}
impl<S> ServiceWrapper<S> for GateWrapper {
    type Service = Gate<S>;
    fn wrap(&self, inner: S) -> Self::Service {
        Gate {
            inner,
            signal: self.0.clone(),
        }
    }
}
impl<S> Service<u32> for Gate<S>
where
    S: Service<u32>,
    S::Response: 'static,
    S::Error: 'static,
{
    type Response = S::Response;
    type Error = S::Error;
    type Future<'a>
        = LocalBoxFuture<'a, Result<S::Response, S::Error>>
    where
        Self: 'a;
    fn execute<'a>(&'a self, request: u32, context: &'a RequestContext) -> Self::Future<'a>
    where
        u32: 'a,
    {
        Box::pin(async move {
            FakeSleep(self.signal.clone()).await;
            self.inner.execute(request, context).await
        })
    }
}

#[test]
fn deadline_scope_depends_on_position_around_queue() {
    for outer in [true, false] {
        let timer = FakeTimer::default();
        let gate = Arc::new(Signal::default());
        let calls = Arc::new(AtomicUsize::new(0));
        let context = RequestContext::new().child(Some(Instant::now() + Duration::from_secs(60)));
        let mut cx = Context::from_waker(Waker::noop());
        if outer {
            let service = ServiceBuilder::new()
                .wrap(DeadlineWrapper::new(timer.clone()))
                .wrap(GateWrapper(gate.clone()))
                .build(CountHandler(calls.clone()));
            let mut future = Box::pin(service.execute(1, &context));
            assert!(future.as_mut().poll(&mut cx).is_pending());
            timer.0.fire();
            assert_eq!(
                future.as_mut().poll(&mut cx),
                Poll::Ready(Err(ExecutionError::DeadlineExceeded))
            );
        } else {
            let service = ServiceBuilder::new()
                .wrap(GateWrapper(gate.clone()))
                .wrap(DeadlineWrapper::new(timer.clone()))
                .build(CountHandler(calls.clone()));
            let mut future = Box::pin(service.execute(1, &context));
            assert!(future.as_mut().poll(&mut cx).is_pending());
            assert_eq!(timer.0.created.load(Ordering::SeqCst), 0);
            timer.0.fire();
            assert!(future.as_mut().poll(&mut cx).is_pending());
            gate.fire();
            assert_eq!(
                future.as_mut().poll(&mut cx),
                Poll::Ready(Err(ExecutionError::DeadlineExceeded))
            );
        }
        assert_eq!(calls.load(Ordering::SeqCst), 0);
    }
}

#[test]
fn deadline_scope_applies_to_real_admission_queue_by_wrapper_order() {
    for outer in [true, false] {
        let timer = FakeTimer::default();
        let limit = ConcurrencyLimit::new(1, 1).unwrap();
        let held = limit.try_acquire(1).unwrap();
        let calls = Arc::new(AtomicUsize::new(0));
        let context = RequestContext::new().child(Some(Instant::now() + Duration::from_secs(60)));
        let mut cx = Context::from_waker(Waker::noop());
        if outer {
            let service = ServiceBuilder::new()
                .wrap(DeadlineWrapper::new(timer.clone()))
                .wrap(ConcurrencyWrapper::new(
                    limit.clone(),
                    1,
                    AdmissionPolicy::Wait,
                ))
                .build(CountHandler(calls.clone()));
            let mut future = Box::pin(service.execute(1, &context));
            assert!(future.as_mut().poll(&mut cx).is_pending());
            assert_eq!(limit.queued(), 1);
            timer.0.fire();
            assert_eq!(
                future.as_mut().poll(&mut cx),
                Poll::Ready(Err(ExecutionError::DeadlineExceeded))
            );
            assert_eq!(limit.queued(), 0);
            drop(held);
        } else {
            let service = ServiceBuilder::new()
                .wrap(ConcurrencyWrapper::new(
                    limit.clone(),
                    1,
                    AdmissionPolicy::Wait,
                ))
                .wrap(DeadlineWrapper::new(timer.clone()))
                .build(CountHandler(calls.clone()));
            let mut future = Box::pin(service.execute(1, &context));
            assert!(future.as_mut().poll(&mut cx).is_pending());
            assert_eq!(timer.0.created.load(Ordering::SeqCst), 0);
            timer.0.fire();
            assert!(future.as_mut().poll(&mut cx).is_pending());
            drop(held);
            assert_eq!(
                future.as_mut().poll(&mut cx),
                Poll::Ready(Err(ExecutionError::Inner(ExecutionError::DeadlineExceeded)))
            );
        }
        assert_eq!(limit.available(), 1);
        assert_eq!(calls.load(Ordering::SeqCst), 0);
    }
}

struct PendingWork(Arc<AtomicUsize>);
impl Future for PendingWork {
    type Output = Result<u32, Infallible>;
    fn poll(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<Self::Output> {
        Poll::Pending
    }
}
impl Drop for PendingWork {
    fn drop(&mut self) {
        self.0.fetch_add(1, Ordering::SeqCst);
    }
}

struct ObservedDrop {
    limit: ConcurrencyLimit,
    available_during_drop: Arc<AtomicUsize>,
}
impl Future for ObservedDrop {
    type Output = Result<u32, Infallible>;
    fn poll(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<Self::Output> {
        Poll::Pending
    }
}
impl Drop for ObservedDrop {
    fn drop(&mut self) {
        self.available_during_drop
            .store(self.limit.available(), Ordering::SeqCst);
    }
}

#[test]
fn capacity_is_held_until_cancelled_inner_future_is_dropped() {
    for expire in [false, true] {
        let timer = FakeTimer::default();
        let limit = ConcurrencyLimit::new(1, 0).unwrap();
        let observed = Arc::new(AtomicUsize::new(usize::MAX));
        let handler_limit = limit.clone();
        let handler_observed = observed.clone();
        let handler = product_os_pathway::service_fn(move |_: u32| ObservedDrop {
            limit: handler_limit.clone(),
            available_during_drop: handler_observed.clone(),
        });
        let service = ServiceBuilder::new()
            .wrap(DeadlineWrapper::new(timer.clone()))
            .wrap(ConcurrencyWrapper::new(
                limit.clone(),
                1,
                AdmissionPolicy::Reject,
            ))
            .build(handler);
        let context = RequestContext::new().child(Some(Instant::now() + Duration::from_secs(60)));
        let mut future = Box::pin(service.execute(1, &context));
        let mut cx = Context::from_waker(Waker::noop());
        assert!(future.as_mut().poll(&mut cx).is_pending());
        if expire {
            timer.0.fire();
            assert_eq!(
                future.as_mut().poll(&mut cx),
                Poll::Ready(Err(ExecutionError::DeadlineExceeded))
            );
            assert_eq!(observed.load(Ordering::SeqCst), 0);
        }
        drop(future);
        assert_eq!(observed.load(Ordering::SeqCst), 0);
        assert_eq!(limit.available(), 1);
    }
}

struct WakeCounter(AtomicUsize);
impl Wake for WakeCounter {
    fn wake(self: Arc<Self>) {
        self.0.fetch_add(1, Ordering::SeqCst);
    }
    fn wake_by_ref(self: &Arc<Self>) {
        self.0.fetch_add(1, Ordering::SeqCst);
    }
}

#[test]
fn expiry_wakes_and_drops_inner_and_dropped_wrapper_cancels_work() {
    for expire in [false, true] {
        let timer = FakeTimer::default();
        let context = RequestContext::new().child(Some(Instant::now() + Duration::from_secs(60)));
        let drops = Arc::new(AtomicUsize::new(0));
        let service_drops = drops.clone();
        let handler =
            product_os_pathway::service_fn(move |_: u32| PendingWork(service_drops.clone()));
        let service = ServiceBuilder::new()
            .wrap(DeadlineWrapper::new(timer.clone()))
            .build(handler);
        let mut future = Box::pin(service.execute(1, &context));
        let counter = Arc::new(WakeCounter(AtomicUsize::new(0)));
        let waker = Waker::from(counter.clone());
        let mut cx = Context::from_waker(&waker);
        assert!(future.as_mut().poll(&mut cx).is_pending());
        if expire {
            timer.0.fire();
            assert!(counter.0.load(Ordering::SeqCst) > 0);
            assert_eq!(
                future.as_mut().poll(&mut cx),
                Poll::Ready(Err(ExecutionError::DeadlineExceeded))
            );
            assert_eq!(drops.load(Ordering::SeqCst), 1);
        }
        drop(future);
        assert_eq!(drops.load(Ordering::SeqCst), 1);
    }
}

#[test]
fn simultaneous_cancellation_wins_and_drops_inner_before_return() {
    let timer = FakeTimer::default();
    let token = CancellationToken::new();
    let context = RequestContext::new()
        .with_cancellation(token.clone())
        .child(Some(Instant::now() + Duration::from_secs(60)));
    let drops = Arc::new(AtomicUsize::new(0));
    let service_drops = drops.clone();
    let handler = product_os_pathway::service_fn(move |_: u32| PendingWork(service_drops.clone()));
    let service = ServiceBuilder::new()
        .wrap(DeadlineWrapper::new(timer.clone()))
        .build(handler);
    let mut future = Box::pin(service.execute(1, &context));
    let mut cx = Context::from_waker(Waker::noop());
    assert!(future.as_mut().poll(&mut cx).is_pending());
    timer.0.fire();
    token.cancel();
    assert_eq!(
        future.as_mut().poll(&mut cx),
        Poll::Ready(Err(ExecutionError::Cancelled))
    );
    assert_eq!(drops.load(Ordering::SeqCst), 1);
}

#[test]
fn finished_context_does_not_create_timer_or_call_inner() {
    let timer = FakeTimer::default();
    let token = CancellationToken::new();
    token.cancel();
    let context = RequestContext::new()
        .with_cancellation(token)
        .child(Some(Instant::now()));
    let calls = Arc::new(AtomicUsize::new(0));
    let service = ServiceBuilder::new()
        .wrap(DeadlineWrapper::new(timer.clone()))
        .build(CountHandler(calls.clone()));
    let mut future = Box::pin(service.execute(1, &context));
    assert_eq!(
        future
            .as_mut()
            .poll(&mut Context::from_waker(Waker::noop())),
        Poll::Ready(Err(ExecutionError::Cancelled))
    );
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    assert_eq!(timer.0.created.load(Ordering::SeqCst), 0);
}

#[test]
fn relative_timeout_scope_changes_with_queue_position() {
    for outer in [true, false] {
        let timer = FakeTimer::default();
        let gate = Arc::new(Signal::default());
        let calls = Arc::new(AtomicUsize::new(0));
        let context = RequestContext::new();
        let mut cx = Context::from_waker(Waker::noop());
        if outer {
            let service = ServiceBuilder::new()
                .wrap(TimeoutWrapper::new(timer.clone(), Duration::from_secs(60)))
                .wrap(GateWrapper(gate.clone()))
                .build(CountHandler(calls.clone()));
            let mut future = Box::pin(service.execute(1, &context));
            assert!(future.as_mut().poll(&mut cx).is_pending());
            timer.0.fire();
            assert_eq!(
                future.as_mut().poll(&mut cx),
                Poll::Ready(Err(TimeoutError::Execution(
                    ExecutionError::DeadlineExceeded
                )))
            );
            assert_eq!(calls.load(Ordering::SeqCst), 0);
        } else {
            let service = ServiceBuilder::new()
                .wrap(GateWrapper(gate.clone()))
                .wrap(TimeoutWrapper::new(timer.clone(), Duration::from_secs(60)))
                .build(CountHandler(calls.clone()));
            let mut future = Box::pin(service.execute(1, &context));
            assert!(future.as_mut().poll(&mut cx).is_pending());
            assert_eq!(timer.0.created.load(Ordering::SeqCst), 0);
            gate.fire();
            assert_eq!(future.as_mut().poll(&mut cx), Poll::Ready(Ok(1)));
            assert_eq!(calls.load(Ordering::SeqCst), 1);
        }
    }
}

#[tokio::test]
async fn timeout_inherits_earlier_deadline_and_reports_overflow() {
    let timer = FakeTimer::default();
    let parent_deadline = Instant::now() + Duration::from_secs(5);
    let context = RequestContext::new().child(Some(parent_deadline));
    let observed = Arc::new(Mutex::new(None));
    let handler_observed = observed.clone();
    let handler =
        product_os_pathway::service_fn_with_context(move |_: (), context: RequestContext| {
            *handler_observed.lock().unwrap() = context.deadline();
            ready(Ok::<_, Infallible>(()))
        });
    let service = ServiceBuilder::new()
        .wrap(TimeoutWrapper::new(timer.clone(), Duration::from_secs(60)))
        .build(handler);
    assert_eq!(service.execute((), &context).await, Ok(()));
    assert_eq!(*observed.lock().unwrap(), Some(parent_deadline));

    let overflow = ServiceBuilder::new()
        .wrap(TimeoutWrapper::new(timer, Duration::MAX))
        .build(CountHandler(Arc::new(AtomicUsize::new(0))));
    assert_eq!(overflow.execute(1, &context).await, Ok(1));
    assert_eq!(
        overflow.execute(1, &RequestContext::new()).await,
        Err(TimeoutError::DeadlineOverflow)
    );
    let cancelled = CancellationToken::new();
    cancelled.cancel();
    let cancelled_context = RequestContext::new().with_cancellation(cancelled);
    assert_eq!(
        overflow.execute(1, &cancelled_context).await,
        Err(TimeoutError::Execution(ExecutionError::Cancelled))
    );
}
