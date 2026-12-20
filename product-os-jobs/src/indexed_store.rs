//! File-backed scheduler store with in-memory schedule/run/lease indexes.

use std::path::Path;
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

use chrono::{DateTime, Utc};
use uuid::Uuid;

use crate::error::Result;
use crate::index::{LeaseIndex, RunIndex, RunIndexWarmup, RunWarmupPhase, ScheduleIndex};
use crate::storage::{
    sort_ready_runs, FileSchedulerStore, RunMaintenanceReport, RunRetentionPolicy,
};
use crate::traits::{LeaseManager, SchedulerStore};
use crate::types::{JobLease, ScheduleSpec, ScheduledRun};

/// Background warmup configuration.
#[derive(Debug, Clone, Copy)]
pub struct WarmupConfig {
    /// Whether to spawn background indexing.
    pub enabled: bool,
    /// Files processed per batch.
    pub batch_size: usize,
    /// Pause between batches in milliseconds.
    pub interval_ms: u64,
}

impl Default for WarmupConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            batch_size: 500,
            interval_ms: 25,
        }
    }
}

/// `FileSchedulerStore` wrapper with hot in-memory indexes.
#[derive(Clone)]
pub struct IndexedSchedulerStore {
    inner: FileSchedulerStore,
    schedules: Arc<ScheduleIndex>,
    runs: Arc<RunIndex>,
    leases: Arc<LeaseIndex>,
    warmup: Arc<Mutex<RunIndexWarmup>>,
}

impl std::fmt::Debug for IndexedSchedulerStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("IndexedSchedulerStore")
            .field("root", &self.inner.root_dir())
            .field("indexed_runs", &self.runs.run_count())
            .field("indexed_schedules", &self.schedules.len())
            .finish()
    }
}

impl IndexedSchedulerStore {
    /// Open storage with empty indexes (non-blocking by default).
    pub fn open(path: &Path) -> Result<Self> {
        Self::open_with_retention(path, RunRetentionPolicy::default())
    }

    /// Open storage with optional synchronous prune on open.
    pub fn open_with_retention(path: &Path, retention: RunRetentionPolicy) -> Result<Self> {
        let inner = FileSchedulerStore::new(path)?;
        let store = Self {
            inner,
            schedules: Arc::new(ScheduleIndex::new()),
            runs: Arc::new(RunIndex::new()),
            leases: Arc::new(LeaseIndex::new()),
            warmup: Arc::new(Mutex::new(RunIndexWarmup::default())),
        };
        store.schedules.replace_all(store.inner.load_schedules()?);
        store.leases.replace_all(store.inner.load_leases()?);
        if retention.prune_on_open {
            let (runs, report) = store.inner.load_and_maintain_runs(&retention)?;
            store.runs.replace_all(runs);
            if let Ok(mut guard) = store.warmup.lock() {
                guard.mark_complete(report);
            }
            tracing::info!(
                scanned = report.scanned,
                pruned = report.pruned,
                loaded = report.loaded,
                "scheduler store loaded synchronously (prune_on_open=true)"
            );
        }
        Ok(store)
    }

    /// Start background batched run indexing.
    pub fn spawn_background_warmup(&self, config: WarmupConfig) -> Option<JoinHandle<()>> {
        if !config.enabled {
            return None;
        }
        {
            let guard = self.warmup.lock().expect("warmup lock");
            if guard.phase() != RunWarmupPhase::Idle {
                return None;
            }
        }
        let store = self.clone();
        let batch_size = config.batch_size.max(1);
        let interval_ms = config.interval_ms;
        let progress = Arc::clone(&self.warmup);
        Some(
            std::thread::Builder::new()
                .name("scheduler-run-warmup".into())
                .spawn(move || warmup_loop(store, batch_size, interval_ms, progress))
                .expect("spawn scheduler run warmup thread"),
        )
    }

    /// Underlying file store.
    pub fn inner_store(&self) -> &FileSchedulerStore {
        &self.inner
    }

    /// Shared run index.
    pub fn run_index(&self) -> Arc<RunIndex> {
        Arc::clone(&self.runs)
    }

    /// Shared schedule index.
    pub fn schedule_index(&self) -> Arc<ScheduleIndex> {
        Arc::clone(&self.schedules)
    }

    /// Warmup progress snapshot.
    pub fn warmup_progress(&self) -> RunIndexWarmup {
        self.warmup.lock().expect("warmup lock").clone()
    }

    /// Root directory of the underlying file store.
    pub fn root_dir(&self) -> &Path {
        self.inner.root_dir()
    }

    /// Whether run-index warmup finished.
    pub fn warmup_complete(&self) -> bool {
        self.warmup
            .lock()
            .ok()
            .is_some_and(|guard| guard.phase() == RunWarmupPhase::Complete)
    }

