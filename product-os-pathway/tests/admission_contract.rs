use product_os_pathway::{AdmissionError, ConcurrencyLimit};
use std::{
    future::{pending, Future},
    panic::{catch_unwind, AssertUnwindSafe},
    pin::Pin,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
    task::{Context, Poll, Wake, Waker},
    time::Duration,
};

struct Counter(AtomicUsize);
impl Wake for Counter {
    fn wake(self: Arc<Self>) {
        self.0.fetch_add(1, Ordering::SeqCst);
    }
    fn wake_by_ref(self: &Arc<Self>) {
        self.0.fetch_add(1, Ordering::SeqCst);
    }
}

#[test]
fn weighted_waiters_are_bounded_and_strictly_fifo() {
    let limit = ConcurrencyLimit::new(3, 2).unwrap();
    let held = limit.try_acquire(2).unwrap();
    let mut first = Box::pin(limit.acquire(2));
    let mut second = Box::pin(limit.acquire(1));
    let first_counter = Arc::new(Counter(AtomicUsize::new(0)));
    let second_counter = Arc::new(Counter(AtomicUsize::new(0)));
    let first_waker = Waker::from(first_counter.clone());
    let second_waker = Waker::from(second_counter.clone());
    let mut first_cx = Context::from_waker(&first_waker);
    let mut second_cx = Context::from_waker(&second_waker);
    assert!(first.as_mut().poll(&mut first_cx).is_pending());
    assert!(second.as_mut().poll(&mut second_cx).is_pending());
    assert!(matches!(
        limit.try_acquire(1),
        Err(AdmissionError::Overloaded)
    ));
    assert!(matches!(
        Box::pin(limit.acquire(1)).as_mut().poll(&mut first_cx),
        Poll::Ready(Err(AdmissionError::Overloaded))
    ));
    assert_eq!(limit.queued(), 2);
    drop(held);
    assert!(first_counter.0.load(Ordering::SeqCst) > 0);
    assert!(second.as_mut().poll(&mut second_cx).is_pending());
    let permit1 = match first.as_mut().poll(&mut first_cx) {
        Poll::Ready(Ok(p)) => p,
        _ => panic!("head not admitted"),
    };
    assert!(second_counter.0.load(Ordering::SeqCst) > 0);
    let permit2 = match second.as_mut().poll(&mut second_cx) {
        Poll::Ready(Ok(p)) => p,
        _ => panic!("second not admitted"),
    };
    assert_eq!(limit.available(), 0);
    drop((permit1, permit2));
    assert_eq!(limit.available(), 3);
    assert_eq!(limit.queued(), 0);
}

#[test]
fn dropping_head_waiter_wakes_next_and_close_wakes_all() {
    let limit = ConcurrencyLimit::new(3, 2).unwrap();
    let held = limit.try_acquire(2).unwrap();
    let mut first = Box::pin(limit.acquire(2));
    let mut second = Box::pin(limit.acquire(1));
    let counter = Arc::new(Counter(AtomicUsize::new(0)));
    let waker = Waker::from(counter.clone());
    let mut cx = Context::from_waker(&waker);
    assert!(first.as_mut().poll(&mut cx).is_pending());
    assert!(second.as_mut().poll(&mut cx).is_pending());
    drop(first);
    assert!(counter.0.load(Ordering::SeqCst) > 0);
    let second = match second.as_mut().poll(&mut cx) {
        Poll::Ready(Ok(p)) => p,
        _ => panic!("next waiter not admitted"),
    };
    let mut blocked = Box::pin(limit.acquire(1));
    let mut blocked2 = Box::pin(limit.acquire(2));
    let counter2 = Arc::new(Counter(AtomicUsize::new(0)));
    let waker2 = Waker::from(counter2.clone());
    let mut cx2 = Context::from_waker(&waker2);
    assert!(blocked.as_mut().poll(&mut cx).is_pending());
    assert!(blocked2.as_mut().poll(&mut cx2).is_pending());
    let before = counter.0.load(Ordering::SeqCst);
    limit.close();
    assert!(counter.0.load(Ordering::SeqCst) > before);
    assert!(counter2.0.load(Ordering::SeqCst) > 0);
    assert!(matches!(
        blocked.as_mut().poll(&mut cx),
        Poll::Ready(Err(AdmissionError::Closed))
    ));
    assert!(matches!(
        blocked2.as_mut().poll(&mut cx2),
        Poll::Ready(Err(AdmissionError::Closed))
    ));
    assert!(matches!(limit.try_acquire(1), Err(AdmissionError::Closed)));
    drop((held, second));
    assert_eq!(limit.available(), 3);
    assert_eq!(limit.queued(), 0);
}

