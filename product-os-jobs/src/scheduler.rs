//! Scheduler engine logic for `product-os-jobs`.

use std::collections::HashMap;

use chrono::Duration;

use crate::clock::Clock;
use crate::error::Result;
use crate::traits::{JobDispatcher, LeaseManager, SchedulerStore};
use crate::types::{
    ConcurrencyPolicy, JobOutcome, JobSpec, QueuePolicy, ReconcileDecision, ReconcileOptions,
    RunOrigin, ScheduleSpec, ScheduledRun, ScheduledRunStatus,
};

/// Lightweight counters emitted by one engine pass (for metrics export).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SchedulerMetrics {
    /// Runs reconciled in the last pass.
    pub reconciled: usize,
    /// Runs dispatched in the last pass.
    pub dispatched: usize,
    /// Pending runs skipped due to unsatisfied dependencies.
    pub dependency_blocked: usize,
    /// Submissions rejected due to queue capacity.
    pub queue_rejected: usize,
    /// Duplicate idempotent submissions suppressed.
    pub duplicate_suppressed: usize,
}

/// Aggregate outcome of reconciling schedules in one pass.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ReconciliationReport {
    /// Runs emitted by this reconciliation pass.
    pub emitted: Vec<ScheduledRun>,
    /// Count of skipped backlog slots.
    pub skipped_runs: u64,
    /// Count of suppressed recoveries.
    pub suppressed_runs: u64,
    /// Count of recovered runs emitted.
    pub recovered_runs: u64,
    /// Count of collapsed backlog runs emitted.
    pub collapsed_runs: u64,
    /// Number of schedules where a misfire/backlog was detected.
    pub schedules_with_misfires: usize,
}

/// Scheduler engine coordinating schedules, queue records, and dispatch.
pub struct SchedulerEngine<C, S, D, L> {
    /// Time source.
    pub clock: C,
    /// Durable scheduler storage.
    pub store: S,
    /// Dispatch target for runnable jobs.
    pub dispatcher: D,
    /// Lease coordination backend.
    pub leases: L,
    /// Queue admission policy.
    pub queue_policy: QueuePolicy,
    /// Last-pass metrics snapshot.
    pub metrics: std::sync::Mutex<SchedulerMetrics>,
}

