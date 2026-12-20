//! Core scheduling types for `product-os-jobs`.

use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::cron::{cached_parse, expression_next_after};
use crate::error::{JobsError, Result};

mod calendar;
pub use crate::event_trigger::{
    matches_filters, AgentEvent, AgentEventKind, EventContextInclude, EventSourceIdentity,
    EventTriggerFilters, EventTriggerSpec, HarnessQualityContextInclude,
    ModelStepStartContextInclude, SessionFinishedContextInclude, SharedContextInclude,
};
pub use calendar::{CalendarPattern, CalendarTrigger};

/// Defines how a job may be triggered.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub enum TriggerSpec {
    /// Run once as soon as admitted.
    Immediate,
    /// Run once at the given time.
    At(DateTime<Utc>),
    /// Run repeatedly using a fixed interval in seconds.
    Interval {
        /// Interval length in seconds.
        seconds: u64,
    },
    /// Run repeatedly using a cron-like expression.
    ///
    /// Phase 2 stores the rule shape and validates basic non-empty semantics.
    /// Full cron expansion lands in a later phase.
    Cron {
        /// Cron expression string.
        expression: String,
        /// IANA timezone name used for evaluation.
        timezone: String,
    },
    /// Calendar-style recurrence with optional start/end window.
    Calendar(CalendarTrigger),
    /// Fire when a matching agent lifecycle or trace event occurs.
    Event(EventTriggerSpec),
}

impl TriggerSpec {
    /// Return the next run time strictly after `after`.
    pub fn next_after(&self, after: DateTime<Utc>) -> Option<DateTime<Utc>> {
        match self {
            Self::Immediate => Some(after),
            Self::Event(_) => None,
            Self::At(at) => (*at > after).then_some(*at),
            Self::Interval { seconds } => {
                let seconds = i64::try_from(*seconds).ok()?;
                Some(after + Duration::seconds(seconds))
            }
            Self::Cron {
                expression,
                timezone,
            } => cron_next_after(expression, timezone, after),
            Self::Calendar(calendar) => calendar.next_after(after),
        }
    }

    /// Validate trigger configuration (fail fast at registration time).
    pub fn validate(&self) -> Result<()> {
        match self {
            Self::Immediate | Self::Event(_) => Ok(()),
            Self::At(at) => {
                if *at < Utc::now() - Duration::days(366 * 10) {
                    return Err(JobsError::InvalidSchedule(
                        "at trigger time is unreasonably far in the past".into(),
                    ));
                }
                Ok(())
            }
            Self::Interval { seconds } => {
                if *seconds == 0 {
                    return Err(JobsError::InvalidSchedule(
                        "interval seconds must be greater than zero".into(),
                    ));
                }
                Ok(())
            }
            Self::Cron {
                expression,
                timezone,
            } => {
                if expression.trim().is_empty() {
                    return Err(JobsError::InvalidSchedule(
                        "cron expression must not be empty".into(),
                    ));
                }
                if timezone.trim().is_empty() {
                    return Err(JobsError::InvalidSchedule(
                        "cron timezone must not be empty".into(),
                    ));
                }
                cached_parse(expression).map_err(JobsError::InvalidSchedule)?;
                validate_timezone(timezone)?;
                Ok(())
            }
            Self::Calendar(calendar) => calendar.validate(),
        }
    }
}

fn cron_next_after(
    expression: &str,
    timezone: &str,
    after: DateTime<Utc>,
) -> Option<DateTime<Utc>> {
    if expression.trim().is_empty() || timezone.trim().is_empty() {
        return None;
    }
    if timezone == "UTC" || timezone == "Etc/UTC" {
        return expression_next_after(expression, after);
    }
    timezone::zoned_next_after(expression, timezone, after)
        .or_else(|| expression_next_after(expression, after))
}

fn validate_timezone(timezone: &str) -> Result<()> {
    if timezone == "UTC" || timezone == "Etc/UTC" {
        return Ok(());
    }
    timezone::validate_timezone(timezone)
}

pub(crate) fn cron_expression_next_after(
    expression: &str,
    after: DateTime<Utc>,
) -> Option<DateTime<Utc>> {
    expression_next_after(expression, after)
}

mod timezone {
    use chrono::{DateTime, Datelike, Duration, Timelike, Utc};
    use chrono_tz::Tz;

    use crate::cron::cached_parse;

    pub fn validate_timezone(name: &str) -> crate::error::Result<()> {
        name.parse::<Tz>().map_err(|_| {
            crate::error::JobsError::InvalidSchedule(format!("unknown timezone '{name}'"))
        })?;
        Ok(())
    }

    pub fn zoned_next_after(
        expression: &str,
        timezone: &str,
        after: DateTime<Utc>,
    ) -> Option<DateTime<Utc>> {
        let tz: Tz = timezone.parse().ok()?;
        let cron = cached_parse(expression).ok()?;
        let mut local = after.with_timezone(&tz) + Duration::minutes(1);
        local = local.with_second(0)?.with_nanosecond(0)?;
        let horizon = local + Duration::days(366 * 2);
        while local <= horizon {
            let utc = local.with_timezone(&Utc);
            if utc > after
                && cron.matches_parts(
                    local.minute(),
                    local.hour(),
                    local.day(),
                    local.month(),
                    local.weekday(),
                )
            {
                return Some(utc);
            }
            local += Duration::minutes(1);
        }
        None
    }
}

