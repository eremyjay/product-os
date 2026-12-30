use product_os_pathway::{
    service_fn, AdmissionPolicy, ConcurrencyLimit, ConcurrencyWrapper, ExecutionError,
    RequestContext, Service, ServiceBuilder,
};
use std::{
    convert::Infallible,
    future::{pending, ready, Future},
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
    task::{Context, Waker},
};

#[tokio::test]
async fn rejection_precedes_invocation_and_inner_errors_release_capacity() {
    let limit = ConcurrencyLimit::new(1, 0).unwrap();
    let held = limit.try_acquire(1).unwrap();
    let calls = Arc::new(AtomicUsize::new(0));
    let handler_calls = calls.clone();
    let handler = service_fn(move |()| {
        handler_calls.fetch_add(1, Ordering::SeqCst);
        ready(Err::<(), _>("inner"))
    });
    let service = ServiceBuilder::new()
        .wrap(ConcurrencyWrapper::new(
            limit.clone(),
            1,
            AdmissionPolicy::Reject,
        ))
        .build(handler);
    let context = RequestContext::new();
    assert_eq!(
        service.execute((), &context).await,
        Err(ExecutionError::Overloaded)
    );
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    drop(held);
    assert_eq!(
        service.execute((), &context).await,
        Err(ExecutionError::Inner("inner"))
    );
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert_eq!(limit.available(), 1);
}

#[test]
fn dropping_waiting_or_in_flight_wrapper_future_releases_resources() {
    let limit = ConcurrencyLimit::new(1, 1).unwrap();
    let held = limit.try_acquire(1).unwrap();
    let service = ServiceBuilder::new()
        .wrap(ConcurrencyWrapper::new(
            limit.clone(),
            1,
            AdmissionPolicy::Wait,
        ))
        .build(service_fn(|()| pending::<Result<(), Infallible>>()));
    let context = RequestContext::new();
    let mut cx = Context::from_waker(Waker::noop());
    let mut waiting = Box::pin(service.execute((), &context));
    assert!(waiting.as_mut().poll(&mut cx).is_pending());
    assert_eq!(limit.queued(), 1);
    drop(waiting);
    assert_eq!(limit.queued(), 0);
    drop(held);
    let mut running = Box::pin(service.execute((), &context));
    assert!(running.as_mut().poll(&mut cx).is_pending());
    assert_eq!(limit.available(), 0);
    drop(running);
    assert_eq!(limit.available(), 1);
}
