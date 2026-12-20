use chrono::{Duration, TimeZone, Utc};
use product_os_jobs::{
    Clock, ConcurrencyPolicy, FileSchedulerStore, InMemorySchedulerStore, JobDispatcher,
    JobOutcome, JobSpec, LeaseManager, MisfirePolicy, RunOrigin, ScheduleSpec, ScheduledRun,
    ScheduledRunStatus, SchedulerEngine, SchedulerStore, SystemClock, TriggerSpec,
};
use std::sync::{Arc, Mutex};
use uuid::Uuid;

#[derive(Clone, Copy)]
struct FixedClock(chrono::DateTime<Utc>);

impl Clock for FixedClock {
    fn now(&self) -> chrono::DateTime<Utc> {
        self.0
    }
}

#[derive(Clone, Default)]
struct RecordingDispatcher {
    dispatched: Arc<Mutex<Vec<Uuid>>>,
}

impl JobDispatcher for RecordingDispatcher {
    fn dispatch(
        &self,
        run: &ScheduledRun,
    ) -> product_os_jobs::Result<product_os_jobs::DispatchReceipt> {
        self.dispatched.lock().unwrap().push(run.id);
        Ok(product_os_jobs::DispatchReceipt {
            run_id: run.id,
            execution_id: Uuid::new_v4(),
        })
    }

    fn may_retry_failure(&self, run: &ScheduledRun, outcome: &JobOutcome) -> bool {
        !outcome.success && run.job.job_type == "retry-me" && run.job.idempotency_key.is_some()
    }
}

#[test]
fn job_spec_has_defaults() {
    let spec = JobSpec::new("example", serde_json::json!({"hello": "world"}));
    assert_eq!(spec.job_type, "example");
}

#[test]
fn scheduler_reconciles_due_interval_schedule() {
    let now = Utc.with_ymd_and_hms(2026, 3, 29, 10, 0, 0).unwrap();
    let store = InMemorySchedulerStore::new();
    let dispatcher = RecordingDispatcher::default();
    let engine = SchedulerEngine::new(FixedClock(now), store.clone(), dispatcher, store.clone());

    let mut schedule = ScheduleSpec::new(
        "heartbeat",
        TriggerSpec::Interval { seconds: 60 },
        JobSpec::new("heartbeat-job", serde_json::json!({"kind": "heartbeat"})),
    );
    schedule.next_run_at = Some(now - Duration::seconds(5));
    schedule.misfire_policy = MisfirePolicy::RunOnceNow;
    engine.register_schedule(schedule).unwrap();

    let emitted = engine.reconcile_due_schedules(10).unwrap();
    assert_eq!(emitted.len(), 1);
    assert_eq!(emitted[0].job.job_type, "heartbeat-job");

    let ready = store.load_ready_runs(now, 10).unwrap();
    assert_eq!(ready.len(), 1);
}

#[test]
fn scheduler_dispatches_ready_runs() {
    let now = Utc.with_ymd_and_hms(2026, 3, 29, 10, 0, 0).unwrap();
    let store = InMemorySchedulerStore::new();
    let dispatcher = RecordingDispatcher::default();
    let engine = SchedulerEngine::new(
        FixedClock(now),
        store.clone(),
        dispatcher.clone(),
        store.clone(),
    );

    let run = ScheduledRun {
        id: Uuid::new_v4(),
        schedule_id: None,
        job: JobSpec::new("dispatch-me", serde_json::json!({"run": true})),
        available_at: now,
        status: product_os_jobs::ScheduledRunStatus::Pending,
        attempt: 0,
        dispatched_job_id: None,
        origin: RunOrigin::Manual,
        completed_at: None,
        error: None,
    };
    store.enqueue_run(&run).unwrap();

    let dispatched = engine.dispatch_ready_runs(10).unwrap();
    assert_eq!(dispatched.len(), 1);
    assert_eq!(dispatcher.dispatched.lock().unwrap().len(), 1);
    assert!(store.load_lease(run.id).unwrap().is_some());
}

