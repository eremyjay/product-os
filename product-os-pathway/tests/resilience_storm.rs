use product_os_pathway::{
    execute_hedged, execute_retry, service_fn, AdmissionPolicy, AttemptBudget,
    BreakerExecutionError, BreakerOutcome, BreakerRejection, BreakerState, CircuitBreaker,
    CircuitBreakerWrapper, ConcurrencyLimit, ConcurrencyWrapper, ExecutionError, HedgeError,
    RequestContext, RetryConfig, RetryError, ServiceBuilder, Timer,
};
use std::{
    future::{poll_fn, ready, Future, Ready},
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Arc,
    },
    task::{Context, Poll, Waker},
    time::{Duration, Instant},
};

struct Immediate;
impl Timer for Immediate {
    type Sleep<'a> = Ready<()>;
    fn sleep_until(&self, _: Instant) -> Self::Sleep<'_> {
        ready(())
    }
}
struct Active(Arc<AtomicUsize>);
impl Drop for Active {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

// Hold calls in flight during overload, inject failures, and drive recovery.
#[tokio::test]
async fn composed_bulkhead_retry_and_breaker_bound_a_failure_wave_and_recover() {
    let breaker = CircuitBreaker::new(2, Duration::from_secs(60), 1, 1).unwrap();
    let limit = ConcurrencyLimit::new(4, 0).unwrap();
    let calls = Arc::new(AtomicUsize::new(0));
    let active = Arc::new(AtomicUsize::new(0));
    let peak = Arc::new(AtomicUsize::new(0));
    let release = Arc::new(AtomicBool::new(false));
    let healthy = Arc::new(AtomicBool::new(false));
    let service = ServiceBuilder::new()
        .wrap(CircuitBreakerWrapper::new(
            breaker.clone(),
            |result: &Result<(), ExecutionError<()>>| match result {
                Ok(()) => BreakerOutcome::Success,
                Err(ExecutionError::Inner(())) => BreakerOutcome::Failure,
                Err(_) => BreakerOutcome::Ignore,
            },
        ))
        .wrap(ConcurrencyWrapper::new(
            limit.clone(),
            1,
            AdmissionPolicy::Reject,
        ))
        .build(service_fn({
            let (calls, active, peak, release, healthy) = (
                calls.clone(),
                active.clone(),
                peak.clone(),
                release.clone(),
                healthy.clone(),
            );
            move |_: ()| {
                calls.fetch_add(1, Ordering::SeqCst);
                let current = active.fetch_add(1, Ordering::SeqCst) + 1;
                peak.fetch_max(current, Ordering::SeqCst);
                let guard = Active(active.clone());
                let (release, healthy) = (release.clone(), healthy.clone());
                async move {
                    let _guard = guard;
                    poll_fn(|_| {
                        if release.load(Ordering::SeqCst) {
                            Poll::Ready(if healthy.load(Ordering::SeqCst) {
                                Ok(())
                            } else {
                                Err(())
                            })
                        } else {
                            Poll::Pending
                        }
                    })
                    .await
                }
            }
        }));
    let context = RequestContext::new();
    let budget = AttemptBudget::new(128);
    let config = RetryConfig::new(4, Duration::ZERO, Duration::ZERO).unwrap();
    let replay = |_: &()| Some(());
    let classify = |e: &BreakerExecutionError<ExecutionError<()>>| {
        matches!(e, BreakerExecutionError::Inner(ExecutionError::Inner(())))
    };
    let jitter = |d, _| d;
    let make = || {
        execute_retry(
            &service,
            (),
            &context,
            &Immediate,
            &budget,
            config,
            &replay,
            classify,
            jitter,
        )
    };
    let mut pending: Vec<_> = (0..4).map(|_| Box::pin(make())).collect();
    let mut cx = Context::from_waker(Waker::noop());
    for future in &mut pending {
        assert!(future.as_mut().poll(&mut cx).is_pending());
    }
    assert_eq!(active.load(Ordering::SeqCst), 4);
    for _ in 0..60 {
        assert!(matches!(
            make().await,
            Err(RetryError::Execution(ExecutionError::Inner(
                BreakerExecutionError::Inner(ExecutionError::Overloaded)
            )))
        ));
    }
    assert_eq!(breaker.state(), BreakerState::Closed);
    assert_eq!(calls.load(Ordering::SeqCst), 4);
    drop(pending.pop());
    assert_eq!(active.load(Ordering::SeqCst), 3);
    assert_eq!(limit.available(), 1);
    release.store(true, Ordering::SeqCst);
    for future in pending {
        assert!(matches!(
            future.await,
            Err(RetryError::Execution(ExecutionError::Inner(
                BreakerExecutionError::Rejected(BreakerRejection::Open { .. })
            )))
        ));
    }
    assert_eq!(breaker.state(), BreakerState::Open);
    assert_eq!(calls.load(Ordering::SeqCst), 5);
    assert_eq!(active.load(Ordering::SeqCst), 0);
    assert_eq!(limit.available(), 4);
    assert_eq!(limit.queued(), 0);
    assert_eq!(peak.load(Ordering::SeqCst), 4);
    assert_eq!(budget.remaining(), 60);
    // Advance half-open admission without a wall-clock sleep, then recover
    // through the actual composed service and its result classifier.
    drop(
        breaker
            .try_acquire_at(Instant::now() + Duration::from_secs(61))
            .unwrap(),
    );
    healthy.store(true, Ordering::SeqCst);
    assert_eq!(make().await, Ok(()));
    assert_eq!(breaker.state(), BreakerState::Closed);
    assert_eq!(calls.load(Ordering::SeqCst), 6);
    assert_eq!(budget.remaining(), 59);
    assert_eq!(limit.available(), 4);
    assert_eq!(active.load(Ordering::SeqCst), 0);
}

#[test]
fn multithreaded_failure_storm_is_bounded_and_recovers() {
    use std::{sync::Barrier, thread};
    const WORKERS: usize = 16;
    const REQUESTS_PER_WORKER: usize = 1_000;
    const BUDGET: usize = 20_000;
    let breaker = CircuitBreaker::new(8, Duration::from_secs(60), 1, 1).unwrap();
    let limit = ConcurrencyLimit::new(4, 0).unwrap();
    let active = Arc::new(AtomicUsize::new(0));
    let peak = Arc::new(AtomicUsize::new(0));
    let calls = Arc::new(AtomicUsize::new(0));
    let first_started = Arc::new(AtomicUsize::new(0));
    let healthy = Arc::new(AtomicBool::new(false));
    let service = Arc::new(
        ServiceBuilder::new()
            .wrap(CircuitBreakerWrapper::new(
                breaker.clone(),
                |result: &Result<(), ExecutionError<()>>| match result {
                    Ok(()) => BreakerOutcome::Success,
                    Err(ExecutionError::Inner(())) => BreakerOutcome::Failure,
                    Err(_) => BreakerOutcome::Ignore,
                },
            ))
            .wrap(ConcurrencyWrapper::new(
                limit.clone(),
                1,
                AdmissionPolicy::Reject,
            ))
            .build(service_fn({
                let (active, peak, calls, first_started, healthy) = (
                    active.clone(),
                    peak.clone(),
                    calls.clone(),
                    first_started.clone(),
                    healthy.clone(),
                );
                move |_: ()| {
                    let order = calls.fetch_add(1, Ordering::SeqCst);
                    let count = active.fetch_add(1, Ordering::SeqCst) + 1;
                    peak.fetch_max(count, Ordering::SeqCst);
                    let guard = Active(active.clone());
                    let (first_started, healthy) = (first_started.clone(), healthy.clone());
                    async move {
                        let _guard = guard;
                        if order < 4 {
                            first_started.fetch_add(1, Ordering::SeqCst);
                            let deadline = Instant::now() + Duration::from_secs(5);
                            while first_started.load(Ordering::SeqCst) < 4
                                && Instant::now() < deadline
                            {
                                thread::yield_now();
                            }
                        }
                        thread::yield_now();
                        if healthy.load(Ordering::SeqCst) {
                            Ok(())
                        } else {
                            Err(())
                        }
                    }
                }
            })),
    );
    let budget = AttemptBudget::new(BUDGET);
    let gate = Arc::new(Barrier::new(WORKERS));
    let mut workers = Vec::new();
    for _ in 0..WORKERS {
        let (service, budget, gate) = (service.clone(), budget.clone(), gate.clone());
        workers.push(thread::spawn(move || {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .build()
                .unwrap();
            let context = RequestContext::new();
            let config = RetryConfig::new(4, Duration::ZERO, Duration::ZERO).unwrap();
            let mut errors = [0usize; 4];
            gate.wait();
            for _ in 0..REQUESTS_PER_WORKER {
                let result = runtime.block_on(execute_retry(
                    service.as_ref(),
                    (),
                    &context,
                    &Immediate,
                    &budget,
                    config,
                    &|_: &()| Some(()),
                    |error| {
                        matches!(
                            error,
                            BreakerExecutionError::Inner(ExecutionError::Inner(()))
                        )
                    },
                    |delay, _| delay,
                ));
                match result {
                    Err(RetryError::Execution(ExecutionError::Inner(
                        BreakerExecutionError::Rejected(BreakerRejection::Open { .. }),
                    ))) => errors[0] += 1,
                    Err(RetryError::Execution(ExecutionError::Inner(
                        BreakerExecutionError::Inner(ExecutionError::Overloaded),
                    ))) => errors[1] += 1,
                    Err(RetryError::Execution(ExecutionError::Inner(
                        BreakerExecutionError::Inner(ExecutionError::Inner(())),
                    ))) => errors[2] += 1,
                    Err(RetryError::BudgetExhausted { .. }) => errors[3] += 1,
                    other => panic!("unexpected storm outcome: {other:?}"),
                }
            }
            errors
        }));
    }
    let mut totals = [0usize; 4];
    for worker in workers {
        for (total, count) in totals.iter_mut().zip(worker.join().unwrap()) {
            *total += count;
        }
    }
    assert_eq!(totals.iter().sum::<usize>(), WORKERS * REQUESTS_PER_WORKER);
    assert!(totals[0] > 0);
    assert_eq!(totals[3], 0);
    assert_eq!(first_started.load(Ordering::SeqCst), 4);
    assert_eq!(peak.load(Ordering::SeqCst), 4);
    assert_eq!(active.load(Ordering::SeqCst), 0);
    assert_eq!(limit.available(), 4);
    assert_eq!(limit.queued(), 0);
    assert_eq!(breaker.state(), BreakerState::Open);
    let reservations = BUDGET - budget.remaining();
    assert!(reservations >= WORKERS * REQUESTS_PER_WORKER);
    assert!(reservations <= BUDGET);
    assert!(calls.load(Ordering::SeqCst) <= reservations);

    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let context = RequestContext::new();
    let small_budget = AttemptBudget::new(32);
    let config = RetryConfig::new(4, Duration::ZERO, Duration::ZERO).unwrap();
    let before = calls.load(Ordering::SeqCst);
    for i in 0..100 {
        let result = runtime.block_on(execute_retry(
            service.as_ref(),
            (),
            &context,
            &Immediate,
            &small_budget,
            config,
            &|_: &()| Some(()),
            |error| {
                matches!(
                    error,
                    BreakerExecutionError::Inner(ExecutionError::Inner(()))
                )
            },
            |delay, _| delay,
        ));
        if i < 32 {
            assert!(matches!(
                result,
                Err(RetryError::Execution(ExecutionError::Inner(
                    BreakerExecutionError::Rejected(BreakerRejection::Open { .. })
                )))
            ));
        } else {
            assert!(matches!(result, Err(RetryError::BudgetExhausted { .. })));
        }
    }
    assert_eq!(small_budget.remaining(), 0);
    assert_eq!(calls.load(Ordering::SeqCst), before);
    drop(
        breaker
            .try_acquire_at(Instant::now() + Duration::from_secs(61))
            .unwrap(),
    );
    healthy.store(true, Ordering::SeqCst);
    let recovery_budget = AttemptBudget::new(1);
    let recovered = runtime.block_on(execute_retry(
        service.as_ref(),
        (),
        &context,
        &Immediate,
        &recovery_budget,
        config,
        &|_: &()| Some(()),
        |_| false,
        |delay, _| delay,
    ));
    assert_eq!(recovered, Ok(()));
    assert_eq!(breaker.state(), BreakerState::Closed);
    assert_eq!(limit.available(), 4);
    assert_eq!(active.load(Ordering::SeqCst), 0);
    assert_eq!(recovery_budget.remaining(), 0);
}

// Exercise both hedged attempts through the same admission and breaker stack.
#[test]
fn hedged_failure_wave_bounds_attempts_releases_capacity_and_recovers() {
    let breaker = CircuitBreaker::new(2, Duration::from_secs(60), 1, 1).unwrap();
    let limit = ConcurrencyLimit::new(4, 0).unwrap();
    let active = Arc::new(AtomicUsize::new(0));
    let peak = Arc::new(AtomicUsize::new(0));
    let calls = Arc::new(AtomicUsize::new(0));
    let release = Arc::new(AtomicBool::new(false));
    let healthy = Arc::new(AtomicBool::new(false));
    let service = ServiceBuilder::new()
        .wrap(CircuitBreakerWrapper::new(
            breaker.clone(),
            |result: &Result<(), ExecutionError<()>>| match result {
                Ok(()) => BreakerOutcome::Success,
                Err(ExecutionError::Inner(())) => BreakerOutcome::Failure,
                Err(_) => BreakerOutcome::Ignore,
            },
        ))
        .wrap(ConcurrencyWrapper::new(
            limit.clone(),
            1,
            AdmissionPolicy::Reject,
        ))
        .build(service_fn({
            let (active, peak, calls, release, healthy) = (
                active.clone(),
                peak.clone(),
                calls.clone(),
                release.clone(),
                healthy.clone(),
            );
            move |_: ()| {
                calls.fetch_add(1, Ordering::SeqCst);
                let count = active.fetch_add(1, Ordering::SeqCst) + 1;
                peak.fetch_max(count, Ordering::SeqCst);
                let guard = Active(active.clone());
                let (release, healthy) = (release.clone(), healthy.clone());
                async move {
                    let _guard = guard;
                    poll_fn(|_| {
                        if release.load(Ordering::SeqCst) {
                            Poll::Ready(if healthy.load(Ordering::SeqCst) {
                                Ok(())
                            } else {
                                Err(())
                            })
                        } else {
                            Poll::Pending
                        }
                    })
                    .await
                }
            }
        }));
    let budget = AttemptBudget::new(80);
    let context = RequestContext::new();
    let replay = |_: &()| Some(());
    let make = || {
        execute_hedged(
            &service,
            (),
            &context,
            &Immediate,
            &budget,
            Duration::ZERO,
            &replay,
        )
    };
    let mut cx = Context::from_waker(Waker::noop());
    let mut held: Vec<_> = (0..2).map(|_| Box::pin(make())).collect();
    for future in &mut held {
        assert!(future.as_mut().poll(&mut cx).is_pending());
    }
    assert_eq!(active.load(Ordering::SeqCst), 4);
    for _ in 0..32 {
        let mut rejected = Box::pin(make());
        assert!(matches!(
            rejected.as_mut().poll(&mut cx),
            Poll::Ready(Err(HedgeError::Both {
                primary: BreakerExecutionError::Inner(ExecutionError::Overloaded),
                hedge: BreakerExecutionError::Inner(ExecutionError::Overloaded),
            }))
        ));
    }
    assert_eq!(budget.remaining(), 12);
    assert_eq!(calls.load(Ordering::SeqCst), 4);
    assert_eq!(breaker.state(), BreakerState::Closed);
    let retry_config = RetryConfig::new(2, Duration::ZERO, Duration::ZERO).unwrap();
    for _ in 0..4 {
        let mut retry = Box::pin(execute_retry(
            &service,
            (),
            &context,
            &Immediate,
            &budget,
            retry_config,
            &replay,
            |_| false,
            |delay, _| delay,
        ));
        assert!(matches!(
            retry.as_mut().poll(&mut cx),
            Poll::Ready(Err(RetryError::Execution(ExecutionError::Inner(
                BreakerExecutionError::Inner(ExecutionError::Overloaded)
            ))))
        ));
    }
    assert_eq!(budget.remaining(), 8);
    drop(held.pop());
    assert_eq!(active.load(Ordering::SeqCst), 2);
    assert_eq!(limit.available(), 2);
    release.store(true, Ordering::SeqCst);
    assert!(matches!(
        held[0].as_mut().poll(&mut cx),
        Poll::Ready(Err(HedgeError::Both {
            primary: BreakerExecutionError::Inner(ExecutionError::Inner(())),
            hedge: BreakerExecutionError::Inner(ExecutionError::Inner(())),
        }))
    ));
    drop(held);
    assert_eq!(breaker.state(), BreakerState::Open);
    assert_eq!(active.load(Ordering::SeqCst), 0);
    assert_eq!(limit.available(), 4);
    assert_eq!(limit.queued(), 0);
    assert_eq!(peak.load(Ordering::SeqCst), 4);
    let mut rejected = Box::pin(make());
    assert!(matches!(
        rejected.as_mut().poll(&mut cx),
        Poll::Ready(Err(HedgeError::Both {
            primary: BreakerExecutionError::Rejected(BreakerRejection::Open { .. }),
            hedge: BreakerExecutionError::Rejected(BreakerRejection::Open { .. }),
        }))
    ));
    assert_eq!(calls.load(Ordering::SeqCst), 4);
    assert_eq!(budget.remaining(), 6);
    drop(
        breaker
            .try_acquire_at(Instant::now() + Duration::from_secs(61))
            .unwrap(),
    );
    healthy.store(true, Ordering::SeqCst);
    let mut recovery = Box::pin(make());
    assert_eq!(recovery.as_mut().poll(&mut cx), Poll::Ready(Ok(())));
    assert_eq!(breaker.state(), BreakerState::Closed);
    assert_eq!(calls.load(Ordering::SeqCst), 5);
    assert_eq!(budget.remaining(), 5);
    assert_eq!(active.load(Ordering::SeqCst), 0);
    assert_eq!(limit.available(), 4);
}

// Real timer wake-ups and concurrent retry/hedge orchestration share one budget.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn concurrent_timed_retry_and_hedge_storm_is_bounded_and_recovers() {
    use product_os_pathway::{CancellationToken, SendHedgeWrapper, SendRetryWrapper, Service};
    use tokio::sync::Barrier;

