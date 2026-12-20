//! Coordinated scheduling for stores that support atomic state transitions.
//!
//! Use this API exclusively for a coordinated deployment. Mixing it with
//! unfenced scheduler writes bypasses its guarantees.

use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::clock::Clock;
use crate::error::{JobsError, Result};
use crate::scheduler::{
    has_reconciliation_effect, is_recovery_origin, update_schedule_after_reconcile,
    ReconciliationReport,
};
use crate::traits::SchedulerStore;
use crate::types::{
    JobOutcome, JobSpec, ReconcileOptions, RunOrigin, ScheduleSpec, ScheduledRun,
    ScheduledRunStatus,
};

/// A schedule and its optimistic concurrency revision.
#[derive(Clone, Debug)]
pub struct ScheduleSnapshot {
    /// Current schedule state.
    pub schedule: ScheduleSpec,
    /// Revision observed with the schedule.
    pub revision: i64,
}

/// A claim identity carried through dispatch and completion.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClaimIdentity {
    /// Run being claimed.
    pub run_id: Uuid,
    /// Monotonically increasing claim generation.
    pub generation: i64,
    /// Unique identity of this claim.
    pub token: Uuid,
}

/// Durable dispatch intent handed to an idempotent executor.
#[derive(Clone, Debug)]
pub struct DispatchIntent {
    /// Original run.
    pub run: ScheduledRun,
    /// Claim to return with completion callbacks.
    pub claim: ClaimIdentity,
    /// Ownership of this outbox delivery attempt.
    pub delivery_token: Uuid,
}

/// A dispatched execution and the current claim required to complete it.
#[derive(Clone, Debug)]
pub struct DispatchedClaim {
    /// Current fenced claim.
    pub claim: ClaimIdentity,
    /// Execution ID returned by the executor.
    pub execution_id: Uuid,
}

impl DispatchIntent {
    /// Stable executor deduplication key across delivery and claim retries.
    pub fn idempotency_key(&self) -> String {
        self.run.id.to_string()
    }
}

/// The executor must deduplicate the stable intent key and return the same
/// execution ID on redelivery. Completion must carry the current claim.
pub trait IdempotentDispatcher: Send + Sync {
    /// Deliver or look up the execution for this intent.
    fn deliver(&self, intent: &DispatchIntent) -> Result<Uuid>;
    /// Whether a failed execution may safely be retried as a new run.
    fn may_retry_failure(&self, _run: &ScheduledRun, _outcome: &JobOutcome) -> bool {
        false
    }
}

/// An atomic schedule update and its emitted runs.
pub struct ReconciliationCommit {
    /// Revision on which the decision was based.
    pub expected_revision: i64,
    /// Updated schedule.
    pub schedule: ScheduleSpec,
    /// Runs to insert, keyed by their occurrence time within the schedule.
    pub runs: Vec<ScheduledRun>,
    /// Scheduled occurrence times, one per run. Collapsed runs use the first
    /// missed occurrence even when they become available immediately.
    pub occurrences: Vec<DateTime<Utc>>,
}

/// Atomic completion effects, including any retry or follow-up.
pub struct CompletionCommit {
    /// Claim supplied by the executor.
    pub claim: ClaimIdentity,
    /// Execution ID returned by the dispatcher.
    pub execution_id: Uuid,
    /// Updated terminal run.
    pub run: ScheduledRun,
    /// Updated schedule statistics, when the schedule still exists.
    pub schedule: Option<ScheduleSnapshot>,
    /// New runs resulting from completion.
    pub new_runs: Vec<ScheduledRun>,
}

/// An administrative cancellation guarded by the observed run and schedule.
pub struct CancellationCommit {
    /// Original run state.
    pub expected_run: ScheduledRun,
    /// Cancelled run state.
    pub run: ScheduledRun,
    /// Updated schedule statistics, if present.
    pub schedule: Option<ScheduleSnapshot>,
}

/// Result of admitting a direct submission.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Admission {
    /// The run was inserted.
    Inserted,
    /// The idempotency key already exists.
    Duplicate,
    /// The queue is at capacity.
    Full,
}