#[test]
fn scheduler_skips_missed_runs_when_configured() {
    let now = Utc.with_ymd_and_hms(2026, 3, 29, 10, 0, 0).unwrap();
    let store = InMemorySchedulerStore::new();
    let dispatcher = RecordingDispatcher::default();
    let engine = SchedulerEngine::new(FixedClock(now), store.clone(), dispatcher, store.clone());

    let mut schedule = ScheduleSpec::new(
        "skip-misfire",
        TriggerSpec::Interval { seconds: 60 },
        JobSpec::new("skip-job", serde_json::json!({})),
    );
    schedule.next_run_at = Some(now - Duration::minutes(3));
    schedule.misfire_policy = MisfirePolicy::Skip;
    engine.register_schedule(schedule).unwrap();

    let emitted = engine.reconcile_due_schedules(10).unwrap();
    assert!(emitted.is_empty());
    assert!(store.load_ready_runs(now, 10).unwrap().is_empty());
}

#[test]
fn scheduler_catch_up_misfire_emits_multiple_runs() {
    let now = Utc.with_ymd_and_hms(2026, 3, 29, 10, 0, 0).unwrap();
    let store = InMemorySchedulerStore::new();
    let dispatcher = RecordingDispatcher::default();
    let engine = SchedulerEngine::new(FixedClock(now), store.clone(), dispatcher, store.clone());

    let mut schedule = ScheduleSpec::new(
        "catch-up",
        TriggerSpec::Interval { seconds: 60 },
        JobSpec::new("catch-up-job", serde_json::json!({})),
    );
    schedule.next_run_at = Some(now - Duration::minutes(4));
    schedule.misfire_policy = MisfirePolicy::CatchUp { max_runs: 3 };
    engine.register_schedule(schedule).unwrap();

    let emitted = engine.reconcile_due_schedules(10).unwrap();
    assert_eq!(emitted.len(), 3);
}

#[test]
fn scheduler_recovery_updates_skipped_counts_for_downtime() {
    let now = Utc.with_ymd_and_hms(2026, 3, 29, 10, 0, 0).unwrap();
    let store = InMemorySchedulerStore::new();
    let dispatcher = RecordingDispatcher::default();
    let engine = SchedulerEngine::new(FixedClock(now), store.clone(), dispatcher, store.clone());

    let mut schedule = ScheduleSpec::new(
        "downtime-skip",
        TriggerSpec::Interval { seconds: 60 },
        JobSpec::new("skip-job", serde_json::json!({})),
    );
    schedule.next_run_at = Some(now - Duration::minutes(4));
    schedule.misfire_policy = MisfirePolicy::Skip;
    let schedule = engine.register_schedule(schedule).unwrap();

    let emitted = engine.recover_missed_runs_after_downtime(10).unwrap();
    assert!(emitted.is_empty());

    let persisted = store.load_schedule(schedule.id).unwrap().unwrap();
    assert_eq!(persisted.stats.skipped_runs, 5);
    assert!(persisted.stats.last_skipped_at.is_some());
}

#[test]
fn scheduler_recovery_collapses_missed_work_when_configured() {
    let now = Utc.with_ymd_and_hms(2026, 3, 29, 10, 0, 0).unwrap();
    let store = InMemorySchedulerStore::new();
    let dispatcher = RecordingDispatcher::default();
    let engine = SchedulerEngine::new(FixedClock(now), store.clone(), dispatcher, store.clone());

    let mut schedule = ScheduleSpec::new(
        "downtime-run-once",
        TriggerSpec::Interval { seconds: 60 },
        JobSpec::new("run-once-job", serde_json::json!({})),
    );
    schedule.next_run_at = Some(now - Duration::minutes(3));
    schedule.misfire_policy = MisfirePolicy::RunOnceNow;
    let schedule = engine.register_schedule(schedule).unwrap();

    let emitted = engine.recover_missed_runs_after_downtime(10).unwrap();
    assert_eq!(emitted.len(), 1);

    let persisted = store.load_schedule(schedule.id).unwrap().unwrap();
    assert_eq!(persisted.stats.emitted_runs, 1);
    assert_eq!(persisted.stats.skipped_runs, 3);
    assert!(persisted.stats.last_emitted_at.is_some());
}

