use product_os_pathway::{
    service_fn, AdmissionPolicy, AttemptBudget, ConcurrencyLimit, ConcurrencyWrapper, HedgeError,
    HedgeWrapper, NeverReplay, RequestContext, SendHedgeWrapper, Service, ServiceBuilder, Timer,
};
use std::{
    cell::Cell,
    future::{pending, ready, Future, Ready},
    rc::Rc,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
    task::{Context, Waker},
    time::{Duration, Instant},
};

#[derive(Clone, Copy)]
struct Immediate;
impl Timer for Immediate {
    type Sleep<'a> = Ready<()>;
    fn sleep_until(&self, _: Instant) -> Self::Sleep<'_> {
        ready(())
    }
}

#[tokio::test]
async fn local_wrapper_supports_non_send_services_and_shares_budget_across_clones() {
    let calls = Rc::new(Cell::new(0));
    let inner = service_fn({
        let calls = calls.clone();
        move |value: usize| {
            calls.set(calls.get() + 1);
            async move { Ok::<_, ()>(value) }
        }
    });
    let budget = AttemptBudget::new(2);
    let service = ServiceBuilder::new()
        .wrap(HedgeWrapper::new(
            Immediate,
            NeverReplay,
            budget.clone(),
            Duration::ZERO,
        ))
        .build(inner);
    let clone = service.clone();
    let context = RequestContext::new();
    assert_eq!(service.execute(1, &context).await, Ok(1));
    assert_eq!(clone.execute(2, &context).await, Ok(2));
    assert_eq!(
        clone.execute(3, &context).await,
        Err(HedgeError::BudgetExhausted)
    );
    assert_eq!(calls.get(), 2);
    assert_eq!(budget.remaining(), 0);
}

#[test]
fn hedge_outside_bulkhead_charges_rejected_backup_and_releases_capacity_on_drop() {
    let calls = Cell::new(0);
    let inner = service_fn(|_: ()| {
        calls.set(calls.get() + 1);
        pending::<Result<(), ()>>()
    });
    let limit = ConcurrencyLimit::new(1, 0).unwrap();
    let budget = AttemptBudget::new(2);
    let service = ServiceBuilder::new()
        .wrap(HedgeWrapper::new(
            Immediate,
            |_: &()| Some(()),
            budget.clone(),
            Duration::ZERO,
        ))
        .wrap(ConcurrencyWrapper::new(
            limit.clone(),
            1,
            AdmissionPolicy::Reject,
        ))
        .build(inner);
    let context = RequestContext::new();
    let mut future = Box::pin(service.execute((), &context));
    let mut cx = Context::from_waker(Waker::noop());
    assert!(future.as_mut().poll(&mut cx).is_pending());
    assert_eq!(calls.get(), 1);
    assert_eq!(budget.remaining(), 0);
    assert_eq!(limit.available(), 0);
    drop(future);
    assert_eq!(limit.available(), 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn send_wrapper_runs_on_a_multithread_executor_and_recovers_from_primary_error() {
    let calls = Arc::new(AtomicUsize::new(0));
    let inner = service_fn({
        let calls = calls.clone();
        move |_: ()| {
            let attempt = calls.fetch_add(1, Ordering::SeqCst);
            async move {
                if attempt == 0 {
                    Err("primary")
                } else {
                    Ok(7)
                }
            }
        }
    });
    let budget = AttemptBudget::new(2);
    let service = ServiceBuilder::new()
        .wrap(SendHedgeWrapper::new(
            Immediate,
            |_: &()| Some(()),
            budget.clone(),
            Duration::ZERO,
        ))
        .build(inner);
    let result = tokio::spawn(async move { service.execute((), &RequestContext::new()).await })
        .await
        .unwrap();
    assert_eq!(result, Ok(7));
    assert_eq!(calls.load(Ordering::SeqCst), 2);
    assert_eq!(budget.remaining(), 0);
}
