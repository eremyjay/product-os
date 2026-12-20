//! Lifecycle observations for existing detached tasks; does not add draining or retries.
use product_os_log_trace::{
    Event, EventDescriptor, EventField, Explanation, FieldValue, Identifier, LogTrace,
};
use std::{future::Future, time::Instant};

tokio::task_local! { static CURRENT_TASK: Identifier; }

#[derive(Clone, Copy)]
pub(crate) enum TaskKind {
    Score,
    Follow,
    LinkSearch,
    Download,
    Status,
}
impl TaskKind {
    fn code(self) -> &'static str {
        match self {
            Self::Score => "score",
            Self::Follow => "follow",
            Self::LinkSearch => "link_search",
            Self::Download => "download",
            Self::Status => "status",
        }
    }
    fn returned(self) -> (&'static str, &'static str) {
        match self {
            Self::Score => ("noop_scorer_returned", "The default scorer task returned. This scorer currently performs no scoring; no score or prioritization result is implied."),
            Self::Follow => ("follow_dispatch_returned", "The follow dispatcher returned. It may have launched a separate link-search task, or skipped work by depth; this does not confirm link extraction or enqueue outcomes."),
            Self::LinkSearch => ("link_search_task_returned", "The link-search task returned after its existing handling of results and errors. Inspect link and queue diagnostics; this does not mean every link was valid or persisted."),
            Self::Download => ("download_task_returned", "The download task returned, possibly after an early lock failure or a handled browser error. Inspect download diagnostics; this is not proof of a successful download or crawl completion."),
            Self::Status => ("download_dispatch_returned", "The status task returned after its existing lock and download-dispatch logic. Child download tasks may still be running; this does not establish browser health or crawl completion."),
        }
    }
}

/// Preserves Tokio spawn/detach semantics while observing queued and running futures.
/// A missing runtime is logged before the same unsupported invocation panics.
pub(crate) fn spawn_task(
    trace: &LogTrace,
    kind: TaskKind,
    future: impl Future<Output = ()> + Send + 'static,
) -> tokio::task::JoinHandle<()> {
    spawn_task_with_dispatch(trace, kind, None, future)
}

/// Associate a download task with the dispatch pass that submitted it.
pub(crate) fn spawn_task_with_dispatch(
    trace: &LogTrace,
    kind: TaskKind,
    dispatch_id: Option<Identifier>,
    future: impl Future<Output = ()> + Send + 'static,
) -> tokio::task::JoinHandle<()> {
    let metadata = Metadata {
        trace: trace.clone(),
        kind,
        task_id: Identifier(*uuid::Uuid::new_v4().as_bytes()),
        parent_task_id: CURRENT_TASK.try_with(|id| *id).ok(),
        dispatch_id,
        created: Instant::now(),
    };
    let handle = match tokio::runtime::Handle::try_current() {
        Ok(handle) => handle,
        Err(_) => {
            metadata.emit(&crate::events::TASK_REJECTED, "scheduling", "runtime_unavailable", "rejected",
                "No Tokio runtime is current, so this task was not submitted. Invoke the crawler from a Tokio runtime. The existing unsupported invocation still panics.", None);
            panic!("Crawler task spawning requires a Tokio runtime");
        }
    };
    // Capture the guard before spawn: shutdown can drop a task without ever polling it.
    let mut guard = TaskGuard {
        metadata: metadata.clone(),
        running: None,
        finished: false,
    };
    let task_id = metadata.task_id;
    let join = handle.spawn(CURRENT_TASK.scope(task_id, async move {
        guard.running = Some(Instant::now());
        guard.metadata.emit(&crate::events::TASK_STARTED, "running", "first_poll", "started",
            "The runtime began polling this task. This does not confirm that its dependencies are available or that its work will complete.", guard.running);
        future.await;
        guard.finished = true;
        let (reason, explanation) = guard.metadata.kind.returned();
        guard.metadata.emit(&crate::events::TASK_RETURNED, "returned", reason, "returned", explanation, guard.running);
    }));
    metadata.emit(&crate::events::TASK_SUBMITTED, "queued", "spawn_returned", "submitted",
        "The runtime returned a task handle. It may already have started or finished on another thread, and runtime shutdown may prevent a first poll. Submission does not confirm completion.", None);
    join
}