#[test]
fn scheduler_creates_retry_run_for_failed_outcome() {
    let now = Utc.with_ymd_and_hms(2026, 3, 29, 10, 0, 0).unwrap();
    let store = InMemorySchedulerStore::new();
    let dispatcher = RecordingDispatcher::default();
    let engine = SchedulerEngine::new(FixedClock(now), store.clone(), dispatcher, store.clone());

    let mut job = JobSpec::new("retry-me", serde_json::json!({}));
    job.retry_policy.max_attempts = 2;
    job.retry_policy.backoff_seconds = 15;
    job.idempotency_key = Some("retry-me:operation-1".into());

    let run = engine.submit_job(job).unwrap();
    let retry = engine
        .complete_run(
            run.id,
            JobOutcome {
                job_id: run.id,
                success: false,
                result: None,
                error: Some("boom".to_string()),
            },
        )
        .unwrap()
        .expect("expected retry run");

    assert_eq!(retry.attempt, 1);
    assert_eq!(retry.available_at, now + Duration::seconds(15));
    assert!(retry.schedule_id.is_none());
    assert_eq!(retry.error, None);
    assert_eq!(
        store.load_run(run.id).unwrap().unwrap().error.as_deref(),
        Some("boom")
    );

    let duplicate_retry = engine
        .complete_run(
            run.id,
            JobOutcome {
                job_id: run.id,
                success: false,
                result: None,
                error: Some("duplicate completion".to_string()),
            },
        )
        .unwrap();
    assert!(duplicate_retry.is_none());
    assert_eq!(store.load_runs().unwrap().len(), 2);
}

#[test]
fn scheduler_dead_letters_unclassified_failure_even_with_retry_policy() {
    let now = Utc.with_ymd_and_hms(2026, 3, 29, 10, 0, 0).unwrap();
    let store = InMemorySchedulerStore::new();
    let dispatcher = RecordingDispatcher::default();
    let engine = SchedulerEngine::new(FixedClock(now), store.clone(), dispatcher, store.clone());

    let mut job = JobSpec::new("unknown-side-effects", serde_json::json!({}));
    job.retry_policy.max_attempts = 2;
    job.retry_policy.backoff_seconds = 15;
    let run = engine.submit_job(job).unwrap();
    let retry = engine
        .complete_run(
            run.id,
            JobOutcome {
                job_id: run.id,
                success: false,
                result: None,
                error: Some("outcome uncertain".into()),
            },
        )
        .unwrap();

    assert!(retry.is_none());
    let failed = store.load_run(run.id).unwrap().unwrap();
    assert_eq!(failed.status, ScheduledRunStatus::DeadLetter);
    assert_eq!(failed.error.as_deref(), Some("outcome uncertain"));
}

#[test]
fn scheduler_quarantines_schedule_after_repeated_recovered_failures() {
    let now = Utc.with_ymd_and_hms(2026, 3, 29, 10, 0, 0).unwrap();
    let store = InMemorySchedulerStore::new();
    let dispatcher = RecordingDispatcher::default();
    let engine = SchedulerEngine::new(FixedClock(now), store.clone(), dispatcher, store.clone());

    let mut schedule = ScheduleSpec::new(
        "quarantine-after-recovery-failures",
        TriggerSpec::Interval { seconds: 60 },
        JobSpec::new("recovering-job", serde_json::json!({})),
    );
    schedule.next_run_at = Some(now - Duration::minutes(4));
    schedule.misfire_policy = MisfirePolicy::CatchUp { max_runs: 1 };
    schedule
        .recovery
        .quarantine_after_consecutive_recovery_failures = Some(1);
    let schedule = engine.register_schedule(schedule).unwrap();

    let emitted = engine.recover_missed_runs_after_downtime(10).unwrap();
    let run = emitted.first().cloned().expect("recovered run");
    assert_eq!(run.origin, RunOrigin::CatchUp);

    let _ = engine
        .complete_run(
            run.id,
            JobOutcome {
                job_id: run.id,
                success: false,
                result: None,
                error: Some("boom".into()),
            },
        )
        .unwrap();

    let persisted = store.load_schedule(schedule.id).unwrap().unwrap();
    assert!(persisted.quarantined);
    assert!(!persisted.enabled);
    assert_eq!(persisted.stats.recovery_failure_streak, 1);
    assert!(persisted.stats.quarantined_at.is_some());
}

