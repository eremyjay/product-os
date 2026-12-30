use product_os_pathway::{recover, service_fn, RequestContext, Service, ServiceBuilder};
use std::{
    cell::Cell,
    future::{pending, Future},
    task::{Context, Waker},
};

#[tokio::test]
async fn recovery_maps_errors_but_leaves_success_untouched() {
    let maps = Cell::new(0);
    let service = ServiceBuilder::new()
        .wrap(recover(|error: &'static str| {
            maps.set(maps.get() + 1);
            error.len()
        }))
        .build(service_fn(|fail: bool| async move {
            if fail {
                Err("failure")
            } else {
                Ok(42)
            }
        }));
    let context = RequestContext::new();
    assert_eq!(service.execute(false, &context).await.unwrap(), 42);
    assert_eq!(maps.get(), 0);
    assert_eq!(service.execute(true, &context).await.unwrap(), 7);
    assert_eq!(maps.get(), 1);
}

#[test]
fn dropping_pending_work_does_not_invoke_recovery() {
    let maps = Cell::new(0);
    let service = ServiceBuilder::new()
        .wrap(recover(|_: ()| {
            maps.set(maps.get() + 1);
            0
        }))
        .build(service_fn(|_: ()| pending::<Result<usize, ()>>()));
    let context = RequestContext::new();
    let mut future = Box::pin(service.execute((), &context));
    let mut cx = Context::from_waker(Waker::noop());
    assert!(future.as_mut().poll(&mut cx).is_pending());
    drop(future);
    assert_eq!(maps.get(), 0);
}
