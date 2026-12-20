//! Storage implementations and helpers for `product-os-jobs`.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use chrono::{DateTime, Utc};
use serde::Serialize;
use uuid::Uuid;

use crate::error::{JobsError, Result};
use crate::traits::{LeaseManager, SchedulerStore};
use crate::types::{JobLease, ScheduleSpec, ScheduledRun, ScheduledRunStatus};

/// Retention policy for terminal scheduler run records on disk.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RunRetentionPolicy {
    /// Delete terminal runs older than this many days (uses `completed_at`, else `available_at`).
    pub terminal_max_age_days: u32,
    /// Maximum terminal runs to retain globally after per-schedule caps.
    pub terminal_max_count: usize,
    /// Maximum terminal runs to retain per parent schedule (or direct-queue bucket when none).
    pub terminal_max_per_schedule: usize,
    /// Prune stale terminal runs when opening the store (blocking; prefer background warmup).
    pub prune_on_open: bool,
}

/// Result of one progressive maintenance batch.
#[derive(Debug, Clone, Default)]
pub struct MaintenanceBatchResult {
    /// Runs to upsert into the in-memory index after this batch.
    pub indexed: Vec<ScheduledRun>,
    /// Files scanned in this batch.
    pub scanned: usize,
    /// Files deleted in this batch.
    pub pruned: usize,
    /// Whether the full disk pass is complete (global terminal cap applied).
    pub done: bool,
}

/// Progressive run-store maintenance session (batched, non-blocking).
pub struct RunMaintenanceSession {
    store: FileSchedulerStore,
    policy: RunRetentionPolicy,
    paths: Vec<PathBuf>,
    cursor: usize,
    terminal_by_schedule: HashMap<Option<Uuid>, Vec<ScheduledRun>>,
    report: RunMaintenanceReport,
    finished: bool,
    max_age: chrono::Duration,
    now: DateTime<Utc>,
}

impl Default for RunRetentionPolicy {
    fn default() -> Self {
        Self {
            terminal_max_age_days: 7,
            terminal_max_count: 10_000,
            terminal_max_per_schedule: 500,
            prune_on_open: false,
        }
    }
}

impl RunRetentionPolicy {
    /// Disable pruning (tests and explicit opt-out).
    pub fn disabled() -> Self {
        Self {
            terminal_max_age_days: u32::MAX,
            terminal_max_count: usize::MAX,
            terminal_max_per_schedule: usize::MAX,
            prune_on_open: false,
        }
    }
}

/// Summary of a scheduler run store maintenance pass.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RunMaintenanceReport {
    /// Run JSON files examined on disk.
    pub scanned: usize,
    /// Bytes read while examining run files.
    pub bytes_scanned: u64,
    /// Terminal run files deleted by retention rules.
    pub pruned: usize,
    /// Runs loaded into memory after maintenance.
    pub loaded: usize,
    /// Non-terminal runs kept.
    pub active: usize,
    /// Terminal runs kept after retention caps.
    pub terminal_kept: usize,
}

fn run_retention_anchor(run: &ScheduledRun) -> DateTime<Utc> {
    run.completed_at.unwrap_or(run.available_at)
}

/// Describes which storage backend family is active.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StorageKind {
    /// Embedded local storage.
    Embedded,
    /// External relational or service-backed storage.
    External,
}

#[derive(Default)]
struct InMemoryState {
    schedules: HashMap<Uuid, ScheduleSpec>,
    runs: HashMap<Uuid, ScheduledRun>,
    leases: HashMap<Uuid, JobLease>,
}

fn fairness_key(run: &ScheduledRun) -> String {
    run.job
        .concurrency_policy
        .as_ref()
        .and_then(|policy| policy.key.clone())
        .unwrap_or_else(|| format!("run:{}", run.id))
}