#[test]
fn file_scheduler_store_persists_and_reloads_state() {
    let now = Utc.with_ymd_and_hms(2026, 3, 29, 10, 0, 0).unwrap();
    let temp = tempfile::tempdir().unwrap();
    let store = FileSchedulerStore::new(temp.path()).unwrap();

    let schedule = ScheduleSpec::new(
        "persisted",
        TriggerSpec::Interval { seconds: 60 },
        JobSpec::new("persisted-job", serde_json::json!({"saved": true})),
    );
    store.save_schedule(&schedule).unwrap();

    let run = ScheduledRun {
        id: Uuid::new_v4(),
        schedule_id: Some(schedule.id),
        job: schedule.job.clone(),
        available_at: now,
        status: product_os_jobs::ScheduledRunStatus::Pending,
        attempt: 0,
        dispatched_job_id: None,
        origin: RunOrigin::OnTime,
        completed_at: None,
        error: None,
    };
    store.enqueue_run(&run).unwrap();
    store
        .claim(run.id, "worker-a", now + Duration::minutes(5))
        .unwrap();

    let reopened = FileSchedulerStore::new(temp.path()).unwrap();
    assert_eq!(reopened.load_schedules().unwrap().len(), 1);
    assert!(reopened.load_run(run.id).unwrap().is_some());
    assert_eq!(reopened.load_ready_runs(now, 10).unwrap().len(), 1);

    reopened.release(run.id).unwrap();
}

#[test]
fn file_scheduler_store_recovers_missed_work_after_restart() {
    let now = Utc.with_ymd_and_hms(2026, 3, 29, 10, 0, 0).unwrap();
    let temp = tempfile::tempdir().unwrap();
    let store = FileSchedulerStore::new(temp.path()).unwrap();
    let dispatcher = RecordingDispatcher::default();
    let engine = SchedulerEngine::new(FixedClock(now), store.clone(), dispatcher, store.clone());

    let mut schedule = ScheduleSpec::new(
        "restart-recovery",
        TriggerSpec::Interval { seconds: 60 },
        JobSpec::new(
            "recover-after-restart",
            serde_json::json!({"restart": true}),
        ),
    );
    schedule.next_run_at = Some(now - Duration::minutes(3));
    schedule.misfire_policy = MisfirePolicy::CatchUp { max_runs: 2 };
    let schedule = engine.register_schedule(schedule).unwrap();

    let reopened_store = FileSchedulerStore::new(temp.path()).unwrap();
    let reopened_engine = SchedulerEngine::new(
        FixedClock(now),
        reopened_store.clone(),
        RecordingDispatcher::default(),
        reopened_store.clone(),
    );

    let emitted = reopened_engine
        .recover_missed_runs_after_downtime(10)
        .unwrap();
    assert_eq!(emitted.len(), 2);

    let persisted = reopened_store.load_schedule(schedule.id).unwrap().unwrap();
    assert_eq!(persisted.stats.emitted_runs, 2);
    assert_eq!(persisted.stats.skipped_runs, 2);
    assert!(persisted.stats.last_emitted_at.is_some());
}

#[test]
fn scheduler_respects_per_key_concurrency_limits() {
    let now = Utc.with_ymd_and_hms(2026, 3, 29, 10, 0, 0).unwrap();
    let store = InMemorySchedulerStore::new();
    let dispatcher = RecordingDispatcher::default();
    let engine = SchedulerEngine::new(
        FixedClock(now),
        store.clone(),
        dispatcher.clone(),
        store.clone(),
    );

    let policy = ConcurrencyPolicy {
        max_concurrent_runs: 1,
        key: Some("agent-alpha".to_string()),
    };

    let mut already_running = JobSpec::new("running", serde_json::json!({}));
    already_running.concurrency_policy = Some(policy.clone());
    store
        .enqueue_run(&ScheduledRun {
            id: Uuid::new_v4(),
            schedule_id: None,
            job: already_running,
            available_at: now,
            status: product_os_jobs::ScheduledRunStatus::Dispatched,
            attempt: 0,
            dispatched_job_id: Some(Uuid::new_v4()),
            origin: RunOrigin::OnTime,
            completed_at: None,
            error: None,
        })
        .unwrap();

    let mut blocked_job = JobSpec::new("blocked", serde_json::json!({}));
    blocked_job.concurrency_policy = Some(policy);
    store
        .enqueue_run(&ScheduledRun {
            id: Uuid::new_v4(),
            schedule_id: None,
            job: blocked_job,
            available_at: now,
            status: product_os_jobs::ScheduledRunStatus::Pending,
            attempt: 0,
            dispatched_job_id: None,
            origin: RunOrigin::OnTime,
            completed_at: None,
            error: None,
        })
        .unwrap();

    let dispatched = engine.dispatch_ready_runs(10).unwrap();
    assert!(dispatched.is_empty());
    assert!(dispatcher.dispatched.lock().unwrap().is_empty());
}

