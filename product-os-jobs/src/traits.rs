//! Public trait boundaries for `product-os-jobs`.

use chrono::{DateTime, Utc};
use uuid::Uuid;

use crate::error::Result;
use crate::types::{DispatchReceipt, JobLease, JobOutcome, ScheduleSpec, ScheduledRun};

/// Persistence interface for scheduler state.
pub trait SchedulerStore: Send + Sync {
    /// Persist or update a schedule definition.
    fn save_schedule(&self, schedule: &ScheduleSpec) -> Result<()>;
    /// Load a specific schedule if it exists.
    fn load_schedule(&self, schedule_id: Uuid) -> Result<Option<ScheduleSpec>>;
    /// Load all known schedules.
    fn load_schedules(&self) -> Result<Vec<ScheduleSpec>>;
    /// Load schedules due at or before `now`.
    fn load_due_schedules(&self, now: DateTime<Utc>, limit: usize) -> Result<Vec<ScheduleSpec>> {
        Ok(self
            .load_schedules()?
            .into_iter()
            .filter(|schedule| schedule.is_due(now))
            .take(limit)
            .collect())
    }
    /// Count pending + ready runs.
    fn count_pending_runs(&self) -> Result<usize> {
        Ok(self
            .load_runs()?
            .into_iter()
            .filter(|run| {
                matches!(
                    run.status,
                    crate::types::ScheduledRunStatus::Pending
                        | crate::types::ScheduledRunStatus::Ready
                )
            })
            .count())
    }
    /// Find an active run by idempotency key.
    fn find_by_idempotency_key(&self, key: &str) -> Result<Option<ScheduledRun>> {
        let _ = key;
        Ok(None)
    }
    /// Whether a dependency run has completed successfully.
    fn dependency_satisfied(&self, dependency_id: Uuid) -> Result<bool> {
        Ok(self
            .load_run(dependency_id)?
            .is_some_and(|run| run.status == crate::types::ScheduledRunStatus::Completed))
    }
    /// Persist a runnable job run record.
    fn enqueue_run(&self, run: &ScheduledRun) -> Result<()>;
    /// Load ready-to-dispatch runs up to the requested limit.
    fn load_ready_runs(&self, now: DateTime<Utc>, limit: usize) -> Result<Vec<ScheduledRun>>;
    /// Load a previously persisted run.
    fn load_run(&self, run_id: Uuid) -> Result<Option<ScheduledRun>>;
    /// Load all persisted runs.
    fn load_runs(&self) -> Result<Vec<ScheduledRun>>;
    /// Load runs that may still be queued or executing.
    fn load_active_runs(&self) -> Result<Vec<ScheduledRun>> {
        Ok(self
            .load_runs()?
            .into_iter()
            .filter(|run| run.status.is_active())
            .collect())
    }
    /// Update a run after dispatch or completion.
    fn save_run(&self, run: &ScheduledRun) -> Result<()>;
}

/// Dispatches runnable jobs into an execution substrate.
pub trait JobDispatcher: Send + Sync {
    /// Dispatch a scheduled run for execution.
    fn dispatch(&self, run: &ScheduledRun) -> Result<DispatchReceipt>;

    /// Whether a failed job of this type may be executed again under its
    /// configured [`RetryPolicy`](crate::types::RetryPolicy).
    ///
    /// Dispatchers must opt in only when the job operation is idempotent or
    /// otherwise safe to repeat. The default keeps unknown job types from
    /// being replayed automatically.
    fn may_retry_failure(&self, _run: &ScheduledRun, _outcome: &JobOutcome) -> bool {
        false
    }
}

/// Receives outcomes for completed executions.
pub trait JobExecutor: Send + Sync {
    /// Record a completed job outcome.
    fn complete(&self, outcome: &JobOutcome) -> Result<()>;
}

/// Manages leases for work in progress.
pub trait LeaseManager: Send + Sync {
    /// Claim a lease for the given job.
    fn claim(&self, job_id: Uuid, holder: &str, expires_at: DateTime<Utc>) -> Result<JobLease>;
    /// Try to claim work, returning `None` when another owner already holds it.
    /// Backends with exclusive claims should override this method.
    fn try_claim(
        &self,
        job_id: Uuid,
        holder: &str,
        _now: DateTime<Utc>,
        expires_at: DateTime<Utc>,
    ) -> Result<Option<JobLease>> {
        self.claim(job_id, holder, expires_at).map(Some)
    }
    /// Release a claim after dispatch fails. Exclusive backends can check ownership.
    fn release_claim(&self, lease: &JobLease) -> Result<()> {
        self.release(lease.job_id)
    }
    /// Load a lease for the given job if one exists.
    fn load_lease(&self, job_id: Uuid) -> Result<Option<JobLease>>;
    /// Load all active leases.
    fn load_leases(&self) -> Result<Vec<JobLease>>;
    /// Release the current lease for the job if present.
    fn release(&self, job_id: Uuid) -> Result<()>;
}
