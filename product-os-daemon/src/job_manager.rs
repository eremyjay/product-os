//! Core job management engine.
//!
//! The [`JobManager`] orchestrates job submission, execution, cancellation,
//! log management, crash recovery, and shutdown behavior.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use tokio::sync::{watch, Mutex, Notify, RwLock, Semaphore};
use uuid::Uuid;

use crate::error::{DaemonError, Result};
use crate::handler::{JobContext, JobHandler, JobLogger};
use crate::job_store::JobStore;
use crate::job_types::{Job, JobLogEntry, JobStatus, LogLevel};
use crate::timestamp::Timestamp;

type JobLogsMap = Arc<RwLock<HashMap<Uuid, Arc<RwLock<Vec<JobLogEntry>>>>>>;

const DAEMON_SUBMISSION_ENVELOPE: &str = "__product_os_daemon_submission";
const DAEMON_SUBMISSION_FORMAT: &str = "format";
const DAEMON_SUBMISSION_FORMAT_V1: &str = "scheduled-run-idempotency-v1";
const DAEMON_SUBMISSION_PAYLOAD: &str = "payload";
const DAEMON_SUBMISSION_IDEMPOTENCY_KEY: &str = "idempotency_key";

fn submission_idempotency_key(job: &Job) -> Option<&str> {
    let envelope = job.payload.get(DAEMON_SUBMISSION_ENVELOPE)?;
    if envelope.get(DAEMON_SUBMISSION_FORMAT)?.as_str()? != DAEMON_SUBMISSION_FORMAT_V1 {
        return None;
    }
    envelope.get(DAEMON_SUBMISSION_IDEMPOTENCY_KEY)?.as_str()
}

fn original_payload(job: &Job) -> &serde_json::Value {
    if submission_idempotency_key(job).is_some() {
        if let Some(payload) = job
            .payload
            .get(DAEMON_SUBMISSION_ENVELOPE)
            .and_then(|envelope| envelope.get(DAEMON_SUBMISSION_PAYLOAD))
        {
            return payload;
        }
    }
    &job.payload
}

fn with_submission_idempotency_key(payload: serde_json::Value, key: &str) -> serde_json::Value {
    let mut envelope = serde_json::Map::new();
    envelope.insert(
        DAEMON_SUBMISSION_FORMAT.to_string(),
        serde_json::Value::String(DAEMON_SUBMISSION_FORMAT_V1.to_string()),
    );
    envelope.insert(
        DAEMON_SUBMISSION_IDEMPOTENCY_KEY.to_string(),
        serde_json::Value::String(key.to_string()),
    );
    envelope.insert(DAEMON_SUBMISSION_PAYLOAD.to_string(), payload);
    let mut job_payload = serde_json::Map::new();
    job_payload.insert(
        DAEMON_SUBMISSION_ENVELOPE.to_string(),
        serde_json::Value::Object(envelope),
    );
    serde_json::Value::Object(job_payload)
}

fn public_job(job: &Job) -> Job {
    let mut public = job.clone();
    public.payload = original_payload(job).clone();
    public
}

#[derive(Clone)]
struct CancelHandle {
    tx: Arc<watch::Sender<bool>>,
    rx: watch::Receiver<bool>,
}

impl CancelHandle {
    fn new() -> Self {
        let (tx, rx) = watch::channel(false);
        Self {
            tx: Arc::new(tx),
            rx,
        }
    }

    fn cancel(&self) {
        let _ = self.tx.send(true);
    }

    fn is_cancelled(&self) -> bool {
        *self.rx.borrow()
    }

    fn receiver(&self) -> watch::Receiver<bool> {
        self.rx.clone()
    }

    async fn cancelled(&mut self) {
        while !*self.rx.borrow() {
            if self.rx.changed().await.is_err() {
                return;
            }
        }
    }
}

struct JobLoggerImpl {
    job_id: Uuid,
    store: Arc<JobStore>,
    job_logs: Arc<RwLock<Vec<JobLogEntry>>>,
}

impl JobLogger for JobLoggerImpl {
    fn log<'a>(
        &'a self,
        level: LogLevel,
        message: String,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send + 'a>> {
        Box::pin(async move {
            let entry = JobLogEntry {
                timestamp: Timestamp::now(),
                level,
                message,
            };

            if self.store.append_log(self.job_id, &entry).await.is_err() {
                tracing::error!("Job log persistence failed");
            }

            self.job_logs.write().await.push(entry);
        })
    }
}