/// Sort ready runs by priority/fairness for dispatch.
pub fn sort_ready_runs(mut runs: Vec<ScheduledRun>, limit: usize) -> Vec<ScheduledRun> {
    runs.sort_by(|left, right| {
        right
            .job
            .priority
            .cmp(&left.job.priority)
            .then_with(|| left.available_at.cmp(&right.available_at))
    });

    let mut grouped: BTreeMap<String, VecDeque<ScheduledRun>> = BTreeMap::new();
    let mut key_order = Vec::new();
    for run in runs {
        let key = fairness_key(&run);
        if !grouped.contains_key(&key) {
            key_order.push(key.clone());
        }
        grouped.entry(key).or_default().push_back(run);
    }

    let mut ordered = Vec::new();
    let mut round = 0usize;
    while ordered.len() < limit && !grouped.is_empty() {
        let keys: Vec<_> = if round == 0 {
            key_order.clone()
        } else {
            key_order.drain(..).collect()
        };
        round += 1;
        for key in keys {
            let Some(queue) = grouped.get_mut(&key) else {
                continue;
            };
            if let Some(mut run) = queue.pop_front() {
                if run.status == ScheduledRunStatus::Pending {
                    run.status = ScheduledRunStatus::Ready;
                }
                ordered.push(run);
                if ordered.len() >= limit {
                    break;
                }
            }
            if queue.is_empty() {
                grouped.remove(&key);
            } else {
                key_order.push(key);
            }
        }
    }

    ordered
}

/// In-memory scheduler storage used for tests and early integrations.
#[derive(Clone, Default)]
pub struct InMemorySchedulerStore {
    inner: Arc<Mutex<InMemoryState>>,
}

impl InMemorySchedulerStore {
    /// Construct a new empty in-memory store.
    pub fn new() -> Self {
        Self::default()
    }

    fn lock(&self) -> Result<std::sync::MutexGuard<'_, InMemoryState>> {
        self.inner
            .lock()
            .map_err(|_| JobsError::Backend("in-memory store mutex poisoned".to_string()))
    }
}

impl SchedulerStore for InMemorySchedulerStore {
    fn save_schedule(&self, schedule: &ScheduleSpec) -> Result<()> {
        self.lock()?.schedules.insert(schedule.id, schedule.clone());
        Ok(())
    }

    fn load_schedule(&self, schedule_id: Uuid) -> Result<Option<ScheduleSpec>> {
        Ok(self.lock()?.schedules.get(&schedule_id).cloned())
    }

    fn load_schedules(&self) -> Result<Vec<ScheduleSpec>> {
        let mut schedules: Vec<_> = self.lock()?.schedules.values().cloned().collect();
        schedules.sort_by_key(|schedule| schedule.next_run_at);
        Ok(schedules)
    }

    fn enqueue_run(&self, run: &ScheduledRun) -> Result<()> {
        self.lock()?.runs.insert(run.id, run.clone());
        Ok(())
    }

    fn load_ready_runs(&self, now: DateTime<Utc>, limit: usize) -> Result<Vec<ScheduledRun>> {
        let runs: Vec<_> = self
            .lock()?
            .runs
            .values()
            .filter(|run| run.is_ready(now))
            .cloned()
            .collect();
        Ok(sort_ready_runs(runs, limit))
    }

    fn load_run(&self, run_id: Uuid) -> Result<Option<ScheduledRun>> {
        Ok(self.lock()?.runs.get(&run_id).cloned())
    }

    fn load_runs(&self) -> Result<Vec<ScheduledRun>> {
        Ok(self.lock()?.runs.values().cloned().collect())
    }

    fn save_run(&self, run: &ScheduledRun) -> Result<()> {
        self.lock()?.runs.insert(run.id, run.clone());
        Ok(())
    }

    fn count_pending_runs(&self) -> Result<usize> {
        Ok(self
            .lock()?
            .runs
            .values()
            .filter(|run| {
                matches!(
                    run.status,
                    ScheduledRunStatus::Pending | ScheduledRunStatus::Ready
                )
            })
            .count())
    }

    fn find_by_idempotency_key(&self, key: &str) -> Result<Option<ScheduledRun>> {
        Ok(self
            .lock()?
            .runs
            .values()
            .find(|run| run.job.idempotency_key.as_deref() == Some(key))
            .cloned())
    }

    fn dependency_satisfied(&self, dependency_id: Uuid) -> Result<bool> {
        Ok(self
            .lock()?
            .runs
            .get(&dependency_id)
            .is_some_and(|run| run.status == ScheduledRunStatus::Completed))
    }
}

