//! File-based persistence layer for jobs and their log streams.
//!
//! Each job is stored as a separate JSON file (`{job_id}.json`) in a configurable
//! directory. Log entries are stored in a separate JSONL file (`{job_id}.log`)
//! for efficient append and streaming operations.
//!
//! # File Layout
//!
//! ```text
//! jobs_dir/
//!   {uuid}.json    -- full Job struct, updated on status changes
//!   {uuid}.log     -- append-only JSONL, one JobLogEntry per line
//! ```

use std::path::PathBuf;
use tokio::io::AsyncBufReadExt;
use uuid::Uuid;

use crate::error::{DaemonError, Result};
use crate::job_types::{Job, JobLogEntry};
use crate::store_diagnostics::Observation;
use product_os_log_trace::LogTrace;

/// Persistent storage backend for jobs and their logs.
///
/// All operations are synchronous file I/O wrapped in `tokio::fs` for
/// async compatibility. The store uses atomic writes (write to temp + rename)
/// for job files to prevent corruption on crash.
#[derive(Debug, Clone)]
pub struct JobStore {
    /// Root directory for job files.
    jobs_dir: PathBuf,
    log_trace: LogTrace,
}

impl JobStore {
    /// Create a new `JobStore` rooted at the given directory.
    ///
    /// Creates the directory (and parents) if it does not exist.
    pub async fn new(jobs_dir: PathBuf) -> Result<Self> {
        Self::new_with_log_trace(jobs_dir, LogTrace::noop()).await
    }

    /// Create a store that reports diagnostics to a caller-owned hook.
    pub async fn new_with_log_trace(jobs_dir: PathBuf, log_trace: LogTrace) -> Result<Self> {
        let mut observation = Observation::new(&log_trace, "open");
        observation.stage = "create_directory";
        let result = tokio::fs::create_dir_all(&jobs_dir)
            .await
            .map_err(Into::into);
        observation.finish(&result);
        result?;
        Ok(Self {
            jobs_dir,
            log_trace,
        })
    }

    /// Persist a job to disk as `{job_id}.json`.
    ///
    /// Uses atomic write (temp file + rename) to avoid partial writes.
    pub async fn save_job(&self, job: &Job) -> Result<()> {
        let mut observation = Observation::for_job(&self.log_trace, "save_job", job.id);
        let result = self.save_job_inner(job, &mut observation).await;
        observation.finish(&result);
        result
    }

    async fn save_job_inner(&self, job: &Job, observation: &mut Observation) -> Result<()> {
        let path = self.job_path(job.id);
        let tmp_path = self.jobs_dir.join(format!("{}.json.tmp", job.id));
        observation.stage = "serialize";
        let json = serde_json::to_string_pretty(job)?;
        observation.stage = "write_temporary";
        tokio::fs::write(&tmp_path, json.as_bytes()).await?;
        observation.confirmed_steps += 1;
        observation.stage = "rename";
        tokio::fs::rename(&tmp_path, &path).await?;
        observation.confirmed_steps += 1;
        Ok(())
    }

    /// Load a single job from disk by its UUID.
    pub async fn load_job(&self, job_id: Uuid) -> Result<Job> {
        let mut observation = Observation::for_job(&self.log_trace, "load_job", job_id);
        let result = self.load_job_inner(job_id, &mut observation).await;
        observation.finish(&result);
        result
    }