/// Retry behavior for failed jobs.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RetryPolicy {
    /// Maximum number of retry attempts.
    pub max_attempts: u32,
    /// Base backoff delay in seconds.
    pub backoff_seconds: u64,
    /// When true, use exponential backoff (`backoff_seconds * 2^(attempt-1)`).
    #[serde(default)]
    pub exponential: bool,
    /// Optional jitter cap in seconds added to each delay.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub jitter_seconds: Option<u64>,
}

impl Default for RetryPolicy {
    fn default() -> Self {
        Self {
            max_attempts: 0,
            backoff_seconds: 0,
            exponential: false,
            jitter_seconds: None,
        }
    }
}

impl RetryPolicy {
    /// Calculate the retry delay for the given 1-based attempt number.
    pub fn retry_delay(&self, attempt: u32) -> Option<Duration> {
        if attempt == 0 || attempt > self.max_attempts {
            return None;
        }
        let multiplier = if self.exponential {
            1u64.checked_shl(attempt.saturating_sub(1))?
        } else {
            u64::from(attempt)
        };
        let mut total_seconds = self.backoff_seconds.checked_mul(multiplier)?;
        if let Some(jitter) = self.jitter_seconds {
            total_seconds = total_seconds.saturating_add(jitter.min(total_seconds));
        }
        let seconds = i64::try_from(total_seconds).ok()?;
        Some(Duration::seconds(seconds))
    }
}

/// Policy controlling execution concurrency.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ConcurrencyPolicy {
    /// Maximum number of concurrently running jobs for the policy scope.
    pub max_concurrent_runs: u32,
    /// Optional grouping key for shared limits.
    pub key: Option<String>,
}

/// Policy for how missed runs are handled.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub enum MisfirePolicy {
    /// Skip missed executions.
    Skip,
    /// Run once immediately when detected.
    RunOnceNow,
    /// Catch up to a bounded number of missed runs.
    CatchUp {
        /// Maximum number of catch-up runs emitted in one reconciliation pass.
        max_runs: u32,
    },
}

/// Extra recovery controls layered on top of [`MisfirePolicy`].
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RecoverySettings {
    /// Lateness window (seconds) for treating a single missed firing as still runnable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grace_seconds: Option<u64>,
    /// Per-schedule cap on catch-up runs emitted in one reconciliation pass.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_catch_up_runs_per_reconcile: Option<u32>,
    /// Maximum age (seconds) for a due firing to still be recovered.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_catch_up_age_seconds: Option<u64>,
    /// Whether startup recovery should emit missed work for this schedule.
    #[serde(default = "default_true")]
    pub recover_on_startup: bool,
    /// Whether runtime backlog recovery should emit missed work for this schedule.
    #[serde(default = "default_true")]
    pub recover_during_runtime: bool,
    /// Whether catch-up runs should be priority-downgraded by one level.
    #[serde(default)]
    pub downgrade_catch_up_priority: bool,
    /// Quarantine the schedule after this many consecutive failed recovered runs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quarantine_after_consecutive_recovery_failures: Option<u32>,
}

impl Default for RecoverySettings {
    fn default() -> Self {
        Self {
            grace_seconds: None,
            max_catch_up_runs_per_reconcile: None,
            max_catch_up_age_seconds: None,
            recover_on_startup: true,
            recover_during_runtime: true,
            downgrade_catch_up_priority: false,
            quarantine_after_consecutive_recovery_failures: None,
        }
    }
}

fn default_true() -> bool {
    true
}

/// Priority used for queue ordering.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord, Default)]
pub enum JobPriority {
    /// Low priority work.
    Low,
    /// Normal priority work.
    #[default]
    Normal,
    /// High priority work.
    High,
    /// Critical priority work.
    Critical,
}

impl JobPriority {
    /// Lower the priority by one level, preserving `Low`.
    pub fn downgraded(self) -> Self {
        match self {
            Self::Critical => Self::High,
            Self::High => Self::Normal,
            Self::Normal => Self::Low,
            Self::Low => Self::Low,
        }
    }
}

/// Why a run exists in the queue.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum RunOrigin {
    /// Normal scheduled firing.
    #[default]
    OnTime,
    /// Missed run recovered individually.
    CatchUp,
    /// Backlog collapsed into one immediate run.
    CollapsedMisfire,
    /// Retry after a failed execution.
    Retry,
    /// Explicit operator-triggered recovery or run creation.
    Manual,
}

/// Reconciliation mode used when evaluating due schedules.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReconcileMode {
    /// Regular periodic scheduler tick.
    Runtime,
    /// Startup reconciliation after downtime.
    Startup,
    /// Schedule resumption after being paused or quarantined.
    Resume,
    /// Explicit operator-triggered recovery.
    Manual,
}