/// The core job management engine.
pub struct JobManager {
    jobs: Arc<RwLock<HashMap<Uuid, Job>>>,
    submission_idempotency_keys: Arc<RwLock<HashMap<String, Uuid>>>,
    submission_idempotency_lock: Mutex<()>,
    store: Arc<JobStore>,
    handlers: Arc<HashMap<String, Arc<dyn JobHandler>>>,
    cancel_handles: Arc<RwLock<HashMap<Uuid, CancelHandle>>>,
    job_logs: JobLogsMap,
    concurrency_semaphore: Arc<Semaphore>,
    completion_notify: Arc<Notify>,
    shutdown_requested: Arc<AtomicBool>,
}

impl JobManager {
    /// Create a new `JobManager`.
    pub async fn new(
        store: JobStore,
        handlers: Vec<Arc<dyn JobHandler>>,
        max_concurrent_jobs: usize,
    ) -> Result<Self> {
        if max_concurrent_jobs == 0 {
            return Err(DaemonError::Internal(
                "max_concurrent_jobs must be greater than 0".to_string(),
            ));
        }

        let mut handler_map = HashMap::new();
        for handler in handlers {
            for job_type in handler.supported_job_types() {
                handler_map.insert(job_type, Arc::clone(&handler));
            }
        }

        let store = Arc::new(store);
        let persisted_jobs = store.load_all_jobs().await?;
        let mut jobs_map = HashMap::new();
        let mut submission_idempotency_keys = HashMap::new();
        let mut re_queue_ids = Vec::new();

        for mut job in persisted_jobs {
            if let Some(key) = submission_idempotency_key(&job) {
                if submission_idempotency_keys
                    .insert(key.to_string(), job.id)
                    .is_some()
                {
                    return Err(DaemonError::Internal(
                        "duplicate persisted job submission idempotency key".into(),
                    ));
                }
            }
            if matches!(job.status, JobStatus::Queued | JobStatus::Running) {
                tracing::info!("Re-queuing recovered job after crash");
                job.status = JobStatus::Queued;
                job.started_at = None;
                job.completed_at = None;
                job.result = None;
                job.error = None;
                store.save_job(&job).await?;
                re_queue_ids.push(job.id);
            }
            jobs_map.insert(job.id, job);
        }

        let manager = Self {
            jobs: Arc::new(RwLock::new(jobs_map)),
            submission_idempotency_keys: Arc::new(RwLock::new(submission_idempotency_keys)),
            submission_idempotency_lock: Mutex::new(()),
            store,
            handlers: Arc::new(handler_map),
            cancel_handles: Arc::new(RwLock::new(HashMap::new())),
            job_logs: Arc::new(RwLock::new(HashMap::new())),
            concurrency_semaphore: Arc::new(Semaphore::new(max_concurrent_jobs)),
            completion_notify: Arc::new(Notify::new()),
            shutdown_requested: Arc::new(AtomicBool::new(false)),
        };

        for job_id in re_queue_ids {
            manager.spawn_job_execution(job_id).await;
        }

        Ok(manager)
    }

    /// Submit a new job for execution.
    pub async fn submit_job(&self, job_type: String, payload: serde_json::Value) -> Result<Uuid> {
        self.submit_job_with_idempotency(job_type, payload, None, None)
            .await
    }

    /// Submit a job using a stable key to deduplicate retransmissions of the
    /// same daemon submission, including after a daemon restart.
    pub async fn submit_job_idempotent(
        &self,
        job_type: String,
        payload: serde_json::Value,
        idempotency_key: String,
    ) -> Result<Uuid> {
        if idempotency_key.trim().is_empty() || idempotency_key.len() > 512 {
            return Err(DaemonError::Internal(
                "idempotency key must contain 1 to 512 bytes".into(),
            ));
        }
        self.submit_job_with_idempotency(job_type, payload, Some(idempotency_key), None)
            .await
    }