impl LeaseManager for InMemorySchedulerStore {
    fn claim(&self, job_id: Uuid, holder: &str, expires_at: DateTime<Utc>) -> Result<JobLease> {
        let lease = JobLease {
            job_id,
            holder: holder.to_string(),
            expires_at,
        };
        self.lock()?.leases.insert(job_id, lease.clone());
        Ok(lease)
    }

    fn load_lease(&self, job_id: Uuid) -> Result<Option<JobLease>> {
        Ok(self.lock()?.leases.get(&job_id).cloned())
    }

    fn load_leases(&self) -> Result<Vec<JobLease>> {
        Ok(self.lock()?.leases.values().cloned().collect())
    }

    fn release(&self, job_id: Uuid) -> Result<()> {
        self.lock()?.leases.remove(&job_id);
        Ok(())
    }
}

/// File-backed embedded scheduler store using JSON persistence.
#[derive(Debug, Clone)]
pub struct FileSchedulerStore {
    root_dir: PathBuf,
    schedules_dir: PathBuf,
    runs_dir: PathBuf,
    leases_dir: PathBuf,
}

impl FileSchedulerStore {
    /// Create a new file-backed store rooted at `root_dir`.
    pub fn new(root_dir: impl Into<PathBuf>) -> Result<Self> {
        let root_dir = root_dir.into();
        let store = Self {
            schedules_dir: root_dir.join("schedules"),
            runs_dir: root_dir.join("runs"),
            leases_dir: root_dir.join("leases"),
            root_dir,
        };
        store.init_dirs()?;
        Ok(store)
    }

    fn init_dirs(&self) -> Result<()> {
        fs::create_dir_all(&self.schedules_dir)
            .map_err(|error| JobsError::Backend(format!("create schedules dir failed: {error}")))?;
        fs::create_dir_all(&self.runs_dir)
            .map_err(|error| JobsError::Backend(format!("create runs dir failed: {error}")))?;
        fs::create_dir_all(&self.leases_dir)
            .map_err(|error| JobsError::Backend(format!("create leases dir failed: {error}")))?;
        Ok(())
    }

    fn write_json<T: Serialize>(&self, path: &Path, value: &T) -> Result<()> {
        let temp_path = path.with_extension("tmp");
        let json = serde_json::to_vec(value)
            .map_err(|error| JobsError::Backend(format!("serialize failed: {error}")))?;
        fs::write(&temp_path, json)
            .map_err(|error| JobsError::Backend(format!("write failed: {error}")))?;
        fs::rename(&temp_path, path)
            .map_err(|error| JobsError::Backend(format!("rename failed: {error}")))?;
        Ok(())
    }

    fn read_all_json<T>(&self, dir: &Path) -> Result<Vec<T>>
    where
        T: for<'de> serde::Deserialize<'de>,
    {
        let mut items = Vec::new();
        let entries = fs::read_dir(dir)
            .map_err(|error| JobsError::Backend(format!("read_dir failed: {error}")))?;
        for entry in entries {
            let entry =
                entry.map_err(|error| JobsError::Backend(format!("dir entry failed: {error}")))?;
            let path = entry.path();
            if path.extension().is_some_and(|ext| ext == "json") {
                let content = fs::read_to_string(&path)
                    .map_err(|error| JobsError::Backend(format!("read file failed: {error}")))?;
                let item = serde_json::from_str::<T>(&content)
                    .map_err(|error| JobsError::Backend(format!("parse file failed: {error}")))?;
                items.push(item);
            }
        }
        Ok(items)
    }

    fn schedule_path(&self, id: Uuid) -> PathBuf {
        self.schedules_dir.join(format!("{id}.json"))
    }

    fn run_path(&self, id: Uuid) -> PathBuf {
        self.runs_dir.join(format!("{id}.json"))
    }

    fn lease_path(&self, id: Uuid) -> PathBuf {
        self.leases_dir.join(format!("{id}.json"))
    }

    /// Return the root directory used by the store.
    pub fn root_dir(&self) -> &Path {
        &self.root_dir
    }

    /// Delete a persisted run file if present.
    pub fn delete_run(&self, run_id: Uuid) -> Result<()> {
        let path = self.run_path(run_id);
        if path.exists() {
            fs::remove_file(&path)
                .map_err(|error| JobsError::Backend(format!("remove run file failed: {error}")))?;
        }
        Ok(())
    }

