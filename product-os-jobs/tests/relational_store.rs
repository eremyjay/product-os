#![cfg(feature = "relational-sqlite-tests")]

use chrono::{Duration, Utc};
use product_os_jobs::coordination::{
    Admission, CoordinatedScheduler, CoordinatedSchedulerStore, DispatchIntent,
    IdempotentDispatcher,
};
use product_os_jobs::{
    DispatchReceipt, JobDispatcher, JobSpec, LeaseManager, RelationalSchedulerStore, ScheduleSpec,
    ScheduledRun, ScheduledRunStatus, SchedulerEngine, SchedulerStore, SystemClock, TriggerSpec,
};
use product_os_store::{ProductOSRelationalStore, RelationalKind, RelationalStore};

fn config(path: &std::path::Path) -> RelationalStore {
    RelationalStore {
        enabled: true,
        kind: RelationalKind::Sqlite,
        host: String::new(),
        port: 0,
        secure: false,
        db_name: path.to_string_lossy().into_owned(),
        username: None,
        password: None,
        pool_size: 1,
        default_limit: 100,
        default_offset: 0,
        prefix: None,
        connection_url: None,
    }
}

fn connect(path: &std::path::Path) -> RelationalSchedulerStore {
    RelationalSchedulerStore::new(ProductOSRelationalStore::try_new(&config(path)).unwrap())
        .unwrap()
}

#[test]
fn persists_schedules_runs_and_arbitrary_payloads_across_connections() {
    let database = tempfile::NamedTempFile::new().unwrap();
    let first = connect(database.path());
    let second = connect(database.path());
    let mut job = JobSpec::new("test", serde_json::json!({"text": "quote ' \\ 日本語"}));
    job.idempotency_key = Some("key ' \\ 日本語".into());
    let schedule = ScheduleSpec::new("test", TriggerSpec::Interval { seconds: 60 }, job);
    first.save_schedule(&schedule).unwrap();
    assert_eq!(
        second.load_schedule(schedule.id).unwrap(),
        Some(schedule.clone())
    );
    let run = ScheduledRun::from_schedule(&schedule, Utc::now() - Duration::seconds(1));
    first.enqueue_run(&run).unwrap();
    assert_eq!(second.load_run(run.id).unwrap(), Some(run.clone()));
    assert_eq!(
        second.find_by_idempotency_key("key ' \\ 日本語").unwrap(),
        Some(run)
    );
    assert_eq!(second.load_ready_runs(Utc::now(), 10).unwrap().len(), 1);
}

#[test]
fn concurrent_claims_are_exclusive_and_stale_release_is_ignored() {
    let database = tempfile::NamedTempFile::new().unwrap();
    let first = connect(database.path());
    let second = connect(database.path());
    let now = Utc::now();
    let schedule = ScheduleSpec::new(
        "test",
        TriggerSpec::Interval { seconds: 60 },
        JobSpec::new("test", serde_json::json!({})),
    );
    let run = ScheduledRun::from_schedule(&schedule, now - Duration::seconds(1));
    first.enqueue_run(&run).unwrap();
    let barrier = std::sync::Arc::new(std::sync::Barrier::new(2));
    let id = run.id;
    let other_barrier = barrier.clone();
    let other = std::thread::spawn(move || {
        other_barrier.wait();
        second
            .try_claim(id, "second", now, now + Duration::minutes(1))
            .unwrap()
    });
    barrier.wait();
    let claim = first
        .try_claim(id, "first", now, now + Duration::minutes(1))
        .unwrap();
    let other_claim = other.join().unwrap();
    assert_ne!(claim.is_some(), other_claim.is_some());
    let original = claim.or(other_claim).unwrap();
    let later = now + Duration::minutes(2);
    let replacement = first
        .try_claim(id, "replacement", later, later + Duration::minutes(1))
        .unwrap()
        .unwrap();
    first.release_claim(&original).unwrap();
    assert_eq!(
        first.load_lease(id).unwrap().unwrap().holder,
        replacement.holder
    );
    first.release_claim(&replacement).unwrap();
    assert!(first.load_lease(id).unwrap().is_none());
}

struct Dispatcher;

impl JobDispatcher for Dispatcher {
    fn dispatch(&self, run: &ScheduledRun) -> product_os_jobs::Result<DispatchReceipt> {
        Ok(DispatchReceipt {
            run_id: run.id,
            execution_id: uuid::Uuid::new_v4(),
        })
    }
}

