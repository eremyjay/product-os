use product_os_pathway::{
    execute_admitted, execute_with_context, service_fn, AdmissionError, AdmissionPolicy,
    CancellationToken, ConcurrencyLimit, ExecutionError, RequestContext, Timer,
};
use std::{
    convert::Infallible,
    future::{pending, ready, Future},
    pin::Pin,
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Arc, Mutex,
    },
    task::{Context, Poll, Wake, Waker},
    time::{Duration, Instant},
};

#[derive(Default)]
struct ManualTimer {
    fired: AtomicBool,
    waker: Mutex<Option<Waker>>,
}

impl ManualTimer {
    fn fire(&self) {
        self.fired.store(true, Ordering::Release);
        if let Some(waker) = self.waker.lock().unwrap().take() {
            waker.wake();
        }
    }
}

struct ManualSleep<'a>(&'a ManualTimer);
impl Future for ManualSleep<'_> {
    type Output = ();
    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<()> {
        *self.0.waker.lock().unwrap() = Some(cx.waker().clone());
        if self.0.fired.load(Ordering::Acquire) {
            Poll::Ready(())
        } else {
            Poll::Pending
        }
    }
}
impl Timer for ManualTimer {
    type Sleep<'a> = ManualSleep<'a>;
    fn sleep_until(&self, _: Instant) -> Self::Sleep<'_> {
        ManualSleep(self)
    }
}

struct Counter(AtomicUsize);
impl Wake for Counter {
    fn wake(self: Arc<Self>) {
        self.0.fetch_add(1, Ordering::SeqCst);
    }
    fn wake_by_ref(self: &Arc<Self>) {
        self.0.fetch_add(1, Ordering::SeqCst);
    }
}

#[tokio::test]
async fn already_finished_context_wins_over_service_failure_without_invocation() {
    let calls = Arc::new(AtomicUsize::new(0));
    let service_calls = calls.clone();
    let service = service_fn(move |()| {
        service_calls.fetch_add(1, Ordering::SeqCst);
        ready(Err::<(), _>("inner"))
    });
    let timer = ManualTimer::default();
    timer.fire();
    let token = CancellationToken::new();
    token.cancel();
    let context = RequestContext::new()
        .with_cancellation(token)
        .child(Some(Instant::now()));
    assert_eq!(
        execute_with_context(&service, (), &context, &timer).await,
        Err(ExecutionError::Cancelled)
    );
    let expired = RequestContext::new().child(Some(Instant::now()));
    let not_fired = ManualTimer::default();
    assert_eq!(
        execute_with_context(&service, (), &expired, &not_fired).await,
        Err(ExecutionError::DeadlineExceeded)
    );
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    let unlimited = RequestContext::new();
    assert_eq!(
        execute_with_context(&service, (), &unlimited, &timer).await,
        Err(ExecutionError::Inner("inner"))
    );
    assert_eq!(calls.load(Ordering::SeqCst), 1);
}

#[test]
fn cancellation_wins_when_deadline_and_cancellation_wake_together() {
    let timer = ManualTimer::default();
    let token = CancellationToken::new();
    let context = RequestContext::new()
        .with_cancellation(token.clone())
        .child(Some(Instant::now() + Duration::from_secs(60)));
    let service = service_fn(|()| pending::<Result<(), Infallible>>());
    let mut execution = Box::pin(execute_with_context(&service, (), &context, &timer));
    let counter = Arc::new(Counter(AtomicUsize::new(0)));
    let waker = Waker::from(counter.clone());
    let mut cx = Context::from_waker(&waker);
    assert!(execution.as_mut().poll(&mut cx).is_pending());
    timer.fire();
    token.cancel();
    assert!(counter.0.load(Ordering::SeqCst) > 0);
    assert_eq!(
        execution.as_mut().poll(&mut cx),
        Poll::Ready(Err(ExecutionError::Cancelled))
    );
}