/// Scheduler-level reconciliation controls.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReconcileOptions {
    /// Why reconciliation is running.
    pub mode: ReconcileMode,
    /// Max runs to emit globally from this pass.
    pub emit_limit: usize,
    /// Max due timestamps to scan per schedule.
    pub scan_limit: usize,
    /// Optional cap on recovered runs across the whole pass.
    pub global_recovery_limit: Option<usize>,
}

impl ReconcileOptions {
    /// Standard runtime reconciliation.
    pub fn runtime(emit_limit: usize) -> Self {
        Self {
            mode: ReconcileMode::Runtime,
            emit_limit,
            scan_limit: 1024,
            global_recovery_limit: None,
        }
    }

    /// Startup recovery reconciliation.
    pub fn startup(emit_limit: usize) -> Self {
        Self {
            mode: ReconcileMode::Startup,
            emit_limit,
            scan_limit: 1024,
            global_recovery_limit: Some(emit_limit),
        }
    }
}

/// Durable execution status for a queued or dispatched run.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub enum ScheduledRunStatus {
    /// Persisted and waiting for its availability time.
    Pending,
    /// Ready to dispatch.
    Ready,
    /// Dispatched into an execution substrate.
    Dispatched,
    /// Finished successfully.
    Completed,
    /// Finished unsuccessfully.
    Failed,
    /// Cancelled or abandoned.
    Cancelled,
    /// Exhausted retries or operator dead-lettered.
    DeadLetter,
}

impl ScheduledRunStatus {
    /// Whether the run has reached a terminal outcome.
    pub fn is_terminal(self) -> bool {
        matches!(
            self,
            Self::Completed | Self::Failed | Self::Cancelled | Self::DeadLetter
        )
    }

    /// Whether the run may still be queued or executing.
    pub fn is_active(self) -> bool {
        !self.is_terminal()
    }
}

/// A durable description of work to be executed.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct JobSpec {
    /// Unique job identifier.
    pub id: Uuid,
    /// Job type routed to an executor.
    pub job_type: String,
    /// Arbitrary job payload.
    pub payload: serde_json::Value,
    /// Queue priority.
    pub priority: JobPriority,
    /// Retry behavior.
    pub retry_policy: RetryPolicy,
    /// Optional concurrency policy.
    pub concurrency_policy: Option<ConcurrencyPolicy>,
    /// Optional idempotency key; duplicate submissions with the same key are ignored.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub idempotency_key: Option<String>,
    /// Run ids that must complete successfully before this job may dispatch.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub depends_on: Vec<Uuid>,
    /// Optional follow-up job enqueued after successful completion.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on_complete: Option<Box<JobSpec>>,
    /// When true, completion is driven by lifecycle callbacks (skip scheduler poll).
    #[serde(default)]
    pub lifecycle_managed: bool,
}

impl JobSpec {
    /// Create a new `JobSpec` with sensible defaults.
    pub fn new(job_type: impl Into<String>, payload: serde_json::Value) -> Self {
        Self {
            id: Uuid::new_v4(),
            job_type: job_type.into(),
            payload,
            priority: JobPriority::default(),
            retry_policy: RetryPolicy::default(),
            concurrency_policy: None,
            idempotency_key: None,
            depends_on: Vec::new(),
            on_complete: None,
            lifecycle_managed: false,
        }
    }
}

/// Describes a schedule that can emit runnable jobs over time.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ScheduleSpec {
    /// Unique schedule identifier.
    pub id: Uuid,
    /// Human-readable schedule name.
    pub name: String,
    /// Trigger definition.
    pub trigger: TriggerSpec,
    /// Template job definition.
    pub job: JobSpec,
    /// Misfire behavior.
    pub misfire_policy: MisfirePolicy,
    /// Deprecated compatibility field mirrored into [`Self::recovery`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grace_seconds: Option<u64>,
    /// Recovery tuning layered on top of the misfire behavior.
    #[serde(default)]
    pub recovery: RecoverySettings,
    /// Whether the schedule is enabled.
    pub enabled: bool,
    /// Whether repeated recovery failures quarantined this schedule.
    #[serde(default)]
    pub quarantined: bool,
    /// Optional next calculated run time.
    pub next_run_at: Option<DateTime<Utc>>,
    /// Time of the last emitted run, if any.
    pub last_run_at: Option<DateTime<Utc>>,
    /// Persistent schedule execution statistics.
    #[serde(default)]
    pub stats: ScheduleStats,
}

impl ScheduleSpec {
    /// Create a new schedule with calculated initial next-run state.
    pub fn new(name: impl Into<String>, trigger: TriggerSpec, job: JobSpec) -> Self {
        let now = Utc::now();
        let next_run_at = match &trigger {
            TriggerSpec::Event(_) => None,
            other => other.next_after(now),
        };
        Self {
            id: Uuid::new_v4(),
            name: name.into(),
            trigger,
            job,
            misfire_policy: MisfirePolicy::Skip,
            grace_seconds: None,
            recovery: RecoverySettings::default(),
            enabled: true,
            quarantined: false,
            next_run_at,
            last_run_at: None,
            stats: ScheduleStats::default(),
        }
    }