#[derive(Clone)]
struct Metadata {
    trace: LogTrace,
    kind: TaskKind,
    task_id: Identifier,
    parent_task_id: Option<Identifier>,
    dispatch_id: Option<Identifier>,
    created: Instant,
}
impl Metadata {
    fn emit(
        &self,
        descriptor: &'static EventDescriptor,
        stage: &'static str,
        reason: &'static str,
        outcome: &'static str,
        explanation: &'static str,
        running: Option<Instant>,
    ) {
        let mut fields = vec![
            EventField::new("task_id", FieldValue::Identifier(self.task_id)),
            EventField::new("operation", FieldValue::Code(self.kind.code())),
            EventField::new("stage", FieldValue::Code(stage)),
            EventField::new("reason", FieldValue::Code(reason)),
            EventField::new("outcome", FieldValue::Code(outcome)),
            EventField::new(
                "explanation",
                FieldValue::Explanation(
                    Explanation::from_reviewed(explanation).expect("reviewed task explanation"),
                ),
            ),
            EventField::new(
                "duration_ms",
                FieldValue::DurationMs(
                    self.created.elapsed().as_millis().min(u64::MAX as u128) as u64
                ),
            ),
        ];
        if let Some(parent) = self.parent_task_id {
            fields.push(EventField::new(
                "parent_task_id",
                FieldValue::Identifier(parent),
            ));
        }
        if let Some(dispatch) = self.dispatch_id {
            fields.push(EventField::new(
                "dispatch_id",
                FieldValue::Identifier(dispatch),
            ));
        }
        if let Some(running) = running {
            fields.push(EventField::new(
                "run_duration_ms",
                FieldValue::DurationMs(running.elapsed().as_millis().min(u64::MAX as u128) as u64),
            ));
        }
        let _ = self.trace.emit(&Event::new(descriptor, &fields));
    }
}
struct TaskGuard {
    metadata: Metadata,
    running: Option<Instant>,
    finished: bool,
}
impl Drop for TaskGuard {
    fn drop(&mut self) {
        if !self.finished {
            let panicked = std::thread::panicking();
            self.metadata.emit(
                if panicked { &crate::events::TASK_PANICKED } else { &crate::events::TASK_INTERRUPTED },
                if self.running.is_some() { "running" } else { "queued" },
                if panicked { "panic_unwind" } else { "outcome_unconfirmed" }, "unconfirmed",
                "The task future was dropped before it returned. Check cancellation, runtime shutdown or unwind diagnostics. Prior browser/storage effects and separately spawned child tasks may remain; this event does not prove rollback or safe replay. Process aborts do not run this guard.", self.running);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use product_os_log_trace::{EmitError, EventHook};
    use std::sync::{Arc, Mutex};
    #[derive(Debug)]
    struct Record {
        code: String,
        task: Identifier,
        parent: Option<Identifier>,
        dispatch: Option<Identifier>,
        fields: Vec<(String, String)>,
    }
    #[derive(Default)]
    struct Capture(Mutex<Vec<Record>>);
    impl EventHook for Capture {
        fn emit(&self, event: &Event<'_>) -> Result<(), EmitError> {
            event.validate().unwrap();
            let mut task = None;
            let mut parent = None;
            let mut dispatch = None;
            let mut fields = Vec::new();
            for field in event.fields {
                match field.value {
                    FieldValue::Identifier(id) if field.key == "task_id" => task = Some(id),
                    FieldValue::Identifier(id) if field.key == "parent_task_id" => {
                        parent = Some(id)
                    }
                    FieldValue::Identifier(id) if field.key == "dispatch_id" => dispatch = Some(id),
                    FieldValue::Code(value) => fields.push((field.key.into(), value.into())),
                    FieldValue::Explanation(value) => {
                        fields.push((field.key.into(), value.as_str().into()))
                    }
                    FieldValue::DurationMs(value) => {
                        fields.push((field.key.into(), value.to_string()))
                    }
                    _ => panic!("unexpected field"),
                }
            }
            assert!(!format!("{fields:?}").contains("PRIVATE_"));
            assert!(fields.iter().any(|(key, _)| key == "duration_ms"));
            self.0.lock().unwrap().push(Record {
                code: event.descriptor.code.as_str().into(),
                task: task.unwrap(),
                parent,
                dispatch,
                fields,
            });
            Ok(())
        }
    }
    fn field<'a>(record: &'a Record, key: &str) -> Option<&'a str> {
        record
            .fields
            .iter()
            .find(|(name, _)| name == key)
            .map(|(_, value)| value.as_str())
    }

