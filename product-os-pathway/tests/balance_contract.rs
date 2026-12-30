use product_os_pathway::{DestinationError, DestinationPool};
use std::{
    sync::{Arc, Barrier},
    thread,
    time::{Duration, Instant},
};

#[test]
fn empty_pool_and_bounds_are_explicit() {
    let now = Instant::now();
    assert!(matches!(
        DestinationPool::<()>::new(0, 1, Duration::ZERO),
        Err(DestinationError::InvalidBounds)
    ));
    let pool = DestinationPool::new(1, 3, Duration::from_secs(2)).unwrap();
    assert!(matches!(
        pool.least_outstanding_at(now),
        Err(DestinationError::NoHealthyDestination)
    ));
    assert!(matches!(
        pool.power_of_two_at(now, 1, 2),
        Err(DestinationError::NoHealthyDestination)
    ));
    assert!(matches!(
        pool.insert("long", 1, now),
        Err(DestinationError::InvalidKey)
    ));
    pool.insert("a", 1, now).unwrap();
    assert!(matches!(
        pool.insert("a", 2, now),
        Err(DestinationError::Duplicate)
    ));
    assert!(matches!(
        pool.insert("b", 2, now),
        Err(DestinationError::Full)
    ));
}

#[test]
fn removed_destination_remains_usable_by_existing_lease_but_cannot_be_selected() {
    let now = Instant::now();
    let pool = DestinationPool::new(2, 32, Duration::from_secs(10)).unwrap();
    let old = pool.insert("worker", 42, now).unwrap();
    let lease = pool.least_outstanding_at(now).unwrap();
    assert_eq!(old.outstanding(), 1);
    pool.remove(&old).unwrap();
    assert_eq!(*lease.value(), 42);
    assert!(matches!(
        pool.least_outstanding_at(now),
        Err(DestinationError::NoHealthyDestination)
    ));
    let new = pool.insert("worker", 99, now).unwrap();
    assert_eq!(
        pool.update_health(&old, 100, false, now),
        Err(DestinationError::StaleHandle)
    );
    assert_eq!(pool.remove(&old), Err(DestinationError::StaleHandle));
    assert_eq!(*pool.least_outstanding_at(now).unwrap().value(), 99);
    drop(lease);
    assert_eq!(old.outstanding(), 0);
    assert_eq!(new.outstanding(), 0);
}

#[test]
fn stale_out_of_order_and_expired_health_cannot_revive_destinations() {
    let now = Instant::now();
    let pool = DestinationPool::new(2, 8, Duration::from_secs(5)).unwrap();
    let a = pool.insert("a", 1, now).unwrap();
    pool.update_health(&a, 2, false, now + Duration::from_secs(1))
        .unwrap();
    assert_eq!(
        pool.update_health(&a, 1, true, now + Duration::from_secs(2)),
        Err(DestinationError::StaleHealth)
    );
    assert_eq!(
        pool.update_health(&a, 3, true, now),
        Err(DestinationError::StaleHealth)
    );
    assert!(matches!(
        pool.least_outstanding_at(now + Duration::from_secs(2)),
        Err(DestinationError::NoHealthyDestination)
    ));
    pool.update_health(&a, 3, true, now + Duration::from_secs(2))
        .unwrap();
    assert!(pool
        .least_outstanding_at(now + Duration::from_secs(7))
        .is_ok());
    assert!(matches!(
        pool.least_outstanding_at(now + Duration::from_secs(8)),
        Err(DestinationError::NoHealthyDestination)
    ));
    assert!(matches!(
        pool.least_outstanding_at(now),
        Err(DestinationError::NoHealthyDestination)
    ));
}

#[test]
fn least_outstanding_and_power_of_two_select_less_busy_candidates() {
    let now = Instant::now();
    let pool = DestinationPool::new(3, 8, Duration::from_secs(10)).unwrap();
    let a = pool.insert("a", 1, now).unwrap();
    let b = pool.insert("b", 2, now).unwrap();
    let c = pool.insert("c", 3, now).unwrap();
    let first = pool.power_of_two_at(now, 0, 0).unwrap();
    assert_eq!(first.key(), "a");
    let second = pool.power_of_two_at(now, 0, 0).unwrap();
    assert_eq!(second.key(), "b");
    let third = pool.least_outstanding_at(now).unwrap();
    assert_eq!(third.key(), "c");
    let fourth = pool.least_outstanding_at(now).unwrap();
    assert_eq!(fourth.key(), "a");
    assert_eq!(
        (a.outstanding(), b.outstanding(), c.outstanding()),
        (2, 1, 1)
    );
    drop((first, second, third, fourth));
    assert_eq!(
        (a.outstanding(), b.outstanding(), c.outstanding()),
        (0, 0, 0)
    );
}

