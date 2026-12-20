//! In-memory indexes for schedules, runs, and leases.

use std::cmp::Reverse;
use std::collections::{BTreeSet, BinaryHeap, HashMap, HashSet};
use std::sync::{Arc, Mutex};

use chrono::{DateTime, Utc};
use uuid::Uuid;

use crate::types::{JobLease, ScheduleSpec, ScheduledRun, ScheduledRunStatus};

/// Background run-index warmup progress.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RunWarmupPhase {
    /// Warmup has not started.
    #[default]
    Idle,
    /// Scanning and indexing run files.
    Running,
    /// Full pass finished.
    Complete,
    /// Warmup failed partway through.
    Failed,
}

/// Shared warmup progress for status endpoints and logs.
#[derive(Debug, Clone, Default)]
pub struct RunIndexWarmup {
    phase: RunWarmupPhase,
    pub(crate) total_paths: usize,
    pub(crate) scanned: usize,
    pub(crate) pruned: usize,
    pub(crate) indexed: usize,
    pub(crate) bytes_scanned: u64,
    pub(crate) active: usize,
    pub(crate) terminal_kept: usize,
    pub(crate) last_batch_scanned: usize,
    pub(crate) last_batch_pruned: usize,
}

impl RunIndexWarmup {
    /// Current phase.
    pub fn phase(&self) -> RunWarmupPhase {
        self.phase
    }

    /// Bytes read while scanning persisted run records.
    pub fn bytes_scanned(&self) -> u64 {
        self.bytes_scanned
    }

    /// Run files visited by the warmup scan.
    pub fn scanned(&self) -> usize {
        self.scanned
    }

    /// Run files pruned during the warmup scan.
    pub fn pruned(&self) -> usize {
        self.pruned
    }

    /// Whether background indexing is still in progress.
    pub fn is_running(&self) -> bool {
        self.phase == RunWarmupPhase::Running
    }

    /// Mark warmup started.
    pub fn begin(&mut self, total_paths: usize) {
        self.phase = RunWarmupPhase::Running;
        self.total_paths = total_paths;
    }

    /// Mark warmup complete.
    pub fn mark_complete(&mut self, report: crate::storage::RunMaintenanceReport) {
        self.phase = RunWarmupPhase::Complete;
        self.scanned = report.scanned;
        self.bytes_scanned = report.bytes_scanned;
        self.pruned = report.pruned;
        self.indexed = report.loaded;
        self.active = report.active;
        self.terminal_kept = report.terminal_kept;
    }

    /// Mark warmup failed.
    pub fn mark_failed(&mut self) {
        self.phase = RunWarmupPhase::Failed;
    }

    /// Advance warmup batch progress.
    pub fn advance_batch(
        &mut self,
        batch_scanned: usize,
        batch_pruned: usize,
        report: crate::storage::RunMaintenanceReport,
        indexed_runs: usize,
    ) {
        self.scanned = report.scanned;
        self.bytes_scanned = report.bytes_scanned;
        self.pruned = report.pruned;
        self.indexed = indexed_runs;
        self.active = report.active;
        self.terminal_kept = report.terminal_kept;
        self.last_batch_scanned = batch_scanned;
        self.last_batch_pruned = batch_pruned;
    }
}

/// In-memory schedule index keyed by id with a due-time heap.
#[derive(Debug, Default)]
pub struct ScheduleIndex {
    inner: Mutex<ScheduleIndexInner>,
}

#[derive(Debug, Default)]
struct ScheduleIndexInner {
    schedules: HashMap<Uuid, ScheduleSpec>,
    due_heap: BinaryHeap<Reverse<(DateTime<Utc>, Uuid)>>,
}

impl ScheduleIndex {
    /// Empty schedule index.
    pub fn new() -> Self {
        Self::default()
    }

    /// Upsert one schedule and refresh due ordering.
    pub fn upsert(&self, schedule: ScheduleSpec) {
        let mut guard = self.inner.lock().expect("schedule index lock");
        guard.schedules.insert(schedule.id, schedule.clone());
        if let Some(next) = schedule.next_run_at {
            guard.due_heap.push(Reverse((next, schedule.id)));
        }
    }

    /// Remove a schedule from the index.
    pub fn remove(&self, schedule_id: Uuid) {
        self.inner
            .lock()
            .expect("schedule index lock")
            .schedules
            .remove(&schedule_id);
    }