#[test]
fn scheduler_dispatches_and_persists_status() {
    let database = tempfile::NamedTempFile::new().unwrap();
    let store = connect(database.path());
    let observer = connect(database.path());
    let engine = SchedulerEngine::new(SystemClock, store.clone(), Dispatcher, store);
    let run = engine
        .submit_job(JobSpec::new("test", serde_json::json!({})))
        .unwrap();
    assert_eq!(engine.dispatch_ready_runs(10).unwrap().len(), 1);
    assert_eq!(
        observer.load_run(run.id).unwrap().unwrap().status,
        ScheduledRunStatus::Dispatched
    );
    assert!(observer
        .try_claim(
            run.id,
            "other",
            Utc::now(),
            Utc::now() + Duration::minutes(1)
        )
        .unwrap()
        .is_none());
}

#[derive(Default)]
struct DeduplicatingDispatcher(std::sync::Mutex<std::collections::HashMap<String, uuid::Uuid>>);

impl IdempotentDispatcher for DeduplicatingDispatcher {
    fn deliver(&self, intent: &DispatchIntent) -> product_os_jobs::Result<uuid::Uuid> {
        Ok(*self
            .0
            .lock()
            .unwrap()
            .entry(intent.idempotency_key())
            .or_insert_with(uuid::Uuid::new_v4))
    }

    fn may_retry_failure(
        &self,
        _run: &ScheduledRun,
        _outcome: &product_os_jobs::JobOutcome,
    ) -> bool {
        true
    }
}

#[test]
fn coordinated_schedulers_reconcile_once_and_complete_once() {
    let database = tempfile::NamedTempFile::new().unwrap();
    let first = connect(database.path());
    let second = connect(database.path());
    let mut schedule = ScheduleSpec::new(
        "interval",
        TriggerSpec::Interval { seconds: 60 },
        JobSpec::new("test", serde_json::json!({})),
    );
    schedule.next_run_at = Some(Utc::now() - Duration::seconds(1));
    schedule.misfire_policy = product_os_jobs::MisfirePolicy::RunOnceNow;
    first.put_schedule(&schedule).unwrap();
    let barrier = std::sync::Arc::new(std::sync::Barrier::new(2));
    let other_barrier = barrier.clone();
    let other_store = second.clone();
    let other = std::thread::spawn(move || {
        let engine = CoordinatedScheduler::new(
            SystemClock,
            other_store,
            DeduplicatingDispatcher::default(),
            "second",
        );
        other_barrier.wait();
        engine
            .reconcile(product_os_jobs::ReconcileOptions::runtime(10))
            .unwrap()
            .emitted
            .len()
    });
    let engine = CoordinatedScheduler::new(
        SystemClock,
        first.clone(),
        DeduplicatingDispatcher::default(),
        "first",
    );
    barrier.wait();
    let emitted = engine
        .reconcile(product_os_jobs::ReconcileOptions::runtime(10))
        .unwrap()
        .emitted
        .len();
    assert_eq!(emitted + other.join().unwrap(), 1);
    assert_eq!(first.load_runs().unwrap().len(), 1);
    assert_eq!(engine.prepare(10, Duration::minutes(1)).unwrap(), 1);
    assert_eq!(
        second
            .prepare_dispatch(
                first.load_runs().unwrap()[0].id,
                Utc::now(),
                "second",
                Duration::minutes(1)
            )
            .unwrap(),
        false
    );
    let intent = second
        .take_dispatch(Duration::seconds(30))
        .unwrap()
        .unwrap();
    let execution_id = engine.dispatcher.deliver(&intent).unwrap();
    assert!(second.acknowledge_dispatch(&intent, execution_id).unwrap());
    assert!(!first.acknowledge_dispatch(&intent, execution_id).unwrap());
    let outcome = product_os_jobs::JobOutcome {
        job_id: execution_id,
        success: true,
        result: None,
        error: None,
    };
    assert!(engine
        .complete(&intent.claim, execution_id, &outcome)
        .unwrap());
    assert!(!engine
        .complete(&intent.claim, execution_id, &outcome)
        .unwrap());
    assert_eq!(
        second
            .schedule_snapshot(schedule.id)
            .unwrap()
            .unwrap()
            .schedule
            .stats
            .completed_runs,
        1
    );
}