    async fn load_job_inner(&self, job_id: Uuid, observation: &mut Observation) -> Result<Job> {
        let path = self.job_path(job_id);
        observation.stage = "read";
        let data = match tokio::fs::read_to_string(&path).await {
            Ok(data) => data,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Err(DaemonError::JobNotFound(job_id));
            }
            Err(e) => return Err(e.into()),
        };
        observation.stage = "decode";
        let job: Job = serde_json::from_str(&data)?;
        Ok(job)
    }

    /// Load all jobs from the store directory.
    ///
    /// Skips unreadable or invalid files and reports aggregate diagnostics.
    pub async fn load_all_jobs(&self) -> Result<Vec<Job>> {
        let mut observation = Observation::new(&self.log_trace, "load_all_jobs");
        let result = self.load_all_jobs_inner(&mut observation).await;
        observation.finish(&result);
        result
    }

    async fn load_all_jobs_inner(&self, observation: &mut Observation) -> Result<Vec<Job>> {
        let mut jobs = Vec::new();
        observation.stage = "list";
        let mut entries = tokio::fs::read_dir(&self.jobs_dir).await?;
        loop {
            observation.stage = "list";
            let Some(entry) = entries.next_entry().await? else {
                break;
            };
            let path = entry.path();
            let file_name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
            // Only process .json files, skip .json.tmp atomicity artifacts
            if file_name.ends_with(".json") && !file_name.ends_with(".json.tmp") {
                observation.stage = "read";
                match tokio::fs::read_to_string(&path).await {
                    Ok(data) => match serde_json::from_str::<Job>(&data) {
                        Ok(job) => jobs.push(job),
                        Err(e) => {
                            observation.stage = "decode";
                            observation.skipped_error(&e.into());
                        }
                    },
                    Err(e) => {
                        observation.skipped_error(&e.into());
                    }
                }
            }
        }
        Ok(jobs)
    }

    /// Delete a job file from disk.
    ///
    /// Silently succeeds if the file does not exist.
    pub async fn delete_job(&self, job_id: Uuid) -> Result<()> {
        let mut observation = Observation::for_job(&self.log_trace, "delete_job", job_id);
        let result = self.delete_job_inner(job_id, &mut observation).await;
        observation.finish(&result);
        result
    }

    async fn delete_job_inner(&self, job_id: Uuid, observation: &mut Observation) -> Result<()> {
        let path = self.job_path(job_id);
        observation.stage = "delete_job";
        match tokio::fs::remove_file(&path).await {
            Ok(()) => {
                observation.confirmed_steps += 1;
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e.into()),
        }
        let log_path = self.log_path(job_id);
        observation.stage = "delete_log";
        match tokio::fs::remove_file(&log_path).await {
            Ok(()) => {
                observation.confirmed_steps += 1;
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e.into()),
        }
        Ok(())
    }

    /// Append a log entry to the job's JSONL log file.
    ///
    /// Each entry is written as a single JSON line followed by a newline.
    /// This format supports efficient append and streaming reads.
    pub async fn append_log(&self, job_id: Uuid, entry: &JobLogEntry) -> Result<()> {
        let mut observation = Observation::for_job(&self.log_trace, "append_log", job_id);
        let result = self.append_log_inner(job_id, entry, &mut observation).await;
        observation.finish(&result);
        result
    }

    async fn append_log_inner(
        &self,
        job_id: Uuid,
        entry: &JobLogEntry,
        observation: &mut Observation,
    ) -> Result<()> {
        let log_path = self.log_path(job_id);
        observation.stage = "serialize";
        let mut line = serde_json::to_string(entry)?;
        line.push('\n');

        // Append to the log file (create if it doesn't exist)
        use tokio::io::AsyncWriteExt;
        observation.stage = "open_log";
        let mut file = tokio::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&log_path)
            .await?;
        observation.stage = "append";
        file.write_all(line.as_bytes()).await?;
        observation.confirmed_steps += 1;
        observation.stage = "flush";
        file.flush().await?;
        observation.confirmed_steps += 1;
        Ok(())
    }

    /// Read log entries starting from a given index.
    ///
    /// Returns all successfully parsed entries from `from_index` to the end of
    /// the log file. The index counts only valid parsed entries, so callers can
    /// compute the next `from_index` as `from_index + entries.len()`.
    ///
    /// If the log file does not exist, returns an empty vector.
    pub async fn read_logs(&self, job_id: Uuid, from_index: usize) -> Result<Vec<JobLogEntry>> {
        let mut observation = Observation::for_job(&self.log_trace, "read_logs", job_id);
        let result = self
            .read_logs_inner(job_id, from_index, &mut observation)
            .await;
        observation.finish(&result);
        result
    }

    async fn read_logs_inner(
        &self,
        job_id: Uuid,
        from_index: usize,
        observation: &mut Observation,
    ) -> Result<Vec<JobLogEntry>> {
        let log_path = self.log_path(job_id);
        observation.stage = "open_log";
        let file = match tokio::fs::File::open(&log_path).await {
            Ok(file) => file,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(e.into()),
        };

        let mut reader = tokio::io::BufReader::new(file);
        let mut line = String::new();
        let mut parsed_index = 0usize;
        let mut entries = Vec::new();

        loop {
            line.clear();
            observation.stage = "read_log";
            let bytes_read = reader.read_line(&mut line).await?;
            if bytes_read == 0 {
                break;
            }
            if line.trim().is_empty() {
                continue;
            }
            observation.stage = "decode_log";
            match serde_json::from_str::<JobLogEntry>(line.trim_end()) {
                Ok(entry) => {
                    if parsed_index >= from_index {
                        entries.push(entry);
                    }
                    parsed_index += 1;
                }
                Err(e) => {
                    observation.stage = "decode_log";
                    observation.skipped_error(&e.into());
                }
            }
        }

        Ok(entries)
    }

    /// Count the total number of log entries for a job.
    pub async fn log_count(&self, job_id: Uuid) -> Result<usize> {
        let mut observation = Observation::for_job(&self.log_trace, "log_count", job_id);
        let result = self.log_count_inner(job_id, &mut observation).await;
        observation.finish(&result);
        result
    }

    async fn log_count_inner(&self, job_id: Uuid, observation: &mut Observation) -> Result<usize> {
        let log_path = self.log_path(job_id);
        observation.stage = "open_log";
        let file = match tokio::fs::File::open(&log_path).await {
            Ok(file) => file,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(0),
            Err(e) => return Err(e.into()),
        };

        let mut reader = tokio::io::BufReader::new(file);
        let mut line = String::new();
        let mut count = 0usize;

        loop {
            line.clear();
            observation.stage = "read_log";
            let bytes_read = reader.read_line(&mut line).await?;
            if bytes_read == 0 {
                break;
            }
            if line.trim().is_empty() {
                continue;
            }
            observation.stage = "decode_log";
            match serde_json::from_str::<JobLogEntry>(line.trim_end()) {
                Ok(_) => count += 1,
                Err(e) => {
                    observation.stage = "decode_log";
                    observation.skipped_error(&e.into());
                }
            }
        }

        Ok(count)
    }

    /// Returns the path to a job's JSON file.
    fn job_path(&self, job_id: Uuid) -> PathBuf {
        self.jobs_dir.join(format!("{}.json", job_id))
    }

    /// Returns the path to a job's JSONL log file.
    fn log_path(&self, job_id: Uuid) -> PathBuf {
        self.jobs_dir.join(format!("{}.log", job_id))
    }

    /// Returns the root jobs directory path.
    #[deprecated(
        since = "0.0.1",
        note = "Use `jobs_dir_path()` which returns `&Path` instead of `&PathBuf`."
    )]
    pub fn jobs_dir(&self) -> &PathBuf {
        &self.jobs_dir
    }

    /// Returns the root jobs directory as a `Path` reference.
    pub fn jobs_dir_path(&self) -> &std::path::Path {
        &self.jobs_dir
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::job_types::{JobLogEntry, LogLevel};
    use crate::timestamp::Timestamp;

    #[derive(Default)]
    struct Capture(
        std::sync::Mutex<
            Vec<(
                String,
                Option<product_os_log_trace::Identifier>,
                Vec<(String, String)>,
            )>,
        >,
    );

    impl product_os_log_trace::EventHook for Capture {
        fn emit(
            &self,
            event: &product_os_log_trace::Event<'_>,
        ) -> std::result::Result<(), product_os_log_trace::EmitError> {
            event.validate().unwrap();
            let fields = event
                .fields
                .iter()
                .map(|field| {
                    let value = match field.value {
                        product_os_log_trace::FieldValue::Code(value) => value.to_owned(),
                        product_os_log_trace::FieldValue::Count(value) => value.to_string(),
                        product_os_log_trace::FieldValue::Explanation(value) => {
                            value.as_str().to_owned()
                        }
                        _ => format!("{:?}", field.value),
                    };
                    (field.key.to_owned(), value)
                })
                .collect();
            self.0.lock().unwrap().push((
                event.descriptor.code.as_str().to_owned(),
                event.context.trace_id,
                fields,
            ));
            Ok(())
        }
    }

    #[tokio::test]
    async fn diagnostic_store_reports_partial_writes_skips_and_safe_context() {
        let dir = tempfile::tempdir().unwrap();
        let capture = std::sync::Arc::new(Capture::default());
        let trace = LogTrace::from_arc(capture.clone());
        let store = JobStore::new_with_log_trace(dir.path().to_path_buf(), trace.clone())
            .await
            .unwrap();
        let job = Job::new(
            "PRIVATE_TYPE".into(),
            serde_json::json!({"secret": "PRIVATE_PAYLOAD"}),
        );
        tokio::fs::create_dir(store.job_path(job.id)).await.unwrap();
        assert!(store.save_job(&job).await.is_err());
        tokio::fs::remove_dir(store.job_path(job.id)).await.unwrap();
        store.save_job(&job).await.unwrap();
        tokio::fs::create_dir(store.log_path(job.id)).await.unwrap();
        assert!(store.delete_job(job.id).await.is_err());
        tokio::fs::remove_dir(store.log_path(job.id)).await.unwrap();
        tokio::fs::write(dir.path().join("PRIVATE_BAD.json"), b"PRIVATE_INVALID")
            .await
            .unwrap();
        assert!(store.load_all_jobs().await.unwrap().is_empty());
        assert!(store.load_job(job.id).await.is_err());
        let observation = Observation::for_job(&trace, "save_job", job.id);
        drop(observation);
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _observation = Observation::for_job(&trace, "save_job", job.id);
            panic!("PRIVATE_PANIC");
        }));
        let records = capture.0.lock().unwrap();
        let has = |code: &str, key: &str, value: &str| {
            records.iter().any(|(actual, _, fields)| {
                actual.ends_with(code) && fields.contains(&(key.into(), value.into()))
            })
        };
        assert!(has(".failed", "stage", "rename"));
        assert!(has(".failed", "stage", "delete_log"));
        assert!(
            records
                .iter()
                .filter(|(code, _, fields)| code.ends_with(".failed")
                    && fields.contains(&("confirmed_steps".into(), "1".into())))
                .count()
                >= 2
        );
        assert!(has(".degraded", "skipped_count", "1"));
        assert!(has(".rejected", "reason", "job_missing"));
        assert!(has(".interrupted", "reason", "future_dropped"));
        assert!(has(".panicked", "reason", "panic_unwind"));
        assert!(records
            .iter()
            .any(|(_, id, _)| *id == Some(product_os_log_trace::Identifier(*job.id.as_bytes()))));
        let output = format!("{records:?}");
        assert!(!output.contains("PRIVATE_"));
        assert!(!output.contains(dir.path().to_str().unwrap()));
    }

    #[tokio::test]
    async fn test_save_and_load_job() {
        let dir = tempfile::tempdir().unwrap();
        let store = JobStore::new(dir.path().to_path_buf()).await.unwrap();

        let job = Job::new("test".to_string(), serde_json::json!({"key": "value"}));
        let job_id = job.id;

        store.save_job(&job).await.unwrap();
        let loaded = store.load_job(job_id).await.unwrap();

        assert_eq!(loaded.id, job_id);
        assert_eq!(loaded.job_type, "test");
        assert!(loaded.logs.is_empty());
    }

    #[tokio::test]
    async fn test_load_all_jobs() {
        let dir = tempfile::tempdir().unwrap();
        let store = JobStore::new(dir.path().to_path_buf()).await.unwrap();

        let job1 = Job::new("type1".to_string(), serde_json::json!({}));
        let job2 = Job::new("type2".to_string(), serde_json::json!({}));

        store.save_job(&job1).await.unwrap();
        store.save_job(&job2).await.unwrap();

        let all = store.load_all_jobs().await.unwrap();
        assert_eq!(all.len(), 2);
    }

    #[tokio::test]
    async fn test_delete_job() {
        let dir = tempfile::tempdir().unwrap();
        let store = JobStore::new(dir.path().to_path_buf()).await.unwrap();

        let job = Job::new("test".to_string(), serde_json::json!({}));
        let job_id = job.id;

        store.save_job(&job).await.unwrap();
        store.delete_job(job_id).await.unwrap();

        let result = store.load_job(job_id).await;
        assert!(result.is_err());
    }

    #[tokio::test]
    async fn test_append_and_read_logs() {
        let dir = tempfile::tempdir().unwrap();
        let store = JobStore::new(dir.path().to_path_buf()).await.unwrap();

        let job_id = Uuid::new_v4();
        let entry1 = JobLogEntry {
            timestamp: Timestamp::now(),
            level: LogLevel::Info,
            message: "Starting job".to_string(),
        };
        let entry2 = JobLogEntry {
            timestamp: Timestamp::now(),
            level: LogLevel::Debug,
            message: "Processing step 1".to_string(),
        };

        store.append_log(job_id, &entry1).await.unwrap();
        store.append_log(job_id, &entry2).await.unwrap();

        let all_logs = store.read_logs(job_id, 0).await.unwrap();
        assert_eq!(all_logs.len(), 2);
        assert_eq!(all_logs[0].message, "Starting job");

        let from_1 = store.read_logs(job_id, 1).await.unwrap();
        assert_eq!(from_1.len(), 1);
        assert_eq!(from_1[0].message, "Processing step 1");

        let count = store.log_count(job_id).await.unwrap();
        assert_eq!(count, 2);
    }

    #[tokio::test]
    async fn test_read_logs_nonexistent() {
        let dir = tempfile::tempdir().unwrap();
        let store = JobStore::new(dir.path().to_path_buf()).await.unwrap();

        let logs = store.read_logs(Uuid::new_v4(), 0).await.unwrap();
        assert!(logs.is_empty());
    }

    #[tokio::test]
    async fn test_job_json_does_not_embed_logs() {
        let dir = tempfile::tempdir().unwrap();
        let store = JobStore::new(dir.path().to_path_buf()).await.unwrap();

        let mut job = Job::new("test".to_string(), serde_json::json!({}));
        job.logs.push(JobLogEntry {
            timestamp: Timestamp::now(),
            level: LogLevel::Info,
            message: "persist separately".to_string(),
        });
        let job_id = job.id;

        store.save_job(&job).await.unwrap();

        let job_json = tokio::fs::read_to_string(dir.path().join(format!("{}.json", job_id)))
            .await
            .unwrap();
        assert!(!job_json.contains("persist separately"));
        assert!(!job_json.contains("\"logs\""));
    }
}