    /// Load schedules due at or before `now`, up to `limit`.
    pub fn due_schedules(&self, now: DateTime<Utc>, limit: usize) -> Vec<ScheduleSpec> {
        let guard = self.inner.lock().expect("schedule index lock");
        let mut due = Vec::new();
        for schedule in guard.schedules.values() {
            if schedule.is_due(now) {
                due.push(schedule.clone());
                if due.len() >= limit {
                    break;
                }
            }
        }
        due.sort_by_key(|schedule| schedule.next_run_at);
        due
    }

    /// All schedules in the index.
    pub fn all(&self) -> Vec<ScheduleSpec> {
        let mut schedules: Vec<_> = self
            .inner
            .lock()
            .expect("schedule index lock")
            .schedules
            .values()
            .cloned()
            .collect();
        schedules.sort_by_key(|schedule| schedule.next_run_at);
        schedules
    }

    /// Lookup one schedule.
    pub fn get(&self, schedule_id: Uuid) -> Option<ScheduleSpec> {
        self.inner
            .lock()
            .expect("schedule index lock")
            .schedules
            .get(&schedule_id)
            .cloned()
    }

    /// Replace all schedules from a snapshot.
    pub fn replace_all(&self, schedules: Vec<ScheduleSpec>) {
        let mut guard = self.inner.lock().expect("schedule index lock");
        guard.schedules.clear();
        guard.due_heap.clear();
        for schedule in schedules {
            if let Some(next) = schedule.next_run_at {
                guard.due_heap.push(Reverse((next, schedule.id)));
            }
            guard.schedules.insert(schedule.id, schedule);
        }
    }

    /// Number of indexed schedules.
    pub fn len(&self) -> usize {
        self.inner
            .lock()
            .expect("schedule index lock")
            .schedules
            .len()
    }
}

/// Thread-safe in-memory run index with status-aware lookups.
#[derive(Debug)]
pub struct RunIndex {
    inner: Mutex<RunIndexInner>,
}

#[derive(Debug, Default)]
struct RunIndexInner {
    runs: HashMap<Uuid, Arc<ScheduledRun>>,
    by_execution_id: HashMap<Uuid, Uuid>,
    ready_ids: HashSet<Uuid>,
    active_ids: HashSet<Uuid>,
    dispatched_ids: HashSet<Uuid>,
    status_counts: HashMap<&'static str, u64>,
    idempotency_keys: HashMap<String, Uuid>,
    subagents_by_parent: HashMap<String, BTreeSet<(Reverse<DateTime<Utc>>, Uuid)>>,
    subagent_run_by_task_id: HashMap<Uuid, Uuid>,
}

impl RunIndex {
    /// Empty index.
    pub fn new() -> Self {
        Self {
            inner: Mutex::new(RunIndexInner::default()),
        }
    }

    fn refresh_status_sets(inner: &mut RunIndexInner, run: &ScheduledRun) {
        inner.ready_ids.remove(&run.id);
        inner.active_ids.remove(&run.id);
        inner.dispatched_ids.remove(&run.id);
        if run.is_ready(Utc::now()) {
            inner.ready_ids.insert(run.id);
        }
        if run.status.is_active() {
            inner.active_ids.insert(run.id);
        }
        if run.status == ScheduledRunStatus::Dispatched {
            inner.dispatched_ids.insert(run.id);
        }
        *inner
            .status_counts
            .entry(status_label(run.status))
            .or_default() += 1;
        if let Some(key) = run.job.idempotency_key.as_ref() {
            inner.idempotency_keys.insert(key.clone(), run.id);
        }
        index_subagent(inner, run);
    }

    /// Insert or replace one run.
    pub fn upsert(&self, run: ScheduledRun) {
        let mut guard = self.inner.lock().expect("run index lock");
        if let Some(previous) = guard.runs.get(&run.id).cloned() {
            if let Some(old_job) = previous.dispatched_job_id {
                guard.by_execution_id.remove(&old_job);
            }
            if let Some(old_key) = previous.job.idempotency_key.as_ref() {
                guard.idempotency_keys.remove(old_key);
            }
            inner_clear_status(&mut guard, &previous);
        }
        if let Some(job_id) = run.dispatched_job_id {
            guard.by_execution_id.insert(job_id, run.id);
        }
        let arc = Arc::new(run.clone());
        Self::refresh_status_sets(&mut guard, &run);
        guard.runs.insert(run.id, arc);
    }