#[test]
fn concurrent_selections_track_and_release_all_outstanding_calls() {
    let now = Instant::now();
    let pool = DestinationPool::new(2, 8, Duration::from_secs(10)).unwrap();
    let a = pool.insert("a", 1, now).unwrap();
    let b = pool.insert("b", 2, now).unwrap();
    let barrier = Arc::new(Barrier::new(33));
    let threads: Vec<_> = (0..32)
        .map(|_| {
            let pool = pool.clone();
            let barrier = barrier.clone();
            thread::spawn(move || {
                let lease = pool.least_outstanding_at(now).unwrap();
                barrier.wait();
                barrier.wait();
                drop(lease);
            })
        })
        .collect();
    barrier.wait();
    assert_eq!((a.outstanding(), b.outstanding()), (16, 16));
    barrier.wait();
    for thread in threads {
        thread.join().unwrap();
    }
    assert_eq!((a.outstanding(), b.outstanding()), (0, 0));
}

#[tokio::test]
async fn destination_removal_during_execution_keeps_lease_until_cancellation() {
    let now = Instant::now();
    let pool = DestinationPool::new(1, 8, Duration::from_secs(10)).unwrap();
    let handle = pool.insert("a", 42, now).unwrap();
    let lease = pool.least_outstanding_at(now).unwrap();
    let (started_tx, started_rx) = tokio::sync::oneshot::channel();
    let task = tokio::spawn(async move {
        assert_eq!(*lease.value(), 42);
        started_tx.send(()).unwrap();
        std::future::pending::<()>().await;
        drop(lease);
    });
    started_rx.await.unwrap();
    pool.remove(&handle).unwrap();
    assert_eq!(handle.outstanding(), 1);
    assert!(matches!(
        pool.least_outstanding_at(now),
        Err(DestinationError::NoHealthyDestination)
    ));
    task.abort();
    assert!(task.await.unwrap_err().is_cancelled());
    assert_eq!(handle.outstanding(), 0);
}

#[test]
fn repeated_membership_churn_rejects_old_health_handles() {
    let now = Instant::now();
    let pool = DestinationPool::new(1, 8, Duration::from_secs(10)).unwrap();
    let mut old = pool.insert("a", 0, now).unwrap();
    for value in 1..=1000 {
        pool.remove(&old).unwrap();
        let new = pool.insert("a", value, now).unwrap();
        assert_eq!(
            pool.update_health(&old, value as u64, false, now),
            Err(DestinationError::StaleHandle)
        );
        assert_eq!(*pool.least_outstanding_at(now).unwrap().value(), value);
        old = new;
    }
}

#[test]
fn exact_affinity_respects_health_and_membership_incarnation() {
    let now = Instant::now();
    let pool = DestinationPool::new(2, 16, Duration::from_secs(5)).unwrap();
    let preferred = pool.insert("preferred", 7, now).unwrap();
    let other = pool.insert("other", 9, now).unwrap();
    let busy = pool.lease_at(&preferred, now).unwrap();
    let exact = pool.lease_at(&preferred, now).unwrap();
    assert_eq!(*exact.value(), 7);
    assert_eq!(preferred.outstanding(), 2);
    assert_eq!(other.outstanding(), 0);
    pool.update_health(&preferred, 1, false, now).unwrap();
    assert!(matches!(
        pool.lease_at(&preferred, now),
        Err(DestinationError::NoHealthyDestination)
    ));
    assert_eq!(*exact.value(), 7);
    pool.update_health(&preferred, 2, true, now + Duration::from_secs(1))
        .unwrap();
    assert!(pool
        .lease_at(&preferred, now + Duration::from_secs(6))
        .is_ok());
    assert!(matches!(
        pool.lease_at(&preferred, now + Duration::from_secs(7)),
        Err(DestinationError::NoHealthyDestination)
    ));
    assert!(matches!(
        pool.lease_at(&preferred, now),
        Err(DestinationError::NoHealthyDestination)
    ));
    pool.remove(&preferred).unwrap();
    let replacement = pool.insert("preferred", 8, now).unwrap();
    assert!(matches!(
        pool.lease_at(&preferred, now),
        Err(DestinationError::StaleHandle)
    ));
    assert_eq!(*pool.lease_at(&replacement, now).unwrap().value(), 8);
    let other_pool = DestinationPool::new(1, 16, Duration::from_secs(5)).unwrap();
    other_pool.insert("preferred", 99, now).unwrap();
    assert!(matches!(
        other_pool.lease_at(&replacement, now),
        Err(DestinationError::StaleHandle)
    ));
    drop(exact);
    drop(busy);
    assert_eq!(preferred.outstanding(), 0);
}

#[test]
fn exact_affinity_racing_removal_never_revives_a_stale_handle() {
    for _ in 0..64 {
        let now = Instant::now();
        let pool = DestinationPool::new(1, 8, Duration::from_secs(1)).unwrap();
        let handle = pool.insert("worker", 42, now).unwrap();
        let barrier = Arc::new(Barrier::new(2));
        let worker = {
            let (pool, handle, barrier) = (pool.clone(), handle.clone(), barrier.clone());
            thread::spawn(move || {
                barrier.wait();
                match pool.lease_at(&handle, now) {
                    Ok(lease) => {
                        assert_eq!(*lease.value(), 42);
                        drop(lease);
                    }
                    Err(error) => assert_eq!(error, DestinationError::StaleHandle),
                }
            })
        };
        barrier.wait();
        pool.remove(&handle).unwrap();
        worker.join().unwrap();
        assert!(matches!(
            pool.lease_at(&handle, now),
            Err(DestinationError::StaleHandle)
        ));
        assert_eq!(handle.outstanding(), 0);
    }
}
