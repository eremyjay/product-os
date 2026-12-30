use product_os_pathway::{
    service_fn, AdmissionPolicy, BreakerExecutionError, BreakerOutcome, BreakerRejection,
    BreakerState, CircuitBreaker, CircuitBreakerWrapper, ConcurrencyLimit, ConcurrencyWrapper,
    RequestContext, Service, ServiceBuilder, ServiceWrapper,
};
use std::{
    future::{pending, ready, Future},
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
    task::{Context, Waker},
    time::Duration,
};

#[tokio::test]
async fn wrapper_opens_and_recovers_while_sharing_state_across_clones() {
    let breaker = CircuitBreaker::new(2, Duration::ZERO, 1, 1).unwrap();
    let calls = Arc::new(AtomicUsize::new(0));
    let service = CircuitBreakerWrapper::new(breaker.clone(), |result: &Result<u32, ()>| {
        if result.is_ok() {
            BreakerOutcome::Success
        } else {
            BreakerOutcome::Failure
        }
    })
    .wrap(service_fn({
        let calls = calls.clone();
        move |_: ()| {
            ready(if calls.fetch_add(1, Ordering::SeqCst) < 2 {
                Err(())
            } else {
                Ok(42)
            })
        }
    }));
    let context = RequestContext::new();
    assert_eq!(
        service.execute((), &context).await,
        Err(BreakerExecutionError::Inner(()))
    );
    assert_eq!(
        service.clone().execute((), &context).await,
        Err(BreakerExecutionError::Inner(()))
    );
    assert_eq!(breaker.state(), BreakerState::Open);
    assert_eq!(service.execute((), &context).await, Ok(42));
    assert_eq!(breaker.state(), BreakerState::Closed);
}

#[tokio::test]
async fn failure_storm_is_short_circuited_and_retries_stop_on_open() {
    use product_os_pathway::{execute_retry, AttemptBudget, RetryConfig, RetryError, Timer};
    use std::time::Instant;
    struct Immediate;
    impl Timer for Immediate {
        type Sleep<'a> = std::future::Ready<()>;
        fn sleep_until(&self, _: Instant) -> Self::Sleep<'_> {
            ready(())
        }
    }
    let breaker = CircuitBreaker::new(2, Duration::from_secs(60), 1, 1).unwrap();
    let calls = AtomicUsize::new(0);
    let service = CircuitBreakerWrapper::new(breaker.clone(), |_: &Result<(), ()>| {
        BreakerOutcome::Failure
    })
    .wrap(service_fn(|_: ()| {
        calls.fetch_add(1, Ordering::SeqCst);
        ready(Err::<(), ()>(()))
    }));
    let context = RequestContext::new();
    let budget = AttemptBudget::new(10);
    let result = execute_retry(
        &service,
        (),
        &context,
        &Immediate,
        &budget,
        RetryConfig::new(10, Duration::ZERO, Duration::ZERO).unwrap(),
        &|_: &()| Some(()),
        |error| matches!(error, BreakerExecutionError::Inner(())),
        |delay, _| delay,
    )
    .await;
    assert!(matches!(
        result,
        Err(RetryError::Execution(
            product_os_pathway::ExecutionError::Inner(BreakerExecutionError::Rejected(
                BreakerRejection::Open { .. }
            ))
        ))
    ));
    assert_eq!(calls.load(Ordering::SeqCst), 2);
    assert_eq!(budget.remaining(), 7);
    for _ in 0..1000 {
        assert!(matches!(
            service.execute((), &context).await,
            Err(BreakerExecutionError::Rejected(
                BreakerRejection::Open { .. }
            ))
        ));
    }
    assert_eq!(calls.load(Ordering::SeqCst), 2);
}

#[test]
fn cancelled_probe_releases_slot_and_drops_inner_first() {
    struct Guard {
        breaker: CircuitBreaker,
        observed: Arc<AtomicUsize>,
    }
    impl Drop for Guard {
        fn drop(&mut self) {
            if matches!(
                self.breaker.try_acquire(),
                Err(BreakerRejection::ProbeLimit)
            ) {
                self.observed.fetch_add(1, Ordering::SeqCst);
            }
        }
    }
    let breaker = CircuitBreaker::new(1, Duration::ZERO, 1, 1).unwrap();
    breaker.try_acquire().unwrap().failure();
    let observed = Arc::new(AtomicUsize::new(0));
    let service = CircuitBreakerWrapper::new(breaker.clone(), |_: &Result<(), ()>| {
        BreakerOutcome::Success
    })
    .wrap(service_fn({
        let breaker = breaker.clone();
        let observed = observed.clone();
        move |_: ()| {
            let guard = Guard {
                breaker: breaker.clone(),
                observed: observed.clone(),
            };
            async move {
                let _guard = guard;
                pending::<Result<(), ()>>().await
            }
        }
    }));
    let context = RequestContext::new();
    let mut future = Box::pin(service.execute((), &context));
    assert!(future
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
        .is_pending());
    assert!(matches!(
        breaker.try_acquire(),
        Err(BreakerRejection::ProbeLimit)
    ));
    drop(future);
    assert_eq!(observed.load(Ordering::SeqCst), 1);
    breaker.try_acquire().unwrap().success();
    assert_eq!(breaker.state(), BreakerState::Closed);
}