    /// List run JSON paths sorted by modification time (newest first).
    pub fn collect_run_paths_by_mtime_desc(&self) -> Result<Vec<PathBuf>> {
        let mut paths = Vec::new();
        let entries = fs::read_dir(&self.runs_dir)
            .map_err(|error| JobsError::Backend(format!("read_dir failed: {error}")))?;
        for entry in entries {
            let entry =
                entry.map_err(|error| JobsError::Backend(format!("dir entry failed: {error}")))?;
            let path = entry.path();
            if path.extension().is_some_and(|ext| ext == "json") {
                paths.push(path);
            }
        }
        paths.sort_by(|left, right| {
            let left_mtime = fs::metadata(left)
                .ok()
                .and_then(|meta| meta.modified().ok());
            let right_mtime = fs::metadata(right)
                .ok()
                .and_then(|meta| meta.modified().ok());
            right_mtime.cmp(&left_mtime)
        });
        Ok(paths)
    }

    fn read_run_at_path(&self, path: &Path) -> Result<Option<ScheduledRun>> {
        let content = fs::read_to_string(path)
            .map_err(|error| JobsError::Backend(format!("read file failed: {error}")))?;
        let run = serde_json::from_str(&content)
            .map_err(|error| JobsError::Backend(format!("parse file failed: {error}")))?;
        Ok(Some(run))
    }
}

impl RunMaintenanceSession {
    /// Begin a progressive maintenance pass (paths collected newest-first).
    pub fn begin(store: &FileSchedulerStore, policy: RunRetentionPolicy) -> Result<Self> {
        let paths = store.collect_run_paths_by_mtime_desc()?;
        Ok(Self {
            store: store.clone(),
            policy,
            paths,
            cursor: 0,
            terminal_by_schedule: HashMap::new(),
            report: RunMaintenanceReport::default(),
            finished: false,
            max_age: chrono::Duration::days(policy.terminal_max_age_days as i64),
            now: Utc::now(),
        })
    }

    /// Total run files discovered for this pass.
    pub fn total_paths(&self) -> usize {
        self.paths.len()
    }

    /// Cumulative report for the session so far.
    pub fn report(&self) -> RunMaintenanceReport {
        self.report
    }

    /// Process up to `batch_size` run files; upsert `indexed` runs into the caller's index.
    pub fn process_batch(&mut self, batch_size: usize) -> Result<MaintenanceBatchResult> {
        if self.finished {
            return Ok(MaintenanceBatchResult {
                done: true,
                ..MaintenanceBatchResult::default()
            });
        }

        let mut batch = MaintenanceBatchResult::default();
        let end = (self.cursor + batch_size).min(self.paths.len());
        let paths: Vec<PathBuf> = self.paths[self.cursor..end].to_vec();
        self.cursor = end;
        for path in paths {
            batch.scanned += 1;
            self.report.scanned += 1;
            self.report.bytes_scanned = self.report.bytes_scanned.saturating_add(
                fs::metadata(&path)
                    .map(|metadata| metadata.len())
                    .unwrap_or_default(),
            );

            let run = match self.read_run_at_path(&path) {
                Ok(Some(run)) => run,
                Ok(None) => continue,
                Err(error) => {
                    let _ = fs::remove_file(&path);
                    batch.pruned += 1;
                    self.report.pruned += 1;
                    tracing::warn!(
                        path = %path.display(),
                        %error,
                        "removed unreadable scheduler run file during warmup"
                    );
                    continue;
                }
            };

            if run.status.is_active() {
                batch.indexed.push(run);
                self.report.active += 1;
                continue;
            }

            if self.now.signed_duration_since(run_retention_anchor(&run)) > self.max_age {
                self.store.delete_run(run.id)?;
                batch.pruned += 1;
                self.report.pruned += 1;
                continue;
            }

            self.stage_terminal_run(run)?;
        }

        if self.cursor >= self.paths.len() {
            batch.indexed.extend(self.finish_terminal_staging()?);
            batch.done = true;
            self.finished = true;
        }

        self.report.loaded = self.report.active + self.report.terminal_kept;
        Ok(batch)
    }