    /// Remove one run from the index.
    pub fn remove(&self, run_id: Uuid) -> bool {
        let mut guard = self.inner.lock().expect("run index lock");
        let Some(previous) = guard.runs.remove(&run_id) else {
            return false;
        };
        if let Some(job_id) = previous.dispatched_job_id {
            guard.by_execution_id.remove(&job_id);
        }
        if let Some(key) = previous.job.idempotency_key.as_ref() {
            guard.idempotency_keys.remove(key);
        }
        inner_clear_status(&mut guard, &previous);
        true
    }

    /// All runs currently indexed.
    pub fn snapshot(&self) -> Vec<ScheduledRun> {
        self.inner
            .lock()
            .expect("run index lock")
            .runs
            .values()
            .map(|run| run.as_ref().clone())
            .collect()
    }

    /// Runs that may still be queued or executing.
    pub fn active_runs(&self) -> Vec<ScheduledRun> {
        let guard = self.inner.lock().expect("run index lock");
        guard
            .active_ids
            .iter()
            .filter_map(|id| guard.runs.get(id).map(|run| run.as_ref().clone()))
            .collect()
    }

    /// Replace the entire index from a fresh snapshot.
    pub fn replace_all(&self, runs: Vec<ScheduledRun>) {
        let mut guard = self.inner.lock().expect("run index lock");
        guard.runs.clear();
        guard.by_execution_id.clear();
        guard.ready_ids.clear();
        guard.active_ids.clear();
        guard.dispatched_ids.clear();
        guard.status_counts.clear();
        guard.idempotency_keys.clear();
        guard.subagents_by_parent.clear();
        guard.subagent_run_by_task_id.clear();
        drop(guard);
        for run in runs {
            self.upsert(run);
        }
    }

    /// Lookup one run by id.
    pub fn get(&self, run_id: Uuid) -> Option<ScheduledRun> {
        self.inner
            .lock()
            .expect("run index lock")
            .runs
            .get(&run_id)
            .map(|run| run.as_ref().clone())
    }

    /// Find the scheduled run associated with an executor job id.
    pub fn find_by_execution_id(&self, execution_id: Uuid) -> Option<ScheduledRun> {
        let guard = self.inner.lock().expect("run index lock");
        let run_id = guard.by_execution_id.get(&execution_id).copied()?;
        guard.runs.get(&run_id).map(|run| run.as_ref().clone())
    }

    /// Find a run by idempotency key.
    pub fn find_by_idempotency_key(&self, key: &str) -> Option<ScheduledRun> {
        let guard = self.inner.lock().expect("run index lock");
        let run_id = guard.idempotency_keys.get(key).copied()?;
        guard.runs.get(&run_id).map(|run| run.as_ref().clone())
    }

    /// Read one bounded page of delegated child runs for a parent session.
    /// Results are newest first; `after` is an exclusive `(available_at, run_id)` cursor.
    pub fn subagent_runs_for_parent_page(
        &self,
        parent_session_id: &str,
        after: Option<(DateTime<Utc>, Uuid)>,
        limit: usize,
    ) -> Vec<ScheduledRun> {
        let guard = self.inner.lock().expect("run index lock");
        let Some(index) = guard.subagents_by_parent.get(parent_session_id) else {
            return Vec::new();
        };
        let ids = match after {
            Some((available_at, run_id)) => index
                .range((
                    std::ops::Bound::Excluded((Reverse(available_at), run_id)),
                    std::ops::Bound::Unbounded,
                ))
                .take(limit)
                .map(|(_, id)| *id)
                .collect::<Vec<_>>(),
            None => index.iter().take(limit).map(|(_, id)| *id).collect(),
        };
        ids.into_iter()
            .filter_map(|id| guard.runs.get(&id).map(|run| run.as_ref().clone()))
            .collect()
    }

    /// Find a delegated child run by its stable public task ID.
    pub fn subagent_run_by_task_id(&self, task_id: Uuid) -> Option<ScheduledRun> {
        let guard = self.inner.lock().expect("run index lock");
        let run_id = guard.subagent_run_by_task_id.get(&task_id).copied()?;
        guard.runs.get(&run_id).map(|run| run.as_ref().clone())
    }

    /// Runs eligible for dispatch at `now`.
    pub fn ready_runs(&self, now: DateTime<Utc>) -> Vec<ScheduledRun> {
        let guard = self.inner.lock().expect("run index lock");
        guard
            .runs
            .values()
            .filter(|run| run.is_ready(now))
            .map(|run| run.as_ref().clone())
            .collect()
    }

