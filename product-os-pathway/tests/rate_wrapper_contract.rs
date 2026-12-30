use product_os_pathway::{
    service_fn, AdmissionPolicy, ConcurrencyLimit, ConcurrencyWrapper, ExecutionError, FixedWindow,
    RateControl, RateError, RateExecutionError, RateLimitWrapper, RateOutcome, RequestContext,
    Service, ServiceBuilder,
};
use std::{
    convert::Infallible,
    future::{pending, ready, Future},
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
    task::{Context, Waker},
    time::Duration,
};

#[tokio::test]
async fn configured_order_determines_charge_on_concurrency_rejection() {
    let context = RequestContext::new();
    for rate_outer in [true, false] {
        let limit = ConcurrencyLimit::new(1, 0).unwrap();
        let held = limit.try_acquire(1).unwrap();
        let rate = FixedWindow::new(1, Duration::from_secs(60)).unwrap();
        let calls = Arc::new(AtomicUsize::new(0));
        let handler_calls = calls.clone();
        let handler = service_fn(move |()| {
            handler_calls.fetch_add(1, Ordering::SeqCst);
            ready(Ok::<_, Infallible>(()))
        });
        if rate_outer {
            let service = ServiceBuilder::new()
                .wrap(RateLimitWrapper::new(rate.clone(), 1))
                .wrap(ConcurrencyWrapper::new(
                    limit.clone(),
                    1,
                    AdmissionPolicy::Reject,
                ))
                .build(handler);
            assert_eq!(
                service.execute((), &context).await,
                Err(RateExecutionError::Inner(ExecutionError::Overloaded))
            );
            assert!(matches!(
                rate.try_acquire(1),
                Ok(RateOutcome::Limited { .. })
            ));
        } else {
            let service = ServiceBuilder::new()
                .wrap(ConcurrencyWrapper::new(
                    limit.clone(),
                    1,
                    AdmissionPolicy::Reject,
                ))
                .wrap(RateLimitWrapper::new(rate.clone(), 1))
                .build(handler);
            assert_eq!(
                service.execute((), &context).await,
                Err(ExecutionError::Overloaded)
            );
            assert!(matches!(
                rate.try_acquire(1),
                Ok(RateOutcome::Granted { .. })
            ));
        }
        assert_eq!(calls.load(Ordering::SeqCst), 0);
        drop(held);
    }
}

#[derive(Clone)]
struct CountingRate(Arc<AtomicUsize>);
impl RateControl for CountingRate {
    fn try_acquire(&self, _: u64) -> Result<RateOutcome, RateError> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Ok(RateOutcome::Granted { remaining: 0 })
    }
}

#[test]
fn pending_execution_charges_once_and_drop_does_not_refund() {
    let count = Arc::new(AtomicUsize::new(0));
    let service = ServiceBuilder::new()
        .wrap(RateLimitWrapper::new(CountingRate(count.clone()), 1))
        .build(service_fn(|()| pending::<Result<(), Infallible>>()));
    let context = RequestContext::new();
    {
        let _unpolled = service.execute((), &context);
    }
    assert_eq!(count.load(Ordering::SeqCst), 0);
    let mut future = Box::pin(service.execute((), &context));
    let mut cx = Context::from_waker(Waker::noop());
    assert!(future.as_mut().poll(&mut cx).is_pending());
    assert!(future.as_mut().poll(&mut cx).is_pending());
    drop(future);
    assert_eq!(count.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn invalid_cost_and_inner_failure_are_distinct() {
    let rate = FixedWindow::new(2, Duration::from_secs(60)).unwrap();
    let bad = ServiceBuilder::new()
        .wrap(RateLimitWrapper::new(rate.clone(), 0))
        .build(service_fn(|()| ready(Err::<(), _>("inner"))));
    assert_eq!(
        bad.execute((), &RequestContext::new()).await,
        Err(RateExecutionError::Rate(RateError::ZeroCost))
    );
    let good = ServiceBuilder::new()
        .wrap(RateLimitWrapper::new(rate, 1))
        .build(service_fn(|()| ready(Err::<(), _>("inner"))));
    assert_eq!(
        good.execute((), &RequestContext::new()).await,
        Err(RateExecutionError::Inner("inner"))
    );
}
