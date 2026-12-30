use product_os_pathway::{TenantError, TenantLimit};
use std::{
    future::{pending, Future},
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc, Barrier,
    },
    task::{Context, Waker},
};

#[test]
fn global_tenant_and_table_bounds_are_independent() {
    let limit = TenantLimit::new(3, 2, 2, 16).unwrap();
    let first = limit.try_acquire("alice", 2).unwrap();
    assert!(matches!(
        limit.try_acquire("alice", 1),
        Err(TenantError::TenantOverloaded)
    ));
    let second = limit.try_acquire("bob", 1).unwrap();
    assert!(matches!(
        limit.try_acquire("charlie", 1),
        Err(TenantError::GlobalOverloaded)
    ));
    assert_eq!(limit.available(), 0);
    assert_eq!(limit.tenant_used("alice"), 2);
    assert_eq!(limit.tenant_used("bob"), 1);
    drop(second);
    assert_eq!(limit.active_tenants(), 1);
    drop(first);
    assert_eq!(limit.active_tenants(), 0);
    assert_eq!(limit.available(), 3);

    let table = TenantLimit::new(4, 2, 1, 16).unwrap();
    let hold = table.try_acquire("alice", 1).unwrap();
    assert!(matches!(
        table.try_acquire("bob", 1),
        Err(TenantError::TenantTableFull)
    ));
    assert_eq!(table.available(), 3);
    drop(hold);
    assert!(table.try_acquire("bob", 1).is_ok());
}

#[test]
fn idle_tenants_are_removed_during_churn_and_debug_is_redacted() {
    let limit = TenantLimit::new(2, 1, 1, 32).unwrap();
    for index in 0..2_000 {
        let tenant = format!("sensitive-{index}");
        let permit = limit.try_acquire(&tenant, 1).unwrap();
        assert!(!format!("{limit:?} {permit:?}").contains(&tenant));
        drop(permit);
        assert_eq!(limit.active_tenants(), 0);
    }
    assert_eq!(limit.available(), 2);
}

#[test]
fn invalid_requests_do_not_allocate_entries_and_close_keeps_existing_permits() {
    assert!(matches!(
        TenantLimit::new(0, 1, 1, 1),
        Err(TenantError::ZeroCapacity)
    ));
    assert!(matches!(
        TenantLimit::new(1, 1, 0, 1),
        Err(TenantError::ZeroTenantLimit)
    ));
    assert!(matches!(
        TenantLimit::new(1, 1, 1, 0),
        Err(TenantError::ZeroKeyLimit)
    ));
    let limit = TenantLimit::new(2, 1, 1, 2).unwrap();
    assert!(matches!(
        limit.try_acquire("", 1),
        Err(TenantError::EmptyTenant)
    ));
    assert!(matches!(
        limit.try_acquire("€", 1),
        Err(TenantError::TenantKeyTooLong)
    ));
    assert!(matches!(
        limit.try_acquire("a", 0),
        Err(TenantError::ZeroWeight)
    ));
    assert!(matches!(
        limit.try_acquire("a", 2),
        Err(TenantError::WeightExceedsCapacity)
    ));
    assert_eq!(limit.active_tenants(), 0);
    let hold = limit.try_acquire("é", 1).unwrap();
    limit.close();
    assert!(matches!(
        limit.try_acquire("é", 1),
        Err(TenantError::Closed)
    ));
    drop(hold);
    assert_eq!(limit.active_tenants(), 0);
    assert_eq!(limit.available(), 2);
}

#[test]
fn scope_releases_both_quotas_when_dropped() {
    let limit = TenantLimit::new(1, 1, 1, 10).unwrap();
    let permit = limit.try_acquire("alice", 1).unwrap();
    let mut future = Box::pin(permit.scope(pending::<()>()));
    assert!(future
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
        .is_pending());
    drop(future);
    assert_eq!(limit.available(), 1);
    assert_eq!(limit.active_tenants(), 0);
}

#[test]
fn concurrent_tenants_never_exceed_global_or_individual_capacity() {
    let limit = TenantLimit::new(5, 2, 4, 8).unwrap();
    let global = Arc::new(AtomicUsize::new(0));
    let tenant_counts: Arc<Vec<AtomicUsize>> =
        Arc::new((0..4).map(|_| AtomicUsize::new(0)).collect());
    let barrier = Arc::new(Barrier::new(8));
    let mut threads = Vec::new();
    for index in 0..8 {
        let (limit, global, tenant_counts, barrier) = (
            limit.clone(),
            global.clone(),
            tenant_counts.clone(),
            barrier.clone(),
        );
        threads.push(std::thread::spawn(move || {
            let tenant = format!("t{}", index % 4);
            barrier.wait();
            for _ in 0..1_000 {
                match limit.try_acquire(&tenant, 1) {
                    Ok(permit) => {
                        let all = global.fetch_add(1, Ordering::SeqCst) + 1;
                        let own = tenant_counts[index % 4].fetch_add(1, Ordering::SeqCst) + 1;
                        assert!(all <= 5);
                        assert!(own <= 2);
                        std::thread::yield_now();
                        tenant_counts[index % 4].fetch_sub(1, Ordering::SeqCst);
                        global.fetch_sub(1, Ordering::SeqCst);
                        drop(permit);
                    }
                    Err(TenantError::GlobalOverloaded | TenantError::TenantOverloaded) => {}
                    Err(error) => panic!("unexpected rejection: {error}"),
                }
            }
        }));
    }
    for thread in threads {
        thread.join().unwrap();
    }
    assert_eq!(global.load(Ordering::SeqCst), 0);
    assert_eq!(limit.available(), 5);
    assert_eq!(limit.active_tenants(), 0);
}
