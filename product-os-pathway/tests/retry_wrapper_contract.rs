use product_os_pathway::{
    service_fn, AdmissionPolicy, AttemptBudget, CancellationToken, ConcurrencyLimit,
    ConcurrencyWrapper, ExecutionError, HedgeError, HedgeWrapper, NeverReplay, RequestContext,
    RetryConfig, RetryError, RetryWrapper, SendRetryWrapper, Service, ServiceBuilder, Timer,
};
use std::{
    cell::{Cell, RefCell},
    future::{ready, Future, Ready},
    pin::Pin,
    rc::Rc,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
    task::{Context, Poll, Waker},
    time::{Duration, Instant},
};

#[derive(Clone, Copy)]
struct Immediate;
impl Timer for Immediate {
    type Sleep<'a> = Ready<()>;
    fn sleep_until(&self, _: Instant) -> Self::Sleep<'_> {
        ready(())
    }
}
#[derive(Clone)]
struct PendingTimer(Arc<AtomicUsize>);
struct PendingSleep(Arc<AtomicUsize>);
impl Future for PendingSleep {
    type Output = ();
    fn poll(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<()> {
        Poll::Pending
    }
}
impl Drop for PendingSleep {
    fn drop(&mut self) {
        self.0.fetch_add(1, Ordering::SeqCst);
    }
}
impl Timer for PendingTimer {
    type Sleep<'a> = PendingSleep;
    fn sleep_until(&self, _: Instant) -> Self::Sleep<'_> {
        PendingSleep(self.0.clone())
    }
}

#[tokio::test]
async fn local_retry_wrapper_applies_replay_classification_jitter_and_shared_budget() {
    let calls = Rc::new(Cell::new(0));
    let jitter = Rc::new(RefCell::new(Vec::new()));
    let inner = service_fn({
        let calls = calls.clone();
        move |value: u32| {
            let n = calls.get();
            calls.set(n + 1);
            async move {
                if n < 2 {
                    Err("retry")
                } else {
                    Ok(value)
                }
            }
        }
    });
    let budget = AttemptBudget::new(3);
    let service = ServiceBuilder::new()
        .wrap(RetryWrapper::new(
            Immediate,
            |n: &u32| Some(*n),
            budget.clone(),
            RetryConfig::new(4, Duration::from_millis(1), Duration::from_millis(3)).unwrap(),
            |e: &&str| *e == "retry",
            {
                let jitter = jitter.clone();
                move |delay, attempt| {
                    jitter.borrow_mut().push((delay, attempt));
                    delay
                }
            },
        ))
        .build(inner);
    let clone = service.clone();
    assert_eq!(service.execute(42, &RequestContext::new()).await, Ok(42));
    assert_eq!(
        *jitter.borrow(),
        [(Duration::from_millis(1), 1), (Duration::from_millis(2), 2)]
    );
    assert_eq!(
        clone.execute(99, &RequestContext::new()).await,
        Err(RetryError::BudgetExhausted { last_error: None })
    );
    assert_eq!(calls.get(), 3);
    assert_eq!(budget.remaining(), 0);
}