#[test]
fn deadline_wakes_a_pending_service_execution() {
    let timer = ManualTimer::default();
    let context = RequestContext::new().child(Some(Instant::now() + Duration::from_secs(60)));
    let service = service_fn(|()| pending::<Result<(), Infallible>>());
    let mut execution = Box::pin(execute_with_context(&service, (), &context, &timer));
    let counter = Arc::new(Counter(AtomicUsize::new(0)));
    let waker = Waker::from(counter.clone());
    let mut cx = Context::from_waker(&waker);
    assert!(execution.as_mut().poll(&mut cx).is_pending());
    timer.fire();
    assert!(counter.0.load(Ordering::SeqCst) > 0);
    assert_eq!(
        execution.as_mut().poll(&mut cx),
        Poll::Ready(Err(ExecutionError::DeadlineExceeded))
    );
}

struct ControlledInner {
    ready: Arc<AtomicBool>,
    drops: Arc<AtomicUsize>,
}

impl Future for ControlledInner {
    type Output = Result<(), &'static str>;

    fn poll(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<Self::Output> {
        if self.ready.load(Ordering::Acquire) {
            Poll::Ready(Err("inner"))
        } else {
            Poll::Pending
        }
    }
}

impl Drop for ControlledInner {
    fn drop(&mut self) {
        self.drops.fetch_add(1, Ordering::SeqCst);
    }
}

#[test]
fn controls_win_over_simultaneously_ready_inner_error_and_drop_work() {
    for cancel in [false, true] {
        let timer = ManualTimer::default();
        let token = CancellationToken::new();
        let context = RequestContext::new()
            .with_cancellation(token.clone())
            .child(Some(Instant::now() + Duration::from_secs(60)));
        let ready = Arc::new(AtomicBool::new(false));
        let drops = Arc::new(AtomicUsize::new(0));
        let future_ready = ready.clone();
        let future_drops = drops.clone();
        let service = service_fn(move |()| ControlledInner {
            ready: future_ready.clone(),
            drops: future_drops.clone(),
        });
        let mut execution = Box::pin(execute_with_context(&service, (), &context, &timer));
        let waker = Waker::noop();
        let mut cx = Context::from_waker(waker);
        assert!(execution.as_mut().poll(&mut cx).is_pending());
        ready.store(true, Ordering::Release);
        if cancel {
            token.cancel();
        } else {
            timer.fire();
        }
        let expected = if cancel {
            ExecutionError::Cancelled
        } else {
            ExecutionError::DeadlineExceeded
        };
        assert_eq!(execution.as_mut().poll(&mut cx), Poll::Ready(Err(expected)));
        assert_eq!(drops.load(Ordering::SeqCst), 1);
    }
}

#[tokio::test]
async fn controls_precede_rejection_and_service_failure() {
    let limit = ConcurrencyLimit::new(1, 0).unwrap();
    let held = limit.try_acquire(1).unwrap();
    let timer = ManualTimer::default();
    let token = CancellationToken::new();
    token.cancel();
    let calls = Arc::new(AtomicUsize::new(0));
    let service_calls = calls.clone();
    let service = service_fn(move |()| {
        service_calls.fetch_add(1, Ordering::SeqCst);
        ready(Err::<(), _>("inner"))
    });
    let cancelled = RequestContext::new()
        .with_cancellation(token)
        .child(Some(Instant::now()));
    let result = execute_admitted(
        &service,
        (),
        &cancelled,
        &timer,
        &limit,
        1,
        AdmissionPolicy::Reject,
    )
    .await;
    assert_eq!(result, Err(ExecutionError::Cancelled));
    let expired = RequestContext::new().child(Some(Instant::now()));
    let result = execute_admitted(
        &service,
        (),
        &expired,
        &timer,
        &limit,
        1,
        AdmissionPolicy::Reject,
    )
    .await;
    assert_eq!(result, Err(ExecutionError::DeadlineExceeded));
    let normal = RequestContext::new();
    let result = execute_admitted(
        &service,
        (),
        &normal,
        &timer,
        &limit,
        1,
        AdmissionPolicy::Reject,
    )
    .await;
    assert_eq!(result, Err(ExecutionError::Overloaded));
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    drop(held);
    let result = execute_admitted(
        &service,
        (),
        &normal,
        &timer,
        &limit,
        1,
        AdmissionPolicy::Reject,
    )
    .await;
    assert_eq!(result, Err(ExecutionError::Inner("inner")));
    assert_eq!(limit.available(), 1);
    limit.close();
    let result = execute_admitted(
        &service,
        (),
        &normal,
        &timer,
        &limit,
        1,
        AdmissionPolicy::Reject,
    )
    .await;
    assert_eq!(
        result,
        Err(ExecutionError::Admission(AdmissionError::Closed))
    );
}

#[test]
fn cancelled_admission_removes_waiter_and_does_not_invoke_service() {
    let limit = ConcurrencyLimit::new(1, 1).unwrap();
    let held = limit.try_acquire(1).unwrap();
    let token = CancellationToken::new();
    let context = RequestContext::new().with_cancellation(token.clone());
    let timer = ManualTimer::default();
    let calls = Arc::new(AtomicUsize::new(0));
    let service_calls = calls.clone();
    let service = service_fn(move |()| {
        service_calls.fetch_add(1, Ordering::SeqCst);
        ready(Ok::<_, Infallible>(()))
    });
    let mut execution = Box::pin(execute_admitted(
        &service,
        (),
        &context,
        &timer,
        &limit,
        1,
        AdmissionPolicy::Wait,
    ));
    let mut cx = Context::from_waker(Waker::noop());
    assert!(execution.as_mut().poll(&mut cx).is_pending());
    assert_eq!(limit.queued(), 1);
    drop(held);
    token.cancel();
    assert_eq!(
        execution.as_mut().poll(&mut cx),
        Poll::Ready(Err(ExecutionError::Cancelled))
    );
    assert_eq!(limit.queued(), 0);
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    assert_eq!(limit.available(), 1);
}

#[test]
fn deadline_during_admission_removes_waiter() {
    let limit = ConcurrencyLimit::new(1, 1).unwrap();
    let held = limit.try_acquire(1).unwrap();
    let context = RequestContext::new().child(Some(Instant::now() + Duration::from_secs(60)));
    let timer = ManualTimer::default();
    let service = service_fn(|()| ready(Ok::<_, Infallible>(())));
    let mut execution = Box::pin(execute_admitted(
        &service,
        (),
        &context,
        &timer,
        &limit,
        1,
        AdmissionPolicy::Wait,
    ));
    let mut cx = Context::from_waker(Waker::noop());
    assert!(execution.as_mut().poll(&mut cx).is_pending());
    assert_eq!(limit.queued(), 1);
    drop(held);
    timer.fire();
    assert_eq!(
        execution.as_mut().poll(&mut cx),
        Poll::Ready(Err(ExecutionError::DeadlineExceeded))
    );
    assert_eq!(limit.queued(), 0);
    assert_eq!(limit.available(), 1);
}

#[test]
fn dropping_admitted_execution_releases_permit_and_inner_future() {
    let limit = ConcurrencyLimit::new(1, 1).unwrap();
    let timer = ManualTimer::default();
    let context = RequestContext::new();
    let ready = Arc::new(AtomicBool::new(false));
    let drops = Arc::new(AtomicUsize::new(0));
    let future_drops = drops.clone();
    let service = service_fn(move |()| ControlledInner {
        ready: ready.clone(),
        drops: future_drops.clone(),
    });
    let mut execution = Box::pin(execute_admitted(
        &service,
        (),
        &context,
        &timer,
        &limit,
        1,
        AdmissionPolicy::Wait,
    ));
    let mut cx = Context::from_waker(Waker::noop());
    assert!(execution.as_mut().poll(&mut cx).is_pending());
    assert_eq!(limit.available(), 0);
    drop(execution);
    assert_eq!(limit.available(), 1);
    assert_eq!(drops.load(Ordering::SeqCst), 1);
}