/// Storage operations whose preconditions and effects must commit atomically.
/// A false result means the caller's snapshot or claim is no longer current.
pub trait CoordinatedSchedulerStore: SchedulerStore {
    /// Insert or replace a schedule and advance its revision.
    fn put_schedule(&self, schedule: &ScheduleSpec) -> Result<()>;
    /// Read a schedule and revision together.
    fn schedule_snapshot(&self, id: Uuid) -> Result<Option<ScheduleSnapshot>>;
    /// Atomically advance the schedule and insert its occurrences.
    fn commit_reconciliation(&self, commit: &ReconciliationCommit) -> Result<bool>;
    /// Atomically enforce queue capacity and submission idempotency.
    fn admit(&self, run: &ScheduledRun, max_pending: usize) -> Result<Admission>;
    /// Find ready runs without active coordinated claims.
    fn coordinated_ready(&self, now: DateTime<Utc>, limit: usize) -> Result<Vec<ScheduledRun>>;
    /// Atomically validate dependencies and concurrency, claim, and record intent.
    fn prepare_dispatch(
        &self,
        run_id: Uuid,
        due_at: DateTime<Utc>,
        holder: &str,
        lease: Duration,
    ) -> Result<bool>;
    /// Lease one pending or abandoned outbox delivery.
    fn take_dispatch(&self, lease: Duration) -> Result<Option<DispatchIntent>>;
    /// List live dispatched claims for executor status polling.
    fn dispatched_claims(&self, limit: usize) -> Result<Vec<DispatchedClaim>>;
    /// Record the receipt only if both the claim and delivery are current.
    fn acknowledge_dispatch(&self, intent: &DispatchIntent, execution_id: Uuid) -> Result<bool>;
    /// Complete a dispatched claim and all associated effects atomically.
    fn commit_completion(&self, commit: &CompletionCommit) -> Result<bool>;
    /// Cancel the observed run and invalidate any active claim atomically.
    fn commit_cancellation(&self, commit: &CancellationCommit) -> Result<bool>;
    /// Extend a live claim using the store's clock. Expired claims cannot be renewed.
    fn renew_claim(&self, claim: &ClaimIdentity, lease: Duration) -> Result<bool>;
    /// Recover expired claims using ownership checks.
    fn recover_expired(&self, limit: usize) -> Result<usize>;
}

/// Scheduler using transactional coordination and a durable dispatch outbox.
pub struct CoordinatedScheduler<C, S, D> {
    /// Schedule time source.
    pub clock: C,
    /// Transactional store.
    pub store: S,
    /// Executor with idempotent delivery.
    pub dispatcher: D,
    /// Identity used for claims.
    pub holder: String,
}

