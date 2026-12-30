use product_os_pathway::{
    execute_hedged, execute_retry, service_fn, AttemptBudget, CancellationToken, ExecutionError,
    HedgeError, NeverReplay, RequestContext, RetryConfig, RetryError, Timer,
};
use std::{
    future::{pending, ready, Future, Ready},
    pin::Pin,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
    task::{Context, Poll, Waker},
    time::{Duration, Instant},
};

struct ImmediateTimer;
impl Timer for ImmediateTimer {
    type Sleep<'a> = Ready<()>;
    fn sleep_until(&self, _: Instant) -> Self::Sleep<'_> {
        ready(())
    }
}
struct PendingTimer;
impl Timer for PendingTimer {
    type Sleep<'a> = std::future::Pending<()>;
    fn sleep_until(&self, _: Instant) -> Self::Sleep<'_> {
        pending()
    }
}

struct Attempt {
    id: usize,
    states: Arc<[AtomicUsize; 2]>,
    drops: Arc<AtomicUsize>,
}
impl Future for Attempt {
    type Output = Result<usize, usize>;
    fn poll(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<Self::Output> {
        match self.states[self.id].load(Ordering::SeqCst) {
            1 => Poll::Ready(Ok(self.id)),
            2 => Poll::Ready(Err(self.id)),
            _ => Poll::Pending,
        }
    }
}
impl Drop for Attempt {
    fn drop(&mut self) {
        self.drops.fetch_add(1, Ordering::SeqCst);
    }
}
fn states() -> Arc<[AtomicUsize; 2]> {
    Arc::new([AtomicUsize::new(0), AtomicUsize::new(0)])
}

#[test]
fn hedge_success_drops_pending_primary_and_charges_both_attempts() {
    let states = states();
    let drops = Arc::new(AtomicUsize::new(0));
    let calls = AtomicUsize::new(0);
    let service = service_fn(|_: ()| Attempt {
        id: calls.fetch_add(1, Ordering::SeqCst),
        states: states.clone(),
        drops: drops.clone(),
    });
    let budget = AttemptBudget::new(2);
    let context = RequestContext::new();
    let replay = |_: &()| Some(());
    let mut future = Box::pin(execute_hedged(
        &service,
        (),
        &context,
        &ImmediateTimer,
        &budget,
        Duration::ZERO,
        &replay,
    ));
    let mut cx = Context::from_waker(Waker::noop());
    assert!(future.as_mut().poll(&mut cx).is_pending());
    assert_eq!(calls.load(Ordering::SeqCst), 2);
    states[1].store(1, Ordering::SeqCst);
    assert_eq!(future.as_mut().poll(&mut cx), Poll::Ready(Ok(1)));
    drop(future);
    assert_eq!(drops.load(Ordering::SeqCst), 2);
    assert_eq!(budget.remaining(), 0);
}

#[test]
fn non_replayable_and_budget_exhausted_calls_run_only_primary() {
    for replayable in [false, true] {
        let calls = AtomicUsize::new(0);
        let service = service_fn(|_: ()| {
            calls.fetch_add(1, Ordering::SeqCst);
            pending::<Result<(), ()>>()
        });
        let budget = AttemptBudget::new(if replayable { 1 } else { 2 });
        let context = RequestContext::new();
        let replay = |_: &()| replayable.then_some(());
        let mut future = Box::pin(execute_hedged(
            &service,
            (),
            &context,
            &ImmediateTimer,
            &budget,
            Duration::ZERO,
            &replay,
        ));
        let mut cx = Context::from_waker(Waker::noop());
        assert!(future.as_mut().poll(&mut cx).is_pending());
        assert_eq!(calls.load(Ordering::SeqCst), 1);
    }
}

#[test]
fn cancellation_drops_both_attempts_and_preserves_shared_token() {
    let states = states();
    let drops = Arc::new(AtomicUsize::new(0));
    let calls = AtomicUsize::new(0);
    let service = service_fn(|_: ()| Attempt {
        id: calls.fetch_add(1, Ordering::SeqCst),
        states: states.clone(),
        drops: drops.clone(),
    });
    let token = CancellationToken::new();
    let context = RequestContext::new().with_cancellation(token.clone());
    let budget = AttemptBudget::new(2);
    let replay = |_: &()| Some(());
    let mut future = Box::pin(execute_hedged(
        &service,
        (),
        &context,
        &ImmediateTimer,
        &budget,
        Duration::ZERO,
        &replay,
    ));
    let mut cx = Context::from_waker(Waker::noop());
    assert!(future.as_mut().poll(&mut cx).is_pending());
    token.cancel();
    states[1].store(1, Ordering::SeqCst);
    assert_eq!(
        future.as_mut().poll(&mut cx),
        Poll::Ready(Err(HedgeError::Execution(ExecutionError::Cancelled)))
    );
    drop(future);
    assert_eq!(drops.load(Ordering::SeqCst), 2);
    assert!(token.is_cancelled());
}

#[test]
fn hedge_error_waits_for_primary() {
    let states = states();
    let drops = Arc::new(AtomicUsize::new(0));
    let calls = AtomicUsize::new(0);
    let service = service_fn(|_: ()| Attempt {
        id: calls.fetch_add(1, Ordering::SeqCst),
        states: states.clone(),
        drops: drops.clone(),
    });
    let context = RequestContext::new();
    let budget = AttemptBudget::new(2);
    let replay = |_: &()| Some(());
    let mut future = Box::pin(execute_hedged(
        &service,
        (),
        &context,
        &ImmediateTimer,
        &budget,
        Duration::ZERO,
        &replay,
    ));
    let mut cx = Context::from_waker(Waker::noop());
    assert!(future.as_mut().poll(&mut cx).is_pending());
    states[1].store(2, Ordering::SeqCst);
    assert!(future.as_mut().poll(&mut cx).is_pending());
    states[0].store(1, Ordering::SeqCst);
    assert_eq!(future.as_mut().poll(&mut cx), Poll::Ready(Ok(0)));
}

#[test]
fn primary_wins_when_both_attempts_complete_together() {
    let states = states();
    let drops = Arc::new(AtomicUsize::new(0));
    let calls = AtomicUsize::new(0);
    let service = service_fn(|_: ()| Attempt {
        id: calls.fetch_add(1, Ordering::SeqCst),
        states: states.clone(),
        drops: drops.clone(),
    });
    let context = RequestContext::new();
    let budget = AttemptBudget::new(2);
    let replay = |_: &()| Some(());
    let mut future = Box::pin(execute_hedged(
        &service,
        (),
        &context,
        &ImmediateTimer,
        &budget,
        Duration::ZERO,
        &replay,
    ));
    let mut cx = Context::from_waker(Waker::noop());
    assert!(future.as_mut().poll(&mut cx).is_pending());
    states[0].store(1, Ordering::SeqCst);
    states[1].store(1, Ordering::SeqCst);
    assert_eq!(future.as_mut().poll(&mut cx), Poll::Ready(Ok(0)));
}

#[test]
fn active_hedge_and_retry_compete_for_the_same_budget() {
    let states = states();
    let drops = Arc::new(AtomicUsize::new(0));
    let calls = AtomicUsize::new(0);
    let service = service_fn(|_: ()| Attempt {
        id: calls.fetch_add(1, Ordering::SeqCst),
        states: states.clone(),
        drops: drops.clone(),
    });
    let context = RequestContext::new();
    let budget = AttemptBudget::new(2);
    let replay = |_: &()| Some(());
    let mut hedge = Box::pin(execute_hedged(
        &service,
        (),
        &context,
        &ImmediateTimer,
        &budget,
        Duration::ZERO,
        &replay,
    ));
    let mut cx = Context::from_waker(Waker::noop());
    assert!(hedge.as_mut().poll(&mut cx).is_pending());
    let retry_service = service_fn(|_: ()| ready(Ok::<_, ()>(())));
    let mut retry = Box::pin(execute_retry(
        &retry_service,
        (),
        &context,
        &ImmediateTimer,
        &budget,
        RetryConfig::new(2, Duration::ZERO, Duration::ZERO).unwrap(),
        &NeverReplay,
        |_| true,
        |d, _| d,
    ));
    assert_eq!(
        retry.as_mut().poll(&mut cx),
        Poll::Ready(Err(RetryError::BudgetExhausted { last_error: None }))
    );
    assert_eq!(calls.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn fast_primary_error_starts_backup_and_reports_both_errors() {
    let calls = AtomicUsize::new(0);
    let service = service_fn(|_: ()| ready(Err::<(), _>(calls.fetch_add(1, Ordering::SeqCst))));
    let budget = AttemptBudget::new(2);
    let result = execute_hedged(
        &service,
        (),
        &RequestContext::new(),
        &PendingTimer,
        &budget,
        Duration::from_secs(30),
        &|_: &()| Some(()),
    )
    .await;
    assert_eq!(
        result,
        Err(HedgeError::Both {
            primary: 0,
            hedge: 1
        })
    );
    assert_eq!(budget.remaining(), 0);
}

#[tokio::test]
async fn retry_and_hedge_share_the_same_attempt_budget() {
    let service = service_fn(|n: u8| ready(Err::<(), _>(n)));
    let budget = AttemptBudget::new(3);
    let context = RequestContext::new();
    assert_eq!(
        execute_hedged(
            &service,
            1,
            &context,
            &ImmediateTimer,
            &budget,
            Duration::ZERO,
            &NeverReplay
        )
        .await,
        Err(HedgeError::Execution(ExecutionError::Inner(1)))
    );
    let result = execute_retry(
        &service,
        2,
        &context,
        &ImmediateTimer,
        &budget,
        RetryConfig::new(5, Duration::ZERO, Duration::ZERO).unwrap(),
        &|n: &u8| Some(*n),
        |_| true,
        |d, _| d,
    )
    .await;
    assert_eq!(
        result,
        Err(RetryError::BudgetExhausted {
            last_error: Some(2)
        })
    );
    assert_eq!(budget.remaining(), 0);
}

#[test]
fn hedge_delay_timer_is_dropped_before_backup_waits() {
    struct TrackedSleep {
        ready: bool,
        drops: Arc<AtomicUsize>,
    }
    impl Future for TrackedSleep {
        type Output = ();
        fn poll(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<()> {
            if self.ready {
                Poll::Ready(())
            } else {
                Poll::Pending
            }
        }
    }
    impl Drop for TrackedSleep {
        fn drop(&mut self) {
            self.drops.fetch_add(1, Ordering::SeqCst);
        }
    }
    struct TrackedTimer {
        ready: bool,
        drops: Arc<AtomicUsize>,
    }
    impl Timer for TrackedTimer {
        type Sleep<'a> = TrackedSleep;
        fn sleep_until(&self, _: Instant) -> Self::Sleep<'_> {
            TrackedSleep {
                ready: self.ready,
                drops: self.drops.clone(),
            }
        }
    }

    for (primary_fails, timer_ready) in [(true, false), (false, true)] {
        let timer_drops = Arc::new(AtomicUsize::new(0));
        let attempt_drops = Arc::new(AtomicUsize::new(0));
        let attempt_states = states();
        if primary_fails {
            attempt_states[0].store(2, Ordering::SeqCst);
        }
        let calls = AtomicUsize::new(0);
        let service = service_fn(|_: ()| Attempt {
            id: calls.fetch_add(1, Ordering::SeqCst),
            states: attempt_states.clone(),
            drops: attempt_drops.clone(),
        });
        let timer = TrackedTimer {
            ready: timer_ready,
            drops: timer_drops.clone(),
        };
        let budget = AttemptBudget::new(2);
        let context = RequestContext::new();
        let replay = |_: &()| Some(());
        let mut future = Box::pin(execute_hedged(
            &service,
            (),
            &context,
            &timer,
            &budget,
            Duration::ZERO,
            &replay,
        ));
        let mut cx = Context::from_waker(Waker::noop());
        assert!(future.as_mut().poll(&mut cx).is_pending());
        assert_eq!(calls.load(Ordering::SeqCst), 2);
        assert_eq!(
            timer_drops.load(Ordering::SeqCst),
            1,
            "primary_fails={primary_fails}"
        );
        assert_eq!(budget.remaining(), 0);
        drop(future);
        assert_eq!(timer_drops.load(Ordering::SeqCst), 1);
        assert_eq!(attempt_drops.load(Ordering::SeqCst), 2);
    }
}