#[test]
fn validates_weights_and_restores_maximum_capacity_without_overflow() {
    assert!(matches!(
        ConcurrencyLimit::new(0, 0),
        Err(AdmissionError::ZeroCapacity)
    ));
    let limit = ConcurrencyLimit::new(usize::MAX, 0).unwrap();
    assert!(matches!(
        limit.try_acquire(0),
        Err(AdmissionError::ZeroWeight)
    ));
    let permit = limit.try_acquire(usize::MAX).unwrap();
    assert!(matches!(
        limit.try_acquire(1),
        Err(AdmissionError::Overloaded)
    ));
    drop(permit);
    assert_eq!(limit.available(), usize::MAX);
    let small = ConcurrencyLimit::new(1, 0).unwrap();
    assert!(matches!(
        small.try_acquire(2),
        Err(AdmissionError::ExceedsCapacity)
    ));
    let held = small.try_acquire(1).unwrap();
    let mut acquire = Box::pin(small.acquire(1));
    assert!(matches!(
        acquire
            .as_mut()
            .poll(&mut Context::from_waker(Waker::noop())),
        Poll::Ready(Err(AdmissionError::Overloaded))
    ));
    drop(held);
}

#[test]
fn independent_limits_are_local_while_clones_share_capacity() {
    let local_a = ConcurrencyLimit::new(1, 0).unwrap();
    let local_b = ConcurrencyLimit::new(1, 0).unwrap();
    let global_clone = local_a.clone();
    let held = local_a.try_acquire(1).unwrap();
    assert!(matches!(
        global_clone.try_acquire(1),
        Err(AdmissionError::Overloaded)
    ));
    assert!(local_b.try_acquire(1).is_ok());
    drop(held);
    assert!(global_clone.try_acquire(1).is_ok());
}

#[test]
fn queued_acquire_replaces_its_waker() {
    let limit = ConcurrencyLimit::new(1, 1).unwrap();
    let held = limit.try_acquire(1).unwrap();
    let mut waiter = Box::pin(limit.acquire(1));
    let old = Arc::new(Counter(AtomicUsize::new(0)));
    let current = Arc::new(Counter(AtomicUsize::new(0)));
    let old_waker = Waker::from(old.clone());
    let current_waker = Waker::from(current.clone());
    assert!(waiter
        .as_mut()
        .poll(&mut Context::from_waker(&old_waker))
        .is_pending());
    assert!(waiter
        .as_mut()
        .poll(&mut Context::from_waker(&current_waker))
        .is_pending());
    drop(held);
    assert_eq!(old.0.load(Ordering::SeqCst), 0);
    assert_eq!(current.0.load(Ordering::SeqCst), 1);
    assert!(matches!(
        waiter
            .as_mut()
            .poll(&mut Context::from_waker(&current_waker)),
        Poll::Ready(Ok(_))
    ));
    assert_eq!(limit.available(), 1);
}

