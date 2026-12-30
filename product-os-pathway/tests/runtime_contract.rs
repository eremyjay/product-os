#![cfg(feature = "tokio-runtime")]

use product_os_pathway::{
    send_from_fn, service_fn, ExecutionError, RequestContext, SendBoxFuture, SendTimeoutWrapper,
    Service, ServiceBuilder, Spawn, TaskError, TimeoutError, Timer, TokioRuntime,
};
use std::{
    future::Future,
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

#[tokio::test(start_paused = true)]
async fn timer_wakes_pending_future_at_deadline() {
    let runtime = TokioRuntime;
    let deadline = tokio::time::Instant::now().into_std() + Duration::from_millis(50);
    let mut sleep = std::pin::pin!(runtime.sleep_until(deadline));
    let counter = Arc::new(Counter(AtomicUsize::new(0)));
    let waker = Waker::from(counter.clone());
    assert!(sleep
        .as_mut()
        .poll(&mut Context::from_waker(&waker))
        .is_pending());
    tokio::time::advance(Duration::from_millis(49)).await;
    assert_eq!(counter.0.load(Ordering::SeqCst), 0);
    tokio::time::advance(Duration::from_millis(2)).await;
    tokio::task::yield_now().await;
    assert!(counter.0.load(Ordering::SeqCst) > 0);
    assert!(matches!(
        sleep.as_mut().poll(&mut Context::from_waker(&waker)),
        Poll::Ready(())
    ));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn spawn_returns_results_and_maps_panics() {
    assert_eq!(TokioRuntime.spawn(async { 42 }).await, Ok(42));
    let failed = TokioRuntime
        .spawn(async { panic!("expected test panic") })
        .await;
    assert_eq!(failed, Err(TaskError::Panicked));
}

struct SendHandler;
impl Service<u32> for SendHandler {
    type Response = u32;
    type Error = &'static str;
    type Future<'a> = std::future::Ready<Result<u32, &'static str>>;
    fn execute<'a>(&'a self, request: u32, _: &'a RequestContext) -> Self::Future<'a>
    where
        u32: 'a,
    {
        std::future::ready(Ok(request + 1))
    }
}

fn send_guard<'a>(
    request: u32,
    context: &'a RequestContext,
    next: &'a SendHandler,
) -> SendBoxFuture<'a, Result<u32, &'static str>> {
    Box::pin(async move {
        if request == 0 {
            Err("rejected")
        } else {
            next.execute(request, context).await
        }
    })
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn sendable_timeout_and_function_wrapper_can_be_spawned() {
    let service = ServiceBuilder::new()
        .wrap(SendTimeoutWrapper::new(
            TokioRuntime,
            Duration::from_secs(1),
        ))
        .wrap(send_from_fn(send_guard))
        .build(SendHandler);
    let task = tokio::spawn(async move {
        let context = RequestContext::new();
        let ok = service.execute(41, &context).await;
        let rejected = service.execute(0, &context).await;
        (ok, rejected)
    });
    let (ok, rejected) = task.await.unwrap();
    assert_eq!(ok, Ok(42));
    assert_eq!(
        rejected,
        Err(TimeoutError::Execution(ExecutionError::Inner("rejected")))
    );
}

#[tokio::test(start_paused = true)]
async fn sendable_timeout_wakes_and_cancels_pending_work() {
    let service = ServiceBuilder::new()
        .wrap(SendTimeoutWrapper::new(
            TokioRuntime,
            Duration::from_millis(20),
        ))
        .build(service_fn(|()| {
            std::future::pending::<Result<(), std::convert::Infallible>>()
        }));
    let task = tokio::spawn(async move { service.execute((), &RequestContext::new()).await });
    tokio::task::yield_now().await;
    tokio::time::advance(Duration::from_millis(25)).await;
    assert_eq!(
        task.await.unwrap(),
        Err(TimeoutError::Execution(ExecutionError::DeadlineExceeded))
    );
}