    /// Submit a job with correlation metadata when the host trusts its transport.
    /// Invalid or disabled context is discarded without affecting the job.
    #[cfg(feature = "distributed-tracing")]
    pub async fn submit_traced_job(
        &self, job_type: String, payload: serde_json::Value,
        idempotency_key: Option<String>, trace: crate::protocol::JobTraceCarrier,
    ) -> Result<Uuid> {
        if idempotency_key.as_ref().is_some_and(|key| key.trim().is_empty() || key.len() > 512) {
            return Err(DaemonError::Internal("invalid idempotency key".into()));
        }
        let trace = if std::env::var("PRODUCT_OS_TRACE_ACCEPT_REMOTE").as_deref() == Ok("1")
            && trace.version == 1
            && product_os_log_trace::opentelemetry::extract(&trace.traceparent, trace.tracestate.as_deref()).is_some()
        { Some(trace) } else { None };
        self.submit_job_with_idempotency(job_type, payload, idempotency_key, trace).await
    }

    async fn submit_job_with_idempotency(
        &self,
        job_type: String,
        payload: serde_json::Value,
        idempotency_key: Option<String>,
        trace: Option<crate::protocol::JobTraceCarrier>,
    ) -> Result<Uuid> {
        if self.shutdown_requested.load(Ordering::SeqCst) {
            return Err(DaemonError::ShuttingDown);
        }

        if !self.handlers.contains_key(&job_type) {
            return Err(DaemonError::HandlerNotFound(job_type));
        }

        if payload.get(DAEMON_SUBMISSION_ENVELOPE).is_some() {
            return Err(DaemonError::Internal(format!(
                "job payload uses reserved field {DAEMON_SUBMISSION_ENVELOPE}"
            )));
        }

        let _idempotency_guard = if idempotency_key.is_some() {
            Some(self.submission_idempotency_lock.lock().await)
        } else {
            None
        };

        if let Some(key) = idempotency_key.as_deref() {
            let existing_id = self
                .submission_idempotency_keys
                .read()
                .await
                .get(key)
                .copied();
            if let Some(existing_id) = existing_id {
                let jobs = self.jobs.read().await;
                let Some(existing) = jobs.get(&existing_id) else {
                    return Err(DaemonError::Internal(
                        "idempotency index references a missing job".into(),
                    ));
                };
                if existing.job_type != job_type {
                    return Err(DaemonError::Internal(
                        "idempotency key was already used for a different job type".into(),
                    ));
                }
                if original_payload(existing) != &payload {
                    return Err(DaemonError::Internal(
                        "idempotency key was reused with a different job payload".into(),
                    ));
                }
                return Ok(existing.id);
            }
        }

        if self.shutdown_requested.load(Ordering::SeqCst) {
            return Err(DaemonError::ShuttingDown);
        }

        let payload = match idempotency_key.as_deref() {
            Some(key) => with_submission_idempotency_key(payload, key),
            None => payload,
        };
        let mut job = Job::new(job_type, payload);
        job.trace = trace;
        let job_id = job.id;

        self.store.save_job(&job).await?;
        self.jobs.write().await.insert(job_id, job);
        if let Some(key) = idempotency_key {
            self.submission_idempotency_keys
                .write()
                .await
                .insert(key, job_id);
        }
        drop(_idempotency_guard);
        self.spawn_job_execution(job_id).await;

        tracing::info!("Job {} submitted", job_id);
        Ok(job_id)
    }

    /// Signal shutdown: reject new work, cancel queued jobs, and signal active jobs.
    pub async fn begin_shutdown(&self) -> Result<()> {
        if self.shutdown_requested.swap(true, Ordering::SeqCst) {
            return Ok(());
        }

        tracing::info!("Job manager entering shutdown mode");

        let mut queued_to_persist = Vec::new();
        {
            let mut jobs_guard = self.jobs.write().await;
            for job in jobs_guard.values_mut() {
                if job.status == JobStatus::Queued {
                    job.status = JobStatus::Cancelled;
                    job.completed_at = Some(Timestamp::now());
                    job.result = None;
                    job.error = None;
                    queued_to_persist.push(job.clone());
                }
            }
        }

        for job in &queued_to_persist {
            self.store.save_job(job).await?;
        }

        let handles = self.cancel_handles.read().await;
        for (job_id, handle) in handles.iter() {
            tracing::debug!("Signalling cancellation for job {}", job_id);
            handle.cancel();
        }
        let signalled = handles.len();
        drop(handles);

        if !queued_to_persist.is_empty() {
            tracing::info!(
                "Cancelled {} queued jobs during shutdown",
                queued_to_persist.len()
            );
        }
        tracing::info!("Signalled {} active job tasks during shutdown", signalled);
        self.completion_notify.notify_waiters();
        Ok(())
    }