    /// Refresh the schedule's next run after `reference_time`.
    pub fn refresh_next_run(&mut self, reference_time: DateTime<Utc>) {
        self.next_run_at = self.trigger.next_after(reference_time);
    }

    /// Returns true if the schedule is enabled and due at or before `now`.
    pub fn is_due(&self, now: DateTime<Utc>) -> bool {
        if matches!(self.trigger, TriggerSpec::Event(_)) {
            return false;
        }
        self.enabled && !self.quarantined && self.next_run_at.is_some_and(|due| due <= now)
    }

    /// Calculate due times that should be emitted at `now` according to the schedule's misfire policy.
    pub fn due_run_times(&self, now: DateTime<Utc>, upper_bound: usize) -> Vec<DateTime<Utc>> {
        self.reconcile_decision(now, ReconcileOptions::runtime(upper_bound))
            .emissions
            .into_iter()
            .map(|emission| emission.available_at)
            .collect()
    }

    /// Compute how missed or due runs should be handled at `now`.
    pub fn reconcile_decision(
        &self,
        now: DateTime<Utc>,
        options: ReconcileOptions,
    ) -> ReconcileDecision {
        let Some(first_due) = self.next_run_at else {
            return ReconcileDecision::default();
        };
        if !self.enabled || self.quarantined || first_due > now || options.emit_limit == 0 {
            return ReconcileDecision::default();
        }

        let due_times = self.enumerate_due_times(now, options.scan_limit);
        if due_times.is_empty() {
            return ReconcileDecision::default();
        }

        let last_due = due_times.last().copied();

        let backlog = due_times.len() > 1;
        let recovery_allowed = match options.mode {
            ReconcileMode::Startup => self.recovery.recover_on_startup,
            ReconcileMode::Runtime => self.recovery.recover_during_runtime || !backlog,
            ReconcileMode::Resume | ReconcileMode::Manual => true,
        };
        if backlog && !recovery_allowed {
            return ReconcileDecision {
                misfire_detected: true,
                suppressed_runs: due_times.len() as u64,
                advance_from: last_due,
                ..ReconcileDecision::default()
            };
        }

        let recovery_limit = self
            .recovery
            .max_catch_up_runs_per_reconcile
            .and_then(|value| usize::try_from(value).ok())
            .unwrap_or(usize::MAX)
            .min(options.global_recovery_limit.unwrap_or(usize::MAX))
            .min(options.emit_limit);

        match self.misfire_policy {
            MisfirePolicy::Skip => self.skip_reconcile(now, &due_times, last_due),
            MisfirePolicy::RunOnceNow => {
                let origin = if backlog || due_times.first().is_some_and(|due| *due < now) {
                    RunOrigin::CollapsedMisfire
                } else {
                    RunOrigin::OnTime
                };
                if origin != RunOrigin::OnTime && recovery_limit == 0 {
                    return ReconcileDecision {
                        misfire_detected: true,
                        suppressed_runs: due_times.len() as u64,
                        advance_from: last_due,
                        ..ReconcileDecision::default()
                    };
                }
                ReconcileDecision {
                    misfire_detected: backlog,
                    recovered_runs: u64::from(origin != RunOrigin::OnTime),
                    collapsed_runs: u64::from(origin == RunOrigin::CollapsedMisfire),
                    skipped_runs: due_times.len().saturating_sub(1) as u64,
                    suppressed_runs: 0,
                    emissions: vec![ReconciledEmission {
                        available_at: if origin == RunOrigin::CollapsedMisfire {
                            now
                        } else {
                            due_times[0]
                        },
                        origin,
                    }],
                    advance_from: Some(now),
                }
            }
            MisfirePolicy::CatchUp { max_runs } => {
                self.catch_up_reconcile(now, &due_times, last_due, recovery_limit, max_runs)
            }
        }
    }

    fn is_beyond_grace(&self, now: DateTime<Utc>, due_at: DateTime<Utc>) -> bool {
        let grace = self.recovery.grace_seconds.or(self.grace_seconds);
        let Some(grace) = grace else {
            return false;
        };
        let lateness = now.signed_duration_since(due_at).num_seconds().max(0) as u64;
        lateness > grace
    }

    fn catch_up_age_exceeded(&self, now: DateTime<Utc>, due_at: DateTime<Utc>) -> bool {
        let Some(max_age) = self.recovery.max_catch_up_age_seconds else {
            return false;
        };
        let lateness = now.signed_duration_since(due_at).num_seconds().max(0) as u64;
        lateness > max_age
    }

    fn enumerate_due_times(&self, now: DateTime<Utc>, scan_limit: usize) -> Vec<DateTime<Utc>> {
        let Some(first_due) = self.next_run_at else {
            return Vec::new();
        };
        if !self.enabled || first_due > now {
            return Vec::new();
        }

        let mut runs = Vec::new();
        let mut cursor = first_due;
        while cursor <= now && runs.len() < scan_limit {
            runs.push(cursor);
            let Some(next) = self.trigger.next_after(cursor) else {
                break;
            };
            if next <= cursor {
                break;
            }
            cursor = next;
        }
        runs
    }