    /// Count pending + ready runs.
    pub fn pending_count(&self) -> usize {
        let guard = self.inner.lock().expect("run index lock");
        guard
            .runs
            .values()
            .filter(|run| {
                matches!(
                    run.status,
                    ScheduledRunStatus::Pending | ScheduledRunStatus::Ready
                )
            })
            .count()
    }

    /// Total indexed runs.
    pub fn run_count(&self) -> usize {
        self.inner.lock().expect("run index lock").runs.len()
    }

    /// Count runs grouped by lowercase status label.
    pub fn counts_by_status(&self) -> HashMap<String, u64> {
        let guard = self.inner.lock().expect("run index lock");
        guard
            .status_counts
            .iter()
            .map(|(status, count)| ((*status).to_string(), *count))
            .collect()
    }

    /// Dispatched runs with an executor job id assigned.
    pub fn dispatched_runs(&self) -> Vec<ScheduledRun> {
        let guard = self.inner.lock().expect("run index lock");
        guard
            .dispatched_ids
            .iter()
            .filter_map(|id| guard.runs.get(id))
            .filter(|run| run.dispatched_job_id.is_some())
            .map(|run| run.as_ref().clone())
            .collect()
    }

    /// Dispatched runs that still need scheduler polling.
    pub fn pollable_dispatched_runs(&self) -> Vec<ScheduledRun> {
        self.dispatched_runs()
            .into_iter()
            .filter(|run| !run.job.lifecycle_managed)
            .collect()
    }

    /// Runs emitted from one schedule id.
    pub fn runs_for_schedule(&self, schedule_id: Uuid) -> Vec<ScheduledRun> {
        self.inner
            .lock()
            .expect("run index lock")
            .runs
            .values()
            .filter(|run| run.schedule_id == Some(schedule_id))
            .map(|run| run.as_ref().clone())
            .collect()
    }

    /// Whether a dependency run completed successfully.
    pub fn dependency_satisfied(&self, dependency_id: Uuid) -> bool {
        let guard = self.inner.lock().expect("run index lock");
        guard
            .runs
            .get(&dependency_id)
            .is_some_and(|run| run.status == ScheduledRunStatus::Completed)
    }
}

fn inner_clear_status(inner: &mut RunIndexInner, run: &ScheduledRun) {
    inner.ready_ids.remove(&run.id);
    inner.active_ids.remove(&run.id);
    inner.dispatched_ids.remove(&run.id);
    let label = status_label(run.status);
    if let Some(count) = inner.status_counts.get_mut(label) {
        *count = count.saturating_sub(1);
        if *count == 0 {
            inner.status_counts.remove(label);
        }
    }
    unindex_subagent(inner, run);
}

fn subagent_parent(run: &ScheduledRun) -> Option<&str> {
    if run.job.job_type != "agent.subagent" {
        return None;
    }
    run.job
        .payload
        .get("parent_session_id")
        .and_then(|value| value.as_str())
}

fn index_subagent(inner: &mut RunIndexInner, run: &ScheduledRun) {
    let Some(parent) = subagent_parent(run) else {
        return;
    };
    let key = (Reverse(run.available_at.clone()), run.id);
    inner
        .subagents_by_parent
        .entry(parent.to_string())
        .or_default()
        .insert(key);
    if let Some(task_id) = run
        .job
        .payload
        .get("task_id")
        .and_then(serde_json::Value::as_str)
        .and_then(|value| Uuid::parse_str(value).ok())
    {
        inner.subagent_run_by_task_id.insert(task_id, run.id);
    }
}

fn unindex_subagent(inner: &mut RunIndexInner, run: &ScheduledRun) {
    let Some(parent) = subagent_parent(run).map(str::to_string) else {
        return;
    };
    let key = (Reverse(run.available_at.clone()), run.id);
    if let Some(index) = inner.subagents_by_parent.get_mut(&parent) {
        index.remove(&key);
        if index.is_empty() {
            inner.subagents_by_parent.remove(&parent);
        }
    }
    if let Some(task_id) = run
        .job
        .payload
        .get("task_id")
        .and_then(serde_json::Value::as_str)
        .and_then(|value| Uuid::parse_str(value).ok())
    {
        if inner.subagent_run_by_task_id.get(&task_id) == Some(&run.id) {
            inner.subagent_run_by_task_id.remove(&task_id);
        }
    }
}

