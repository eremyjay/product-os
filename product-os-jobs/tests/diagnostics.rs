//! Scheduler diagnostics at external dispatch and persistence boundaries.

use chrono::{DateTime, Utc};
use product_os_jobs::{
    DispatchReceipt, InMemorySchedulerStore, JobDispatcher, JobLease, JobSpec, JobsError,
    LeaseManager, RunOrigin, ScheduleSpec, ScheduledRun, ScheduledRunStatus, SchedulerEngine,
    SchedulerStore, SystemClock,
};
use product_os_log_trace::{EmitError, Event, EventHook, FieldValue, LogTrace};
use std::sync::{Arc, Mutex};
use uuid::Uuid;

#[derive(Default)]
struct Capture(Mutex<Vec<(String, Vec<(String, String)>)>>);

impl EventHook for Capture {
    fn emit(&self, event: &Event<'_>) -> Result<(), EmitError> {
        event.validate().unwrap();
        let fields = event
            .fields
            .iter()
            .map(|field| {
                let value = match field.value {
                    FieldValue::Code(value) => value.to_owned(),
                    FieldValue::Count(value) => value.to_string(),
                    FieldValue::Explanation(value) => value.as_str().to_owned(),
                    _ => format!("{:?}", field.value),
                };
                (field.key.to_owned(), value)
            })
            .collect();
        self.0
            .lock()
            .unwrap()
            .push((event.descriptor.code.as_str().to_owned(), fields));
        Ok(())
    }
}

struct FailingSave(InMemorySchedulerStore);
impl SchedulerStore for FailingSave {
    fn save_schedule(&self, schedule: &ScheduleSpec) -> product_os_jobs::Result<()> {
        self.0.save_schedule(schedule)
    }
    fn load_schedule(&self, id: Uuid) -> product_os_jobs::Result<Option<ScheduleSpec>> {
        self.0.load_schedule(id)
    }
    fn load_schedules(&self) -> product_os_jobs::Result<Vec<ScheduleSpec>> {
        self.0.load_schedules()
    }
    fn enqueue_run(&self, run: &ScheduledRun) -> product_os_jobs::Result<()> {
        self.0.enqueue_run(run)
    }
    fn load_ready_runs(
        &self,
        now: DateTime<Utc>,
        limit: usize,
    ) -> product_os_jobs::Result<Vec<ScheduledRun>> {
        self.0.load_ready_runs(now, limit)
    }
    fn load_run(&self, id: Uuid) -> product_os_jobs::Result<Option<ScheduledRun>> {
        self.0.load_run(id)
    }
    fn load_runs(&self) -> product_os_jobs::Result<Vec<ScheduledRun>> {
        self.0.load_runs()
    }
    fn save_run(&self, _: &ScheduledRun) -> product_os_jobs::Result<()> {
        Err(JobsError::Backend("PRIVATE_BACKEND".into()))
    }
}

struct Dispatcher(bool);
impl JobDispatcher for Dispatcher {
    fn dispatch(&self, run: &ScheduledRun) -> product_os_jobs::Result<DispatchReceipt> {
        if self.0 {
            Err(JobsError::Dispatch("PRIVATE_DISPATCH".into()))
        } else {
            Ok(DispatchReceipt {
                run_id: run.id,
                execution_id: Uuid::new_v4(),
            })
        }
    }
}

struct FailingRelease(InMemorySchedulerStore);
impl LeaseManager for FailingRelease {
    fn claim(
        &self,
        id: Uuid,
        holder: &str,
        until: DateTime<Utc>,
    ) -> product_os_jobs::Result<JobLease> {
        self.0.claim(id, holder, until)
    }
    fn load_lease(&self, id: Uuid) -> product_os_jobs::Result<Option<JobLease>> {
        self.0.load_lease(id)
    }
    fn load_leases(&self) -> product_os_jobs::Result<Vec<JobLease>> {
        self.0.load_leases()
    }
    fn release(&self, _: Uuid) -> product_os_jobs::Result<()> {
        Err(JobsError::Backend("PRIVATE_RELEASE".into()))
    }
}