#[test]
fn expired_claim_cannot_complete_or_acknowledge_after_recovery() {
    let database = tempfile::NamedTempFile::new().unwrap();
    let first = connect(database.path());
    let second = connect(database.path());
    let engine = CoordinatedScheduler::new(
        SystemClock,
        first.clone(),
        DeduplicatingDispatcher::default(),
        "first",
    );
    let run = engine
        .submit(JobSpec::new("test", serde_json::json!({})), 10)
        .unwrap();
    assert!(first
        .prepare_dispatch(run.id, Utc::now(), "first", Duration::milliseconds(100))
        .unwrap());
    let intent = first.take_dispatch(Duration::seconds(5)).unwrap().unwrap();
    let execution_id = engine.dispatcher.deliver(&intent).unwrap();
    std::thread::sleep(std::time::Duration::from_millis(150));
    assert_eq!(second.recover_expired(10).unwrap(), 1);
    assert!(!first.acknowledge_dispatch(&intent, execution_id).unwrap());
    assert!(second
        .prepare_dispatch(run.id, Utc::now(), "second", Duration::minutes(1))
        .unwrap());
    let replacement = second
        .take_dispatch(Duration::seconds(30))
        .unwrap()
        .unwrap();
    assert!(replacement.claim.generation > intent.claim.generation);
    assert_eq!(
        engine.dispatcher.deliver(&replacement).unwrap(),
        execution_id
    );
    assert!(second
        .acknowledge_dispatch(&replacement, execution_id)
        .unwrap());
    let outcome = product_os_jobs::JobOutcome {
        job_id: execution_id,
        success: true,
        result: None,
        error: None,
    };
    assert!(!engine
        .complete(&intent.claim, execution_id, &outcome)
        .unwrap());
    assert!(engine
        .complete(&replacement.claim, execution_id, &outcome)
        .unwrap());
}

#[test]
fn shared_admission_and_outbox_redelivery() {
    let database = tempfile::NamedTempFile::new().unwrap();
    let first = connect(database.path());
    let second = connect(database.path());
    let engine = CoordinatedScheduler::new(
        SystemClock,
        first.clone(),
        DeduplicatingDispatcher::default(),
        "first",
    );
    let mut job = JobSpec::new("test", serde_json::json!({}));
    job.idempotency_key = Some("same".into());
    let run = engine.submit(job.clone(), 1).unwrap();
    let mut duplicate = run.clone();
    duplicate.id = uuid::Uuid::new_v4();
    assert_eq!(second.admit(&duplicate, 1).unwrap(), Admission::Duplicate);
    assert!(first
        .prepare_dispatch(run.id, Utc::now(), "first", Duration::minutes(1))
        .unwrap());
    let intent = first
        .take_dispatch(Duration::milliseconds(100))
        .unwrap()
        .unwrap();
    let execution = engine.dispatcher.deliver(&intent).unwrap();
    // Simulate a relay crash after delivery, before recording the receipt.
    std::thread::sleep(std::time::Duration::from_millis(150));
    let retry = second
        .take_dispatch(Duration::seconds(30))
        .unwrap()
        .unwrap();
    assert_ne!(intent.delivery_token, retry.delivery_token);
    assert_eq!(engine.dispatcher.deliver(&retry).unwrap(), execution);
    assert!(!first.acknowledge_dispatch(&intent, execution).unwrap());
    assert!(second.acknowledge_dispatch(&retry, execution).unwrap());
}

#[test]
fn reconciliation_rolls_back_all_writes_on_failure() {
    use product_os_jobs::coordination::ReconciliationCommit;
    let database = tempfile::NamedTempFile::new().unwrap();
    let store = connect(database.path());
    let schedule = ScheduleSpec::new(
        "test",
        TriggerSpec::Interval { seconds: 60 },
        JobSpec::new("test", serde_json::json!({})),
    );
    store.put_schedule(&schedule).unwrap();
    let snapshot = store.schedule_snapshot(schedule.id).unwrap().unwrap();
    let now = Utc::now();
    let first = ScheduledRun::from_schedule(&schedule, now);
    let mut duplicate_id = first.clone();
    duplicate_id.available_at += Duration::seconds(1);
    let mut updated = schedule.clone();
    updated.next_run_at = Some(now + Duration::minutes(1));
    let commit = ReconciliationCommit {
        expected_revision: snapshot.revision,
        schedule: updated,
        occurrences: vec![first.available_at, duplicate_id.available_at],
        runs: vec![first.clone(), duplicate_id],
    };
    assert!(store.commit_reconciliation(&commit).is_err());
    let after = store.schedule_snapshot(schedule.id).unwrap().unwrap();
    assert_eq!(after.revision, snapshot.revision);
    assert_eq!(after.schedule, schedule);
    assert!(store.load_runs().unwrap().is_empty());
    let retry = ReconciliationCommit {
        expected_revision: snapshot.revision,
        schedule: commit.schedule,
        occurrences: vec![first.available_at],
        runs: vec![first],
    };
    assert!(store.commit_reconciliation(&retry).unwrap());
}