#[test]
fn scheduler_can_cancel_run() {
    let now = Utc.with_ymd_and_hms(2026, 3, 29, 10, 0, 0).unwrap();
    let store = InMemorySchedulerStore::new();
    let dispatcher = RecordingDispatcher::default();
    let engine = SchedulerEngine::new(FixedClock(now), store.clone(), dispatcher, store.clone());

    let run = engine
        .submit_job(JobSpec::new("cancel-me", serde_json::json!({"x": 1})))
        .unwrap();

    let cancelled = engine.cancel_run(run.id).unwrap().expect("run exists");
    assert_eq!(
        cancelled.status,
        product_os_jobs::ScheduledRunStatus::Cancelled
    );
}

#[test]
fn scheduler_records_completion_stats_for_scheduled_runs() {
    let now = Utc.with_ymd_and_hms(2026, 3, 29, 10, 0, 0).unwrap();
    let store = InMemorySchedulerStore::new();
    let dispatcher = RecordingDispatcher::default();
    let engine = SchedulerEngine::new(FixedClock(now), store.clone(), dispatcher, store.clone());

    let mut schedule = ScheduleSpec::new(
        "complete-tracking",
        TriggerSpec::Interval { seconds: 60 },
        JobSpec::new("scheduled-job", serde_json::json!({})),
    );
    schedule.next_run_at = Some(now);
    schedule.misfire_policy = MisfirePolicy::CatchUp { max_runs: 1 };
    let schedule = engine.register_schedule(schedule).unwrap();

    let emitted = engine.reconcile_due_schedules(10).unwrap();
    let run = emitted.first().cloned().unwrap();
    engine
        .complete_run(
            run.id,
            JobOutcome {
                job_id: run.id,
                success: true,
                result: Some(serde_json::json!({"done": true})),
                error: None,
            },
        )
        .unwrap();

    let persisted = store.load_schedule(schedule.id).unwrap().unwrap();
    assert_eq!(persisted.stats.emitted_runs, 1);
    assert_eq!(persisted.stats.completed_runs, 1);
    assert!(persisted.stats.last_completed_at.is_some());
}

#[test]
fn scheduler_recovers_expired_dispatched_runs() {
    let now = Utc.with_ymd_and_hms(2026, 3, 29, 10, 0, 0).unwrap();
    let store = InMemorySchedulerStore::new();
    let dispatcher = RecordingDispatcher::default();
    let engine = SchedulerEngine::new(FixedClock(now), store.clone(), dispatcher, store.clone());

    let run = ScheduledRun {
        id: Uuid::new_v4(),
        schedule_id: None,
        job: JobSpec::new("recover-me", serde_json::json!({})),
        available_at: now,
        status: product_os_jobs::ScheduledRunStatus::Dispatched,
        attempt: 0,
        dispatched_job_id: Some(Uuid::new_v4()),
        origin: RunOrigin::OnTime,
        completed_at: None,
        error: None,
    };
    store.save_run(&run).unwrap();
    store
        .claim(run.id, "worker-stale", now - Duration::seconds(1))
        .unwrap();

    let recovered = engine.recover_stale_dispatched_runs().unwrap();
    assert_eq!(recovered.len(), 1);
    assert_eq!(
        recovered[0].status,
        product_os_jobs::ScheduledRunStatus::Pending
    );
    assert!(store.load_lease(run.id).unwrap().is_none());
}