    #[tokio::test]
    async fn download_task_retains_dispatch_identity() {
        let capture = Arc::new(Capture::default());
        let trace = LogTrace::from_arc(capture.clone());
        let dispatch = Identifier(*uuid::Uuid::new_v4().as_bytes());
        spawn_task_with_dispatch(&trace, TaskKind::Download, Some(dispatch), async {})
            .await
            .unwrap();
        let records = capture.0.lock().unwrap();
        assert_eq!(records.len(), 3);
        assert!(records
            .iter()
            .all(|record| record.dispatch == Some(dispatch)));
    }

    #[tokio::test]
    async fn diagnostic_task_return_parentage_and_manifest() {
        let capture = Arc::new(Capture::default());
        let trace = LogTrace::from_arc(capture.clone());
        for kind in [TaskKind::Score, TaskKind::Download, TaskKind::Status] {
            spawn_task(&trace, kind, async {}).await.unwrap();
        }
        let child_trace = trace.clone();
        spawn_task(&trace, TaskKind::Follow, async move {
            spawn_task(&child_trace, TaskKind::LinkSearch, async {})
                .await
                .unwrap();
        })
        .await
        .unwrap();
        let records = capture.0.lock().unwrap();
        assert_eq!(records.len(), 15);
        let submitted: Vec<_> = records
            .iter()
            .filter(|r| r.code.ends_with(".submitted"))
            .collect();
        assert_eq!(submitted.len(), 5);
        for record in &submitted {
            assert_eq!(records.iter().filter(|r| r.task == record.task).count(), 3);
            assert_eq!(field(record, "run_duration_ms"), None);
            let returned = records
                .iter()
                .find(|r| r.task == record.task && r.code.ends_with(".returned"))
                .unwrap();
            assert!(field(returned, "run_duration_ms").is_some());
            assert_eq!(field(returned, "outcome"), Some("returned"));
        }
        let parent = submitted
            .iter()
            .find(|r| field(r, "operation") == Some("follow"))
            .unwrap();
        let child = submitted
            .iter()
            .find(|r| field(r, "operation") == Some("link_search"))
            .unwrap();
        assert_eq!(parent.parent, None);
        assert_eq!(child.parent, Some(parent.task));
        assert_ne!(child.task, parent.task);
        assert!(records
            .iter()
            .filter(|r| r.task == child.task)
            .all(|r| r.parent == Some(parent.task)));
        assert!(records
            .iter()
            .any(|r| field(r, "reason") == Some("noop_scorer_returned")));
        use product_os_log_trace::tracing::{product_os_crawler_default_policy, EventLevel};
        for (descriptor, level) in [
            (&crate::events::TASK_SUBMITTED, EventLevel::Debug),
            (&crate::events::TASK_STARTED, EventLevel::Debug),
            (&crate::events::TASK_RETURNED, EventLevel::Debug),
            (&crate::events::TASK_INTERRUPTED, EventLevel::Info),
            (&crate::events::TASK_PANICKED, EventLevel::Error),
            (&crate::events::TASK_REJECTED, EventLevel::Error),
        ] {
            product_os_log_trace::tracing::validate_policy_coverage(
                descriptor,
                product_os_log_trace::tracing::product_os_server_default_policy(
                    descriptor.code.as_str(),
                ),
                &[],
            )
            .unwrap();
            assert_eq!(
                product_os_crawler_default_policy(descriptor.code.as_str())
                    .unwrap()
                    .level,
                level
            );
        }
    }