#[tokio::test]
async fn breaker_outside_bulkhead_does_not_count_overload_as_failure() {
    let breaker = CircuitBreaker::new(1, Duration::from_secs(60), 1, 1).unwrap();
    let limit = ConcurrencyLimit::new(1, 0).unwrap();
    let held = limit.try_acquire(1).unwrap();
    let service = ServiceBuilder::new()
        .wrap(CircuitBreakerWrapper::new(
            breaker.clone(),
            |result: &Result<(), product_os_pathway::ExecutionError<()>>| {
                if result.is_ok() {
                    BreakerOutcome::Success
                } else {
                    BreakerOutcome::Ignore
                }
            },
        ))
        .wrap(ConcurrencyWrapper::new(limit, 1, AdmissionPolicy::Reject))
        .build(service_fn(|_: ()| ready(Ok::<_, ()>(()))));
    let context = RequestContext::new();
    for _ in 0..1000 {
        assert!(matches!(
            service.execute((), &context).await,
            Err(BreakerExecutionError::Inner(
                product_os_pathway::ExecutionError::Overloaded
            ))
        ));
    }
    assert_eq!(breaker.state(), BreakerState::Closed);
    drop(held);
    assert_eq!(service.execute((), &context).await, Ok(()));
}

#[test]
fn independent_bulkheads_and_breakers_isolate_a_failing_destination() {
    let breaker_a = CircuitBreaker::new(1, Duration::from_secs(60), 1, 1).unwrap();
    let breaker_b = CircuitBreaker::new(1, Duration::from_secs(60), 1, 1).unwrap();
    let limit_a = ConcurrencyLimit::new(1, 0).unwrap();
    let limit_b = ConcurrencyLimit::new(1, 0).unwrap();
    let fail = std::sync::atomic::AtomicBool::new(false);
    let classify = |result: &Result<(), product_os_pathway::ExecutionError<()>>| match result {
        Ok(()) => BreakerOutcome::Success,
        Err(product_os_pathway::ExecutionError::Inner(())) => BreakerOutcome::Failure,
        Err(_) => BreakerOutcome::Ignore,
    };
    let a = ServiceBuilder::new()
        .wrap(CircuitBreakerWrapper::new(breaker_a.clone(), classify))
        .wrap(ConcurrencyWrapper::new(
            limit_a.clone(),
            1,
            AdmissionPolicy::Reject,
        ))
        .build(service_fn(|_: ()| {
            std::future::poll_fn(|_| {
                if fail.load(Ordering::SeqCst) {
                    std::task::Poll::Ready(Err(()))
                } else {
                    std::task::Poll::Pending
                }
            })
        }));
    let b = ServiceBuilder::new()
        .wrap(CircuitBreakerWrapper::new(breaker_b.clone(), classify))
        .wrap(ConcurrencyWrapper::new(
            limit_b.clone(),
            1,
            AdmissionPolicy::Reject,
        ))
        .build(service_fn(|_: ()| ready(Ok::<_, ()>(()))));
    let context = RequestContext::new();
    let mut cx = Context::from_waker(Waker::noop());
    let mut pending = Box::pin(a.execute((), &context));
    assert!(pending.as_mut().poll(&mut cx).is_pending());
    assert_eq!(limit_a.available(), 0);
    let mut healthy = Box::pin(b.execute((), &context));
    assert_eq!(
        healthy.as_mut().poll(&mut cx),
        std::task::Poll::Ready(Ok(()))
    );
    assert_eq!(limit_b.available(), 1);
    let mut rejected = Box::pin(a.execute((), &context));
    assert_eq!(
        rejected.as_mut().poll(&mut cx),
        std::task::Poll::Ready(Err(BreakerExecutionError::Inner(
            product_os_pathway::ExecutionError::Overloaded
        )))
    );
    assert_eq!(breaker_a.state(), BreakerState::Closed);
    fail.store(true, Ordering::SeqCst);
    assert_eq!(
        pending.as_mut().poll(&mut cx),
        std::task::Poll::Ready(Err(BreakerExecutionError::Inner(
            product_os_pathway::ExecutionError::Inner(())
        )))
    );
    assert_eq!(breaker_a.state(), BreakerState::Open);
    assert_eq!(limit_a.available(), 1);
    let mut blocked = Box::pin(a.execute((), &context));
    assert!(matches!(
        blocked.as_mut().poll(&mut cx),
        std::task::Poll::Ready(Err(BreakerExecutionError::Rejected(
            BreakerRejection::Open { .. }
        )))
    ));
    let mut still_healthy = Box::pin(b.execute((), &context));
    assert_eq!(
        still_healthy.as_mut().poll(&mut cx),
        std::task::Poll::Ready(Ok(()))
    );
    assert_eq!(breaker_b.state(), BreakerState::Closed);
    assert_eq!(limit_b.available(), 1);
}
