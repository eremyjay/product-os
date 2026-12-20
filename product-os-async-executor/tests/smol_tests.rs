#![cfg(feature = "exec_smol")]

use product_os_async_executor::{Executor, ExecutorPerform, SmolExecutor, Timer};

#[test]
fn test_smol_executor_context() {
    smol::block_on(async {
        let executor = SmolExecutor::context().await;
        assert!(executor.is_ok());
    });
}

#[test]
fn test_smol_executor_spawn_in_context() {
    smol::block_on(async {
        let result = SmolExecutor::spawn_in_context(async { 42 }).await;
        assert!(result.is_ok());
    });
}

#[test]
fn test_smol_executor_spawn_from_executor() {
    smol::block_on(async {
        let executor = SmolExecutor::context().await.unwrap();
        let result = SmolExecutor::spawn_from_executor(&executor, async { "test" }).await;
        assert!(result.is_ok());
    });
}

#[test]
fn test_smol_timer_once() {
    smol::block_on(async {
        let mut timer = SmolExecutor::once(100).await;
        let _elapsed = timer.tick().await;
    });
}

#[test]
fn test_smol_timer_interval() {
    smol::block_on(async {
        let mut timer = SmolExecutor::interval(50).await;
        let _first_tick = timer.tick().await;
        let _second_tick = timer.tick().await;
    });
}

#[test]
fn test_smol_timer_cancel() {
    smol::block_on(async {
        let mut timer = SmolExecutor::interval(100).await;
        timer.cancel().await;
    });
}

#[test]
fn test_smol_executor_clone() {
    smol::block_on(async {
        let executor = SmolExecutor::context().await.unwrap();
        let _cloned = executor.clone();
    });
}

#[test]
fn test_smol_sync_operations() {
    let executor = SmolExecutor::context_sync();
    assert!(executor.is_ok());

    let result = SmolExecutor::spawn_in_context_sync(async { 99 });
    assert!(result.is_ok());
}

#[test]
fn test_smol_timer_sync() {
    let _timer = SmolExecutor::once_sync(100);
    let _timer2 = SmolExecutor::interval_sync(50);
}

#[test]
fn test_smol_multiple_spawns() {
    smol::block_on(async {
        for i in 0..5 {
            let result = SmolExecutor::spawn_in_context(async move { i * 3 }).await;
            assert!(result.is_ok());
        }
    });
}

#[test]
fn test_smol_set_context() {
    smol::block_on(async {
        let mut executor = SmolExecutor::context().await.unwrap();
        let new_executor = smol::Executor::new();
        executor.set_context(new_executor).await;

        let _ = executor.get_executor().await;
    });
}

#[test]
fn test_smol_enter_context() {
    smol::block_on(async {
        let executor = SmolExecutor::context().await.unwrap();
        executor.enter_context().await;
        // Should not panic (was previously todo!(), now a no-op)
    });
}

#[test]
fn test_smol_timer_zero_duration() {
    smol::block_on(async {
        let mut timer = SmolExecutor::interval(0).await;
        let _tick = timer.tick().await;
        // Zero duration should not panic
    });
}

#[cfg(feature = "hyper_executor")]
#[test]
fn test_smol_hyper_executor() {
    use hyper::rt::Executor as HyperExecutor;

    smol::block_on(async {
        let executor = SmolExecutor::context().await.unwrap();
        executor.execute(async {
            smol::Timer::after(std::time::Duration::from_millis(10)).await;
        });
    });
}