    fn stage_terminal_run(&mut self, run: ScheduledRun) -> Result<()> {
        let group = self
            .terminal_by_schedule
            .entry(run.schedule_id)
            .or_default();
        group.push(run);
        group.sort_by(|left, right| run_retention_anchor(right).cmp(&run_retention_anchor(left)));
        while group.len() > self.policy.terminal_max_per_schedule {
            if let Some(evicted) = group.pop() {
                self.store.delete_run(evicted.id)?;
                self.report.pruned += 1;
            }
        }
        Ok(())
    }

    fn read_run_at_path(&self, path: &Path) -> Result<Option<ScheduledRun>> {
        self.store.read_run_at_path(path)
    }

    fn finish_terminal_staging(&mut self) -> Result<Vec<ScheduledRun>> {
        let mut kept_terminal = Vec::new();
        for group in self.terminal_by_schedule.values() {
            kept_terminal.extend(group.iter().cloned());
        }
        kept_terminal
            .sort_by(|left, right| run_retention_anchor(right).cmp(&run_retention_anchor(left)));
        if kept_terminal.len() > self.policy.terminal_max_count {
            for run in kept_terminal.drain(self.policy.terminal_max_count..) {
                self.store.delete_run(run.id)?;
                self.report.pruned += 1;
            }
        }
        self.report.terminal_kept = kept_terminal.len();
        Ok(kept_terminal)
    }
}

impl FileSchedulerStore {
    /// Prune stale terminal runs and return the surviving snapshot for indexing.
    pub fn load_and_maintain_runs(
        &self,
        policy: &RunRetentionPolicy,
    ) -> Result<(Vec<ScheduledRun>, RunMaintenanceReport)> {
        let mut report = RunMaintenanceReport::default();
        let mut active = Vec::new();
        let mut terminal_by_schedule: HashMap<Option<Uuid>, Vec<(ScheduledRun, PathBuf)>> =
            HashMap::new();
        let now = Utc::now();
        let max_age = chrono::Duration::days(policy.terminal_max_age_days as i64);

        let entries = fs::read_dir(&self.runs_dir)
            .map_err(|error| JobsError::Backend(format!("read_dir failed: {error}")))?;
        for entry in entries {
            let entry =
                entry.map_err(|error| JobsError::Backend(format!("dir entry failed: {error}")))?;
            let path = entry.path();
            if !path.extension().is_some_and(|ext| ext == "json") {
                continue;
            }
            report.scanned += 1;

            let content = match fs::read_to_string(&path) {
                Ok(content) => content,
                Err(error) => {
                    let _ = fs::remove_file(&path);
                    report.pruned += 1;
                    tracing::warn!(
                        path = %path.display(),
                        %error,
                        "removed unreadable scheduler run file"
                    );
                    continue;
                }
            };
            report.bytes_scanned = report.bytes_scanned.saturating_add(content.len() as u64);
            let run = match serde_json::from_str::<ScheduledRun>(&content) {
                Ok(run) => run,
                Err(error) => {
                    let _ = fs::remove_file(&path);
                    report.pruned += 1;
                    tracing::warn!(
                        path = %path.display(),
                        %error,
                        "removed corrupt scheduler run file"
                    );
                    continue;
                }
            };

            if run.status.is_active() {
                active.push(run);
                continue;
            }

            if now.signed_duration_since(run_retention_anchor(&run)) > max_age {
                self.delete_run(run.id)?;
                report.pruned += 1;
                continue;
            }

            terminal_by_schedule
                .entry(run.schedule_id)
                .or_default()
                .push((run, path));
        }

        let mut kept_terminal = Vec::new();
        for mut group in terminal_by_schedule.into_values() {
            group.sort_by(|(left, _), (right, _)| {
                run_retention_anchor(right).cmp(&run_retention_anchor(left))
            });
            for (index, (run, _path)) in group.into_iter().enumerate() {
                if index >= policy.terminal_max_per_schedule {
                    self.delete_run(run.id)?;
                    report.pruned += 1;
                } else {
                    kept_terminal.push(run);
                }
            }
        }

        kept_terminal
            .sort_by(|left, right| run_retention_anchor(right).cmp(&run_retention_anchor(left)));
        if kept_terminal.len() > policy.terminal_max_count {
            for run in kept_terminal.drain(policy.terminal_max_count..) {
                self.delete_run(run.id)?;
                report.pruned += 1;
            }
        }

        report.active = active.len();
        report.terminal_kept = kept_terminal.len();
        active.extend(kept_terminal);
        report.loaded = active.len();
        Ok((active, report))
    }