    fn skip_reconcile(
        &self,
        now: DateTime<Utc>,
        due_times: &[DateTime<Utc>],
        last_due: Option<DateTime<Utc>>,
    ) -> ReconcileDecision {
        if due_times.len() > 1 {
            return ReconcileDecision {
                misfire_detected: true,
                skipped_runs: due_times.len() as u64,
                advance_from: last_due,
                ..ReconcileDecision::default()
            };
        }
        if let Some(first_due) = due_times.first().copied() {
            if self.is_beyond_grace(now, first_due) {
                return ReconcileDecision {
                    misfire_detected: true,
                    skipped_runs: 1,
                    advance_from: last_due,
                    ..ReconcileDecision::default()
                };
            }
            return ReconcileDecision {
                emissions: vec![ReconciledEmission {
                    available_at: first_due,
                    origin: RunOrigin::OnTime,
                }],
                advance_from: last_due,
                ..ReconcileDecision::default()
            };
        }
        ReconcileDecision::default()
    }

    fn catch_up_reconcile(
        &self,
        now: DateTime<Utc>,
        due_times: &[DateTime<Utc>],
        last_due: Option<DateTime<Utc>>,
        recovery_limit: usize,
        max_runs: u32,
    ) -> ReconcileDecision {
        let policy_limit = usize::try_from(max_runs).unwrap_or(usize::MAX);
        let effective_limit = recovery_limit.min(policy_limit);
        let mut emissions = Vec::new();
        let mut skipped_runs = 0u64;
        let mut suppressed_runs = 0u64;
        let mut recovered_runs = 0u64;
        let mut misfire_detected = false;

        for (index, due_at) in due_times.iter().copied().enumerate() {
            let is_recovery = due_at < now || index > 0;
            if is_recovery {
                misfire_detected = true;
            }
            if self.catch_up_age_exceeded(now, due_at) {
                suppressed_runs += 1;
                continue;
            }
            if emissions.len() >= effective_limit {
                skipped_runs += 1;
                continue;
            }

            let origin = if is_recovery {
                recovered_runs += 1;
                RunOrigin::CatchUp
            } else {
                RunOrigin::OnTime
            };
            emissions.push(ReconciledEmission {
                available_at: due_at,
                origin,
            });
        }

        ReconcileDecision {
            emissions,
            skipped_runs,
            suppressed_runs,
            recovered_runs,
            misfire_detected,
            advance_from: last_due,
            ..ReconcileDecision::default()
        }
    }
}

/// Persistent schedule execution metadata.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(default)]
pub struct ScheduleStats {
    /// Total number of runs emitted from this schedule.
    pub emitted_runs: u64,
    /// Total number of completed runs.
    pub completed_runs: u64,
    /// Total number of failed runs.
    pub failed_runs: u64,
    /// Total number of cancelled runs.
    pub cancelled_runs: u64,
    /// Total number of missed or collapsed runs skipped by recovery logic.
    pub skipped_runs: u64,
    /// Total number of recovered runs emitted after a miss or backlog.
    pub recovered_runs: u64,
    /// Total number of missed backlogs collapsed into a single run.
    pub collapsed_runs: u64,
    /// Total number of recoverable runs intentionally suppressed by policy.
    pub recovery_suppressed_runs: u64,
    /// Time of the most recently emitted run.
    pub last_emitted_at: Option<DateTime<Utc>>,
    /// Time of the most recent completed run.
    pub last_completed_at: Option<DateTime<Utc>>,
    /// Time of the most recent failed run.
    pub last_failed_at: Option<DateTime<Utc>>,
    /// Time of the most recent cancelled run.
    pub last_cancelled_at: Option<DateTime<Utc>>,
    /// Time the scheduler most recently recorded skipped work for this schedule.
    pub last_skipped_at: Option<DateTime<Utc>>,
    /// Time recovery most recently emitted or collapsed work.
    pub last_recovery_at: Option<DateTime<Utc>>,
    /// Time a misfire/backlog was most recently observed.
    pub last_misfire_at: Option<DateTime<Utc>>,
    /// Time catch-up recovery most recently emitted recovered runs.
    pub last_catch_up_at: Option<DateTime<Utc>>,
    /// Consecutive failed recovered runs.
    pub recovery_failure_streak: u32,
    /// Time the schedule was quarantined due to repeated recovery failures.
    pub quarantined_at: Option<DateTime<Utc>>,
}

impl ScheduleStats {
    pub(crate) fn record_emitted(&mut self, count: usize, last_time: Option<DateTime<Utc>>) {
        self.emitted_runs += count as u64;
        self.last_emitted_at = last_time;
    }

