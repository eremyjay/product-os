//! Idempotent daemon dispatch and fenced completion polling.

use std::collections::HashSet;
use std::sync::{mpsc, Arc};
use std::time::Duration as Timeout;

use chrono::Duration;
use product_os_daemon::{DaemonClient, DaemonListenAddr, JobStatus};
use tokio::runtime::Runtime;
use uuid::Uuid;

use crate::clock::Clock;
use crate::coordination::{
    validate_duration, CoordinatedScheduler, CoordinatedSchedulerStore, DispatchIntent,
    IdempotentDispatcher,
};
use crate::error::{JobsError, Result};
use crate::types::{JobOutcome, ScheduledRun};

type Work = Box<dyn FnOnce(&DaemonClient, &Runtime, Timeout) + Send>;

/// Dispatches through one durable `product-os-daemon` endpoint.
///
/// The daemon must retain its job records and their idempotency keys across
/// restarts. All scheduler instances must target the same logical daemon.
#[derive(Clone)]
pub struct DaemonIdempotentDispatcher {
    worker: mpsc::Sender<Work>,
    retryable_types: Arc<HashSet<String>>,
}

impl DaemonIdempotentDispatcher {
    /// Connect requests through a dedicated runtime with a per-RPC timeout.
    pub fn new(listen: DaemonListenAddr, timeout: Timeout) -> Result<Self> {
        if timeout.is_zero() {
            return Err(JobsError::Dispatch(
                "daemon RPC timeout must be positive".into(),
            ));
        }
        let (worker, requests) = mpsc::channel::<Work>();
        let (ready, startup) = mpsc::sync_channel(1);
        std::thread::Builder::new()
            .name("jobs-daemon-dispatch".into())
            .spawn(move || {
                let runtime = match tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                {
                    Ok(runtime) => runtime,
                    Err(error) => {
                        let _ = ready.send(Err(JobsError::Dispatch(error.to_string())));
                        return;
                    }
                };
                let client = DaemonClient::new(listen);
                if ready.send(Ok(())).is_err() {
                    return;
                }
                for request in requests {
                    request(&client, &runtime, timeout);
                }
            })
            .map_err(|error| JobsError::Dispatch(error.to_string()))?;
        startup
            .recv()
            .map_err(|error| JobsError::Dispatch(error.to_string()))??;
        Ok(Self {
            worker,
            retryable_types: Arc::default(),
        })
    }

    /// Opt in job types whose failed operations are safe to execute again.
    pub fn with_retryable_job_types(mut self, types: impl IntoIterator<Item = String>) -> Self {
        self.retryable_types = Arc::new(types.into_iter().collect());
        self
    }

    fn call<T: Send + 'static>(
        &self,
        operation: impl FnOnce(&DaemonClient, &Runtime, Timeout) -> Result<T> + Send + 'static,
    ) -> Result<T> {
        let (sender, receiver) = mpsc::sync_channel(1);
        self.worker
            .send(Box::new(move |client, runtime, timeout| {
                let _ = sender.send(operation(client, runtime, timeout));
            }))
            .map_err(|_| JobsError::Dispatch("daemon dispatcher stopped".into()))?;
        receiver
            .recv()
            .map_err(|error| JobsError::Dispatch(error.to_string()))?
    }

    fn status(&self, execution_id: Uuid) -> Result<JobStatusSnapshot> {
        self.call(move |client, runtime, timeout| {
            let job = runtime
                .block_on(async {
                    tokio::time::timeout(timeout, client.get_job(execution_id)).await
                })
                .map_err(|_| JobsError::Dispatch("daemon status RPC timed out".into()))?
                .map_err(|error| JobsError::Dispatch(error.to_string()))?;
            Ok(JobStatusSnapshot {
                status: job.status,
                result: job.result,
                error: job.error,
            })
        })
    }
}

struct JobStatusSnapshot {
    status: JobStatus,
    result: Option<serde_json::Value>,
    error: Option<String>,
}

impl IdempotentDispatcher for DaemonIdempotentDispatcher {
    fn deliver(&self, intent: &DispatchIntent) -> Result<Uuid> {
        let job_type = intent.run.job.job_type.clone();
        let payload = intent.run.job.payload.clone();
        let key = intent.idempotency_key();
        self.call(move |client, runtime, timeout| {
            runtime
                .block_on(async {
                    tokio::time::timeout(
                        timeout,
                        client.submit_job_idempotent(&job_type, payload, &key),
                    )
                    .await
                })
                .map_err(|_| JobsError::Dispatch("daemon submission RPC timed out".into()))?
                .map_err(|error| JobsError::Dispatch(error.to_string()))
        })
    }

    fn may_retry_failure(&self, run: &ScheduledRun, outcome: &JobOutcome) -> bool {
        !outcome.success && self.retryable_types.contains(&run.job.job_type)
    }
}

/// Results from one daemon completion polling pass.
#[derive(Debug, Default)]
pub struct CompletionPollReport {
    /// Terminal executions committed to the scheduler.
    pub completed: usize,
    /// Executions still queued or running.
    pub pending: usize,
    /// Claims that changed or expired during polling.
    pub stale: usize,
    /// Per-execution RPC or completion errors, for retry on a later pass.
    pub errors: Vec<(Uuid, String)>,
}

impl<C: Clock, S: CoordinatedSchedulerStore>
    CoordinatedScheduler<C, S, DaemonIdempotentDispatcher>
{
    /// Poll daemon jobs and complete them with the current database claim.
    /// Live claims are renewed before polling. Run this periodically, well
    /// before the claim lease expires. Expired claims require recovery.
    pub fn poll_daemon_completions(
        &self,
        limit: usize,
        lease: Duration,
    ) -> Result<CompletionPollReport> {
        validate_duration(lease)?;
        let mut report = CompletionPollReport::default();
        for entry in self.store.dispatched_claims(limit)? {
            let result = (|| -> Result<Option<bool>> {
                if !self.store.renew_claim(&entry.claim, lease)? {
                    return Ok(Some(false));
                }
                let job = self.dispatcher.status(entry.execution_id)?;
                match job.status {
                    JobStatus::Queued | JobStatus::Running => Ok(None),
                    JobStatus::Completed | JobStatus::Failed => {
                        let success = job.status == JobStatus::Completed;
                        let outcome = JobOutcome {
                            job_id: entry.claim.run_id,
                            success,
                            result: job.result,
                            error: job.error,
                        };
                        self.complete(&entry.claim, entry.execution_id, &outcome)
                            .map(Some)
                    }
                    JobStatus::Cancelled => self
                        .complete_cancelled(&entry.claim, entry.execution_id)
                        .map(Some),
                }
            })();
            match result {
                Ok(Some(true)) => report.completed += 1,
                Ok(Some(false)) => report.stale += 1,
                Ok(None) => report.pending += 1,
                Err(error) => report.errors.push((entry.execution_id, error.to_string())),
            }
        }
        Ok(report)
    }
}