    #[tokio::test]
    async fn diagnostic_task_abort_and_panic_keep_unconfirmed_outcomes() {
        let capture = Arc::new(Capture::default());
        let trace = LogTrace::from_arc(capture.clone());
        let (started_tx, started_rx) = tokio::sync::oneshot::channel();
        let join = spawn_task(&trace, TaskKind::Download, async move {
            started_tx.send(()).unwrap();
            std::future::pending::<()>().await;
        });
        started_rx.await.unwrap();
        join.abort();
        assert!(join.await.unwrap_err().is_cancelled());
        let panic = spawn_task(&trace, TaskKind::LinkSearch, async {
            panic!("injected PRIVATE_panic payload")
        });
        assert!(panic.await.unwrap_err().is_panic());
        let records = capture.0.lock().unwrap();
        assert_eq!(records.len(), 6);
        assert!(!records.iter().any(|r| r.code.ends_with(".returned")));
        for suffix in [".interrupted", ".panicked"] {
            let record = records.iter().find(|r| r.code.ends_with(suffix)).unwrap();
            assert_eq!(field(record, "stage"), Some("running"));
            assert_eq!(field(record, "outcome"), Some("unconfirmed"));
            assert!(field(record, "run_duration_ms").is_some());
        }
    }

    #[test]
    fn diagnostic_task_runtime_shutdown_before_and_after_first_poll() {
        for poll in [false, true] {
            let capture = Arc::new(Capture::default());
            let trace = LogTrace::from_arc(capture.clone());
            let runtime = tokio::runtime::Builder::new_current_thread()
                .build()
                .unwrap();
            let (tx, rx) = tokio::sync::oneshot::channel();
            {
                let _entered = runtime.enter();
                // Drop the handle as production does. This must not cancel a task by itself.
                drop(spawn_task(&trace, TaskKind::Status, async move {
                    tx.send(()).unwrap();
                    std::future::pending::<()>().await;
                }));
            }
            if poll {
                runtime.block_on(rx).unwrap();
            }
            drop(runtime);
            let records = capture.0.lock().unwrap();
            assert_eq!(records.len(), if poll { 3 } else { 2 });
            let interrupted = records
                .iter()
                .find(|r| r.code.ends_with(".interrupted"))
                .unwrap();
            assert_eq!(
                field(interrupted, "stage"),
                Some(if poll { "running" } else { "queued" })
            );
            assert_eq!(field(interrupted, "run_duration_ms").is_some(), poll);
            assert!(!records.iter().any(|r| r.code.ends_with(".returned")));
        }
    }

    #[test]
    fn diagnostic_task_missing_runtime_does_not_poll_work() {
        let capture = Arc::new(Capture::default());
        let trace = LogTrace::from_arc(capture.clone());
        let polled = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let work_polled = polled.clone();
        assert!(std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            spawn_task(&trace, TaskKind::Follow, async move {
                work_polled.store(true, std::sync::atomic::Ordering::SeqCst);
            });
        }))
        .is_err());
        assert!(!polled.load(std::sync::atomic::Ordering::SeqCst));
        let records = capture.0.lock().unwrap();
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].code, "product_os.crawler.task.rejected");
        assert_eq!(field(&records[0], "reason"), Some("runtime_unavailable"));
        assert_eq!(field(&records[0], "run_duration_ms"), None);
    }
}