    async fn spawn_job_execution(&self, job_id: Uuid) {
        let jobs = Arc::clone(&self.jobs);
        let store = Arc::clone(&self.store);
        let handlers = Arc::clone(&self.handlers);
        let cancel_handles = Arc::clone(&self.cancel_handles);
        let job_logs_map = Arc::clone(&self.job_logs);
        let semaphore = Arc::clone(&self.concurrency_semaphore);
        let completion_notify = Arc::clone(&self.completion_notify);

        let cancel_handle = CancelHandle::new();
        cancel_handles
            .write()
            .await
            .insert(job_id, cancel_handle.clone());

        #[cfg(feature = "distributed-tracing")]
        let span = {
            static DESCRIPTOR: product_os_log_trace::spans::SpanDescriptor =
                product_os_log_trace::spans::SpanDescriptor::new("product_os.daemon.execute_job", product_os_log_trace::spans::SpanKind::Consumer, &[]);
            let parent = self.jobs.read().await.get(&job_id)
                .filter(|_| std::env::var("PRODUCT_OS_TRACE_ACCEPT_REMOTE").as_deref() == Ok("1"))
                .and_then(|job| job.trace.as_ref())
                .filter(|trace| trace.version == 1)
                .and_then(|trace| product_os_log_trace::opentelemetry::extract(&trace.traceparent, trace.tracestate.as_deref()));
            product_os_log_trace::spans::Span::start_with(
                &product_os_log_trace::opentelemetry::TracingSpanHook, &DESCRIPTOR, &[], parent.as_ref(),
            ).expect("empty job span schema")
        };
        #[cfg(feature = "distributed-tracing")]
        let outcome_jobs = Arc::clone(&self.jobs);
        let execution = async move {
            let mut cancel_before_start = cancel_handle.clone();
            let _permit = tokio::select! {
                permit = semaphore.acquire() => {
                    match permit {
                        Ok(permit) => permit,
                        Err(_) => {
                            tracing::error!("Job {} aborted: concurrency semaphore closed", job_id);
                            Self::fail_job(&jobs, &store, job_id, "Semaphore closed".to_string()).await;
                            cancel_handles.write().await.remove(&job_id);
                            completion_notify.notify_waiters();
                            return;
                        }
                    }
                }
                _ = cancel_before_start.cancelled() => {
                    tracing::info!("Job {} cancelled before execution started", job_id);
                    cancel_handles.write().await.remove(&job_id);
                    completion_notify.notify_waiters();
                    return;
                }
            };

            let log_vec = Arc::new(RwLock::new(Vec::new()));
            job_logs_map
                .write()
                .await
                .insert(job_id, Arc::clone(&log_vec));

            let job_snapshot = {
                let mut jobs_guard = jobs.write().await;
                match jobs_guard.get_mut(&job_id) {
                    Some(job) if job.status == JobStatus::Cancelled => {
                        tracing::info!("Job {} was cancelled before running", job_id);
                        job_logs_map.write().await.remove(&job_id);
                        cancel_handles.write().await.remove(&job_id);
                        completion_notify.notify_waiters();
                        return;
                    }
                    Some(job) => {
                        job.status = JobStatus::Running;
                        job.started_at = Some(Timestamp::now());
                        job.error = None;
                        job.result = None;
                        job.clone()
                    }
                    None => {
                        tracing::error!("Job {} not found in memory at execution time", job_id);
                        job_logs_map.write().await.remove(&job_id);
                        cancel_handles.write().await.remove(&job_id);
                        completion_notify.notify_waiters();
                        return;
                    }
                }
            };

            if store.save_job(&job_snapshot).await.is_err() {
                tracing::error!("Job running state persistence failed");
            }

            let handler = match handlers.get(job_snapshot.job_type.as_str()) {
                Some(handler) => Arc::clone(handler),
                None => {
                    Self::fail_job(
                        &jobs,
                        &store,
                        job_id,
                        format!("No handler for job type: {}", job_snapshot.job_type),
                    )
                    .await;
                    job_logs_map.write().await.remove(&job_id);
                    cancel_handles.write().await.remove(&job_id);
                    completion_notify.notify_waiters();
                    return;
                }
            };

            let logger = JobLoggerImpl {
                job_id,
                store: Arc::clone(&store),
                job_logs: Arc::clone(&log_vec),
            };
            let context = JobContext::new(public_job(&job_snapshot), cancel_handle.receiver());
            let mut cancel_during_run = cancel_handle.clone();

            tracing::debug!("Starting job handler");

            let result = if handler.handles_cancellation() {
                // The handler receives the same signal through JobContext and must be allowed to
                // finish process termination, reaping, and durable lifecycle updates.
                handler.handle(&context, &logger).await
            } else {
                tokio::select! {
                    result = handler.handle(&context, &logger) => result,
                    _ = cancel_during_run.cancelled() => Err("Job cancelled".to_string()),
                }
            };

            let final_logs = log_vec.read().await.clone();
            let mut final_job = None;
            {
                let mut jobs_guard = jobs.write().await;
                if let Some(job) = jobs_guard.get_mut(&job_id) {
                    if job.status != JobStatus::Cancelled {
                        match result {
                            Ok(value) => {
                                job.status = JobStatus::Completed;
                                job.result = Some(value);
                                job.error = None;
                            }
                            Err(err) => {
                                if cancel_handle.is_cancelled() {
                                    job.status = JobStatus::Cancelled;
                                    job.error = None;
                                } else {
                                    job.status = JobStatus::Failed;
                                    job.error = Some(err);
                                }
                                job.result = None;
                            }
                        }
                        job.completed_at = Some(Timestamp::now());
                    } else if job.completed_at.is_none() {
                        job.completed_at = Some(Timestamp::now());
                    }

                    job.logs = final_logs;
                    final_job = Some(job.clone());
                }
            }

            if let Some(job) = final_job {
                if store.save_job(&job).await.is_err() {
                    tracing::error!("Final job state persistence failed");
                }
            }

            cancel_handles.write().await.remove(&job_id);
            job_logs_map.write().await.remove(&job_id);
            completion_notify.notify_waiters();
            tracing::info!("Job {} execution finished", job_id);
        };
        #[cfg(feature = "distributed-tracing")]
        let execution = async move {
            span.scope_future(execution).await;
            let jobs = outcome_jobs.read().await;
            let outcome = match jobs.get(&job_id).map(|job| &job.status) {
                Some(JobStatus::Completed) => product_os_log_trace::spans::SpanOutcome::Completed,
                Some(JobStatus::Failed) => product_os_log_trace::spans::SpanOutcome::Failed,
                _ => product_os_log_trace::spans::SpanOutcome::Interrupted,
            };
            span.end(outcome);
        };
        tokio::spawn(execution);
    }