    fn iter_run_files(&self) -> Result<impl Iterator<Item = PathBuf>> {
        let entries = fs::read_dir(&self.runs_dir)
            .map_err(|error| JobsError::Backend(format!("read_dir failed: {error}")))?;
        Ok(entries.filter_map(|entry| {
            let entry = entry.ok()?;
            let path = entry.path();
            path.extension()
                .is_some_and(|ext| ext == "json")
                .then_some(path)
        }))
    }

    fn read_run_file(&self, path: &Path) -> Result<Option<ScheduledRun>> {
        let content = fs::read_to_string(path)
            .map_err(|error| JobsError::Backend(format!("read file failed: {error}")))?;
        let run = serde_json::from_str(&content)
            .map_err(|error| JobsError::Backend(format!("parse file failed: {error}")))?;
        Ok(Some(run))
    }
}

impl SchedulerStore for FileSchedulerStore {
    fn save_schedule(&self, schedule: &ScheduleSpec) -> Result<()> {
        self.write_json(&self.schedule_path(schedule.id), schedule)
    }

    fn load_schedule(&self, schedule_id: Uuid) -> Result<Option<ScheduleSpec>> {
        let path = self.schedule_path(schedule_id);
        if !path.exists() {
            return Ok(None);
        }
        let content = fs::read_to_string(&path)
            .map_err(|error| JobsError::Backend(format!("read schedule failed: {error}")))?;
        let schedule = serde_json::from_str(&content)
            .map_err(|error| JobsError::Backend(format!("parse schedule failed: {error}")))?;
        Ok(Some(schedule))
    }

    fn load_schedules(&self) -> Result<Vec<ScheduleSpec>> {
        let mut schedules = self.read_all_json::<ScheduleSpec>(&self.schedules_dir)?;
        schedules.sort_by_key(|schedule| schedule.next_run_at);
        Ok(schedules)
    }

    fn enqueue_run(&self, run: &ScheduledRun) -> Result<()> {
        self.write_json(&self.run_path(run.id), run)
    }

    fn load_ready_runs(&self, now: DateTime<Utc>, limit: usize) -> Result<Vec<ScheduledRun>> {
        let mut runs = Vec::new();
        for path in self.iter_run_files()? {
            let Some(run) = self.read_run_file(&path)? else {
                continue;
            };
            if run.is_ready(now) {
                runs.push(run);
            }
        }
        Ok(sort_ready_runs(runs, limit))
    }

    fn load_run(&self, run_id: Uuid) -> Result<Option<ScheduledRun>> {
        let path = self.run_path(run_id);
        if !path.exists() {
            return Ok(None);
        }
        let content = fs::read_to_string(&path)
            .map_err(|error| JobsError::Backend(format!("read run failed: {error}")))?;
        let run = serde_json::from_str(&content)
            .map_err(|error| JobsError::Backend(format!("parse run failed: {error}")))?;
        Ok(Some(run))
    }

    fn load_runs(&self) -> Result<Vec<ScheduledRun>> {
        self.read_all_json::<ScheduledRun>(&self.runs_dir)
    }

    fn save_run(&self, run: &ScheduledRun) -> Result<()> {
        self.write_json(&self.run_path(run.id), run)
    }
}

impl LeaseManager for FileSchedulerStore {
    fn claim(&self, job_id: Uuid, holder: &str, expires_at: DateTime<Utc>) -> Result<JobLease> {
        let lease = JobLease {
            job_id,
            holder: holder.to_string(),
            expires_at,
        };
        self.write_json(&self.lease_path(job_id), &lease)?;
        Ok(lease)
    }

    fn load_lease(&self, job_id: Uuid) -> Result<Option<JobLease>> {
        let path = self.lease_path(job_id);
        if !path.exists() {
            return Ok(None);
        }
        let content = fs::read_to_string(&path)
            .map_err(|error| JobsError::Backend(format!("read lease failed: {error}")))?;
        let lease = serde_json::from_str(&content)
            .map_err(|error| JobsError::Backend(format!("parse lease failed: {error}")))?;
        Ok(Some(lease))
    }

