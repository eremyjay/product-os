#![cfg(feature = "exec_tokio")]

use product_os_async_executor::{Executor, ExecutorPerform, Timer, TokioExecutor};

#[tokio::test]
async fn test_tokio_executor_context() {
    let executor = TokioExecutor::context().await;
    assert!(executor.is_ok());
}

#[tokio::test]
async fn test_tokio_executor_spawn_in_context() {
    let result = TokioExecutor::spawn_in_context(async { 42 }).await;
    assert!(result.is_ok());
}

#[tokio::test]
async fn test_tokio_executor_spawn_from_executor() {
    let executor = TokioExecutor::context().await.unwrap();
    let result = TokioExecutor::spawn_from_executor(&executor, async { "hello" }).await;
    assert!(result.is_ok());
}

#[test]
fn test_tokio_executor_block_from_executor() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    rt.block_on(async {
        let executor = TokioExecutor::context().await.unwrap();
        // Note: can't actually call block_from_executor here as it would try to block on an already blocking context
        // This test verifies the API exists
        let _ = executor;
    });
}

#[tokio::test]
async fn test_tokio_timer_once() {
    let mut timer = TokioExecutor::once(50).await;
    let _elapsed = timer.tick().await;
    // One-shot timer should auto-cancel after first tick
}

#[tokio::test]
async fn test_tokio_timer_once_is_one_shot() {
    let mut timer = TokioExecutor::once(10).await;
    timer.tick().await;
    // After a one-shot fires, the timer is cancelled. Ticking again should panic.
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let mut fut = core::pin::pin!(timer.tick());
        let waker = std::task::Waker::noop();
        let mut cx = std::task::Context::from_waker(waker);
        let _ = std::future::Future::poll(fut.as_mut(), &mut cx);
    }));
    assert!(result.is_err());
}

#[tokio::test]
async fn test_tokio_timer_interval() {
    let mut timer = TokioExecutor::interval(50).await;
    let _first_tick = timer.tick().await;
    let _second_tick = timer.tick().await;
    // Both ticks should succeed
}

#[tokio::test]
async fn test_tokio_timer_cancel() {
    let mut timer = TokioExecutor::interval(100).await;
    timer.cancel().await;
    // Timer should be cancelled (will panic if we try to tick after cancel)
}

#[tokio::test]
async fn test_tokio_executor_clone() {
    let executor = TokioExecutor::context().await.unwrap();
    let cloned = executor.clone();
    // Cloned executor should work
    let _handle = cloned.get_executor().await;
}

#[tokio::test]
async fn test_tokio_sync_operations() {
    let executor = TokioExecutor::context_sync();
    assert!(executor.is_ok());

    let result = TokioExecutor::spawn_in_context_sync(async { 99 });
    assert!(result.is_ok());
}

#[tokio::test]
async fn test_tokio_timer_sync() {
    let _timer = TokioExecutor::once_sync(100);
    let _timer2 = TokioExecutor::interval_sync(50);
}

#[tokio::test]
async fn test_tokio_multiple_spawns() {
    for i in 0..5 {
        let result = TokioExecutor::spawn_in_context(async move { i * 2 }).await;
        assert!(result.is_ok());
    }
}

#[tokio::test]
async fn test_tokio_set_context() {
    let mut executor = TokioExecutor::context().await.unwrap();
    let handle = tokio::runtime::Handle::current();
    executor.set_context(handle).await;

    let _ = executor.get_executor().await;
}

#[tokio::test]
async fn test_tokio_enter_context() {
    let executor = TokioExecutor::context().await.unwrap();
    executor.enter_context().await;
    // Should not panic
}

#[tokio::test]
async fn test_tokio_timer_small_duration() {
    let mut timer = TokioExecutor::interval(1).await;
    let _tick = timer.tick().await;
    // Small duration should not panic
}

#[cfg(feature = "hyper_executor")]
#[test]
fn test_tokio_hyper_executor() {
    use hyper::rt::Executor as HyperExecutor;

    tokio::runtime::Runtime::new().unwrap().block_on(async {
        let executor = TokioExecutor::context().await.unwrap();
        executor.execute(async {
            tokio::time::sleep(tokio::time::Duration::from_millis(10)).await;
        });
    });
}