    pub(crate) fn record_reconciliation(
        &mut self,
        decision: &ReconcileDecision,
        at: DateTime<Utc>,
    ) {
        if decision.misfire_detected {
            self.last_misfire_at = Some(at);
        }
        if decision.recovered_runs > 0 || decision.collapsed_runs > 0 {
            self.last_recovery_at = Some(at);
        }
        if decision.recovered_runs > 0 {
            self.recovered_runs += decision.recovered_runs;
            self.last_catch_up_at = Some(at);
        }
        if decision.collapsed_runs > 0 {
            self.collapsed_runs += decision.collapsed_runs;
        }
        if decision.suppressed_runs > 0 {
            self.recovery_suppressed_runs += decision.suppressed_runs;
        }
    }

    pub(crate) fn record_completed(&mut self, at: DateTime<Utc>) {
        self.completed_runs += 1;
        self.last_completed_at = Some(at);
    }

    pub(crate) fn record_failed(&mut self, at: DateTime<Utc>) {
        self.failed_runs += 1;
        self.last_failed_at = Some(at);
    }

    pub(crate) fn record_cancelled(&mut self, at: DateTime<Utc>) {
        self.cancelled_runs += 1;
        self.last_cancelled_at = Some(at);
    }

    pub(crate) fn record_skipped(&mut self, count: u64, at: DateTime<Utc>) {
        self.skipped_runs += count;
        self.last_skipped_at = Some(at);
    }

    pub(crate) fn record_recovered_failure(&mut self, at: DateTime<Utc>) {
        self.recovery_failure_streak = self.recovery_failure_streak.saturating_add(1);
        self.last_failed_at = Some(at);
    }

    pub(crate) fn clear_recovery_failure_streak(&mut self) {
        self.recovery_failure_streak = 0;
    }

    pub(crate) fn record_quarantined(&mut self, at: DateTime<Utc>) {
        self.quarantined_at = Some(at);
    }
}

/// One run emitted by reconciliation along with its origin metadata.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReconciledEmission {
    /// When the run becomes available.
    pub available_at: DateTime<Utc>,
    /// Why the run was emitted.
    pub origin: RunOrigin,
}

/// Outcome of reconciling missed or due schedule runs.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ReconcileDecision {
    /// Runs that should be emitted now.
    pub emissions: Vec<ReconciledEmission>,
    /// Number of due runs intentionally skipped or collapsed.
    pub skipped_runs: u64,
    /// Number of runs suppressed by explicit recovery settings.
    pub suppressed_runs: u64,
    /// Number of recovered runs emitted.
    pub recovered_runs: u64,
    /// Number of backlogs collapsed into one run.
    pub collapsed_runs: u64,
    /// Whether a misfire or backlog was observed.
    pub misfire_detected: bool,
    /// Anchor time used to compute the next future occurrence.
    pub advance_from: Option<DateTime<Utc>>,
}

/// Runnable record emitted by a schedule or direct queue submission.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ScheduledRun {
    /// Unique run identifier.
    pub id: Uuid,
    /// Optional parent schedule identifier.
    pub schedule_id: Option<Uuid>,
    /// Job definition for this run.
    pub job: JobSpec,
    /// When the run becomes ready.
    pub available_at: DateTime<Utc>,
    /// Current durable status.
    pub status: ScheduledRunStatus,
    /// Attempt number starting from 0.
    pub attempt: u32,
    /// External execution identifier, if dispatched.
    pub dispatched_job_id: Option<Uuid>,
    /// Why this run was created.
    #[serde(default)]
    pub origin: RunOrigin,
    /// When the run reached a terminal status, if recorded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub completed_at: Option<DateTime<Utc>>,
    /// Failure details returned by the executor, when the run failed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

impl ScheduledRun {
    /// Build a run from a schedule at the given availability time.
    pub fn from_schedule(schedule: &ScheduleSpec, available_at: DateTime<Utc>) -> Self {
        Self::from_schedule_with_origin(schedule, available_at, RunOrigin::OnTime)
    }

    /// Build a run from a schedule with explicit origin metadata.
    pub fn from_schedule_with_origin(
        schedule: &ScheduleSpec,
        available_at: DateTime<Utc>,
        origin: RunOrigin,
    ) -> Self {
        let mut job = schedule.job.clone();
        if origin == RunOrigin::CatchUp && schedule.recovery.downgrade_catch_up_priority {
            job.priority = job.priority.downgraded();
        }
        Self {
            id: Uuid::new_v4(),
            schedule_id: Some(schedule.id),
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

    /// Returns true if the run can be dispatched at `now`.
    pub fn is_ready(&self, now: DateTime<Utc>) -> bool {
        matches!(
            self.status,
            ScheduledRunStatus::Pending | ScheduledRunStatus::Ready
        ) && self.available_at <= now
    }

    /// Build a retry run scheduled after a failure delay.
    pub fn retry_from(&self, base_time: DateTime<Utc>, delay: Duration) -> Self {
        Self {
            id: Uuid::new_v4(),
            schedule_id: self.schedule_id,
            job: self.job.clone(),
            available_at: base_time + delay,
            status: ScheduledRunStatus::Pending,
            attempt: self.attempt + 1,
            dispatched_job_id: None,
            origin: RunOrigin::Retry,
            completed_at: None,
            error: None,
        }
    }
}

/// Lease information for claimed work.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct JobLease {
    /// Leased job identifier.
    pub job_id: Uuid,
    /// Worker identifier holding the lease.
    pub holder: String,
    /// Lease expiry.
    pub expires_at: DateTime<Utc>,
}

/// Final execution outcome for a job.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct JobOutcome {
    /// Completed job identifier.
    pub job_id: Uuid,
    /// Whether the run succeeded.
    pub success: bool,
    /// Optional structured result payload.
    pub result: Option<serde_json::Value>,
    /// Optional failure message.
    pub error: Option<String>,
}