#[test]
fn scheduler_recovers_dispatched_runs_without_leases() {
    let now = Utc.with_ymd_and_hms(2026, 3, 29, 10, 0, 0).unwrap();
    let store = InMemorySchedulerStore::new();
    let dispatcher = RecordingDispatcher::default();
    let engine = SchedulerEngine::new(FixedClock(now), store.clone(), dispatcher, store.clone());

    let run = ScheduledRun {
        id: Uuid::new_v4(),
        schedule_id: None,
        job: JobSpec::new("recover-missing-lease", serde_json::json!({})),
        available_at: now,
        status: product_os_jobs::ScheduledRunStatus::Dispatched,
        attempt: 0,
        dispatched_job_id: Some(Uuid::new_v4()),
        origin: RunOrigin::OnTime,
        completed_at: None,
        error: None,
    };
    store.save_run(&run).unwrap();

    let recovered = engine.recover_stale_dispatched_runs().unwrap();
    assert_eq!(recovered.len(), 1);
    assert_eq!(
        recovered[0].status,
        product_os_jobs::ScheduledRunStatus::Pending
    );
}

#[test]
fn scheduler_handles_many_repeated_reconcile_dispatch_complete_cycles() {
    let start = Utc.with_ymd_and_hms(2026, 3, 29, 10, 0, 0).unwrap();
    let store = InMemorySchedulerStore::new();
    let dispatcher = RecordingDispatcher::default();

    let mut schedule = ScheduleSpec::new(
        "cycle-soak",
        TriggerSpec::Interval { seconds: 60 },
        JobSpec::new("cycle-job", serde_json::json!({"kind": "cycle"})),
    );
    schedule.next_run_at = Some(start);
    schedule.misfire_policy = MisfirePolicy::RunOnceNow;
    let initial_engine = SchedulerEngine::new(
        FixedClock(start),
        store.clone(),
        dispatcher.clone(),
        store.clone(),
    );
    let schedule = initial_engine.register_schedule(schedule).unwrap();

    for minute in 0..20 {
        let now = start + Duration::minutes(minute);
        let engine = SchedulerEngine::new(
            FixedClock(now),
            store.clone(),
            dispatcher.clone(),
            store.clone(),
        );

        let emitted = engine.reconcile_due_schedules(8).unwrap();
        assert_eq!(
            emitted.len(),
            1,
            "expected exactly one emitted run at cycle {minute}"
        );

        let dispatched = engine.dispatch_ready_runs(8).unwrap();
        assert_eq!(
            dispatched.len(),
            1,
            "expected exactly one dispatched run at cycle {minute}"
        );

        let run = dispatched.first().cloned().unwrap();
        let retry = engine
            .complete_run(
                run.id,
                JobOutcome {
                    job_id: run.job.id,
                    success: true,
                    result: Some(serde_json::json!({"cycle": minute})),
                    error: None,
                },
            )
            .unwrap();
        assert!(retry.is_none());
    }

    let persisted = store.load_schedule(schedule.id).unwrap().unwrap();
    assert_eq!(persisted.stats.emitted_runs, 20);
    assert_eq!(persisted.stats.completed_runs, 20);
    assert_eq!(dispatcher.dispatched.lock().unwrap().len(), 20);
    assert_eq!(
        store
            .load_runs()
            .unwrap()
            .into_iter()
            .filter(|run| run.status == product_os_jobs::ScheduledRunStatus::Completed)
            .count(),
        20
    );
}

#[test]
fn scheduler_recovers_stale_dispatched_run_and_allows_redispatch() {
    let now = Utc.with_ymd_and_hms(2026, 3, 29, 10, 0, 0).unwrap();
    let store = InMemorySchedulerStore::new();
    let dispatcher = RecordingDispatcher::default();
    let engine = SchedulerEngine::new(
        FixedClock(now),
        store.clone(),
        dispatcher.clone(),
        store.clone(),
    );

    let run = engine
        .submit_job(JobSpec::new(
            "recover-and-redispatch",
            serde_json::json!({"kind": "fault"}),
        ))
        .unwrap();

    let dispatched = engine
        .dispatch_ready_runs_with_leases(1, "worker-a", Duration::minutes(5))
        .unwrap();
    assert_eq!(dispatched.len(), 1);

    store
        .claim(run.id, "worker-a", now - Duration::seconds(1))
        .unwrap();

    let recovered = engine.recover_stale_dispatched_runs().unwrap();
    assert_eq!(recovered.len(), 1);
    assert_eq!(
        recovered[0].status,
        product_os_jobs::ScheduledRunStatus::Pending
    );

    let redispatched = engine
        .dispatch_ready_runs_with_leases(1, "worker-b", Duration::minutes(5))
        .unwrap();
    assert_eq!(redispatched.len(), 1);
    assert_eq!(
        redispatched[0].status,
        product_os_jobs::ScheduledRunStatus::Dispatched
    );
    assert_eq!(dispatcher.dispatched.lock().unwrap().len(), 2);
}

