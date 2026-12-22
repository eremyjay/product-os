//! [`MetricLogger`] implementation backed by an experiment store.
//!
//! [`ExperimentMetricLogger`] bridges the synchronous [`MetricLogger`] trait
//! (used by training callbacks) to the asynchronous experiment store
//! trait for persistent metric storage.
//!
//! Metric writes are best-effort tasks on the current Tokio runtime. Construction
//! needs no runtime, but logging without a current handle drops the metric and
//! emits a diagnostic. Calls do not wait for storage or guarantee shutdown flush.

use std::collections::HashMap;
use std::sync::Arc;

use crate::core::storage::ExperimentStore;
use crate::core::traits::MetricLogger;
use crate::core::types::ModelError;
use crate::experiments::events;
use product_os_log_trace::{
    Event, EventContext, EventDescriptor, EventField, Explanation, FieldValue, LogTrace,
};
use std::time::Instant;

/// A [`MetricLogger`] that persists metrics to an [`ExperimentStore`].
///
/// Each metric requested via [`MetricLogger::log_metric`] or
/// [`MetricLogger::log_epoch`] is submitted independently to the current Tokio
/// runtime for the configured run. Writes are best effort, are not awaited, and
/// are not flushed when this logger is dropped.
///
/// # Examples
///
/// ```rust
/// use std::sync::Arc;
/// use product_os_models::experiments::logger::ExperimentMetricLogger;
/// use product_os_models::experiments::memory_store::InMemoryExperimentStore;
/// use product_os_models::MetricLogger;
///
/// let store = Arc::new(InMemoryExperimentStore::new());
/// let logger = ExperimentMetricLogger::new("run-001".to_string(), store);
///
/// // Can be passed to any function expecting &dyn MetricLogger
/// logger.log_message("Training started");
/// ```
pub struct ExperimentMetricLogger {
    /// The run ID to associate metrics with.
    run_id: String,
    /// The underlying experiment store.
    store: Arc<dyn ExperimentStore>,
    log_trace: LogTrace,
    event_context: EventContext,
}

impl ExperimentMetricLogger {
    /// Create a new metric logger for the given run.
    ///
    /// # Arguments
    ///
    /// * `run_id` -- The unique identifier of the run to log metrics for.
    /// * `store` -- The experiment store to persist metrics to.
    pub fn new(run_id: String, store: Arc<dyn ExperimentStore>) -> Self {
        Self::new_with_log_trace(run_id, store, LogTrace::noop())
    }

    /// Creates a metric logger with an explicitly supplied consumer event hook.
    pub fn new_with_log_trace(
        run_id: String,
        store: Arc<dyn ExperimentStore>,
        log_trace: LogTrace,
    ) -> Self {
        Self {
            run_id,
            store,
            log_trace,
            event_context: EventContext::default(),
        }
    }

    /// Supplies approved correlation identifiers that survive the spawned-task boundary.
    /// Raw run/metric identifiers are never copied into diagnostic fields.
    pub fn with_event_context(mut self, context: EventContext) -> Self {
        self.event_context = context;
        self
    }

    /// Returns a reference to the run ID this logger writes to.
    pub fn run_id(&self) -> &str {
        &self.run_id
    }
}

impl MetricLogger for ExperimentMetricLogger {
    fn log_metric(&self, name: &str, value: f64, step: usize) {
        let started = Instant::now();
        let values_finite = value.is_finite();
        let Ok(handle) = tokio::runtime::Handle::try_current() else {
            emit_metric(
                &self.log_trace,
                self.event_context,
                &events::RUNTIME_UNAVAILABLE,
                "runtime_unavailable",
                "scheduling",
                1,
                step,
                values_finite,
                started,
                None,
            );
            return;
        };
        let store = self.store.clone();
        let run_id = self.run_id.clone();
        let metric_name = name.to_owned();
        // Construct the guard before spawning so runtime shutdown before the first
        // task poll still reports an unconfirmed queued write.
        let mut observation = MetricWrite {
            log_trace: self.log_trace.clone(),
            context: self.event_context,
            started,
            step,
            values_finite,
            stage: "queued",
            finished: false,
        };
        handle.spawn(async move {
            observation.stage = "store_write";
            match store.log_metric(&run_id, &metric_name, value, step).await {
                Ok(()) => {
                    observation.finish(&events::METRIC_STORE_RETURNED, "store_returned", None)
                }
                Err(error) => observation.finish(
                    &events::METRIC_PERSISTENCE_FAILED,
                    "store_failed",
                    Some(&error),
                ),
            }
        });
        // On a multi-thread runtime a terminal event may precede this observation.
        emit_metric(
            &self.log_trace,
            self.event_context,
            &events::METRIC_SUBMISSION_RETURNED,
            "submission_returned",
            "scheduling",
            1,
            step,
            values_finite,
            started,
            None,
        );
    }