    async fn fail_job(
        jobs: &Arc<RwLock<HashMap<Uuid, Job>>>,
        store: &Arc<JobStore>,
        job_id: Uuid,
        error: String,
    ) {
        let mut to_persist = None;
        {
            let mut jobs_guard = jobs.write().await;
            if let Some(job) = jobs_guard.get_mut(&job_id) {
                job.status = JobStatus::Failed;
                job.error = Some(error);
                job.result = None;
                job.completed_at = Some(Timestamp::now());
                to_persist = Some(job.clone());
            }
        }

        if let Some(job) = to_persist {
            if store.save_job(&job).await.is_err() {
                tracing::error!("Job failure state persistence failed");
            }
        }
    }

    /// Cancel a running or queued job.
    pub async fn cancel_job(&self, job_id: Uuid) -> Result<()> {
        let mut queued_cancelled = None;
        let should_signal = {
            let mut jobs_guard = self.jobs.write().await;
            let job = jobs_guard
                .get_mut(&job_id)
                .ok_or(DaemonError::JobNotFound(job_id))?;

            match job.status {
                JobStatus::Queued => {
                    job.status = JobStatus::Cancelled;
                    job.completed_at = Some(Timestamp::now());
                    job.result = None;
                    job.error = None;
                    queued_cancelled = Some(job.clone());
                    true
                }
                JobStatus::Running => true,
                ref other => {
                    return Err(DaemonError::Internal(format!(
                        "Cannot cancel job {} in {:?} status",
                        job_id, other
                    )));
                }
            }
        };

        if let Some(job) = queued_cancelled {
            self.store.save_job(&job).await?;
            tracing::info!("Job {} cancelled while queued", job_id);
        }

        if should_signal {
            let handles = self.cancel_handles.read().await;
            if let Some(handle) = handles.get(&job_id) {
                tracing::debug!("Sending cancellation signal for job {}", job_id);
                handle.cancel();
            }
        }

        self.completion_notify.notify_waiters();
        Ok(())
    }