fn status_label(status: ScheduledRunStatus) -> &'static str {
    match status {
        ScheduledRunStatus::Pending => "pending",
        ScheduledRunStatus::Ready => "ready",
        ScheduledRunStatus::Dispatched => "dispatched",
        ScheduledRunStatus::Completed => "completed",
        ScheduledRunStatus::Failed => "failed",
        ScheduledRunStatus::Cancelled => "cancelled",
        ScheduledRunStatus::DeadLetter => "deadletter",
    }
}

#[cfg(test)]
mod run_index_tests {
    use chrono::TimeZone;
    use serde_json::json;

    use super::*;
    use crate::types::{JobSpec, RunOrigin};

    fn subagent_run(
        parent: &str,
        available_at: DateTime<Utc>,
        status: ScheduledRunStatus,
    ) -> ScheduledRun {
        let id = Uuid::new_v4();
        let task_id = Uuid::new_v4();
        let mut job = JobSpec::new(
            "agent.subagent",
            json!({ "parent_session_id": parent, "task_id": task_id }),
        );
        job.id = id;
        ScheduledRun {
            id,
            schedule_id: None,
            job,
            available_at,
            status,
            attempt: 0,
            dispatched_job_id: None,
            origin: RunOrigin::OnTime,
            completed_at: None,
            error: None,
        }
    }

    #[test]
    fn subagent_page_is_parent_scoped_ordered_and_cursor_bounded() {
        let index = RunIndex::new();
        let timestamp = |seconds| Utc.timestamp_opt(seconds, 0).single().unwrap();
        let older = subagent_run("parent-a", timestamp(10), ScheduledRunStatus::Pending);
        let newest = subagent_run("parent-a", timestamp(30), ScheduledRunStatus::Pending);
        let middle = subagent_run("parent-a", timestamp(20), ScheduledRunStatus::Completed);
        let other_parent = subagent_run("parent-b", timestamp(40), ScheduledRunStatus::Completed);
        for run in [older.clone(), newest.clone(), middle.clone(), other_parent] {
            index.upsert(run);
        }

        let first_page = index.subagent_runs_for_parent_page("parent-a", None, 1);
        assert_eq!(first_page.len(), 1);
        assert_eq!(first_page[0].id, newest.id);
        let task_id = Uuid::parse_str(newest.job.payload["task_id"].as_str().unwrap()).unwrap();
        assert_eq!(
            index.subagent_run_by_task_id(task_id).unwrap().id,
            newest.id
        );

        let second_page = index.subagent_runs_for_parent_page(
            "parent-a",
            Some((newest.available_at, newest.id)),
            1,
        );
        assert_eq!(second_page.len(), 1);
        assert_eq!(second_page[0].id, middle.id);

        let mut transitioned = middle.clone();
        transitioned.status = ScheduledRunStatus::Failed;
        index.upsert(transitioned);
        assert_eq!(
            index.subagent_runs_for_parent_page("parent-a", None, 10)[1].id,
            middle.id
        );
    }
}

/// In-memory lease index backed by optional file persistence.
#[derive(Debug, Default)]
pub struct LeaseIndex {
    inner: Mutex<HashMap<Uuid, JobLease>>,
}

impl LeaseIndex {
    /// Empty lease index.
    pub fn new() -> Self {
        Self::default()
    }

    /// Upsert a lease.
    pub fn upsert(&self, lease: JobLease) {
        self.inner
            .lock()
            .expect("lease index lock")
            .insert(lease.job_id, lease);
    }

    /// Remove a lease.
    pub fn remove(&self, job_id: Uuid) {
        self.inner.lock().expect("lease index lock").remove(&job_id);
    }

    /// Lookup one lease.
    pub fn get(&self, job_id: Uuid) -> Option<JobLease> {
        self.inner
            .lock()
            .expect("lease index lock")
            .get(&job_id)
            .cloned()
    }

    /// Replace all leases.
    pub fn replace_all(&self, leases: Vec<JobLease>) {
        let mut guard = self.inner.lock().expect("lease index lock");
        guard.clear();
        for lease in leases {
            guard.insert(lease.job_id, lease);
        }
    }

    /// All leases in the index.
    pub fn all(&self) -> Vec<JobLease> {
        self.inner
            .lock()
            .expect("lease index lock")
            .values()
            .cloned()
            .collect()
    }

    /// Whether the index is populated.
    pub fn is_empty(&self) -> bool {
        self.inner.lock().expect("lease index lock").is_empty()
    }
}