    /// Whether warmup is still running.
    pub fn warmup_running(&self) -> bool {
        self.warmup
            .lock()
            .ok()
            .is_some_and(|guard| guard.is_running())
    }

    /// Prune aged terminal runs already in the index.
    pub fn prune_indexed_terminal_runs(
        &self,
        retention: &RunRetentionPolicy,
    ) -> Result<RunMaintenanceReport> {
        let now = Utc::now();
        let max_age = chrono::Duration::days(retention.terminal_max_age_days as i64);
        let mut report = RunMaintenanceReport::default();
        for run in self.runs.snapshot() {
            if run.status.is_active() {
                report.active += 1;
                continue;
            }
            report.terminal_kept += 1;
            if now.signed_duration_since(run.completed_at.unwrap_or(run.available_at)) <= max_age {
                continue;
            }
            self.inner.delete_run(run.id)?;
            self.runs.remove(run.id);
            report.pruned += 1;
            report.terminal_kept = report.terminal_kept.saturating_sub(1);
        }
        report.loaded = self.runs.run_count();
        report.scanned = report.loaded;
        Ok(report)
    }

    /// Re-scan disk when warmup is complete; otherwise prune indexed terminals only.
    pub fn maintain_runs(&self, retention: &RunRetentionPolicy) -> Result<RunMaintenanceReport> {
        let phase = self.warmup.lock().expect("warmup lock").phase();
        if phase == RunWarmupPhase::Running {
            return Ok(RunMaintenanceReport::default());
        }
        if phase == RunWarmupPhase::Complete {
            return self.prune_indexed_terminal_runs(retention);
        }
        let (runs, report) = self.inner.load_and_maintain_runs(retention)?;
        self.runs.replace_all(runs);
        Ok(report)
    }
}

fn warmup_loop(
    store: IndexedSchedulerStore,
    batch_size: usize,
    interval_ms: u64,
    progress: Arc<Mutex<RunIndexWarmup>>,
) {
    let policy = RunRetentionPolicy::default();
    let Ok(mut session) = crate::storage::RunMaintenanceSession::begin(store.inner_store(), policy)
    else {
        if let Ok(mut guard) = progress.lock() {
            guard.mark_failed();
        }
        return;
    };

    {
        if let Ok(mut guard) = progress.lock() {
            guard.begin(session.total_paths());
        }
    }

    loop {
        let batch = match session.process_batch(batch_size) {
            Ok(batch) => batch,
            Err(error) => {
                tracing::warn!(%error, "scheduler run warmup batch failed");
                if let Ok(mut guard) = progress.lock() {
                    guard.mark_failed();
                }
                return;
            }
        };

        for run in batch.indexed {
            store.runs.upsert(run);
        }

        if let Ok(mut guard) = progress.lock() {
            guard.advance_batch(
                batch.scanned,
                batch.pruned,
                session.report(),
                store.runs.run_count(),
            );
        }

        if batch.done {
            let report = session.report();
            tracing::info!(
                scanned = report.scanned,
                pruned = report.pruned,
                loaded = report.loaded,
                active = report.active,
                terminal_kept = report.terminal_kept,
                "scheduler run store background warmup complete"
            );
            if let Ok(mut guard) = progress.lock() {
                guard.mark_complete(report);
            }
            return;
        }

        if interval_ms > 0 {
            std::thread::sleep(std::time::Duration::from_millis(interval_ms));
        }
    }
}

impl SchedulerStore for IndexedSchedulerStore {
    fn save_schedule(&self, schedule: &ScheduleSpec) -> Result<()> {
        self.inner.save_schedule(schedule)?;
        self.schedules.upsert(schedule.clone());
        Ok(())
    }

    fn load_schedule(&self, schedule_id: Uuid) -> Result<Option<ScheduleSpec>> {
        if let Some(schedule) = self.schedules.get(schedule_id) {
            return Ok(Some(schedule));
        }
        let schedule = self.inner.load_schedule(schedule_id)?;
        if let Some(ref schedule) = schedule {
            self.schedules.upsert(schedule.clone());
        }
        Ok(schedule)
    }

    fn load_schedules(&self) -> Result<Vec<ScheduleSpec>> {
        if self.schedules.len() > 0 {
            return Ok(self.schedules.all());
        }
        let schedules = self.inner.load_schedules()?;
        self.schedules.replace_all(schedules.clone());
        Ok(schedules)
    }

