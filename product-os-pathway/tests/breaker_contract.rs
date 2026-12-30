use product_os_pathway::{BreakerRejection, BreakerState, CircuitBreaker};
use std::{
    sync::{Arc, Barrier},
    thread,
    time::{Duration, Instant},
};

#[test]
fn failures_open_and_bounded_probes_recover() {
    let now = Instant::now();
    let cooldown = Duration::from_secs(10);
    let breaker = CircuitBreaker::new(2, cooldown, 2, 3).unwrap();
    breaker.try_acquire_at(now).unwrap().failure_at(now);
    breaker.try_acquire_at(now).unwrap().success();
    breaker.try_acquire_at(now).unwrap().failure_at(now);
    breaker.try_acquire_at(now).unwrap().failure_at(now);
    assert_eq!(breaker.state(), BreakerState::Open);
    assert!(
        matches!(breaker.try_acquire_at(now + Duration::from_secs(9)), Err(BreakerRejection::Open { retry_after }) if retry_after == Duration::from_secs(1))
    );
    assert!(
        matches!(breaker.try_acquire_at(now - Duration::from_secs(1)), Err(BreakerRejection::Open { retry_after }) if retry_after == cooldown)
    );
    let later = now + cooldown;
    let first = breaker.try_acquire_at(later).unwrap();
    let second = breaker.try_acquire_at(later).unwrap();
    assert!(matches!(
        breaker.try_acquire_at(later),
        Err(BreakerRejection::ProbeLimit)
    ));
    drop(first);
    let replacement = breaker.try_acquire_at(later).unwrap();
    second.success();
    replacement.success();
    assert_eq!(breaker.state(), BreakerState::HalfOpen);
    breaker.try_acquire_at(later).unwrap().success();
    assert_eq!(breaker.state(), BreakerState::Closed);
}

#[test]
fn stale_completions_cannot_close_or_reopen_a_new_epoch() {
    let now = Instant::now();
    let breaker = CircuitBreaker::new(1, Duration::from_secs(1), 2, 1).unwrap();
    let stale_closed = breaker.try_acquire_at(now).unwrap();
    breaker.try_acquire_at(now).unwrap().failure_at(now);
    stale_closed.success();
    assert_eq!(breaker.state(), BreakerState::Open);
    let later = now + Duration::from_secs(1);
    let stale_probe = breaker.try_acquire_at(later).unwrap();
    breaker.try_acquire_at(later).unwrap().success();
    assert_eq!(breaker.state(), BreakerState::Closed);
    stale_probe.failure_at(later);
    assert_eq!(breaker.state(), BreakerState::Closed);
}

#[test]
fn failed_probe_restarts_cooldown_and_stale_drop_does_not_release_new_slot() {
    let now = Instant::now();
    let breaker = CircuitBreaker::new(1, Duration::from_secs(1), 2, 2).unwrap();
    breaker.try_acquire_at(now).unwrap().failure_at(now);
    let later = now + Duration::from_secs(1);
    let stale = breaker.try_acquire_at(later).unwrap();
    breaker.try_acquire_at(later).unwrap().failure_at(later);
    assert!(matches!(
        breaker.try_acquire_at(later),
        Err(BreakerRejection::Open { .. })
    ));
    let next = later + Duration::from_secs(1);
    let one = breaker.try_acquire_at(next).unwrap();
    let two = breaker.try_acquire_at(next).unwrap();
    drop(stale);
    assert!(matches!(
        breaker.try_acquire_at(next),
        Err(BreakerRejection::ProbeLimit)
    ));
    drop((one, two));
    assert!(breaker.try_acquire_at(next).is_ok());
}

#[test]
fn concurrent_probe_admission_never_exceeds_the_limit() {
    let now = Instant::now();
    let breaker = CircuitBreaker::new(1, Duration::ZERO, 3, 4).unwrap();
    breaker.try_acquire_at(now).unwrap().failure_at(now);
    let barrier = Arc::new(Barrier::new(17));
    let mut threads = Vec::new();
    for _ in 0..16 {
        let breaker = breaker.clone();
        let barrier = barrier.clone();
        threads.push(thread::spawn(move || {
            barrier.wait();
            let permit = breaker.try_acquire_at(now).ok();
            barrier.wait();
            permit.is_some()
        }));
    }
    barrier.wait();
    barrier.wait();
    assert_eq!(
        threads
            .into_iter()
            .map(|t| t.join().unwrap())
            .filter(|success| *success)
            .count(),
        3
    );
}

#[test]
fn zero_thresholds_are_rejected() {
    assert!(CircuitBreaker::new(0, Duration::ZERO, 1, 1).is_err());
    assert!(CircuitBreaker::new(1, Duration::ZERO, 0, 1).is_err());
    assert!(CircuitBreaker::new(1, Duration::ZERO, 1, 0).is_err());
}

#[tokio::test]
async fn cancelling_an_in_flight_probe_releases_its_slot() {
    let now = Instant::now();
    let breaker = CircuitBreaker::new(1, Duration::ZERO, 1, 1).unwrap();
    breaker.try_acquire_at(now).unwrap().failure_at(now);
    let permit = breaker.try_acquire_at(now).unwrap();
    let task = tokio::spawn(async move {
        let _permit = permit;
        std::future::pending::<()>().await;
    });
    tokio::task::yield_now().await;
    assert!(matches!(
        breaker.try_acquire_at(now),
        Err(BreakerRejection::ProbeLimit)
    ));
    task.abort();
    assert!(task.await.unwrap_err().is_cancelled());
    breaker.try_acquire_at(now).unwrap().success();
    assert_eq!(breaker.state(), BreakerState::Closed);
}