#[test]
fn cancelling_during_wrapper_backoff_drops_the_sleep_without_another_attempt() {
    let drops = Arc::new(AtomicUsize::new(0));
    let calls = Cell::new(0);
    let inner = service_fn(|_: ()| {
        calls.set(calls.get() + 1);
        ready(Err::<(), _>("failed"))
    });
    let budget = AttemptBudget::new(3);
    let service = ServiceBuilder::new()
        .wrap(RetryWrapper::new(
            PendingTimer(drops.clone()),
            |_: &()| Some(()),
            budget.clone(),
            RetryConfig::new(3, Duration::from_secs(1), Duration::from_secs(1)).unwrap(),
            |_: &&str| true,
            |delay, _| delay,
        ))
        .build(inner);
    let token = CancellationToken::new();
    let context = RequestContext::new().with_cancellation(token.clone());
    let mut future = Box::pin(service.execute((), &context));
    let mut cx = Context::from_waker(Waker::noop());
    assert!(future.as_mut().poll(&mut cx).is_pending());
    token.cancel();
    assert_eq!(
        future.as_mut().poll(&mut cx),
        Poll::Ready(Err(RetryError::Execution(ExecutionError::Cancelled)))
    );
    drop(future);
    assert_eq!(calls.get(), 1);
    assert_eq!(drops.load(Ordering::SeqCst), 1);
    assert_eq!(budget.remaining(), 2);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn send_retry_composes_with_per_attempt_admission() {
    let calls = Arc::new(AtomicUsize::new(0));
    let inner = service_fn({
        let calls = calls.clone();
        move |_: ()| {
            let n = calls.fetch_add(1, Ordering::SeqCst);
            async move {
                if n == 0 {
                    Err("failure")
                } else {
                    Ok(7)
                }
            }
        }
    });
    let budget = AttemptBudget::new(2);
    let limit = ConcurrencyLimit::new(1, 0).unwrap();
    let service = ServiceBuilder::new()
        .wrap(SendRetryWrapper::new(
            Immediate,
            |_: &()| Some(()),
            budget.clone(),
            RetryConfig::new(2, Duration::ZERO, Duration::ZERO).unwrap(),
            |error: &ExecutionError<&str>| matches!(error, ExecutionError::Inner("failure")),
            |delay, _| delay,
        ))
        .wrap(ConcurrencyWrapper::new(
            limit.clone(),
            1,
            AdmissionPolicy::Reject,
        ))
        .build(inner);
    let result = tokio::spawn(async move { service.execute((), &RequestContext::new()).await })
        .await
        .unwrap();
    assert_eq!(result, Ok(7));
    assert_eq!(calls.load(Ordering::SeqCst), 2);
    assert_eq!(budget.remaining(), 0);
    assert_eq!(limit.available(), 1);
}

#[tokio::test]
async fn nested_retry_and_hedge_conservatively_charge_each_orchestrator() {
    let budget = AttemptBudget::new(2);
    let calls = Cell::new(0);
    let service = ServiceBuilder::new()
        .wrap(RetryWrapper::new(
            Immediate,
            NeverReplay,
            budget.clone(),
            RetryConfig::new(2, Duration::ZERO, Duration::ZERO).unwrap(),
            |_: &HedgeError<()>| false,
            |delay, _| delay,
        ))
        .wrap(HedgeWrapper::new(
            Immediate,
            NeverReplay,
            budget.clone(),
            Duration::ZERO,
        ))
        .build(service_fn(|_: ()| {
            calls.set(calls.get() + 1);
            ready(Ok::<_, ()>(7))
        }));
    assert_eq!(service.execute((), &RequestContext::new()).await, Ok(7));
    assert_eq!(budget.remaining(), 0);
    assert_eq!(calls.get(), 1);
}

#[test]
fn cancellation_observed_between_backoff_control_checks_prevents_timer_creation() {
    #[derive(Clone)]
    struct CancellingTimer {
        token: CancellationToken,
        created: Arc<AtomicUsize>,
        polled: Arc<AtomicUsize>,
    }
    struct Sleep {
        index: usize,
        token: CancellationToken,
        polled: Arc<AtomicUsize>,
    }
    impl Future for Sleep {
        type Output = ();
        fn poll(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<()> {
            self.polled.fetch_add(1, Ordering::SeqCst);
            if self.index == 1 {
                self.token.cancel();
            }
            Poll::Pending
        }
    }
    impl Timer for CancellingTimer {
        type Sleep<'a> = Sleep;
        fn sleep_until(&self, _: Instant) -> Self::Sleep<'_> {
            Sleep {
                index: self.created.fetch_add(1, Ordering::SeqCst),
                token: self.token.clone(),
                polled: self.polled.clone(),
            }
        }
    }
    let token = CancellationToken::new();
    let created = Arc::new(AtomicUsize::new(0));
    let polled = Arc::new(AtomicUsize::new(0));
    let timer = CancellingTimer {
        token: token.clone(),
        created: created.clone(),
        polled: polled.clone(),
    };
    let budget = AttemptBudget::new(2);
    let service = ServiceBuilder::new()
        .wrap(RetryWrapper::new(
            timer,
            |_: &()| Some(()),
            budget.clone(),
            RetryConfig::new(2, Duration::ZERO, Duration::ZERO).unwrap(),
            |_: &&str| true,
            |delay, _| delay,
        ))
        .build(service_fn(|_: ()| ready(Err::<(), _>("failure"))));
    let context = RequestContext::new()
        .with_cancellation(token)
        .child(Some(Instant::now() + Duration::from_secs(60)));
    let mut future = Box::pin(service.execute((), &context));
    let mut cx = Context::from_waker(Waker::noop());
    assert_eq!(
        future.as_mut().poll(&mut cx),
        Poll::Ready(Err(RetryError::Execution(ExecutionError::Cancelled)))
    );
    assert_eq!(created.load(Ordering::SeqCst), 2);
    assert_eq!(polled.load(Ordering::SeqCst), 3);
    assert_eq!(budget.remaining(), 1);
}
