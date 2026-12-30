use product_os_pathway::{
    refresh_discovery, DestinationError, DestinationPool, DiscoveryEntry, DiscoveryError,
    DiscoverySnapshot, DiscoverySource,
};
use std::{
    future::{ready, Future, Ready},
    pin::Pin,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc, Barrier,
    },
    thread,
    time::{Duration, Instant},
};

fn entry(
    key: &str,
    revision: u64,
    value: u32,
    sequence: u64,
    healthy: bool,
    now: Instant,
) -> DiscoveryEntry<u32> {
    DiscoveryEntry::new(key.to_owned(), revision, value, sequence, healthy, now)
}

#[test]
fn snapshots_preserve_identity_newer_health_and_outstanding_leases() {
    let pool = DestinationPool::new(3, 16, Duration::from_secs(10)).unwrap();
    let now = Instant::now();
    pool.apply_snapshot(DiscoverySnapshot::new(
        1,
        vec![
            entry("a", 1, 10, 1, true, now),
            entry("b", 1, 20, 1, true, now),
        ],
    ))
    .unwrap();
    let old = pool.handle("a").unwrap();
    let lease = pool.least_outstanding_at(now).unwrap();
    assert_eq!(lease.key(), "a");
    pool.update_health(&old, 5, false, now).unwrap();
    pool.apply_snapshot(DiscoverySnapshot::new(
        2,
        vec![
            entry("a", 1, 999, 4, true, now),
            entry("b", 1, 20, 2, true, now),
        ],
    ))
    .unwrap();
    assert_eq!(pool.handle("a").unwrap().outstanding(), 1);
    assert_eq!(pool.least_outstanding_at(now).unwrap().key(), "b");
    pool.apply_snapshot(DiscoverySnapshot::new(
        3,
        vec![entry("a", 2, 30, 1, true, now)],
    ))
    .unwrap();
    assert_eq!(*lease.value(), 10);
    assert_eq!(*pool.least_outstanding_at(now).unwrap().value(), 30);
    assert_eq!(
        pool.update_health(&old, 6, true, now),
        Err(DestinationError::StaleHandle)
    );
    drop(lease);
    assert_eq!(old.outstanding(), 0);
}

#[test]
fn rejected_or_stale_snapshots_leave_the_whole_pool_unchanged() {
    let pool = DestinationPool::new(2, 4, Duration::from_secs(10)).unwrap();
    let now = Instant::now();
    pool.apply_snapshot(DiscoverySnapshot::new(
        10,
        vec![entry("a", 1, 1, 0, true, now)],
    ))
    .unwrap();
    for (snapshot, expected) in [
        (
            DiscoverySnapshot::new(9, vec![]),
            DestinationError::StaleSnapshot,
        ),
        (
            DiscoverySnapshot::new(
                11,
                vec![
                    entry("a", 1, 2, 1, true, now),
                    entry("a", 2, 3, 1, true, now),
                ],
            ),
            DestinationError::Duplicate,
        ),
        (
            DiscoverySnapshot::new(11, vec![entry("longer", 1, 2, 1, true, now)]),
            DestinationError::InvalidKey,
        ),
        (
            DiscoverySnapshot::new(
                11,
                vec![
                    entry("a", 1, 2, 1, true, now),
                    entry("b", 1, 3, 1, true, now),
                    entry("c", 1, 4, 1, true, now),
                ],
            ),
            DestinationError::Full,
        ),
    ] {
        assert_eq!(pool.apply_snapshot(snapshot), Err(expected));
        assert_eq!(*pool.least_outstanding_at(now).unwrap().value(), 1);
        assert!(pool.handle("b").is_none());
    }
    pool.apply_snapshot(DiscoverySnapshot::new(11, vec![]))
        .unwrap();
    assert!(matches!(
        pool.least_outstanding_at(now),
        Err(DestinationError::NoHealthyDestination)
    ));
}