    fn load_due_schedules(&self, now: DateTime<Utc>, limit: usize) -> Result<Vec<ScheduleSpec>> {
        if self.schedules.len() > 0 {
            return Ok(self.schedules.due_schedules(now, limit));
        }
        let schedules = self.load_schedules()?;
        Ok(schedules
            .into_iter()
            .filter(|schedule| schedule.is_due(now))
            .take(limit)
            .collect())
    }

    fn enqueue_run(&self, run: &ScheduledRun) -> Result<()> {
        self.inner.enqueue_run(run)?;
        self.runs.upsert(run.clone());
        Ok(())
    }

    fn load_ready_runs(&self, now: DateTime<Utc>, limit: usize) -> Result<Vec<ScheduledRun>> {
        let runs = self.runs.ready_runs(now);
        Ok(sort_ready_runs(runs, limit))
    }

    fn load_run(&self, run_id: Uuid) -> Result<Option<ScheduledRun>> {
        if let Some(run) = self.runs.get(run_id) {
            return Ok(Some(run));
        }
        let run = self.inner.load_run(run_id)?;
        if let Some(ref run) = run {
            self.runs.upsert(run.clone());
        }
        Ok(run)
    }

    fn load_runs(&self) -> Result<Vec<ScheduledRun>> {
        let snapshot = self.runs.snapshot();
        if !snapshot.is_empty() || self.warmup_complete() {
            return Ok(snapshot);
        }
        let runs = self.inner.load_runs()?;
        self.runs.replace_all(runs.clone());
        Ok(runs)
    }

    fn load_active_runs(&self) -> Result<Vec<ScheduledRun>> {
        let active = self.runs.active_runs();
        if !active.is_empty() || self.warmup_complete() {
            return Ok(active);
        }
        Ok(self
            .inner
            .load_runs()?
            .into_iter()
            .filter(|run| run.status.is_active())
            .collect())
    }

    fn count_pending_runs(&self) -> Result<usize> {
        Ok(self.runs.pending_count())
    }

    fn find_by_idempotency_key(&self, key: &str) -> Result<Option<ScheduledRun>> {
        Ok(self.runs.find_by_idempotency_key(key))
    }

    fn dependency_satisfied(&self, dependency_id: Uuid) -> Result<bool> {
        if self.runs.dependency_satisfied(dependency_id) {
            return Ok(true);
        }
        Ok(self
            .inner
            .load_run(dependency_id)?
            .is_some_and(|run| run.status == crate::types::ScheduledRunStatus::Completed))
    }

    fn save_run(&self, run: &ScheduledRun) -> Result<()> {
        self.inner.save_run(run)?;
        self.runs.upsert(run.clone());
        Ok(())
    }
}

impl LeaseManager for IndexedSchedulerStore {
    fn claim(&self, job_id: Uuid, holder: &str, expires_at: DateTime<Utc>) -> Result<JobLease> {
        let lease = self.inner.claim(job_id, holder, expires_at)?;
        self.leases.upsert(lease.clone());
        Ok(lease)
    }

    fn load_lease(&self, job_id: Uuid) -> Result<Option<JobLease>> {
        if let Some(lease) = self.leases.get(job_id) {
            return Ok(Some(lease));
        }
        let lease = self.inner.load_lease(job_id)?;
        if let Some(ref lease) = lease {
            self.leases.upsert(lease.clone());
        }
        Ok(lease)
    }

    fn load_leases(&self) -> Result<Vec<JobLease>> {
        if !self.leases.is_empty() {
            return Ok(self.leases.all());
        }
        let leases = self.inner.load_leases()?;
        self.leases.replace_all(leases.clone());
        Ok(leases)
    }

    fn release(&self, job_id: Uuid) -> Result<()> {
        self.inner.release(job_id)?;
        self.leases.remove(job_id);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::{JobSpec, RunOrigin, ScheduledRunStatus};

    #[test]
    fn open_is_non_blocking_with_empty_index() {
        let temp = tempfile::tempdir().unwrap();
        let store = FileSchedulerStore::new(temp.path()).unwrap();
        for _index in 0..8 {
            let run = ScheduledRun {
                id: Uuid::new_v4(),
                schedule_id: None,
                job: JobSpec::new("agent.instruction", serde_json::json!({})),
                available_at: Utc::now(),
                status: ScheduledRunStatus::Completed,
                attempt: 0,
                dispatched_job_id: None,
                origin: RunOrigin::OnTime,
                completed_at: Some(Utc::now()),
                error: None,
            };
            store.enqueue_run(&run).unwrap();
        }

        let indexed =
            IndexedSchedulerStore::open_with_retention(temp.path(), RunRetentionPolicy::disabled())
                .unwrap();
        assert_eq!(indexed.run_index().run_count(), 0);
        assert_eq!(indexed.load_runs().unwrap().len(), 8);
    }
}
