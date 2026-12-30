use product_os_pathway::{FixedWindow, RateError, RateOutcome, TokenBucket};
use std::{
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
    time::{Duration, Instant},
};

fn granted(remaining: u64) -> Result<RateOutcome, RateError> {
    Ok(RateOutcome::Granted { remaining })
}
fn limited(wait: Duration) -> Result<RateOutcome, RateError> {
    Ok(RateOutcome::Limited {
        retry_after: Some(wait),
    })
}

#[test]
fn fixed_window_boundaries_weight_and_clock_regression() {
    let start = Instant::now();
    let limit = FixedWindow::new_at(3, Duration::from_secs(1), start).unwrap();
    assert_eq!(limit.try_acquire_at(2, start), granted(1));
    assert_eq!(
        limit.try_acquire_at(2, start + Duration::from_millis(250)),
        limited(Duration::from_millis(750))
    );
    assert_eq!(
        limit.try_acquire_at(1, start + Duration::from_millis(999)),
        granted(0)
    );
    assert_eq!(
        limit.try_acquire_at(1, start + Duration::from_millis(999)),
        limited(Duration::from_millis(1))
    );
    assert_eq!(
        limit.try_acquire_at(3, start + Duration::from_secs(1)),
        granted(0)
    );
    assert_eq!(
        limit.try_acquire_at(1, start),
        Err(RateError::ClockMovedBackwards)
    );
    assert_eq!(
        limit.try_acquire_at(1, start + Duration::from_secs(1)),
        limited(Duration::from_secs(1))
    );
    assert_eq!(
        limit.try_acquire_at(3, start + Duration::from_secs(10)),
        granted(0)
    );
}

#[test]
fn token_bucket_preserves_fractional_refill_and_burst_cap() {
    let start = Instant::now();
    let limit = TokenBucket::new_at(3, 2, Duration::from_secs(1), start).unwrap();
    assert_eq!(limit.try_acquire_at(3, start), granted(0));
    assert_eq!(
        limit.try_acquire_at(1, start + Duration::from_millis(250)),
        limited(Duration::from_millis(250))
    );
    assert_eq!(
        limit.try_acquire_at(1, start + Duration::from_millis(499)),
        limited(Duration::from_millis(1))
    );
    assert_eq!(
        limit.try_acquire_at(1, start + Duration::from_millis(500)),
        granted(0)
    );
    assert_eq!(
        limit.try_acquire_at(1, start + Duration::from_millis(750)),
        limited(Duration::from_millis(250))
    );
    assert_eq!(
        limit.try_acquire_at(1, start + Duration::from_secs(1)),
        granted(0)
    );
    assert_eq!(
        limit.try_acquire_at(3, start + Duration::from_secs(100)),
        granted(0)
    );
    assert_eq!(
        limit.try_acquire_at(1, start + Duration::from_secs(100)),
        limited(Duration::from_millis(500))
    );
    assert_eq!(
        limit.try_acquire_at(1, start),
        Err(RateError::ClockMovedBackwards)
    );
    assert_eq!(
        limit.try_acquire_at(1, start + Duration::from_secs(100)),
        limited(Duration::from_millis(500))
    );
}

#[test]
fn rejects_invalid_inputs_and_handles_large_arithmetic() {
    let now = Instant::now();
    assert!(matches!(
        FixedWindow::new_at(0, Duration::from_secs(1), now),
        Err(RateError::ZeroCapacity)
    ));
    assert!(matches!(
        FixedWindow::new_at(1, Duration::ZERO, now),
        Err(RateError::ZeroInterval)
    ));
    assert!(matches!(
        TokenBucket::new_at(1, 0, Duration::from_secs(1), now),
        Err(RateError::ZeroRefill)
    ));
    assert!(matches!(
        TokenBucket::new_at(u64::MAX, 1, Duration::MAX, now),
        Err(RateError::ConfigurationOverflow)
    ));
    let maximum_window = FixedWindow::new_at(u64::MAX, Duration::from_nanos(1), now).unwrap();
    assert_eq!(maximum_window.try_acquire_at(u64::MAX, now), granted(0));
    assert_eq!(
        maximum_window.try_acquire_at(1, now),
        limited(Duration::from_nanos(1))
    );
    assert_eq!(
        maximum_window.try_acquire_at(u64::MAX, now + Duration::from_nanos(1)),
        granted(0)
    );
    let bucket = TokenBucket::new_at(2, 1, Duration::MAX, now).unwrap();
    assert_eq!(bucket.try_acquire_at(0, now), Err(RateError::ZeroCost));
    assert_eq!(
        bucket.try_acquire_at(3, now),
        Err(RateError::CostExceedsCapacity)
    );
    assert_eq!(bucket.try_acquire_at(2, now), granted(0));
    assert_eq!(
        bucket.try_acquire_at(2, now),
        Ok(RateOutcome::Limited { retry_after: None })
    );
    let fast = TokenBucket::new_at(u64::MAX, u64::MAX, Duration::from_nanos(1), now).unwrap();
    assert_eq!(fast.try_acquire_at(u64::MAX, now), granted(0));
    assert_eq!(
        fast.try_acquire_at(u64::MAX, now + Duration::from_nanos(1)),
        granted(0)
    );
}

#[test]
fn clones_enforce_shared_rate_across_threads() {
    let start = Instant::now();
    let fixed = FixedWindow::new_at(100, Duration::from_secs(1), start).unwrap();
    let bucket = TokenBucket::new_at(100, 1, Duration::from_secs(1), start).unwrap();
    let fixed_ok = Arc::new(AtomicUsize::new(0));
    let bucket_ok = Arc::new(AtomicUsize::new(0));
    let mut threads = Vec::new();
    for _ in 0..8 {
        let (fixed, bucket, fixed_ok, bucket_ok) = (
            fixed.clone(),
            bucket.clone(),
            fixed_ok.clone(),
            bucket_ok.clone(),
        );
        threads.push(std::thread::spawn(move || {
            for _ in 0..50 {
                if matches!(
                    fixed.try_acquire_at(1, start),
                    Ok(RateOutcome::Granted { .. })
                ) {
                    fixed_ok.fetch_add(1, Ordering::SeqCst);
                }
                if matches!(
                    bucket.try_acquire_at(1, start),
                    Ok(RateOutcome::Granted { .. })
                ) {
                    bucket_ok.fetch_add(1, Ordering::SeqCst);
                }
            }
        }));
    }
    for thread in threads {
        thread.join().unwrap();
    }
    assert_eq!(fixed_ok.load(Ordering::SeqCst), 100);
    assert_eq!(bucket_ok.load(Ordering::SeqCst), 100);
}