    /// Get job details by id.
    pub async fn get_job(&self, job_id: Uuid) -> Result<Job> {
        let jobs_guard = self.jobs.read().await;
        jobs_guard
            .get(&job_id)
            .map(public_job)
            .ok_or(DaemonError::JobNotFound(job_id))
    }

    /// List jobs with optional status filter and limit.
    pub async fn list_jobs(
        &self,
        status_filter: Option<JobStatus>,
        limit: Option<usize>,
    ) -> Vec<Job> {
        let jobs_guard = self.jobs.read().await;
        let mut jobs: Vec<Job> = jobs_guard
            .values()
            .filter(|job| {
                status_filter
                    .as_ref()
                    .is_none_or(|status| job.status == *status)
            })
            .map(public_job)
            .collect();

        jobs.sort_unstable_by(|a, b| b.created_at.cmp(&a.created_at));

        if let Some(limit) = limit {
            jobs.truncate(limit);
        }

        jobs
    }

    /// Get a job's status/result/error tuple.
    pub async fn get_result(
        &self,
        job_id: Uuid,
    ) -> Result<(JobStatus, Option<serde_json::Value>, Option<String>)> {
        let jobs_guard = self.jobs.read().await;
        let job = jobs_guard
            .get(&job_id)
            .ok_or(DaemonError::JobNotFound(job_id))?;
        Ok((job.status.clone(), job.result.clone(), job.error.clone()))
    }

    /// Stream logs for a job starting from a given index.
    pub async fn stream_logs(
        &self,
        job_id: Uuid,
        from_index: usize,
    ) -> Result<(Vec<JobLogEntry>, bool)> {
        {
            let jobs_guard = self.jobs.read().await;
            if !jobs_guard.contains_key(&job_id) {
                return Err(DaemonError::JobNotFound(job_id));
            }
        }

        let logs_map = self.job_logs.read().await;
        if let Some(log_vec) = logs_map.get(&job_id) {
            let logs = log_vec.read().await;
            let entries = logs.iter().skip(from_index).cloned().collect();
            let is_running = {
                let jobs_guard = self.jobs.read().await;
                jobs_guard
                    .get(&job_id)
                    .is_some_and(|job| job.status == JobStatus::Running)
            };
            return Ok((entries, is_running));
        }
        drop(logs_map);

        let entries = self.store.read_logs(job_id, from_index).await?;
        let is_running = {
            let jobs_guard = self.jobs.read().await;
            jobs_guard
                .get(&job_id)
                .is_some_and(|job| job.status == JobStatus::Running)
        };
        Ok((entries, is_running))
    }

    /// Wait for a job to reach a terminal state.
    pub async fn wait_for_job(&self, job_id: Uuid, timeout: Option<Duration>) -> Result<Job> {
        let deadline = timeout.map(|duration| tokio::time::Instant::now() + duration);

        loop {
            {
                let jobs_guard = self.jobs.read().await;
                match jobs_guard.get(&job_id) {
                    Some(job)
                        if matches!(
                            job.status,
                            JobStatus::Completed | JobStatus::Failed | JobStatus::Cancelled
                        ) =>
                    {
                        return Ok(public_job(job));
                    }
                    Some(_) => {}
                    None => return Err(DaemonError::JobNotFound(job_id)),
                }
            }

            if let Some(deadline) = deadline {
                let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
                if remaining.is_zero() {
                    return Err(DaemonError::Timeout(format!(
                        "Timed out waiting for job {}",
                        job_id
                    )));
                }
                tokio::select! {
                    _ = self.completion_notify.notified() => {}
                    _ = tokio::time::sleep(remaining) => {
                        return Err(DaemonError::Timeout(format!(
                            "Timed out waiting for job {}",
                            job_id
                        )));
                    }
                }
            } else {
                self.completion_notify.notified().await;
            }
        }
    }