/// Admission controls for scheduler queue growth.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub struct QueuePolicy {
    /// Maximum pending + ready runs allowed before rejecting new submissions.
    #[serde(default = "default_max_pending_runs")]
    pub max_pending_runs: usize,
    /// Minimum seconds between event-triggered submissions per schedule id.
    #[serde(default)]
    pub event_rate_limit_seconds: u64,
}

fn default_max_pending_runs() -> usize {
    10_000
}

impl Default for QueuePolicy {
    fn default() -> Self {
        Self {
            max_pending_runs: default_max_pending_runs(),
            event_rate_limit_seconds: 0,
        }
    }
}

/// Context passed to a dispatcher when submitting work.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct DispatchRequest {
    /// Scheduled run being dispatched.
    pub run: ScheduledRun,
    /// Optional idempotency token propagated to the executor.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub idempotency_key: Option<String>,
}

/// Information returned by a dispatcher after queue submission.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DispatchReceipt {
    /// Internal scheduled run identifier.
    pub run_id: Uuid,
    /// External execution job identifier.
    pub execution_id: Uuid,
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    #[test]
    fn interval_trigger_advances() {
        let now = Utc::now();
        let next = TriggerSpec::Interval { seconds: 30 }
            .next_after(now)
            .unwrap();
        assert_eq!(next, now + Duration::seconds(30));
    }

    #[test]
    fn retry_policy_caps_attempts() {
        let retry = RetryPolicy {
            max_attempts: 2,
            backoff_seconds: 10,
            exponential: false,
            jitter_seconds: None,
        };
        assert_eq!(retry.retry_delay(1), Some(Duration::seconds(10)));
        assert_eq!(retry.retry_delay(2), Some(Duration::seconds(20)));
        assert_eq!(retry.retry_delay(3), None);
    }

    #[test]
    fn catch_up_misfire_emits_bounded_runs() {
        let now = Utc::now();
        let mut schedule = ScheduleSpec::new(
            "catch-up",
            TriggerSpec::Interval { seconds: 60 },
            JobSpec::new("job", serde_json::json!({})),
        );
        schedule.next_run_at = Some(now - Duration::minutes(3));
        schedule.misfire_policy = MisfirePolicy::CatchUp { max_runs: 2 };

        let runs = schedule.due_run_times(now, 10);
        assert_eq!(runs.len(), 2);
    }

    #[test]
    fn skip_policy_emits_single_on_time_due_run() {
        let now = Utc::now();
        let due = now - Duration::milliseconds(500);
        let mut schedule = ScheduleSpec::new(
            "on-time-at",
            TriggerSpec::At(due),
            JobSpec::new("job", serde_json::json!({})),
        );
        schedule.next_run_at = Some(due);
        schedule.misfire_policy = MisfirePolicy::Skip;

        let decision = schedule.reconcile_decision(now, ReconcileOptions::runtime(10));
        assert_eq!(
            decision
                .emissions
                .iter()
                .map(|emission| emission.available_at)
                .collect::<Vec<_>>(),
            vec![due]
        );
        assert_eq!(decision.skipped_runs, 0);
    }

    #[test]
    fn skip_policy_skips_backlog_but_not_single_due() {
        let now = Utc::now();
        let mut schedule = ScheduleSpec::new(
            "backlog-skip",
            TriggerSpec::Interval { seconds: 60 },
            JobSpec::new("job", serde_json::json!({})),
        );
        schedule.next_run_at = Some(now - Duration::minutes(3));
        schedule.misfire_policy = MisfirePolicy::Skip;

        let decision = schedule.reconcile_decision(now, ReconcileOptions::runtime(10));
        assert!(decision.emissions.is_empty());
        assert_eq!(decision.skipped_runs, 4);
    }

    #[test]
    fn skip_policy_skips_single_due_beyond_grace() {
        let now = Utc::now();
        let due = now - Duration::minutes(10);
        let mut schedule = ScheduleSpec::new(
            "grace-skip",
            TriggerSpec::Interval { seconds: 3600 },
            JobSpec::new("job", serde_json::json!({})),
        );
        schedule.next_run_at = Some(due);
        schedule.misfire_policy = MisfirePolicy::Skip;
        schedule.recovery.grace_seconds = Some(300);

        let decision = schedule.reconcile_decision(now, ReconcileOptions::runtime(10));
        assert!(decision.emissions.is_empty());
        assert_eq!(decision.skipped_runs, 1);
    }

    #[test]
    fn skip_policy_runs_single_due_within_grace() {
        let now = Utc::now();
        let due = now - Duration::minutes(2);
        let mut schedule = ScheduleSpec::new(
            "grace-run",
            TriggerSpec::Interval { seconds: 3600 },
            JobSpec::new("job", serde_json::json!({})),
        );
        schedule.next_run_at = Some(due);
        schedule.misfire_policy = MisfirePolicy::Skip;
        schedule.recovery.grace_seconds = Some(300);

        let decision = schedule.reconcile_decision(now, ReconcileOptions::runtime(10));
        assert_eq!(
            decision
                .emissions
                .iter()
                .map(|emission| emission.available_at)
                .collect::<Vec<_>>(),
            vec![due]
        );
        assert_eq!(decision.skipped_runs, 0);
    }

    #[test]
    fn run_once_now_records_collapsed_missed_runs() {
        let now = Utc::now();
        let mut schedule = ScheduleSpec::new(
            "run-once-now",
            TriggerSpec::Interval { seconds: 60 },
            JobSpec::new("job", serde_json::json!({})),
        );
        schedule.next_run_at = Some(now - Duration::minutes(3));
        schedule.misfire_policy = MisfirePolicy::RunOnceNow;

        let decision = schedule.reconcile_decision(now, ReconcileOptions::runtime(10));
        assert_eq!(decision.emissions.len(), 1);
        assert_eq!(decision.skipped_runs, 3);
        assert_eq!(decision.collapsed_runs, 1);
    }

    #[test]
    fn catch_up_policy_suppresses_runs_beyond_max_age() {
        let now = Utc::now();
        let mut schedule = ScheduleSpec::new(
            "catch-up-age",
            TriggerSpec::Interval { seconds: 60 },
            JobSpec::new("job", serde_json::json!({})),
        );
        schedule.next_run_at = Some(now - Duration::minutes(10));
        schedule.misfire_policy = MisfirePolicy::CatchUp { max_runs: 10 };
        schedule.recovery.max_catch_up_age_seconds = Some(1);

        let decision = schedule.reconcile_decision(now, ReconcileOptions::runtime(10));
        assert_eq!(decision.emissions.len(), 1);
        assert_eq!(decision.suppressed_runs, 10);
    }

    #[test]
    fn cron_expression_finds_next_matching_time() {
        let after = Utc.with_ymd_and_hms(2026, 3, 29, 10, 7, 0).unwrap();
        let next = TriggerSpec::Cron {
            expression: "15 * * * *".to_string(),
            timezone: "UTC".to_string(),
        }
        .next_after(after)
        .unwrap();

        assert_eq!(next, Utc.with_ymd_and_hms(2026, 3, 29, 10, 15, 0).unwrap());
    }

    #[test]
    fn cron_expression_supports_ranges_lists_and_steps() {
        let after = Utc.with_ymd_and_hms(2026, 3, 29, 8, 9, 0).unwrap();
        let next = TriggerSpec::Cron {
            expression: "*/10 8-10 * * 0,1,2,3,4,5,6".to_string(),
            timezone: "UTC".to_string(),
        }
        .next_after(after)
        .unwrap();

        assert_eq!(next, Utc.with_ymd_and_hms(2026, 3, 29, 8, 10, 0).unwrap());
    }

    #[test]
    fn invalid_cron_expression_returns_none() {
        let after = Utc.with_ymd_and_hms(2026, 3, 29, 8, 9, 0).unwrap();
        let next = TriggerSpec::Cron {
            expression: "invalid cron".to_string(),
            timezone: "UTC".to_string(),
        }
        .next_after(after);

        assert!(next.is_none());
    }

    #[test]
    fn legacy_schedule_stats_deserialize_without_new_fields() {
        let json = r#"{
            "id": "30714705-326c-422b-a9e0-17fe54d19d3a",
            "name": "agent-schedule",
            "trigger": { "At": "2026-06-12T09:44:00Z" },
            "job": {
                "id": "2826b3ff-927a-4cc3-882b-62d61ed449ae",
                "job_type": "agent.instruction",
                "payload": {},
                "priority": "Normal",
                "retry_policy": { "max_attempts": 0, "backoff_seconds": 0 }
            },
            "misfire_policy": "Skip",
            "enabled": true,
            "next_run_at": null,
            "last_run_at": "2026-06-12T09:44:00Z",
            "stats": {
                "emitted_runs": 1,
                "completed_runs": 1,
                "failed_runs": 0,
                "cancelled_runs": 0,
                "skipped_runs": 1,
                "last_emitted_at": "2026-06-12T09:44:00Z",
                "last_completed_at": "2026-06-12T09:45:05.207106Z",
                "last_failed_at": null,
                "last_cancelled_at": null,
                "last_skipped_at": "2026-06-12T07:30:00.757500Z"
            }
        }"#;

        let schedule: ScheduleSpec = serde_json::from_str(json).expect("legacy schedule");
        assert_eq!(schedule.stats.recovered_runs, 0);
        assert_eq!(schedule.stats.collapsed_runs, 0);
        assert_eq!(schedule.stats.recovery_failure_streak, 0);
        assert!(schedule.stats.last_recovery_at.is_none());
    }
}