#[test]
fn snapshot_health_expires_and_rejects_regressed_observations() {
    let pool = DestinationPool::new(1, 8, Duration::from_secs(1)).unwrap();
    let now = Instant::now();
    pool.apply_snapshot(DiscoverySnapshot::new(
        1,
        vec![entry("x", 1, 1, 1, true, now)],
    ))
    .unwrap();
    let later = now + Duration::from_secs(2);
    assert!(matches!(
        pool.least_outstanding_at(later),
        Err(DestinationError::NoHealthyDestination)
    ));
    pool.apply_snapshot(DiscoverySnapshot::new(
        2,
        vec![entry("x", 1, 1, 2, true, later)],
    ))
    .unwrap();
    assert_eq!(*pool.least_outstanding_at(later).unwrap().value(), 1);
    pool.apply_snapshot(DiscoverySnapshot::new(
        3,
        vec![entry("x", 1, 1, 3, false, now)],
    ))
    .unwrap();
    assert_eq!(*pool.least_outstanding_at(later).unwrap().value(), 1);
    assert!(matches!(
        pool.least_outstanding_at(later + Duration::from_secs(2)),
        Err(DestinationError::NoHealthyDestination)
    ));
}

#[test]
fn concurrent_snapshots_never_replace_newer_membership_with_older_data() {
    let pool = DestinationPool::new(1, 8, Duration::from_secs(10)).unwrap();
    let now = Instant::now();
    let barrier = Arc::new(Barrier::new(17));
    let threads: Vec<_> = (1..=16)
        .map(|sequence| {
            let pool = pool.clone();
            let barrier = barrier.clone();
            thread::spawn(move || {
                barrier.wait();
                pool.apply_snapshot(DiscoverySnapshot::new(
                    sequence,
                    vec![entry("x", sequence, sequence as u32, 0, true, now)],
                ))
            })
        })
        .collect();
    barrier.wait();
    for task in threads {
        let result = task.join().unwrap();
        assert!(result.is_ok() || result == Err(DestinationError::StaleSnapshot));
    }
    assert_eq!(*pool.least_outstanding_at(now).unwrap().value(), 16);
}

#[test]
fn discovery_churn_keeps_only_current_incarnation_selectable() {
    let pool = DestinationPool::new(1, 8, Duration::from_secs(10)).unwrap();
    let now = Instant::now();
    let mut previous = None;
    for sequence in 1..=1000 {
        pool.apply_snapshot(DiscoverySnapshot::new(
            sequence,
            vec![entry("x", sequence, sequence as u32, 0, true, now)],
        ))
        .unwrap();
        if let Some(handle) = previous.take() {
            assert_eq!(
                pool.update_health(&handle, 1, true, now),
                Err(DestinationError::StaleHandle)
            );
        }
        previous = pool.handle("x");
        assert_eq!(
            *pool.least_outstanding_at(now).unwrap().value(),
            sequence as u32
        );
    }
}