    #[derive(Clone, Copy)]
    struct TokioTimer;
    impl Timer for TokioTimer {
        type Sleep<'a> = tokio::time::Sleep;
        fn sleep_until(&self, at: Instant) -> Self::Sleep<'_> {
            tokio::time::sleep_until(tokio::time::Instant::from_std(at))
        }
    }
    type InnerError = BreakerExecutionError<ExecutionError<()>>;
    fn downstream_failure(error: &InnerError) -> bool {
        matches!(
            error,
            BreakerExecutionError::Inner(ExecutionError::Inner(()))
        )
    }
    fn retryable(error: &HedgeError<InnerError>) -> bool {
        match error {
            HedgeError::Both { primary, hedge } => {
                downstream_failure(primary) || downstream_failure(hedge)
            }
            HedgeError::Execution(ExecutionError::Inner(error)) => downstream_failure(error),
            _ => false,
        }
    }

    tokio::time::timeout(Duration::from_secs(15), async {
        const WORKERS: usize = 24;
        const REQUESTS: usize = 150;
        const BUDGET: usize = 4_000;
        let breaker = CircuitBreaker::new(8, Duration::from_secs(60), 1, 1).unwrap();
        let limit = ConcurrencyLimit::new(4, 0).unwrap();
        let active = Arc::new(AtomicUsize::new(0));
        let peak = Arc::new(AtomicUsize::new(0));
        let calls = Arc::new(AtomicUsize::new(0));
        let attempts = Arc::new(
            (0..=WORKERS * REQUESTS)
                .map(|_| AtomicUsize::new(0))
                .collect::<Vec<_>>(),
        );
        let healthy = Arc::new(AtomicBool::new(false));
        let initial = Arc::new(Barrier::new(4));
        let initial_ready = Arc::new(AtomicBool::new(false));
        let base = ServiceBuilder::new()
            .wrap(CircuitBreakerWrapper::new(
                breaker.clone(),
                |result: &Result<(), ExecutionError<()>>| match result {
                    Ok(()) => BreakerOutcome::Success,
                    Err(ExecutionError::Inner(())) => BreakerOutcome::Failure,
                    Err(_) => BreakerOutcome::Ignore,
                },
            ))
            .wrap(ConcurrencyWrapper::new(
                limit.clone(),
                1,
                AdmissionPolicy::Reject,
            ))
            .build(service_fn({
                let (active, peak, calls, attempts, healthy, initial, initial_ready) = (
                    active.clone(),
                    peak.clone(),
                    calls.clone(),
                    attempts.clone(),
                    healthy.clone(),
                    initial.clone(),
                    initial_ready.clone(),
                );
                move |request_id: usize| {
                    let order = calls.fetch_add(1, Ordering::SeqCst);
                    attempts[request_id].fetch_add(1, Ordering::SeqCst);
                    let count = active.fetch_add(1, Ordering::SeqCst) + 1;
                    peak.fetch_max(count, Ordering::SeqCst);
                    let guard = Active(active.clone());
                    let (healthy, initial, initial_ready) =
                        (healthy.clone(), initial.clone(), initial_ready.clone());
                    async move {
                        let _guard = guard;
                        if order < 4 {
                            initial.wait().await;
                            initial_ready.store(true, Ordering::SeqCst);
                        }
                        tokio::time::sleep(Duration::from_millis(if order < 4 { 10 } else { 2 }))
                            .await;
                        if healthy.load(Ordering::SeqCst) {
                            Ok(())
                        } else {
                            Err(())
                        }
                    }
                }
            }));
        let build = |budget: AttemptBudget| {
            ServiceBuilder::new()
                .wrap(SendRetryWrapper::new(
                    TokioTimer,
                    |request: &usize| Some(*request),
                    budget.clone(),
                    RetryConfig::new(3, Duration::from_millis(1), Duration::from_millis(2))
                        .unwrap(),
                    retryable,
                    |delay, _| delay,
                ))
                .wrap(SendHedgeWrapper::new(
                    TokioTimer,
                    |request: &usize| Some(*request),
                    budget,
                    Duration::from_millis(1),
                ))
                .build(base.clone())
        };
        let budget = AttemptBudget::new(BUDGET);
        let service = Arc::new(build(budget.clone()));
        let gate = Arc::new(Barrier::new(WORKERS));
        let mut workers = Vec::new();
        for worker in 0..WORKERS {
            let (service, gate, initial_ready) =
                (service.clone(), gate.clone(), initial_ready.clone());
            workers.push(tokio::spawn(async move {
                let context = RequestContext::new();
                let mut exhausted = 0;
                let mut cancelled = 0;
                gate.wait().await;
                for request in 0..REQUESTS {
                    let request_id = worker * REQUESTS + request;
                    let result = if request % 17 == 0 {
                        let token = CancellationToken::new();
                        let scoped = RequestContext::new().with_cancellation(token.clone());
                        let ready = initial_ready.clone();
                        let (result, ()) =
                            tokio::join!(service.execute(request_id, &scoped), async move {
                                while !ready.load(Ordering::SeqCst) {
                                    tokio::task::yield_now().await;
                                }
                                tokio::time::sleep(Duration::from_millis(2)).await;
                                token.cancel();
                            });
                        result
                    } else {
                        service.execute(request_id, &context).await
                    };
                    assert!(result.is_err(), "unhealthy service cannot succeed");
                    if matches!(
                        result,
                        Err(RetryError::Execution(ExecutionError::Cancelled))
                    ) {
                        cancelled += 1;
                    }
                    if matches!(
                        result,
                        Err(RetryError::BudgetExhausted { .. })
                            | Err(RetryError::Execution(ExecutionError::Inner(
                                HedgeError::BudgetExhausted
                            )))
                    ) {
                        exhausted += 1;
                    }
                    tokio::time::sleep(Duration::from_millis(1)).await;
                }
                (exhausted, cancelled)
            }));
        }
        let mut exhausted = 0;
        let mut cancelled = 0;
        for worker in workers {
            let (worker_exhausted, worker_cancelled) = worker.await.unwrap();
            exhausted += worker_exhausted;
            cancelled += worker_cancelled;
        }
        assert!(exhausted > 0);
        assert!(cancelled > 0);
        assert_eq!(budget.remaining(), 0);
        assert_eq!(peak.load(Ordering::SeqCst), 4);
        assert_eq!(active.load(Ordering::SeqCst), 0);
        assert_eq!(limit.available(), 4);
        assert_eq!(limit.queued(), 0);
        assert_eq!(breaker.state(), BreakerState::Open);
        assert!(calls.load(Ordering::SeqCst) <= BUDGET);
        assert!(attempts
            .iter()
            .all(|count| count.load(Ordering::SeqCst) <= 6));
        assert_eq!(
            attempts
                .iter()
                .map(|count| count.load(Ordering::SeqCst))
                .sum::<usize>(),
            calls.load(Ordering::SeqCst)
        );

        drop(
            breaker
                .try_acquire_at(Instant::now() + Duration::from_secs(61))
                .unwrap(),
        );
        healthy.store(true, Ordering::SeqCst);
        let recovery_budget = AttemptBudget::new(3);
        let recovery = build(recovery_budget.clone());
        assert_eq!(
            recovery
                .execute(WORKERS * REQUESTS, &RequestContext::new())
                .await,
            Ok(())
        );
        assert_eq!(breaker.state(), BreakerState::Closed);
        assert_eq!(active.load(Ordering::SeqCst), 0);
        assert_eq!(limit.available(), 4);
        assert!(recovery_budget.remaining() <= 1);
    })
    .await
    .expect("timed resilience storm timed out");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn timed_breaker_recovery_limits_probes_and_releases_cancelled_capacity() {
    use product_os_pathway::Service;
    tokio::time::timeout(Duration::from_secs(5), async {
        let breaker = CircuitBreaker::new(1, Duration::from_millis(80), 1, 1).unwrap();
        let limit = ConcurrencyLimit::new(1, 0).unwrap();
        let healthy = Arc::new(AtomicBool::new(false));
        let started = Arc::new(tokio::sync::Notify::new());
        let release = Arc::new(tokio::sync::Notify::new());
        let calls = Arc::new(AtomicUsize::new(0));
        let service = Arc::new(
            ServiceBuilder::new()
                .wrap(CircuitBreakerWrapper::new(
                    breaker.clone(),
                    |result: &Result<(), ExecutionError<()>>| match result {
                        Ok(()) => BreakerOutcome::Success,
                        Err(ExecutionError::Inner(())) => BreakerOutcome::Failure,
                        Err(_) => BreakerOutcome::Ignore,
                    },
                ))
                .wrap(ConcurrencyWrapper::new(
                    limit.clone(),
                    1,
                    AdmissionPolicy::Reject,
                ))
                .build(service_fn({
                    let (healthy, started, release, calls) = (
                        healthy.clone(),
                        started.clone(),
                        release.clone(),
                        calls.clone(),
                    );
                    move |_: ()| {
                        calls.fetch_add(1, Ordering::SeqCst);
                        let (healthy, started, release) =
                            (healthy.clone(), started.clone(), release.clone());
                        async move {
                            if !healthy.load(Ordering::SeqCst) {
                                return Err(());
                            }
                            started.notify_one();
                            release.notified().await;
                            Ok(())
                        }
                    }
                })),
        );
        assert_eq!(
            service.execute((), &RequestContext::new()).await,
            Err(BreakerExecutionError::Inner(ExecutionError::Inner(())))
        );
        assert_eq!(breaker.state(), BreakerState::Open);
        healthy.store(true, Ordering::SeqCst);
        tokio::time::sleep(Duration::from_millis(100)).await;
        let first = tokio::spawn({
            let service = service.clone();
            async move { service.execute((), &RequestContext::new()).await }
        });
        started.notified().await;
        assert_eq!(breaker.state(), BreakerState::HalfOpen);
        assert_eq!(limit.available(), 0);
        assert_eq!(
            service.execute((), &RequestContext::new()).await,
            Err(BreakerExecutionError::Rejected(
                BreakerRejection::ProbeLimit
            ))
        );
        first.abort();
        assert!(first.await.unwrap_err().is_cancelled());
        assert_eq!(limit.available(), 1);
        assert_eq!(breaker.state(), BreakerState::HalfOpen);
        let second = tokio::spawn({
            let service = service.clone();
            async move { service.execute((), &RequestContext::new()).await }
        });
        started.notified().await;
        release.notify_one();
        assert_eq!(second.await.unwrap(), Ok(()));
        assert_eq!(breaker.state(), BreakerState::Closed);
        assert_eq!(limit.available(), 1);
        assert_eq!(calls.load(Ordering::SeqCst), 3);
    })
    .await
    .expect("timed breaker recovery test timed out");
}
