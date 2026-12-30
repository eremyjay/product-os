use product_os_pathway::{
    execute_retry, service_fn, AttemptBudget, CancellationToken, ExecutionError, NeverReplay,
    RequestContext, RetryConfig, RetryError, Timer,
};
use std::{
    future::{pending, ready, Ready},
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc, Barrier, Mutex,
    },
    thread,
    time::{Duration, Instant},
};

#[derive(Default)]
struct ImmediateTimer(Mutex<Vec<Instant>>);
impl Timer for ImmediateTimer {
    type Sleep<'a> = Ready<()>;
    fn sleep_until(&self, deadline: Instant) -> Self::Sleep<'_> {
        self.0.lock().unwrap().push(deadline);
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
struct TokioTimer;
impl Timer for TokioTimer {
    type Sleep<'a> = tokio::time::Sleep;
    fn sleep_until(&self, deadline: Instant) -> Self::Sleep<'_> {
        tokio::time::sleep_until(tokio::time::Instant::from_std(deadline))
    }
}

#[tokio::test]
async fn replay_is_explicit_and_default_safe_policy_stops_after_one_attempt() {
    let calls = AtomicUsize::new(0);
    let service = service_fn(|_: String| {
        calls.fetch_add(1, Ordering::SeqCst);
        ready(Err::<(), _>("failed"))
    });
    let budget = AttemptBudget::new(10);
    let result = execute_retry(
        &service,
        "non-idempotent".to_owned(),
        &RequestContext::new(),
        &ImmediateTimer::default(),
        &budget,
        RetryConfig::new(5, Duration::ZERO, Duration::ZERO).unwrap(),
        &NeverReplay,
        |_| true,
        |d, _| d,
    )
    .await;
    assert_eq!(
        result,
        Err(RetryError::Execution(ExecutionError::Inner("failed")))
    );
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert_eq!(budget.remaining(), 9);
}

#[tokio::test]
async fn replayable_requests_retry_with_bounded_backoff_and_preserve_response() {
    let calls = AtomicUsize::new(0);
    let service = service_fn(|request: u32| {
        let n = calls.fetch_add(1, Ordering::SeqCst);
        ready(if n < 3 { Err("retry") } else { Ok(request) })
    });
    let timer = ImmediateTimer::default();
    let jitter_inputs = Mutex::new(Vec::new());
    let budget = AttemptBudget::new(10);
    let result = execute_retry(
        &service,
        42,
        &RequestContext::new(),
        &timer,
        &budget,
        RetryConfig::new(5, Duration::from_millis(1), Duration::from_millis(3)).unwrap(),
        &|request: &u32| Some(*request),
        |_| true,
        |d, attempt| {
            jitter_inputs.lock().unwrap().push((d, attempt));
            d
        },
    )
    .await;
    assert_eq!(result, Ok(42));
    assert_eq!(calls.load(Ordering::SeqCst), 4);
    assert_eq!(budget.remaining(), 6);
    assert_eq!(
        *jitter_inputs.lock().unwrap(),
        vec![
            (Duration::from_millis(1), 1),
            (Duration::from_millis(2), 2),
            (Duration::from_millis(3), 3)
        ]
    );
    assert_eq!(timer.0.lock().unwrap().len(), 3);
}

#[tokio::test]
async fn exhausted_shared_budget_preserves_last_error_and_bounds_attempts() {
    let service = service_fn(|n: u8| ready(Err::<(), _>(n)));
    let budget = AttemptBudget::new(2);
    let result = execute_retry(
        &service,
        7,
        &RequestContext::new(),
        &ImmediateTimer::default(),
        &budget,
        RetryConfig::new(10, Duration::ZERO, Duration::ZERO).unwrap(),
        &|n: &u8| Some(*n),
        |_| true,
        |d, _| d,
    )
    .await;
    assert_eq!(
        result,
        Err(RetryError::BudgetExhausted {
            last_error: Some(7)
        })
    );
    assert_eq!(budget.remaining(), 0);
}

#[tokio::test]
async fn cancellation_during_backoff_stops_before_another_attempt() {
    let calls = Arc::new(AtomicUsize::new(0));
    let service_calls = calls.clone();
    let service = service_fn(move |n: u8| {
        service_calls.fetch_add(1, Ordering::SeqCst);
        ready(Err::<(), _>(n))
    });
    let token = CancellationToken::new();
    let context = RequestContext::new().with_cancellation(token.clone());
    let budget = AttemptBudget::new(5);
    let config = RetryConfig::new(5, Duration::from_secs(1), Duration::from_secs(1)).unwrap();
    let future = execute_retry(
        &service,
        7,
        &context,
        &PendingTimer,
        &budget,
        config,
        &|n: &u8| Some(*n),
        |_| true,
        |d, _| d,
    );
    tokio::pin!(future);
    tokio::select! { biased; result = &mut future => panic!("unexpected {result:?}"), _ = tokio::task::yield_now() => {} }
    token.cancel();
    assert_eq!(
        future.await,
        Err(RetryError::Execution(ExecutionError::Cancelled))
    );
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert_eq!(budget.remaining(), 4);
}

#[tokio::test]
async fn deadline_during_backoff_prevents_another_attempt() {
    let calls = AtomicUsize::new(0);
    let service = service_fn(|n: u8| {
        calls.fetch_add(1, Ordering::SeqCst);
        ready(Err::<(), _>(n))
    });
    let context = RequestContext::new().child(Some(Instant::now() + Duration::from_millis(30)));
    let budget = AttemptBudget::new(5);
    let result = execute_retry(
        &service,
        7,
        &context,
        &TokioTimer,
        &budget,
        RetryConfig::new(5, Duration::from_secs(1), Duration::from_secs(1)).unwrap(),
        &|n: &u8| Some(*n),
        |_| true,
        |d, _| d,
    )
    .await;
    assert_eq!(
        result,
        Err(RetryError::Execution(ExecutionError::DeadlineExceeded))
    );
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert_eq!(budget.remaining(), 4);
}

#[tokio::test]
async fn classifier_can_stop_retries_even_when_request_is_replayable() {
    let service = service_fn(|n: u8| ready(Err::<(), _>(n)));
    let budget = AttemptBudget::new(3);
    let result = execute_retry(
        &service,
        7,
        &RequestContext::new(),
        &ImmediateTimer::default(),
        &budget,
        RetryConfig::new(3, Duration::ZERO, Duration::ZERO).unwrap(),
        &|n: &u8| Some(*n),
        |_| false,
        |d, _| d,
    )
    .await;
    assert_eq!(result, Err(RetryError::Execution(ExecutionError::Inner(7))));
    assert_eq!(budget.remaining(), 2);
}

#[test]
fn concurrent_reservations_never_exceed_the_shared_budget() {
    let budget = AttemptBudget::new(7);
    let barrier = Arc::new(Barrier::new(33));
    let threads: Vec<_> = (0..32)
        .map(|_| {
            let budget = budget.clone();
            let barrier = barrier.clone();
            thread::spawn(move || {
                barrier.wait();
                budget.try_reserve()
            })
        })
        .collect();
    barrier.wait();
    assert_eq!(
        threads
            .into_iter()
            .map(|t| t.join().unwrap())
            .filter(|ok| *ok)
            .count(),
        7
    );
    assert_eq!(budget.remaining(), 0);
}