    fn load_leases(&self) -> Result<Vec<JobLease>> {
        self.read_all_json::<JobLease>(&self.leases_dir)
    }

    fn release(&self, job_id: Uuid) -> Result<()> {
        let path = self.lease_path(job_id);
        if path.exists() {
            fs::remove_file(path)
                .map_err(|error| JobsError::Backend(format!("remove lease failed: {error}")))?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use chrono::Duration;

    use super::*;
    use crate::types::{JobPriority, JobSpec, RunOrigin};

    #[test]
    fn ready_runs_sort_by_priority_then_time() {
        let store = InMemorySchedulerStore::new();
        let now = Utc::now();

        let mut low_job = JobSpec::new("low", serde_json::json!({}));
        low_job.priority = JobPriority::Low;
        let mut critical_job = JobSpec::new("critical", serde_json::json!({}));
        critical_job.priority = JobPriority::Critical;

        store
            .enqueue_run(&ScheduledRun {
                id: Uuid::new_v4(),
                schedule_id: None,
                job: low_job,
                available_at: now,
                status: ScheduledRunStatus::Pending,
                attempt: 0,
                dispatched_job_id: None,
                origin: RunOrigin::OnTime,
                completed_at: None,
                error: None,
            })
            .unwrap();
        store
            .enqueue_run(&ScheduledRun {
                id: Uuid::new_v4(),
                schedule_id: None,
                job: critical_job,
                available_at: now + Duration::seconds(1),
                status: ScheduledRunStatus::Pending,
                attempt: 0,
                dispatched_job_id: None,
                origin: RunOrigin::OnTime,
                completed_at: None,
                error: None,
            })
            .unwrap();

        let ready = store
            .load_ready_runs(now + Duration::seconds(10), 10)
            .unwrap();
        assert_eq!(ready[0].job.job_type, "critical");
        assert_eq!(ready[1].job.job_type, "low");
    }

    #[test]
    fn ready_runs_interleave_by_fairness_key() {
        let now = Utc::now();
        let store = InMemorySchedulerStore::new();

        let mut alpha_a = JobSpec::new("alpha-a", serde_json::json!({}));
        alpha_a.priority = JobPriority::High;
        alpha_a.concurrency_policy = Some(crate::types::ConcurrencyPolicy {
            max_concurrent_runs: 2,
            key: Some("alpha".to_string()),
        });
        let mut alpha_b = JobSpec::new("alpha-b", serde_json::json!({}));
        alpha_b.priority = JobPriority::High;
        alpha_b.concurrency_policy = Some(crate::types::ConcurrencyPolicy {
            max_concurrent_runs: 2,
            key: Some("alpha".to_string()),
        });
        let mut beta = JobSpec::new("beta", serde_json::json!({}));
        beta.priority = JobPriority::High;
        beta.concurrency_policy = Some(crate::types::ConcurrencyPolicy {
            max_concurrent_runs: 2,
            key: Some("beta".to_string()),
        });

        for job in [alpha_a, alpha_b, beta] {
            store
                .enqueue_run(&ScheduledRun {
                    id: Uuid::new_v4(),
                    schedule_id: None,
                    job,
                    available_at: now,
                    status: ScheduledRunStatus::Pending,
                    attempt: 0,
                    dispatched_job_id: None,
                    origin: RunOrigin::OnTime,
                    completed_at: None,
                    error: None,
                })
                .unwrap();
        }

        let ready = store.load_ready_runs(now, 10).unwrap();
        assert_eq!(ready.len(), 3);
        assert_ne!(ready[0].job.job_type, ready[1].job.job_type);
    }

    #[test]
    fn maintenance_session_processes_in_batches() {
        let temp = tempfile::tempdir().unwrap();
        let store = FileSchedulerStore::new(temp.path()).unwrap();
        let schedule_id = Uuid::new_v4();
        let now = Utc::now();

        store
            .enqueue_run(&sample_terminal_run(
                schedule_id,
                now - Duration::days(30),
                ScheduledRunStatus::Completed,
            ))
            .unwrap();
        store
            .enqueue_run(&sample_terminal_run(
                schedule_id,
                now,
                ScheduledRunStatus::Completed,
            ))
            .unwrap();

        let mut pending = sample_terminal_run(schedule_id, now, ScheduledRunStatus::Pending);
        pending.completed_at = None;
        store.enqueue_run(&pending).unwrap();

        let policy = RunRetentionPolicy {
            terminal_max_age_days: 7,
            terminal_max_count: 10,
            terminal_max_per_schedule: 10,
            prune_on_open: false,
        };
        let mut session = RunMaintenanceSession::begin(&store, policy).unwrap();
        let mut indexed = Vec::new();
        loop {
            let batch = session.process_batch(1).unwrap();
            indexed.extend(batch.indexed);
            if batch.done {
                break;
            }
        }

        assert!(session.report().pruned >= 1);
        assert!(indexed.iter().any(|run| run.id == pending.id));
    }

    #[test]
    fn file_store_round_trips_schedules_runs_and_leases() {
        let temp = tempfile::tempdir().unwrap();
        let store = FileSchedulerStore::new(temp.path()).unwrap();
        let now = Utc::now();

        let schedule = ScheduleSpec::new(
            "persisted",
            crate::types::TriggerSpec::Interval { seconds: 60 },
            JobSpec::new("persist-job", serde_json::json!({"ok": true})),
        );
        store.save_schedule(&schedule).unwrap();

        let run = ScheduledRun {
            id: Uuid::new_v4(),
            schedule_id: Some(schedule.id),
            job: schedule.job.clone(),
            available_at: now,
            status: ScheduledRunStatus::Pending,
            attempt: 0,
            dispatched_job_id: None,
            origin: RunOrigin::OnTime,
            completed_at: None,
            error: None,
        };
        store.enqueue_run(&run).unwrap();
        store
            .claim(run.id, "worker-1", now + Duration::minutes(5))
            .unwrap();

        let reopened = FileSchedulerStore::new(temp.path()).unwrap();
        assert_eq!(reopened.load_schedules().unwrap().len(), 1);
        assert!(reopened.load_run(run.id).unwrap().is_some());
        assert_eq!(reopened.load_ready_runs(now, 10).unwrap().len(), 1);
    }

    #[test]
    fn file_store_prunes_terminal_runs_by_age_and_count() {
        let temp = tempfile::tempdir().unwrap();
        let store = FileSchedulerStore::new(temp.path()).unwrap();
        let now = Utc::now();
        let schedule_id = Uuid::new_v4();

        let mut pending = sample_terminal_run(schedule_id, now, ScheduledRunStatus::Pending);
        pending.completed_at = None;
        store.enqueue_run(&pending).unwrap();

        let old_completed = sample_terminal_run(
            schedule_id,
            now - Duration::days(30),
            ScheduledRunStatus::Completed,
        );
        store.enqueue_run(&old_completed).unwrap();

        for offset in 0..3 {
            let run = sample_terminal_run(
                schedule_id,
                now - Duration::hours(offset),
                ScheduledRunStatus::Completed,
            );
            store.enqueue_run(&run).unwrap();
        }

        let policy = RunRetentionPolicy {
            terminal_max_age_days: 7,
            terminal_max_count: 2,
            terminal_max_per_schedule: 2,
            prune_on_open: true,
        };
        let (loaded, report) = store.load_and_maintain_runs(&policy).unwrap();

        assert_eq!(report.scanned, 5);
        assert!(report.pruned >= 2);
        assert_eq!(report.active, 1);
        assert!(report.terminal_kept <= 2);
        assert_eq!(loaded.len(), report.active + report.terminal_kept);
        assert!(loaded.iter().any(|run| run.id == pending.id));
        assert!(loaded.iter().all(|run| run.id != old_completed.id));
        assert!(store.load_run(old_completed.id).unwrap().is_none());
    }

    fn sample_terminal_run(
        schedule_id: Uuid,
        completed_at: DateTime<Utc>,
        status: ScheduledRunStatus,
    ) -> ScheduledRun {
        ScheduledRun {
            id: Uuid::new_v4(),
            schedule_id: Some(schedule_id),
            job: JobSpec::new("retention-test", serde_json::json!({})),
            available_at: completed_at,
            status,
            attempt: 0,
            dispatched_job_id: None,
            origin: RunOrigin::OnTime,
            completed_at: Some(completed_at),
            error: None,
        }
    }
}