#[test]
fn calendar_weekly_schedule_respects_end_window() {
    use product_os_jobs::{CalendarPattern, CalendarTrigger};

    let start = Utc.with_ymd_and_hms(2026, 6, 10, 9, 0, 0).unwrap();
    let end = Utc.with_ymd_and_hms(2026, 6, 17, 9, 0, 0).unwrap();
    let now = Utc.with_ymd_and_hms(2026, 6, 10, 8, 0, 0).unwrap();
    let store = InMemorySchedulerStore::new();
    let dispatcher = RecordingDispatcher::default();
    let engine = SchedulerEngine::new(FixedClock(now), store.clone(), dispatcher, store.clone());

    let trigger = TriggerSpec::Calendar(CalendarTrigger {
        timezone: "UTC".into(),
        start_at: start,
        end_at: Some(end),
        pattern: CalendarPattern::Weekly {
            days_of_week: vec![1, 3, 5],
            hour: 9,
            minute: 0,
        },
    });
    let mut schedule = ScheduleSpec::new(
        "weekly-agent",
        trigger,
        JobSpec::new("agent.instruction", serde_json::json!({"prompt": "hi"})),
    );
    schedule.next_run_at = Some(start);
    schedule.misfire_policy = MisfirePolicy::RunOnceNow;
    store.save_schedule(&schedule).unwrap();

    let emitted = engine.reconcile_due_schedules(10).unwrap();
    assert_eq!(emitted.len(), 0);

    let later = Utc.with_ymd_and_hms(2026, 6, 10, 9, 0, 1).unwrap();
    let engine = SchedulerEngine::new(
        FixedClock(later),
        store.clone(),
        RecordingDispatcher::default(),
        store.clone(),
    );
    let emitted = engine.reconcile_due_schedules(10).unwrap();
    assert_eq!(emitted.len(), 1);

    let after_end = Utc.with_ymd_and_hms(2026, 6, 18, 0, 0, 0).unwrap();
    let reloaded = store.load_schedule(schedule.id).unwrap().unwrap();
    assert!(reloaded.trigger.next_after(after_end).is_none());
}

#[test]
fn register_schedule_rejects_invalid_cron() {
    let store = InMemorySchedulerStore::new();
    let engine = SchedulerEngine::new(
        SystemClock,
        store.clone(),
        RecordingDispatcher::default(),
        store.clone(),
    );
    let schedule = ScheduleSpec::new(
        "bad-cron",
        TriggerSpec::Cron {
            expression: "not a cron".into(),
            timezone: "UTC".into(),
        },
        JobSpec::new("agent.instruction", serde_json::json!({})),
    );
    assert!(engine.register_schedule(schedule).is_err());
}

#[test]
fn dead_letter_replay_requeues_run() {
    let store = InMemorySchedulerStore::new();
    let engine = SchedulerEngine::new(
        SystemClock,
        store.clone(),
        RecordingDispatcher::default(),
        store.clone(),
    );
    let run = ScheduledRun {
        id: Uuid::new_v4(),
        schedule_id: None,
        job: JobSpec::new("agent.instruction", serde_json::json!({})),
        available_at: Utc::now(),
        status: ScheduledRunStatus::DeadLetter,
        attempt: 2,
        dispatched_job_id: None,
        origin: RunOrigin::Manual,
        completed_at: Some(Utc::now()),
        error: None,
    };
    store.enqueue_run(&run).unwrap();
    let replayed = engine.replay_dead_letter(run.id).unwrap().unwrap();
    assert_eq!(replayed.status, ScheduledRunStatus::Pending);
    assert_eq!(replayed.attempt, 0);
}

#[test]
fn submit_job_rejects_duplicate_idempotency_key() {
    let store = InMemorySchedulerStore::new();
    let engine = SchedulerEngine::new(
        SystemClock,
        store.clone(),
        RecordingDispatcher::default(),
        store.clone(),
    );
    let mut job = JobSpec::new("agent.instruction", serde_json::json!({}));
    job.idempotency_key = Some("same-key".into());
    engine.submit_job(job.clone()).unwrap();
    assert!(engine.submit_job(job).is_err());
}
