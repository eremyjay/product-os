//! Performance and chaos-oriented scheduler tests.

use chrono::Utc;
use product_os_jobs::{
    IndexedSchedulerStore, JobSpec, LeaseManager, RunOrigin, ScheduleIndex, ScheduledRun,
    ScheduledRunStatus, SchedulerEngine, SchedulerStore, SystemClock, TriggerSpec,
};
use uuid::Uuid;

struct NoopDispatcher;

impl product_os_jobs::JobDispatcher for NoopDispatcher {
    fn dispatch(
        &self,
        run: &ScheduledRun,
    ) -> product_os_jobs::Result<product_os_jobs::DispatchReceipt> {
        Ok(product_os_jobs::DispatchReceipt {
            run_id: run.id,
            execution_id: Uuid::new_v4(),
        })
    }
}

#[test]
#[ignore = "perf lane: run with cargo test -- --ignored"]
fn indexed_store_ready_runs_scales() {
    let temp = tempfile::tempdir().unwrap();
    let store = IndexedSchedulerStore::open(temp.path()).unwrap();
    let now = Utc::now();
    for index in 0..500u32 {
        let run = ScheduledRun {
            id: Uuid::new_v4(),
            schedule_id: None,
            job: JobSpec::new("agent.instruction", serde_json::json!({ "n": index })),
            available_at: now,
            status: ScheduledRunStatus::Pending,
            attempt: 0,
            dispatched_job_id: None,
            origin: RunOrigin::OnTime,
            completed_at: None,
            error: None,
        };
        store.enqueue_run(&run).unwrap();
    }
    let start = std::time::Instant::now();
    for _ in 0..100 {
        let ready = store.load_ready_runs(now, 32).unwrap();
        assert!(!ready.is_empty());
    }
    assert!(start.elapsed() < std::time::Duration::from_secs(3));
}

#[test]
fn schedule_index_returns_due_without_full_scan() {
    let index = ScheduleIndex::new();
    let now = Utc::now();
    for offset in 0..32 {
        let trigger = TriggerSpec::Interval { seconds: 60 };
        let mut schedule = product_os_jobs::ScheduleSpec::new(
            format!("s-{offset}"),
            trigger,
            JobSpec::new("agent.instruction", serde_json::json!({})),
        );
        schedule.next_run_at = Some(now - chrono::Duration::seconds(offset));
        index.upsert(schedule);
    }
    let due = index.due_schedules(now, 8);
    assert_eq!(due.len(), 8);
}

#[test]
fn dispatch_claims_lease_before_executor_submit() {
    let temp = tempfile::tempdir().unwrap();
    let store = IndexedSchedulerStore::open(temp.path()).unwrap();
    let engine = SchedulerEngine::new(SystemClock, store.clone(), NoopDispatcher, store.clone());
    let run = ScheduledRun {
        id: Uuid::new_v4(),
        schedule_id: None,
        job: JobSpec::new("agent.instruction", serde_json::json!({})),
        available_at: Utc::now(),
        status: ScheduledRunStatus::Pending,
        attempt: 0,
        dispatched_job_id: None,
        origin: RunOrigin::Manual,
        completed_at: None,
        error: None,
    };
    store.enqueue_run(&run).unwrap();
    let dispatched = engine.dispatch_ready_runs(1).unwrap();
    assert_eq!(dispatched.len(), 1);
    assert!(store.load_lease(run.id).unwrap().is_some());
}