fn run() -> ScheduledRun {
    ScheduledRun {
        id: Uuid::new_v4(),
        schedule_id: None,
        job: JobSpec::new(
            "PRIVATE_TYPE",
            serde_json::json!({"secret": "PRIVATE_PAYLOAD"}),
        ),
        available_at: Utc::now(),
        status: ScheduledRunStatus::Pending,
        attempt: 0,
        dispatched_job_id: None,
        origin: RunOrigin::Manual,
        completed_at: None,
        error: None,
    }
}

#[test]
fn reports_dispatch_returned_before_save_failed() {
    let store = InMemorySchedulerStore::new();
    let run = run();
    store.enqueue_run(&run).unwrap();
    let capture = Arc::new(Capture::default());
    let trace = LogTrace::from_arc(capture.clone());
    let engine = SchedulerEngine::new(
        SystemClock,
        FailingSave(store.clone()),
        Dispatcher(false),
        store.clone(),
    );
    assert!(engine
        .dispatch_ready_runs_with_log_trace(
            1,
            "PRIVATE_HOLDER",
            chrono::Duration::minutes(1),
            &trace
        )
        .is_err());
    assert!(store.load_lease(run.id).unwrap().is_some());
    assert_eq!(
        store.load_run(run.id).unwrap().unwrap().status,
        ScheduledRunStatus::Pending
    );
    let events = capture.0.lock().unwrap();
    assert_eq!(events.len(), 1);
    let fields = &events[0].1;
    assert!(fields.contains(&("stage".into(), "save_dispatched".into())));
    assert!(fields.contains(&("dispatch_returned".into(), "1".into())));
    assert!(fields.contains(&("run_saved".into(), "0".into())));
    assert!(fields.contains(&("lease_claimed".into(), "1".into())));
    assert!(fields.contains(&("cause_reason".into(), "backend_failed".into())));
    assert!(!format!("{events:?}").contains("PRIVATE_"));
}

#[test]
fn reports_dispatch_failure_when_lease_release_also_fails() {
    let store = InMemorySchedulerStore::new();
    store.enqueue_run(&run()).unwrap();
    let capture = Arc::new(Capture::default());
    let trace = LogTrace::from_arc(capture.clone());
    let engine = SchedulerEngine::new(
        SystemClock,
        store.clone(),
        Dispatcher(true),
        FailingRelease(store),
    );
    assert!(engine
        .dispatch_ready_runs_with_log_trace(
            1,
            "PRIVATE_HOLDER",
            chrono::Duration::minutes(1),
            &trace
        )
        .is_err());
    let events = capture.0.lock().unwrap();
    let fields = &events[0].1;
    assert!(fields.contains(&("stage".into(), "lease_release".into())));
    assert!(fields.contains(&("cause_reason".into(), "backend_failed".into())));
    assert!(fields.contains(&("prior_cause".into(), "dispatch_failed".into())));
    assert!(!format!("{events:?}").contains("PRIVATE_"));
}

#[test]
fn reports_saved_completion_before_lease_release_failed() {
    let store = InMemorySchedulerStore::new();
    let mut run = run();
    run.status = ScheduledRunStatus::Dispatched;
    store.enqueue_run(&run).unwrap();
    let capture = Arc::new(Capture::default());
    let trace = LogTrace::from_arc(capture.clone());
    let engine = SchedulerEngine::new(
        SystemClock,
        store.clone(),
        Dispatcher(false),
        FailingRelease(store.clone()),
    );
    let result = engine.complete_run_with_log_trace(
        run.id,
        product_os_jobs::JobOutcome {
            job_id: run.id,
            success: true,
            result: Some(serde_json::json!("PRIVATE_RESULT")),
            error: None,
        },
        &trace,
    );
    assert!(result.is_err());
    assert_eq!(
        store.load_run(run.id).unwrap().unwrap().status,
        ScheduledRunStatus::Completed
    );
    let events = capture.0.lock().unwrap();
    let fields = &events[0].1;
    assert!(fields.contains(&("stage".into(), "lease_release".into())));
    assert!(fields.contains(&("run_saved".into(), "1".into())));
    assert!(fields.contains(&("lease_released".into(), "0".into())));
    assert!(!format!("{events:?}").contains("PRIVATE_"));
}