    /// Current counts of running, queued, and total jobs.
    pub async fn job_counts(&self) -> (usize, usize, usize) {
        let jobs_guard = self.jobs.read().await;
        let (mut running, mut queued) = (0usize, 0usize);
        for job in jobs_guard.values() {
            match job.status {
                JobStatus::Running => running += 1,
                JobStatus::Queued => queued += 1,
                _ => {}
            }
        }
        (running, queued, jobs_guard.len())
    }

    /// Wait until all queued/running jobs and their execution tasks are drained,
    /// or the timeout expires.
    ///
    /// A job can reach a terminal in-memory state before its final state has
    /// been persisted. Execution handles remain registered until that write
    /// and the rest of task cleanup have completed, so shutdown must wait for
    /// both the job counts and the active handles to reach zero.
    pub async fn wait_for_drain(&self, timeout: Duration) -> bool {
        let deadline = tokio::time::Instant::now() + timeout;

        loop {
            // Register before checking state so a completion between the
            // check and the select cannot be lost.
            let notified = self.completion_notify.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();

            let (running, queued, _) = self.job_counts().await;
            let active_executions = !self.cancel_handles.read().await.is_empty();
            if running == 0 && queued == 0 && !active_executions {
                return true;
            }

            let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
            if remaining.is_zero() {
                return false;
            }

            tokio::select! {
                _ = &mut notified => {}
                _ = tokio::time::sleep(remaining) => return false,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{with_submission_idempotency_key, CancelHandle, JobManager};
    use crate::handler::{JobContext, JobHandler, JobLogger};
    use crate::job_store::JobStore;
    use crate::job_types::{Job, JobStatus};
    use std::time::Duration;

    struct EchoHandler;

    impl JobHandler for EchoHandler {
        fn handle<'a>(
            &'a self,
            context: &'a JobContext,
            _: &'a dyn JobLogger,
        ) -> std::pin::Pin<
            Box<dyn std::future::Future<Output = Result<serde_json::Value, String>> + Send + 'a>,
        > {
            Box::pin(async move { Ok(context.payload().clone()) })
        }

        fn supported_job_types(&self) -> Vec<String> {
            vec!["echo".into()]
        }
    }

    #[tokio::test]
    async fn restart_resumes_persisted_queued_jobs_and_keeps_submission_identity() {
        let temp = tempfile::tempdir().unwrap();
        let store = JobStore::new(temp.path().to_path_buf()).await.unwrap();
        let payload = serde_json::json!({"message": "hello"});
        let job = Job::new(
            "echo".into(),
            with_submission_idempotency_key(payload.clone(), "stable"),
        );
        let id = job.id;
        store.save_job(&job).await.unwrap();

        let manager = JobManager::new(store, vec![std::sync::Arc::new(EchoHandler)], 1)
            .await
            .unwrap();
        let completed = manager
            .wait_for_job(id, Some(Duration::from_secs(5)))
            .await
            .unwrap();
        assert_eq!(completed.status, JobStatus::Completed);
        assert_eq!(completed.result, Some(payload.clone()));
        assert_eq!(
            manager
                .submit_job_idempotent("echo".into(), payload, "stable".into())
                .await
                .unwrap(),
            id
        );
    }

    #[tokio::test]
    async fn wait_for_drain_waits_for_terminal_execution_cleanup() {
        let temp = tempfile::tempdir().expect("temporary jobs directory");
        let store = JobStore::new(temp.path().to_path_buf())
            .await
            .expect("job store");
        let manager = JobManager::new(store, Vec::new(), 1)
            .await
            .expect("job manager");

        let mut job = Job::new("test".to_string(), serde_json::Value::Null);
        job.status = JobStatus::Cancelled;
        job.completed_at = Some(crate::timestamp::Timestamp::now());
        let job_id = job.id;
        manager.jobs.write().await.insert(job_id, job);
        manager
            .cancel_handles
            .write()
            .await
            .insert(job_id, CancelHandle::new());

        assert!(
            !manager.wait_for_drain(Duration::from_millis(10)).await,
            "a terminal in-memory status must not hide an execution task still cleaning up"
        );

        manager.cancel_handles.write().await.remove(&job_id);
        manager.completion_notify.notify_waiters();
        assert!(manager.wait_for_drain(Duration::from_millis(10)).await);
    }
}