impl<C: Clock, S: CoordinatedSchedulerStore, D: IdempotentDispatcher>
    CoordinatedScheduler<C, S, D>
{
    /// Create a coordinated scheduler.
    pub fn new(clock: C, store: S, dispatcher: D, holder: impl Into<String>) -> Self {
        Self {
            clock,
            store,
            dispatcher,
            holder: holder.into(),
        }
    }

    /// Register or update a schedule.
    pub fn register_schedule(&self, mut schedule: ScheduleSpec) -> Result<()> {
        schedule.trigger.validate()?;
        if schedule.next_run_at.is_none() && schedule.enabled {
            schedule.refresh_next_run(self.clock.now());
        }
        self.store.put_schedule(&schedule)
    }

    /// Reconcile due schedules. Conflicting snapshots are retried on the next pass.
    pub fn reconcile(&self, options: ReconcileOptions) -> Result<ReconciliationReport> {
        let now = self.clock.now();
        let mut report = ReconciliationReport::default();
        let mut budget = options.global_recovery_limit.unwrap_or(usize::MAX);
        for candidate in self.store.load_due_schedules(now, options.emit_limit)? {
            let Some(snapshot) = self.store.schedule_snapshot(candidate.id)? else {
                continue;
            };
            let mut schedule = snapshot.schedule;
            let remaining = options.emit_limit.saturating_sub(report.emitted.len());
            if remaining == 0 || !schedule.is_due(now) {
                continue;
            }
            let mut opts = options;
            opts.emit_limit = remaining;
            if opts.global_recovery_limit.is_some() {
                opts.global_recovery_limit = Some(budget.min(remaining));
            }
            let decision = schedule.reconcile_decision(now, opts);
            if !has_reconciliation_effect(&decision) {
                continue;
            }
            let runs: Vec<_> = decision
                .emissions
                .iter()
                .map(|emission| {
                    ScheduledRun::from_schedule_with_origin(
                        &schedule,
                        emission.available_at,
                        emission.origin,
                    )
                })
                .collect();
            let occurrences = decision
                .emissions
                .iter()
                .map(|emission| {
                    if emission.origin == RunOrigin::CollapsedMisfire {
                        schedule.next_run_at.unwrap_or(emission.available_at)
                    } else {
                        emission.available_at
                    }
                })
                .collect();
            update_schedule_after_reconcile(
                &mut schedule,
                &decision,
                runs.len(),
                runs.last().map(|r| r.available_at),
                now,
            );
            let commit = ReconciliationCommit {
                expected_revision: snapshot.revision,
                schedule,
                runs,
                occurrences,
            };
            if !self.store.commit_reconciliation(&commit)? {
                if self
                    .store
                    .schedule_snapshot(commit.schedule.id)?
                    .is_some_and(|current| current.revision == commit.expected_revision)
                {
                    return Err(JobsError::Backend(
                        "schedule occurrence already exists; review the schedule rewind".into(),
                    ));
                }
                continue;
            }
            budget = budget.saturating_sub(
                commit
                    .runs
                    .iter()
                    .filter(|r| is_recovery_origin(r.origin))
                    .count(),
            );
            report.emitted.extend(commit.runs);
            report.schedules_with_misfires += usize::from(decision.misfire_detected);
            report.skipped_runs += decision.skipped_runs;
            report.suppressed_runs += decision.suppressed_runs;
            report.recovered_runs += decision.recovered_runs;
            report.collapsed_runs += decision.collapsed_runs;
        }
        Ok(report)
    }

    /// Admit a direct job under a shared pending limit.
    pub fn submit(&self, job: JobSpec, max_pending: usize) -> Result<ScheduledRun> {
        let run = direct_run(job, self.clock.now(), RunOrigin::Manual);
        match self.store.admit(&run, max_pending)? {
            Admission::Inserted => Ok(run),
            Admission::Duplicate => Err(JobsError::DuplicateSubmission(
                run.job.idempotency_key.clone().unwrap_or_default(),
            )),
            Admission::Full => Err(JobsError::QueueFull("shared queue capacity reached".into())),
        }
    }

    /// Prepare dispatch intents for eligible runs.
    pub fn prepare(&self, limit: usize, lease: Duration) -> Result<usize> {
        validate_duration(lease)?;
        if limit == 0 {
            return Ok(0);
        }
        let now = self.clock.now();
        let mut count = 0;
        // Blocked candidates must not occupy the entire dispatch window.
        for run in self.store.coordinated_ready(now, usize::MAX)? {
            count += usize::from(
                self.store
                    .prepare_dispatch(run.id, now, &self.holder, lease)?,
            );
            if count == limit {
                break;
            }
        }
        Ok(count)
    }

    /// Recover expired claims and make their runs eligible for another claim.
    pub fn recover(&self, limit: usize) -> Result<usize> {
        self.store.recover_expired(limit)
    }

    /// Deliver one outbox entry. Errors leave it leased for later redelivery.
    pub fn deliver_one(&self, delivery_lease: Duration) -> Result<bool> {
        validate_duration(delivery_lease)?;
        let Some(intent) = self.store.take_dispatch(delivery_lease)? else {
            return Ok(false);
        };
        let execution_id = self.dispatcher.deliver(&intent)?;
        self.store.acknowledge_dispatch(&intent, execution_id)
    }

    /// Renew a claim while its execution is running.
    pub fn renew(&self, claim: &ClaimIdentity, lease: Duration) -> Result<bool> {
        validate_duration(lease)?;
        self.store.renew_claim(claim, lease)
    }

    /// Administratively cancel a run. An already running executor must stop
    /// its own external work when it observes the invalidated claim.
    pub fn cancel(&self, run_id: Uuid) -> Result<bool> {
        for _ in 0..8 {
            let Some(expected_run) = self.store.load_run(run_id)? else {
                return Ok(false);
            };
            if expected_run.status.is_terminal() {
                return Ok(false);
            }
            let now = self.clock.now();
            let mut schedule = match expected_run.schedule_id {
                Some(id) => self.store.schedule_snapshot(id)?,
                None => None,
            };
            if let Some(snapshot) = &mut schedule {
                snapshot.schedule.stats.record_cancelled(now);
            }
            let mut run = expected_run.clone();
            run.status = ScheduledRunStatus::Cancelled;
            run.completed_at = Some(now);
            if self.store.commit_cancellation(&CancellationCommit {
                expected_run,
                run,
                schedule,
            })? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Complete only the current claim. Stale callbacks return false.
    pub fn complete(
        &self,
        claim: &ClaimIdentity,
        execution_id: Uuid,
        outcome: &JobOutcome,
    ) -> Result<bool> {
        for _ in 0..8 {
            let Some(mut run) = self.store.load_run(claim.run_id)? else {
                return Ok(false);
            };
            if run.status != ScheduledRunStatus::Dispatched
                || run.dispatched_job_id != Some(execution_id)
            {
                return Ok(false);
            }
            let now = self.clock.now();
            let mut schedule = match run.schedule_id {
                Some(id) => self.store.schedule_snapshot(id)?,
                None => None,
            };
            let mut new_runs = Vec::new();
            if outcome.success {
                run.status = ScheduledRunStatus::Completed;
                run.error = None;
                if let Some(snapshot) = &mut schedule {
                    snapshot.schedule.stats.record_completed(now);
                    if is_recovery_origin(run.origin) {
                        snapshot.schedule.stats.clear_recovery_failure_streak();
                    }
                }
                if let Some(job) = &run.job.on_complete {
                    new_runs.push(direct_run((**job).clone(), now, RunOrigin::Manual));
                }
            } else {
                run.status = ScheduledRunStatus::Failed;
                run.error = outcome.error.clone();
                if let Some(snapshot) = &mut schedule {
                    let schedule = &mut snapshot.schedule;
                    schedule.stats.record_failed(now);
                    if is_recovery_origin(run.origin) {
                        schedule.stats.record_recovered_failure(now);
                        if schedule
                            .recovery
                            .quarantine_after_consecutive_recovery_failures
                            .is_some_and(|limit| schedule.stats.recovery_failure_streak >= limit)
                        {
                            schedule.quarantined = true;
                            schedule.enabled = false;
                            schedule.stats.record_quarantined(now);
                        }
                    }
                }
                let delay = self
                    .dispatcher
                    .may_retry_failure(&run, outcome)
                    .then(|| run.job.retry_policy.retry_delay(run.attempt + 1))
                    .flatten();
                if let Some(delay) = delay {
                    new_runs.push(run.retry_from(now, delay));
                } else {
                    run.status = ScheduledRunStatus::DeadLetter;
                }
            }
            run.completed_at = Some(now);
            let commit = CompletionCommit {
                claim: claim.clone(),
                execution_id,
                run,
                schedule,
                new_runs,
            };
            if self.store.commit_completion(&commit)? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Record an executor cancellation only while its claim is current.
    pub fn complete_cancelled(&self, claim: &ClaimIdentity, execution_id: Uuid) -> Result<bool> {
        for _ in 0..8 {
            let Some(mut run) = self.store.load_run(claim.run_id)? else {
                return Ok(false);
            };
            if run.status != ScheduledRunStatus::Dispatched
                || run.dispatched_job_id != Some(execution_id)
            {
                return Ok(false);
            }
            let now = self.clock.now();
            let mut schedule = match run.schedule_id {
                Some(id) => self.store.schedule_snapshot(id)?,
                None => None,
            };
            if let Some(snapshot) = &mut schedule {
                snapshot.schedule.stats.record_cancelled(now);
            }
            run.status = ScheduledRunStatus::Cancelled;
            run.completed_at = Some(now);
            if self.store.commit_completion(&CompletionCommit {
                claim: claim.clone(),
                execution_id,
                run,
                schedule,
                new_runs: Vec::new(),
            })? {
                return Ok(true);
            }
        }
        Ok(false)
    }
}

pub(crate) fn validate_duration(duration: Duration) -> Result<i64> {
    duration
        .num_microseconds()
        .filter(|n| *n > 0)
        .ok_or_else(|| {
            JobsError::Backend("lease duration must be positive and fit in microseconds".into())
        })
}

fn direct_run(job: JobSpec, available_at: DateTime<Utc>, origin: RunOrigin) -> ScheduledRun {
    ScheduledRun {
        id: Uuid::new_v4(),
        schedule_id: None,
        job,
        available_at,
        status: ScheduledRunStatus::Pending,
        attempt: 0,
        dispatched_job_id: None,
        origin,
        completed_at: None,
        error: None,
    }
}