    fn log_epoch(&self, epoch: usize, metrics: &HashMap<String, f64>) {
        emit_metric(
            &self.log_trace,
            self.event_context,
            &events::EPOCH_METRICS_REQUESTED,
            if metrics.is_empty() {
                "empty_epoch"
            } else {
                "epoch_requested"
            },
            "scheduling",
            metrics.len() as u64,
            epoch,
            metrics.values().all(|value| value.is_finite()),
            Instant::now(),
            None,
        );
        for (name, value) in metrics {
            self.log_metric(name, *value, epoch);
        }
    }

    fn log_message(&self, message: &str) {
        // Free-form training messages can contain prompt, label, or user data.
        let _ = message;
    }
}

struct MetricWrite {
    log_trace: LogTrace,
    context: EventContext,
    started: Instant,
    step: usize,
    values_finite: bool,
    stage: &'static str,
    finished: bool,
}
impl MetricWrite {
    fn finish(
        &mut self,
        descriptor: &'static EventDescriptor,
        reason: &'static str,
        error: Option<&ModelError>,
    ) {
        self.finished = true;
        emit_metric(
            &self.log_trace,
            self.context,
            descriptor,
            reason,
            self.stage,
            1,
            self.step,
            self.values_finite,
            self.started,
            error,
        );
    }
}
impl Drop for MetricWrite {
    fn drop(&mut self) {
        if !self.finished {
            self.finish(
                &events::METRIC_WRITE_INTERRUPTED,
                "outcome_unconfirmed",
                None,
            );
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn emit_metric(
    log_trace: &LogTrace,
    context: EventContext,
    descriptor: &'static EventDescriptor,
    reason: &'static str,
    stage: &'static str,
    metric_count: u64,
    step: usize,
    values_finite: bool,
    started: Instant,
    error: Option<&ModelError>,
) {
    let explanation = match reason {
        "runtime_unavailable" => "No current Tokio runtime handle was available. The metric was dropped without calling the experiment store. Invoke the logger within the intended runtime; construction alone does not schedule writes.",
        "submission_returned" => "The best-effort task submission call returned. Execution, storage and shutdown flush are not guaranteed; a terminal task event may appear before this record on another thread.",
        "store_returned" => "The experiment store returned Ok for one metric. An in-memory backend is not durable, and this acknowledgment does not confirm training success or completion of an epoch batch.",
        "outcome_unconfirmed" => "The queued or running metric task was dropped without an observed store result, possibly due to runtime shutdown or unwinding. A write may have occurred; inspect stored metrics before replaying because retries are not guaranteed idempotent.",
        "epoch_requested" => "The logger received an epoch metric batch and will submit its entries independently. Writes are best effort, not atomic, and this call does not await their outcomes. Inspect individual store results for partial failures.",
        "empty_epoch" => "The epoch metric map was empty. No per-metric task or store write was requested; this does not imply the training run produced valid measurements.",
        _ => "The experiment store returned an error for a best-effort metric write. Training continues. Check run lifecycle, store availability and the typed cause; a backend may have applied partial changes before returning the error.",
    };
    let mut fields = vec![
        EventField::new("reason", FieldValue::Code(reason)),
        EventField::new(
            "explanation",
            FieldValue::Explanation(
                Explanation::from_reviewed(explanation).expect("reviewed metric outcome"),
            ),
        ),
        EventField::new("stage", FieldValue::Code(stage)),
        EventField::new("metric_count", FieldValue::Count(metric_count)),
        EventField::new("step", FieldValue::Count(step as u64)),
        EventField::new("values_finite", FieldValue::Bool(values_finite)),
        EventField::new(
            "duration_ms",
            FieldValue::DurationMs(started.elapsed().as_millis().min(u64::MAX as u128) as u64),
        ),
    ];
    if let Some(error) = error {
        let (cause, hint) = error.diagnostic_detail();
        fields.push(EventField::new("cause_reason", FieldValue::Code(cause)));
        fields.push(EventField::new(
            "cause_explanation",
            FieldValue::Explanation(
                Explanation::from_reviewed(hint).expect("reviewed model cause"),
            ),
        ));
    }
    let _ = log_trace.emit(&Event {
        descriptor,
        context,
        fields: &fields,
    });
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::experiments::memory_store::InMemoryExperimentStore;
    use crate::experiments::store::ExperimentStoreExt;
    use crate::experiments::types::{Experiment, Run, RunStatus};

    fn make_experiment() -> Experiment {
        Experiment {
            id: "exp-1".to_string(),
            name: "Test".to_string(),
            description: None,
            model_kind_id: "test".to_string(),
            created_at: 1700000000,
            updated_at: 1700000000,
            tags: vec![],
        }
    }

    fn make_run() -> Run {
        Run {
            id: "run-1".to_string(),
            experiment_id: "exp-1".to_string(),
            status: RunStatus::Running,
            hyperparameters: serde_json::json!({}),
            dataset_id: "ds-1".to_string(),
            preprocessing_pipeline_id: None,
            metrics: vec![],
            artifact_path: None,
            started_at: 1700000000,
            finished_at: None,
            error_message: None,
        }
    }

    #[tokio::test]
    async fn test_logger_logs_metric() {
        let store = Arc::new(InMemoryExperimentStore::new());
        store
            .create_experiment_full(&make_experiment())
            .await
            .unwrap();
        store.create_run_full(&make_run()).await.unwrap();

        let logger = ExperimentMetricLogger::new("run-1".to_string(), store.clone());
        logger.log_metric("loss", 0.5, 1);

        // Give the spawned task time to complete
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;

        let metrics = ExperimentStore::get_run_metrics(&*store, "run-1")
            .await
            .unwrap();
        assert_eq!(metrics.len(), 1);
        assert_eq!(metrics[0].name, "loss");
        assert_eq!(metrics[0].value, 0.5);
        assert_eq!(metrics[0].step, 1);
    }

    #[tokio::test]
    async fn test_logger_logs_epoch() {
        let store = Arc::new(InMemoryExperimentStore::new());
        store
            .create_experiment_full(&make_experiment())
            .await
            .unwrap();
        store.create_run_full(&make_run()).await.unwrap();

        let logger = ExperimentMetricLogger::new("run-1".to_string(), store.clone());

        let mut metrics = HashMap::new();
        metrics.insert("loss".to_string(), 0.3);
        metrics.insert("accuracy".to_string(), 0.9);
        logger.log_epoch(5, &metrics);

        // Give spawned tasks time to complete
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;

        let all_metrics = ExperimentStore::get_run_metrics(&*store, "run-1")
            .await
            .unwrap();
        assert_eq!(all_metrics.len(), 2);
    }

    #[tokio::test]
    async fn test_logger_run_id() {
        let store = Arc::new(InMemoryExperimentStore::new());
        let logger = ExperimentMetricLogger::new("run-42".to_string(), store);
        assert_eq!(logger.run_id(), "run-42");
    }

    #[tokio::test]
    async fn test_logger_message_does_not_panic() {
        let store = Arc::new(InMemoryExperimentStore::new());
        let logger = ExperimentMetricLogger::new("run-1".to_string(), store);
        // Should not panic even though run doesn't exist
        logger.log_message("Training started");
    }
    #[derive(Clone, Debug)]
    struct Record {
        code: String,
        fields: Vec<(String, String)>,
        context: EventContext,
    }
    impl Record {
        fn field(&self, key: &str) -> Option<&str> {
            self.fields
                .iter()
                .find(|(k, _)| k == key)
                .map(|(_, v)| v.as_str())
        }
    }
    #[derive(Default)]
    struct Capture(std::sync::Mutex<Vec<Record>>);
    impl product_os_log_trace::EventHook for Capture {
        fn emit(&self, event: &Event<'_>) -> Result<(), product_os_log_trace::EmitError> {
            event.validate().unwrap();
            let mut fields = Vec::new();
            for field in event.fields {
                let remaining: Vec<_> = event
                    .fields
                    .iter()
                    .filter(|f| f.key != field.key)
                    .copied()
                    .collect();
                let required = event
                    .descriptor
                    .fields
                    .iter()
                    .find(|f| f.key == field.key)
                    .unwrap()
                    .required;
                assert_eq!(
                    Event::new(event.descriptor, &remaining).validate().is_err(),
                    required
                );
                let value = match field.value {
                    FieldValue::Code(v) => v.to_owned(),
                    FieldValue::Explanation(v) => {
                        assert!(!v.as_str().is_empty());
                        v.as_str().to_owned()
                    }
                    FieldValue::Count(v) | FieldValue::DurationMs(v) => v.to_string(),
                    FieldValue::Bool(v) => v.to_string(),
                    _ => panic!("unexpected metric field"),
                };
                assert!(!value.contains("PRIVATE_"));
                fields.push((field.key.to_owned(), value));
            }
            self.0.lock().unwrap().push(Record {
                code: event.descriptor.code.as_str().to_owned(),
                fields,
                context: event.context,
            });
            Ok(())
        }
    }
    fn context() -> EventContext {
        EventContext {
            request_id: Some(product_os_log_trace::Identifier([7; 16])),
            trace_id: Some(product_os_log_trace::Identifier([8; 16])),
            span_id: None,
            operation_id: None,
        }
    }
    async fn wait_for(capture: &Capture, reason: &str, count: usize) {
        tokio::time::timeout(std::time::Duration::from_secs(2), async {
            loop {
                if capture
                    .0
                    .lock()
                    .unwrap()
                    .iter()
                    .filter(|row| row.field("reason") == Some(reason))
                    .count()
                    == count
                {
                    break;
                }
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
    }
    struct ControlledStore {
        pending: bool,
        entered: Arc<std::sync::atomic::AtomicBool>,
        inner: InMemoryExperimentStore,
    }
    impl ExperimentStore for ControlledStore {
        fn create_experiment(
            &self,
            name: &str,
        ) -> std::pin::Pin<
            Box<dyn std::future::Future<Output = Result<String, ModelError>> + Send + '_>,
        > {
            self.inner.create_experiment(name)
        }
        fn create_run(
            &self,
            id: &str,
            config: &serde_json::Value,
        ) -> std::pin::Pin<
            Box<dyn std::future::Future<Output = Result<String, ModelError>> + Send + '_>,
        > {
            self.inner.create_run(id, config)
        }
        fn log_metric(
            &self,
            _id: &str,
            _name: &str,
            _value: f64,
            _step: usize,
        ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<(), ModelError>> + Send + '_>>
        {
            Box::pin(async move {
                self.entered
                    .store(true, std::sync::atomic::Ordering::SeqCst);
                if self.pending {
                    std::future::pending().await
                } else {
                    Err(ModelError::Io(std::io::Error::new(
                        std::io::ErrorKind::PermissionDenied,
                        "PRIVATE_path",
                    )))
                }
            })
        }
        fn get_run_metrics(
            &self,
            id: &str,
        ) -> std::pin::Pin<
            Box<
                dyn std::future::Future<
                        Output = Result<Vec<crate::core::storage::MetricEntry>, ModelError>,
                    > + Send
                    + '_,
            >,
        > {
            self.inner.get_run_metrics(id)
        }
        fn list_runs(
            &self,
            id: &str,
        ) -> std::pin::Pin<
            Box<
                dyn std::future::Future<
                        Output = Result<Vec<crate::core::storage::RunSummary>, ModelError>,
                    > + Send
                    + '_,
            >,
        > {
            self.inner.list_runs(id)
        }
    }

    #[test]
    fn diagnostic_metric_without_runtime_and_empty_epoch() {
        let entered = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let store = Arc::new(ControlledStore {
            pending: false,
            entered: entered.clone(),
            inner: InMemoryExperimentStore::new(),
        });
        let capture = Arc::new(Capture::default());
        let logger = ExperimentMetricLogger::new_with_log_trace(
            "PRIVATE_run".into(),
            store,
            LogTrace::from_arc(capture.clone()),
        )
        .with_event_context(context());
        logger.log_metric("PRIVATE_metric", f64::NAN, 9);
        logger.log_epoch(10, &HashMap::new());
        logger.log_message("PRIVATE_message");
        assert!(!entered.load(std::sync::atomic::Ordering::SeqCst));
        let rows = capture.0.lock().unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].field("reason"), Some("runtime_unavailable"));
        assert_eq!(rows[0].field("values_finite"), Some("false"));
        assert_eq!(rows[0].field("step"), Some("9"));
        assert_eq!(rows[1].field("reason"), Some("empty_epoch"));
        assert_eq!(rows[1].field("metric_count"), Some("0"));
        assert!(rows.iter().all(|row| row.context == context()));
    }

    #[tokio::test]
    async fn diagnostic_metric_real_memory_store_and_typed_failure() {
        let capture = Arc::new(Capture::default());
        let store = Arc::new(InMemoryExperimentStore::new());
        store
            .create_experiment_full(&make_experiment())
            .await
            .unwrap();
        store.create_run_full(&make_run()).await.unwrap();
        let logger = ExperimentMetricLogger::new_with_log_trace(
            "run-1".into(),
            store.clone(),
            LogTrace::from_arc(capture.clone()),
        )
        .with_event_context(context());
        logger.log_epoch(
            5,
            &HashMap::from([
                ("PRIVATE_loss".into(), 0.3),
                ("PRIVATE_score".into(), f64::NAN),
            ]),
        );
        wait_for(&capture, "store_returned", 2).await;
        let metrics = ExperimentStore::get_run_metrics(store.as_ref(), "run-1")
            .await
            .unwrap();
        assert_eq!(metrics.len(), 2);
        assert!(
            metrics.iter().any(|metric| metric.value.is_nan()),
            "logging must not change acceptance of values"
        );
        let entered = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let failed = Arc::new(ControlledStore {
            pending: false,
            entered,
            inner: InMemoryExperimentStore::new(),
        });
        let logger = ExperimentMetricLogger::new_with_log_trace(
            "PRIVATE_run".into(),
            failed,
            LogTrace::from_arc(capture.clone()),
        )
        .with_event_context(context());
        logger.log_metric("PRIVATE_metric", 1.0, 6);
        wait_for(&capture, "store_failed", 1).await;
        let rows = capture.0.lock().unwrap();
        assert_eq!(rows.len(), 7);
        assert!(rows.iter().all(|row| row.context == context()));
        let failure = rows
            .iter()
            .find(|row| row.field("reason") == Some("store_failed"))
            .unwrap();
        assert_eq!(failure.field("cause_reason"), Some("permission_denied"));
        assert_eq!(failure.field("stage"), Some("store_write"));
        assert!(failure.code.ends_with("metric_persistence.failed"));
        assert!(rows
            .iter()
            .all(|row| row.field("reason") != Some("outcome_unconfirmed")));
    }

    #[test]
    fn diagnostic_metric_runtime_shutdown_before_and_after_first_poll() {
        for run_task in [false, true] {
            let capture = Arc::new(Capture::default());
            let entered = Arc::new(std::sync::atomic::AtomicBool::new(false));
            let store = Arc::new(ControlledStore {
                pending: true,
                entered: entered.clone(),
                inner: InMemoryExperimentStore::new(),
            });
            let logger = ExperimentMetricLogger::new_with_log_trace(
                "PRIVATE_run".into(),
                store,
                LogTrace::from_arc(capture.clone()),
            )
            .with_event_context(context());
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap();
            {
                let _entered = runtime.enter();
                logger.log_metric("PRIVATE_metric", 2.0, 3);
            }
            if run_task {
                runtime.block_on(async {
                    tokio::time::timeout(std::time::Duration::from_secs(2), async {
                        while !entered.load(std::sync::atomic::Ordering::SeqCst) {
                            tokio::task::yield_now().await;
                        }
                    })
                    .await
                    .unwrap();
                });
            }
            drop(runtime);
            assert_eq!(entered.load(std::sync::atomic::Ordering::SeqCst), run_task);
            let rows = capture.0.lock().unwrap();
            assert_eq!(rows.len(), 2);
            let interrupted = rows
                .iter()
                .find(|row| row.field("reason") == Some("outcome_unconfirmed"))
                .unwrap();
            assert_eq!(
                interrupted.field("stage"),
                Some(if run_task { "store_write" } else { "queued" })
            );
            assert_eq!(interrupted.context, context());
        }
    }
}