struct PanicFuture;
impl Future for PanicFuture {
    type Output = ();
    fn poll(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<()> {
        panic!("expected unwind")
    }
}

struct ScopedDropProbe {
    limit: ConcurrencyLimit,
    available_during_drop: Arc<AtomicUsize>,
}
impl Future for ScopedDropProbe {
    type Output = ();
    fn poll(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<()> {
        Poll::Pending
    }
}
impl Drop for ScopedDropProbe {
    fn drop(&mut self) {
        self.available_during_drop
            .store(self.limit.available(), Ordering::SeqCst);
    }
}

#[test]
fn permit_scope_holds_capacity_through_inner_future_destruction() {
    let limit = ConcurrencyLimit::new(1, 0).unwrap();
    let observed = Arc::new(AtomicUsize::new(usize::MAX));
    let probe = ScopedDropProbe {
        limit: limit.clone(),
        available_during_drop: observed.clone(),
    };
    let mut future = Box::pin(limit.try_acquire(1).unwrap().scope(probe));
    assert!(future
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
        .is_pending());
    drop(future);
    assert_eq!(observed.load(Ordering::SeqCst), 0);
    assert_eq!(limit.available(), 1);
}

#[test]
fn scoped_permit_is_released_before_poll_during_work_and_on_unwind() {
    let limit = ConcurrencyLimit::new(1, 0).unwrap();
    let before_poll = limit.try_acquire(1).unwrap().scope(pending::<()>());
    drop(before_poll);
    assert_eq!(limit.available(), 1);
    let mut completed = Box::pin(limit.try_acquire(1).unwrap().scope(async { 42 }));
    let mut cx = Context::from_waker(Waker::noop());
    assert_eq!(completed.as_mut().poll(&mut cx), Poll::Ready(42));
    assert_eq!(limit.available(), 1);
    let mut during = Box::pin(limit.try_acquire(1).unwrap().scope(pending::<()>()));
    assert!(during.as_mut().poll(&mut cx).is_pending());
    assert_eq!(limit.available(), 0);
    drop(during);
    assert_eq!(limit.available(), 1);
    let outcome = catch_unwind(AssertUnwindSafe(|| {
        let mut future = Box::pin(limit.try_acquire(1).unwrap().scope(PanicFuture));
        let _ = future.as_mut().poll(&mut cx);
    }));
    assert!(outcome.is_err());
    assert_eq!(limit.available(), 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn shared_limit_is_strict_across_workers_under_contention() {
    let limit = ConcurrencyLimit::new(4, 128).unwrap();
    let active = Arc::new(AtomicUsize::new(0));
    let peak = Arc::new(AtomicUsize::new(0));
    let mut tasks = tokio::task::JoinSet::new();
    for index in 0..100 {
        let (limit, active, peak) = (limit.clone(), active.clone(), peak.clone());
        let weight = if index % 3 == 0 { 2 } else { 1 };
        tasks.spawn(async move {
            let permit = limit.acquire(weight).await.unwrap();
            permit
                .scope(async {
                    let now = active.fetch_add(weight, Ordering::SeqCst) + weight;
                    peak.fetch_max(now, Ordering::SeqCst);
                    tokio::task::yield_now().await;
                    active.fetch_sub(weight, Ordering::SeqCst);
                })
                .await;
        });
    }
    while let Some(result) = tasks.join_next().await {
        result.unwrap();
    }
    assert!(peak.load(Ordering::SeqCst) <= 4);
    assert_eq!(active.load(Ordering::SeqCst), 0);
    assert_eq!(limit.available(), 4);
    assert_eq!(limit.queued(), 0);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn cancelled_waiters_are_removed_under_contention() {
    let limit = ConcurrencyLimit::new(1, 64).unwrap();
    let held = limit.try_acquire(1).unwrap();
    let mut tasks = Vec::new();
    for _ in 0..50 {
        let limit = limit.clone();
        tasks.push(tokio::spawn(async move {
            let _permit = limit.acquire(1).await.unwrap();
            tokio::task::yield_now().await;
        }));
    }
    tokio::time::timeout(Duration::from_secs(2), async {
        while limit.queued() != 50 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    let mut survivors = Vec::new();
    for (index, task) in tasks.into_iter().enumerate() {
        if index % 2 == 0 {
            task.abort();
            assert!(task.await.unwrap_err().is_cancelled());
        } else {
            survivors.push(task);
        }
    }
    assert_eq!(limit.queued(), 25);
    drop(held);
    tokio::time::timeout(Duration::from_secs(2), async {
        for task in survivors {
            task.await.unwrap();
        }
    })
    .await
    .unwrap();
    assert_eq!(limit.queued(), 0);
    assert_eq!(limit.available(), 1);
}

#[tokio::test]
async fn resizing_wakes_waiters_and_never_revokes_existing_permits() {
    let limit = ConcurrencyLimit::new(4, 2).unwrap();
    let held = limit.try_acquire(4).unwrap();
    let waiter_limit = limit.clone();
    let waiter = tokio::spawn(async move { waiter_limit.acquire(3).await });
    while limit.queued() != 1 {
        tokio::task::yield_now().await;
    }

    limit.set_capacity(2).unwrap();
    assert!(matches!(
        waiter.await.unwrap(),
        Err(AdmissionError::ExceedsCapacity)
    ));
    assert_eq!(limit.capacity(), 2);
    assert_eq!(limit.available(), 0);
    assert_eq!(
        limit.try_acquire(3).unwrap_err(),
        AdmissionError::ExceedsCapacity
    );
    assert_eq!(
        limit.set_capacity(5),
        Err(AdmissionError::ExceedsMaximumCapacity)
    );

    drop(held);
    assert_eq!(limit.available(), 2);
    assert_eq!(limit.try_acquire(2).unwrap().weight(), 2);
}