#[test]
fn retained_or_retired_values_drop_outside_the_pool_lock() {
    struct Reentrant {
        holder: std::sync::Weak<std::sync::Mutex<DestinationPool<Reentrant>>>,
        drops: Arc<AtomicUsize>,
    }
    impl Drop for Reentrant {
        fn drop(&mut self) {
            if let Some(holder) = self.holder.upgrade() {
                let pool = holder.lock().unwrap().clone();
                let (sender, receiver) = std::sync::mpsc::channel();
                let worker = thread::spawn(move || {
                    let _ = sender.send(pool.handle("x").is_some());
                });
                assert!(receiver
                    .recv_timeout(Duration::from_secs(1))
                    .expect("pool lock held during value drop"));
                worker.join().unwrap();
            }
            self.drops.fetch_add(1, Ordering::SeqCst);
        }
    }
    let pool = DestinationPool::new(1, 8, Duration::from_secs(10)).unwrap();
    let now = Instant::now();
    let drops = Arc::new(AtomicUsize::new(0));
    let holder = Arc::new(std::sync::Mutex::new(pool.clone()));
    let make = || Reentrant {
        holder: Arc::downgrade(&holder),
        drops: drops.clone(),
    };
    pool.apply_snapshot(DiscoverySnapshot::new(
        1,
        vec![DiscoveryEntry::new("x".into(), 1, make(), 0, true, now)],
    ))
    .unwrap();
    pool.apply_snapshot(DiscoverySnapshot::new(
        2,
        vec![DiscoveryEntry::new("x".into(), 1, make(), 1, true, now)],
    ))
    .unwrap();
    pool.apply_snapshot(DiscoverySnapshot::new(
        3,
        vec![DiscoveryEntry::new("x".into(), 2, make(), 1, true, now)],
    ))
    .unwrap();
    assert_eq!(
        pool.apply_snapshot(DiscoverySnapshot::new(
            2,
            vec![DiscoveryEntry::new("x".into(), 3, make(), 1, true, now)],
        )),
        Err(DestinationError::StaleSnapshot)
    );
    assert_eq!(drops.load(Ordering::SeqCst), 3);
    drop(holder);
    drop(pool);
    assert_eq!(drops.load(Ordering::SeqCst), 4);
}

struct ImmediateSource(Option<DiscoverySnapshot<u32>>);
impl DiscoverySource for ImmediateSource {
    type Endpoint = u32;
    type Error = &'static str;
    type SnapshotFuture<'a> = Ready<Result<DiscoverySnapshot<u32>, &'static str>>;
    fn snapshot(&mut self) -> Self::SnapshotFuture<'_> {
        ready(self.0.take().ok_or("unavailable"))
    }
}
struct PendingSource(Arc<AtomicUsize>);
struct PendingSnapshot(Arc<AtomicUsize>);
impl Future for PendingSnapshot {
    type Output = Result<DiscoverySnapshot<u32>, &'static str>;
    fn poll(self: Pin<&mut Self>, _: &mut std::task::Context<'_>) -> std::task::Poll<Self::Output> {
        std::task::Poll::Pending
    }
}
impl Drop for PendingSnapshot {
    fn drop(&mut self) {
        self.0.fetch_add(1, Ordering::SeqCst);
    }
}
impl DiscoverySource for PendingSource {
    type Endpoint = u32;
    type Error = &'static str;
    type SnapshotFuture<'a> = PendingSnapshot;
    fn snapshot(&mut self) -> Self::SnapshotFuture<'_> {
        PendingSnapshot(self.0.clone())
    }
}

#[tokio::test]
async fn provider_failure_and_cancelled_fetch_do_not_change_membership() {
    let pool = DestinationPool::new(1, 8, Duration::from_secs(10)).unwrap();
    let now = Instant::now();
    let mut source = ImmediateSource(Some(DiscoverySnapshot::new(
        1,
        vec![entry("x", 1, 42, 0, true, now)],
    )));
    refresh_discovery(&pool, &mut source).await.unwrap();
    assert_eq!(
        refresh_discovery(&pool, &mut source).await,
        Err(DiscoveryError::Source("unavailable"))
    );
    source.0 = Some(DiscoverySnapshot::new(1, vec![]));
    assert_eq!(
        refresh_discovery(&pool, &mut source).await,
        Err(DiscoveryError::Snapshot(DestinationError::StaleSnapshot))
    );
    let dropped = Arc::new(AtomicUsize::new(0));
    let mut pending = PendingSource(dropped.clone());
    let mut future = Box::pin(refresh_discovery(&pool, &mut pending));
    tokio::select! { result = &mut future => panic!("unexpected {result:?}"), _ = tokio::task::yield_now() => {} }
    drop(future);
    assert_eq!(dropped.load(Ordering::SeqCst), 1);
    assert_eq!(*pool.least_outstanding_at(now).unwrap().value(), 42);
}