impl<C, S, D, L> SchedulerEngine<C, S, D, L>
where
    C: Clock,
    S: SchedulerStore,
    D: JobDispatcher,
    L: LeaseManager,
{
    /// Construct a new scheduler engine.
    pub fn new(clock: C, store: S, dispatcher: D, leases: L) -> Self {
        Self {
            clock,
            store,
            dispatcher,
            leases,
            queue_policy: QueuePolicy::default(),
            metrics: std::sync::Mutex::new(SchedulerMetrics::default()),
        }
    }

    /// Construct an engine with explicit queue policy.
    pub fn with_queue_policy(
        clock: C,
        store: S,
        dispatcher: D,
        leases: L,
        queue_policy: QueuePolicy,
    ) -> Self {
        Self {
            clock,
            store,
            dispatcher,
            leases,
            queue_policy,
            metrics: std::sync::Mutex::new(SchedulerMetrics::default()),
        }
    }

    /// Register or update a schedule and persist its initial next-run state.
    pub fn register_schedule(&self, mut schedule: ScheduleSpec) -> Result<ScheduleSpec> {
        schedule.trigger.validate()?;
        if schedule.next_run_at.is_none() && schedule.enabled {
            schedule.refresh_next_run(self.clock.now());
        }
        self.store.save_schedule(&schedule)?;
        Ok(schedule)
    }

    /// Reconcile schedules that are due and emit runnable run records.
    pub fn reconcile_due_schedules(&self, limit: usize) -> Result<Vec<ScheduledRun>> {
        Ok(self
            .reconcile_schedules(ReconcileOptions::runtime(limit))?
            .emitted)
    }

    /// Explicit startup/downtime recovery entrypoint.
    ///
    /// This reuses the persisted schedule state and the configured misfire
    /// policies to decide whether missed runs are emitted, collapsed, or skipped.
    pub fn recover_missed_runs_after_downtime(&self, limit: usize) -> Result<Vec<ScheduledRun>> {
        Ok(self
            .reconcile_schedules(ReconcileOptions::startup(limit))?
            .emitted)
    }

    /// Reconcile due schedules with explicit recovery options and a rich report.
    pub fn reconcile_schedules(&self, options: ReconcileOptions) -> Result<ReconciliationReport> {
        let _span =
            tracing::debug_span!("reconcile_schedules", emit_limit = options.emit_limit).entered();
        let now = self.clock.now();
        let schedules = self.store.load_due_schedules(now, options.emit_limit)?;
        let mut report = ReconciliationReport::default();
        let mut remaining_recovery_budget = options.global_recovery_limit.unwrap_or(usize::MAX);

        for mut schedule in schedules {
            if report.emitted.len() >= options.emit_limit {
                break;
            }
            if !schedule.is_due(now) {
                continue;
            }

            let remaining = options.emit_limit.saturating_sub(report.emitted.len());
            let mut schedule_options = options;
            schedule_options.emit_limit = remaining;
            if schedule_options.global_recovery_limit.is_some() {
                schedule_options.global_recovery_limit =
                    Some(remaining_recovery_budget.min(remaining));
            }

            let decision = schedule.reconcile_decision(now, schedule_options);
            if decision.misfire_detected {
                report.schedules_with_misfires += 1;
            }
            if !has_reconciliation_effect(&decision) {
                continue;
            }

            let mut emitted_count = 0usize;
            let mut last_emitted = None;
            for emission in &decision.emissions {
                if is_recovery_origin(emission.origin) {
                    remaining_recovery_budget = remaining_recovery_budget.saturating_sub(1);
                }
                let run = ScheduledRun::from_schedule_with_origin(
                    &schedule,
                    emission.available_at,
                    emission.origin,
                );
                self.store.enqueue_run(&run)?;
                last_emitted = Some(emission.available_at);
                emitted_count += 1;
                report.emitted.push(run);
            }

            update_schedule_after_reconcile(
                &mut schedule,
                &decision,
                emitted_count,
                last_emitted,
                now,
            );
            self.store.save_schedule(&schedule)?;

            report.skipped_runs += decision.skipped_runs;
            report.suppressed_runs += decision.suppressed_runs;
            report.recovered_runs += decision.recovered_runs;
            report.collapsed_runs += decision.collapsed_runs;
        }

        Ok(report)
    }

    /// Reconcile one schedule with explicit recovery options.
    pub fn reconcile_schedule(
        &self,
        schedule_id: uuid::Uuid,
        options: ReconcileOptions,
    ) -> Result<ReconciliationReport> {
        let now = self.clock.now();
        let Some(mut schedule) = self.store.load_schedule(schedule_id)? else {
            return Ok(ReconciliationReport::default());
        };
        if !schedule.is_due(now) || options.emit_limit == 0 {
            return Ok(ReconciliationReport::default());
        }

        let decision = schedule.reconcile_decision(now, options);
        let mut report = ReconciliationReport::default();
        if decision.misfire_detected {
            report.schedules_with_misfires = 1;
        }
        if !has_reconciliation_effect(&decision) {
            return Ok(report);
        }

        let emitted_count = decision.emissions.len();
        let mut last_emitted = None;
        for emission in &decision.emissions {
            let run = ScheduledRun::from_schedule_with_origin(
                &schedule,
                emission.available_at,
                emission.origin,
            );
            self.store.enqueue_run(&run)?;
            last_emitted = Some(emission.available_at);
            report.emitted.push(run);
        }

        update_schedule_after_reconcile(&mut schedule, &decision, emitted_count, last_emitted, now);
        self.store.save_schedule(&schedule)?;
        report.skipped_runs = decision.skipped_runs;
        report.suppressed_runs = decision.suppressed_runs;
        report.recovered_runs = decision.recovered_runs;
        report.collapsed_runs = decision.collapsed_runs;
        Ok(report)
    }

    /// Submit a direct one-off job to the queue.
    pub fn submit_job(&self, job: JobSpec) -> Result<ScheduledRun> {
        if let Some(key) = job.idempotency_key.as_deref() {
            if self.store.find_by_idempotency_key(key)?.is_some() {
                return Err(crate::error::JobsError::DuplicateSubmission(
                    key.to_string(),
                ));
            }
        }
        let pending = self.store.count_pending_runs()?;
        if pending >= self.queue_policy.max_pending_runs {
            return Err(crate::error::JobsError::QueueFull(format!(
                "pending runs {pending} >= cap {}",
                self.queue_policy.max_pending_runs
            )));
        }
        let run = ScheduledRun {
            id: uuid::Uuid::new_v4(),
            schedule_id: None,
            job,
            available_at: self.clock.now(),
            status: ScheduledRunStatus::Pending,
            attempt: 0,
            dispatched_job_id: None,
            origin: RunOrigin::Manual,
            completed_at: None,
            error: None,
        };
        self.store.enqueue_run(&run)?;
        Ok(run)
    }

    /// Chain a follow-up job after successful completion of `parent_run_id`.
    pub fn chain_follow_up(&self, parent_run_id: uuid::Uuid) -> Result<Option<ScheduledRun>> {
        let Some(parent) = self.store.load_run(parent_run_id)? else {
            return Ok(None);
        };
        let Some(follow_up) = parent.job.on_complete.as_ref() else {
            return Ok(None);
        };
        self.submit_job((**follow_up).clone()).map(Some)
    }

    /// Dispatch ready runs through the configured dispatcher.
    pub fn dispatch_ready_runs(&self, limit: usize) -> Result<Vec<ScheduledRun>> {
        self.dispatch_ready_runs_with_leases(limit, "scheduler", Duration::minutes(5))
    }

    /// Dispatch ready runs and attach execution leases to each dispatched run.
    pub fn dispatch_ready_runs_with_leases(
        &self,
        limit: usize,
        lease_holder: &str,
        lease_duration: Duration,
    ) -> Result<Vec<ScheduledRun>> {
        self.dispatch_ready_runs_with_log_trace(
            limit,
            lease_holder,
            lease_duration,
            &product_os_log_trace::LogTrace::noop(),
        )
    }

    /// Dispatch with caller-owned diagnostics for partial external effects.
    pub fn dispatch_ready_runs_with_log_trace(
        &self,
        limit: usize,
        lease_holder: &str,
        lease_duration: Duration,
        log_trace: &product_os_log_trace::LogTrace,
    ) -> Result<Vec<ScheduledRun>> {
        let mut observation = crate::diagnostics::Observation::new(log_trace, "dispatch");
        #[cfg(feature = "distributed-tracing")]
        let span = {
            static DESCRIPTOR: product_os_log_trace::spans::SpanDescriptor =
                product_os_log_trace::spans::SpanDescriptor::new(
                    "product_os.jobs.dispatch_ready_runs_with_leases",
                    product_os_log_trace::spans::SpanKind::Producer,
                    &[],
                );
            product_os_log_trace::opentelemetry::start_span(&DESCRIPTOR)
        };
        #[allow(unused_mut)]
        let mut operation = || {
            let _span = tracing::debug_span!("dispatch_ready_runs", limit).entered();
            let now = self.clock.now();
            observation.stage = "load_ready";
            let ready_runs = self.store.load_ready_runs(now, limit)?;
            observation.stage = "load_active";
            let all_runs = self.store.load_active_runs()?;
            let mut active_by_key = active_concurrency_counts(&all_runs);
            let mut dispatched = Vec::new();
            let mut dependency_blocked = 0usize;

            for mut run in ready_runs {
                observation.stage = "dependencies";
                if !dependencies_met(&self.store, &run)? {
                    dependency_blocked += 1;
                    continue;
                }
                if !can_dispatch_run(&run, &active_by_key) {
                    continue;
                }

                observation.stage = "lease_claim";
                let Some(lease) =
                    self.leases
                        .try_claim(run.id, lease_holder, now, now + lease_duration)?
                else {
                    continue;
                };
                observation.lease_claimed += 1;
                observation.stage = "dispatch";
                match self.dispatcher.dispatch(&run) {
                    Ok(receipt) => {
                        observation.dispatch_returned += 1;
                        run.dispatched_job_id = Some(receipt.execution_id);
                        run.status = ScheduledRunStatus::Dispatched;
                        observation.stage = "save_dispatched";
                        self.store.save_run(&run)?;
                        observation.run_saved += 1;
                        if let Some(policy) = &run.job.concurrency_policy {
                            bump_active_count(&mut active_by_key, policy);
                        }
                        dispatched.push(run);
                    }
                    Err(error) => {
                        observation.stage = "lease_release";
                        observation.prior_cause = Some(crate::diagnostics::cause(&error));
                        self.leases.release_claim(&lease)?;
                        observation.lease_released += 1;
                        observation.stage = "dispatch";
                        observation.prior_cause = None;
                        return Err(error);
                    }
                }

                if dispatched.len() >= limit {
                    break;
                }
            }

            if let Ok(mut metrics) = self.metrics.lock() {
                metrics.dependency_blocked = dependency_blocked;
                metrics.dispatched = dispatched.len();
            }

            Ok(dispatched)
        };
        #[cfg(feature = "distributed-tracing")]
        let result = span.in_scope(operation);
        #[cfg(not(feature = "distributed-tracing"))]
        let result = operation();
        #[cfg(feature = "distributed-tracing")]
        span.end(if result.is_ok() {
            product_os_log_trace::spans::SpanOutcome::Completed
        } else {
            product_os_log_trace::spans::SpanOutcome::Failed
        });
        observation.finish(&result);
        result
    }

    /// Persist the outcome of a previously dispatched run and enqueue a retry when allowed.
    pub fn complete_run(
        &self,
        run_id: uuid::Uuid,
        outcome: JobOutcome,
    ) -> Result<Option<ScheduledRun>> {
        self.complete_run_with_log_trace(run_id, outcome, &product_os_log_trace::LogTrace::noop())
    }

    /// Complete a run with caller-owned diagnostics for partial persistence.
    pub fn complete_run_with_log_trace(
        &self,
        run_id: uuid::Uuid,
        outcome: JobOutcome,
        log_trace: &product_os_log_trace::LogTrace,
    ) -> Result<Option<ScheduledRun>> {
        let trace = log_trace
            .clone()
            .with_context(product_os_log_trace::EventContext {
                request_id: None,
                trace_id: None,
                span_id: None,
                operation_id: Some(product_os_log_trace::Identifier(*run_id.as_bytes())),
            });
        let mut observation = crate::diagnostics::Observation::new(&trace, "complete_run");
        #[cfg(feature = "distributed-tracing")]
        let span = {
            static DESCRIPTOR: product_os_log_trace::spans::SpanDescriptor =
                product_os_log_trace::spans::SpanDescriptor::new(
                    "product_os.jobs.complete_run",
                    product_os_log_trace::spans::SpanKind::Internal,
                    &[],
                );
            product_os_log_trace::opentelemetry::start_span(&DESCRIPTOR)
        };
        #[allow(unused_mut)]
        let mut operation = || {
            let now = self.clock.now();
            observation.stage = "load_run";
            let Some(mut run) = self.store.load_run(run_id)? else {
                return Ok(None);
            };
            if run.status.is_terminal() {
                return Ok(None);
            }

            observation.stage = "update_schedule";
            let retry_run = if outcome.success {
                run.status = ScheduledRunStatus::Completed;
                run.completed_at = Some(now);
                run.error = None;
                self.update_schedule_stats(run.schedule_id, |schedule| {
                    schedule.stats.record_completed(now);
                    if is_recovery_origin(run.origin) {
                        schedule.stats.clear_recovery_failure_streak();
                    }
                })?;
                let _ = self.chain_follow_up(run_id)?;
                None
            } else {
                run.status = ScheduledRunStatus::Failed;
                run.completed_at = Some(now);
                run.error = outcome.error.clone();
                self.update_schedule_after_failure(run.schedule_id, run.origin, now, |schedule| {
                    schedule.stats.record_failed(now);
                })?;
                let retry_is_safe = self.dispatcher.may_retry_failure(&run, &outcome);
                let retry_delay = retry_is_safe
                    .then(|| run.job.retry_policy.retry_delay(run.attempt + 1))
                    .flatten();
                if let Some(delay) = retry_delay {
                    Some(run.retry_from(now, delay))
                } else {
                    run.status = ScheduledRunStatus::DeadLetter;
                    None
                }
            };
            observation.stage = "save_run";
            self.store.save_run(&run)?;
            observation.run_saved += 1;
            observation.stage = "lease_release";
            self.leases.release(run.id)?;
            observation.lease_released += 1;

            if let Some(retry_run) = &retry_run {
                observation.stage = "enqueue_retry";
                self.store.enqueue_run(retry_run)?;
                observation.retry_enqueued += 1;
            }

            Ok(retry_run)
        };
        #[cfg(feature = "distributed-tracing")]
        let result = span.in_scope(operation);
        #[cfg(not(feature = "distributed-tracing"))]
        let result = operation();
        #[cfg(feature = "distributed-tracing")]
        span.end(if result.is_ok() {
            product_os_log_trace::spans::SpanOutcome::Completed
        } else {
            product_os_log_trace::spans::SpanOutcome::Failed
        });
        observation.finish(&result);
        result
    }

    /// Mark a run as cancelled if it exists.
    pub fn cancel_run(&self, run_id: uuid::Uuid) -> Result<Option<ScheduledRun>> {
        let Some(mut run) = self.store.load_run(run_id)? else {
            return Ok(None);
        };
        let now = self.clock.now();
        run.status = ScheduledRunStatus::Cancelled;
        run.completed_at = Some(now);
        self.store.save_run(&run)?;
        self.update_schedule_stats(run.schedule_id, |schedule| {
            schedule.stats.record_cancelled(now);
        })?;
        self.leases.release(run.id)?;
        Ok(Some(run))
    }

    /// Recover dispatched runs whose leases are missing or expired by re-queueing them.
    pub fn recover_stale_dispatched_runs(&self) -> Result<Vec<ScheduledRun>> {
        let now = self.clock.now();
        let runs = self.store.load_active_runs()?;
        let mut recovered = Vec::new();

        for mut run in runs {
            if run.status != ScheduledRunStatus::Dispatched {
                continue;
            }

            let lease = self.leases.load_lease(run.id)?;
            let Some(lease) = lease else {
                run.status = ScheduledRunStatus::Pending;
                run.dispatched_job_id = None;
                self.store.save_run(&run)?;
                recovered.push(run);
                continue;
            };

            if lease.expires_at <= now {
                run.status = ScheduledRunStatus::Pending;
                run.dispatched_job_id = None;
                self.store.save_run(&run)?;
                self.leases.release(run.id)?;
                recovered.push(run);
            }
        }

        Ok(recovered)
    }

    /// Re-queue a dead-letter run as a new pending attempt.
    pub fn replay_dead_letter(&self, run_id: uuid::Uuid) -> Result<Option<ScheduledRun>> {
        let Some(mut run) = self.store.load_run(run_id)? else {
            return Ok(None);
        };
        if run.status != ScheduledRunStatus::DeadLetter {
            return Ok(Some(run));
        }
        let now = self.clock.now();
        run.status = ScheduledRunStatus::Pending;
        run.available_at = now;
        run.completed_at = None;
        run.dispatched_job_id = None;
        run.attempt = 0;
        self.store.save_run(&run)?;
        Ok(Some(run))
    }

    fn update_schedule_stats<F>(&self, schedule_id: Option<uuid::Uuid>, update: F) -> Result<()>
    where
        F: FnOnce(&mut ScheduleSpec),
    {
        let Some(schedule_id) = schedule_id else {
            return Ok(());
        };
        let Some(mut schedule) = self.store.load_schedule(schedule_id)? else {
            return Ok(());
        };
        update(&mut schedule);
        self.store.save_schedule(&schedule)
    }

    fn update_schedule_after_failure<F>(
        &self,
        schedule_id: Option<uuid::Uuid>,
        origin: RunOrigin,
        now: chrono::DateTime<chrono::Utc>,
        update: F,
    ) -> Result<()>
    where
        F: FnOnce(&mut ScheduleSpec),
    {
        let Some(schedule_id) = schedule_id else {
            return Ok(());
        };
        let Some(mut schedule) = self.store.load_schedule(schedule_id)? else {
            return Ok(());
        };
        update(&mut schedule);
        if is_recovery_origin(origin) {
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
        self.store.save_schedule(&schedule)
    }
}

pub(crate) fn has_reconciliation_effect(decision: &ReconcileDecision) -> bool {
    !decision.emissions.is_empty() || decision.skipped_runs > 0 || decision.suppressed_runs > 0
}

pub(crate) fn is_recovery_origin(origin: RunOrigin) -> bool {
    matches!(
        origin,
        RunOrigin::CatchUp | RunOrigin::CollapsedMisfire | RunOrigin::Manual
    )
}

pub(crate) fn update_schedule_after_reconcile(
    schedule: &mut ScheduleSpec,
    decision: &ReconcileDecision,
    emitted_count: usize,
    last_emitted: Option<chrono::DateTime<chrono::Utc>>,
    now: chrono::DateTime<chrono::Utc>,
) {
    if let Some(last_emitted_at) = last_emitted {
        schedule.last_run_at = Some(last_emitted_at);
        schedule
            .stats
            .record_emitted(emitted_count, Some(last_emitted_at));
    }
    schedule.stats.record_reconciliation(decision, now);
    if decision.skipped_runs > 0 {
        schedule.stats.record_skipped(decision.skipped_runs, now);
    }
    if let Some(advance_from) = decision.advance_from {
        schedule.refresh_next_run(advance_from);
    }
}

fn active_concurrency_counts(runs: &[ScheduledRun]) -> HashMap<String, u32> {
    let mut counts = HashMap::new();
    for run in runs {
        if run.status != ScheduledRunStatus::Dispatched {
            continue;
        }
        if let Some(policy) = &run.job.concurrency_policy {
            if let Some(key) = policy.key.as_ref() {
                *counts.entry(key.clone()).or_insert(0) += 1;
            }
        }
    }
    counts
}

fn can_dispatch_run(run: &ScheduledRun, active_by_key: &HashMap<String, u32>) -> bool {
    let Some(policy) = run.job.concurrency_policy.as_ref() else {
        return true;
    };
    let Some(key) = policy.key.as_ref() else {
        return true;
    };
    active_by_key.get(key).copied().unwrap_or(0) < policy.max_concurrent_runs
}

fn bump_active_count(active_by_key: &mut HashMap<String, u32>, policy: &ConcurrencyPolicy) {
    if let Some(key) = policy.key.as_ref() {
        *active_by_key.entry(key.clone()).or_insert(0) += 1;
    }
}

fn dependencies_met<S: SchedulerStore>(store: &S, run: &ScheduledRun) -> Result<bool> {
    for dependency_id in &run.job.depends_on {
        if !store.dependency_satisfied(*dependency_id)? {
            return Ok(false);
        }
    }
    Ok(true)
}
