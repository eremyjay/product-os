use product_os_pathway::{AdmissionError, Priority, PriorityConcurrencyLimit};
use std::time::Duration;

#[cfg(feature = "tokio-runtime")]
use product_os_pathway::{
    execute_priority_admitted, service_fn, AdmissionPolicy, CancellationToken, ExecutionError,
    RequestContext, TokioRuntime,
};
#[cfg(feature = "tokio-runtime")]
use std::convert::Infallible;

#[tokio::test]
async fn weighted_priority_schedule_uses_earliest_deadline_within_each_class() {
    let limit = PriorityConcurrencyLimit::new(1, 6).unwrap();
    let held = limit.try_acquire(Priority::Low, 1).unwrap();
    let now = std::time::Instant::now();
    let cases = [
        (Priority::High, Some(now + Duration::from_secs(3)), 0),
        (Priority::High, Some(now + Duration::from_secs(1)), 1),
        (Priority::High, None, 2),
        (Priority::Normal, None, 3),
        (Priority::Normal, None, 4),
        (Priority::Low, None, 5),
    ];
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let mut tasks = Vec::new();
    for (priority, deadline, id) in cases {
        let limit = limit.clone();
        let tx = tx.clone();
        tasks.push(tokio::spawn(async move {
            let permit = limit.acquire(priority, 1, deadline).await.unwrap();
            tx.send(id).unwrap();
            drop(permit);
        }));
    }
    drop(tx);
    while limit.queued() < cases.len() {
        tokio::task::yield_now().await;
    }
    drop(held);
    let mut order = Vec::new();
    while let Some(id) = rx.recv().await {
        order.push(id);
    }
    for task in tasks {
        task.await.unwrap();
    }
    assert_eq!(order, [1, 0, 2, 3, 4, 5]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn continuous_deadline_arrivals_cannot_starve_the_oldest_eligible_waiter() {
    let limit = PriorityConcurrencyLimit::new(1, 7).unwrap();
    let held = limit.try_acquire(Priority::Low, 1).unwrap();
    let now = std::time::Instant::now();
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let mut tasks = Vec::new();

    for id in 0..7 {
        let deadline = if id == 0 {
            None
        } else {
            Some(now + Duration::from_secs(id as u64))
        };
        let task_limit = limit.clone();
        let tx = tx.clone();
        tasks.push(tokio::spawn(async move {
            let permit = task_limit
                .acquire(Priority::High, 1, deadline)
                .await
                .unwrap();
            tx.send(id).unwrap();
            drop(permit);
        }));
        while limit.queued() < id + 1 {
            tokio::task::yield_now().await;
        }
    }
    drop(tx);
    drop(held);

    let mut order = Vec::new();
    while let Some(id) = rx.recv().await {
        order.push(id);
    }
    for task in tasks {
        task.await.unwrap();
    }
    assert_eq!(order, [1, 2, 3, 4, 5, 0, 6]);
}

#[tokio::test]
async fn reservations_bound_class_flood_and_cancelled_waiters_are_removed() {
    let limit = PriorityConcurrencyLimit::with_reservations(1, 4, [0, 1, 1]).unwrap();
    let held = limit.try_acquire(Priority::High, 1).unwrap();
    let first_limit = limit.clone();
    let first = tokio::spawn(async move { first_limit.acquire(Priority::High, 1, None).await });
    let second_limit = limit.clone();
    let second = tokio::spawn(async move { second_limit.acquire(Priority::High, 1, None).await });
    while limit.queued() < 2 {
        tokio::task::yield_now().await;
    }
    assert_eq!(
        limit.acquire(Priority::High, 1, None).await.unwrap_err(),
        AdmissionError::Overloaded
    );

    let normal_limit = limit.clone();
    let normal = tokio::spawn(async move { normal_limit.acquire(Priority::Normal, 1, None).await });
    let low_limit = limit.clone();
    let low = tokio::spawn(async move { low_limit.acquire(Priority::Low, 1, None).await });
    while limit.queued() < 4 {
        tokio::task::yield_now().await;
    }
    first.abort();
    assert!(first.await.unwrap_err().is_cancelled());
    assert_eq!(limit.queued(), 3);
    drop(held);

    for task in [second, normal, low] {
        drop(task.await.unwrap().unwrap());
    }
    assert_eq!(limit.queued(), 0);
    assert_eq!(limit.available(), 1);
}

#[cfg(feature = "tokio-runtime")]
#[tokio::test]
async fn priority_queue_deadline_and_cancellation_release_waiter_slots() {
    let limit = PriorityConcurrencyLimit::new(1, 2).unwrap();
    let held = limit.try_acquire(Priority::Normal, 1).unwrap();
    let token = CancellationToken::new();
    let context = RequestContext::new().with_cancellation(token.clone());
    let service = service_fn(|()| async { Ok::<_, Infallible>(()) });
    let runtime = TokioRuntime;
    let cancelled = execute_priority_admitted(
        &service,
        (),
        &context,
        &runtime,
        &limit,
        Priority::Low,
        1,
        AdmissionPolicy::Wait,
    );
    tokio::pin!(cancelled);
    let cancellation_result = tokio::select! {
        result = &mut cancelled => result,
        () = async {
            while limit.queued() < 1 {
                tokio::task::yield_now().await;
            }
            token.cancel();
        } => cancelled.await,
    };
    assert_eq!(cancellation_result, Err(ExecutionError::Cancelled));
    assert_eq!(limit.queued(), 0);

    let deadline_context =
        RequestContext::new().child(Some(std::time::Instant::now() + Duration::from_millis(10)));
    let result = tokio::time::timeout(
        Duration::from_secs(1),
        execute_priority_admitted(
            &service,
            (),
            &deadline_context,
            &runtime,
            &limit,
            Priority::Low,
            1,
            AdmissionPolicy::Wait,
        ),
    )
    .await
    .unwrap();
    assert_eq!(result, Err(ExecutionError::DeadlineExceeded));
    assert_eq!(limit.queued(), 0);
    drop(held);
}

#[test]
fn reserved_waiter_headroom_cannot_exceed_the_queue() {
    assert!(matches!(
        PriorityConcurrencyLimit::with_reservations(1, 2, [1, 1, 1]),
        Err(AdmissionError::InvalidReservations)
    ));
    assert!(matches!(
        PriorityConcurrencyLimit::with_reservations(1, usize::MAX, [usize::MAX, 1, 0]),
        Err(AdmissionError::InvalidReservations)
    ));
}