#[test]
fn concurrency_limits_and_renewals_are_shared_and_fenced() {
    let database = tempfile::NamedTempFile::new().unwrap();
    let first = connect(database.path());
    let second = connect(database.path());
    let engine = CoordinatedScheduler::new(
        SystemClock,
        first.clone(),
        DeduplicatingDispatcher::default(),
        "first",
    );
    let mut job = JobSpec::new("test", serde_json::json!({}));
    job.concurrency_policy = Some(product_os_jobs::ConcurrencyPolicy {
        key: Some("shared".into()),
        max_concurrent_runs: 1,
    });
    let one = engine.submit(job.clone(), 10).unwrap();
    let two = engine.submit(job, 10).unwrap();
    assert!(first
        .prepare_dispatch(one.id, Utc::now(), "first", Duration::minutes(1))
        .unwrap());
    assert!(!second
        .prepare_dispatch(two.id, Utc::now(), "second", Duration::minutes(1))
        .unwrap());
    let intent = first.take_dispatch(Duration::seconds(30)).unwrap().unwrap();
    assert!(second
        .renew_claim(&intent.claim, Duration::minutes(2))
        .unwrap());
    let mut stale = intent.claim.clone();
    stale.generation += 1;
    assert!(!second.renew_claim(&stale, Duration::minutes(2)).unwrap());
    let execution_id = engine.dispatcher.deliver(&intent).unwrap();
    assert!(first.acknowledge_dispatch(&intent, execution_id).unwrap());
    let outcome = product_os_jobs::JobOutcome {
        job_id: execution_id,
        success: true,
        result: None,
        error: None,
    };
    assert!(engine
        .complete(&intent.claim, execution_id, &outcome)
        .unwrap());
    assert!(second
        .prepare_dispatch(two.id, Utc::now(), "second", Duration::minutes(1))
        .unwrap());
}

#[test]
fn cancellation_invalidates_dispatched_claim() {
    let database = tempfile::NamedTempFile::new().unwrap();
    let store = connect(database.path());
    let engine = CoordinatedScheduler::new(
        SystemClock,
        store.clone(),
        DeduplicatingDispatcher::default(),
        "worker",
    );
    let run = engine
        .submit(JobSpec::new("test", serde_json::json!({})), 10)
        .unwrap();
    assert!(store
        .prepare_dispatch(run.id, Utc::now(), "worker", Duration::minutes(1))
        .unwrap());
    let intent = store.take_dispatch(Duration::seconds(30)).unwrap().unwrap();
    let execution_id = engine.dispatcher.deliver(&intent).unwrap();
    assert!(store.acknowledge_dispatch(&intent, execution_id).unwrap());
    assert!(engine.cancel(run.id).unwrap());
    assert!(!engine.renew(&intent.claim, Duration::minutes(1)).unwrap());
    let outcome = product_os_jobs::JobOutcome {
        job_id: execution_id,
        success: true,
        result: None,
        error: None,
    };
    assert!(!engine
        .complete(&intent.claim, execution_id, &outcome)
        .unwrap());
    assert_eq!(
        store.load_run(run.id).unwrap().unwrap().status,
        ScheduledRunStatus::Cancelled
    );
}

#[test]
fn retry_and_followup_are_committed_once() {
    let database = tempfile::NamedTempFile::new().unwrap();
    let store = connect(database.path());
    let engine = CoordinatedScheduler::new(
        SystemClock,
        store.clone(),
        DeduplicatingDispatcher::default(),
        "worker",
    );
    let mut job = JobSpec::new("test", serde_json::json!({}));
    job.retry_policy.max_attempts = 1;
    job.on_complete = Some(Box::new(JobSpec::new("followup", serde_json::json!({}))));
    let original = engine.submit(job, 10).unwrap();
    assert_eq!(engine.prepare(10, Duration::minutes(1)).unwrap(), 1);
    let first = store.take_dispatch(Duration::seconds(30)).unwrap().unwrap();
    let execution = engine.dispatcher.deliver(&first).unwrap();
    assert!(store.acknowledge_dispatch(&first, execution).unwrap());
    let failure = product_os_jobs::JobOutcome {
        job_id: execution,
        success: false,
        result: None,
        error: Some("failed".into()),
    };
    assert!(engine.complete(&first.claim, execution, &failure).unwrap());
    assert!(!engine.complete(&first.claim, execution, &failure).unwrap());
    assert_eq!(
        store.load_run(original.id).unwrap().unwrap().status,
        ScheduledRunStatus::Failed
    );
    assert_eq!(engine.prepare(10, Duration::minutes(1)).unwrap(), 1);
    let retry = store.take_dispatch(Duration::seconds(30)).unwrap().unwrap();
    assert_eq!(retry.run.attempt, 1);
    let execution = engine.dispatcher.deliver(&retry).unwrap();
    assert!(store.acknowledge_dispatch(&retry, execution).unwrap());
    let success = product_os_jobs::JobOutcome {
        job_id: execution,
        success: true,
        result: None,
        error: None,
    };
    assert!(engine.complete(&retry.claim, execution, &success).unwrap());
    assert!(!engine.complete(&retry.claim, execution, &success).unwrap());
    let runs = store.load_runs().unwrap();
    assert_eq!(runs.len(), 3);
    assert_eq!(
        runs.iter().filter(|r| r.job.job_type == "followup").count(),
        1
    );
}
