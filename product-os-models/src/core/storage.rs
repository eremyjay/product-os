//! Storage trait abstractions for artifacts, experiments, and jobs.
//!
//! The library defines these traits so that any storage backend can be plugged
//! in. The server crate (`ml-tooling-server`) provides concrete implementations
//! backed by `product-os-store`. The library itself has no opinion on the
//! storage backend.
//!
//! ## Key semantics
//!
//! - **Keys** are opaque strings (typically path-like: `"models/linear-001/weights.bin"`).
//! - **Experiment / run names** must be unique within their parent scope.
//! - **Job ordering** follows FIFO within a `job_type`.
//! - All async methods return `Send` futures for cross-runtime compatibility.
//! - All errors are reported via [`ModelError`].

use serde::{Deserialize, Serialize};

use super::types::ModelError;

// ---------------------------------------------------------------------------
// Artifact storage
// ---------------------------------------------------------------------------

/// Trait for storing and retrieving binary artifacts (model weights, datasets).
pub trait ArtifactStore: Send + Sync {
    /// Save binary data under the given key. Returns the storage path/URL.
    fn save(
        &self,
        key: &str,
        data: &[u8],
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<String, ModelError>> + Send + '_>>;

    /// Load binary data by key.
    fn load(
        &self,
        key: &str,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<Vec<u8>, ModelError>> + Send + '_>>;

    /// Delete an artifact by key.
    fn delete(
        &self,
        key: &str,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<(), ModelError>> + Send + '_>>;

    /// Check whether an artifact exists.
    fn exists(
        &self,
        key: &str,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<bool, ModelError>> + Send + '_>>;

    /// List artifact keys matching a prefix.
    fn list(
        &self,
        prefix: &str,
    ) -> std::pin::Pin<
        Box<dyn std::future::Future<Output = Result<Vec<String>, ModelError>> + Send + '_>,
    >;
}

// ---------------------------------------------------------------------------
// Experiment / run storage
// ---------------------------------------------------------------------------

/// A single logged metric data point.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MetricEntry {
    /// Metric name (e.g., `"loss"`, `"accuracy"`).
    pub name: String,
    /// Metric value.
    pub value: f64,
    /// Training step or epoch number.
    pub step: usize,
    /// Unix timestamp (milliseconds).
    pub timestamp: i64,
}

/// Summary of a training run.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RunSummary {
    /// Unique run ID.
    pub id: String,
    /// Parent experiment ID.
    pub experiment_id: String,
    /// Hyperparameter config (JSON).
    pub config: serde_json::Value,
    /// Current status (e.g., `"running"`, `"completed"`).
    pub status: String,
    /// Unix timestamp of creation.
    pub created_at: i64,
}

/// Trait for experiment and run persistence.
pub trait ExperimentStore: Send + Sync {
    /// Create a new experiment. Returns the experiment ID.
    fn create_experiment(
        &self,
        name: &str,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<String, ModelError>> + Send + '_>>;

    /// Create a run within an experiment. Returns the run ID.
    fn create_run(
        &self,
        experiment_id: &str,
        config: &serde_json::Value,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<String, ModelError>> + Send + '_>>;

    /// Log a metric for a run.
    fn log_metric(
        &self,
        run_id: &str,
        name: &str,
        value: f64,
        step: usize,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<(), ModelError>> + Send + '_>>;

    /// Get all metrics for a run.
    fn get_run_metrics(
        &self,
        run_id: &str,
    ) -> std::pin::Pin<
        Box<dyn std::future::Future<Output = Result<Vec<MetricEntry>, ModelError>> + Send + '_>,
    >;

    /// List runs for an experiment.
    fn list_runs(
        &self,
        experiment_id: &str,
    ) -> std::pin::Pin<
        Box<dyn std::future::Future<Output = Result<Vec<RunSummary>, ModelError>> + Send + '_>,
    >;
}

// ---------------------------------------------------------------------------
// Job queue
// ---------------------------------------------------------------------------

/// Status of an asynchronous job.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum JobStatus {
    /// Waiting to be picked up.
    Pending,
    /// Currently executing.
    Running,
    /// Finished successfully.
    Completed,
    /// Finished with an error.
    Failed,
    /// Cancelled by user.
    Cancelled,
}

/// A queued job.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Job {
    /// Unique job ID.
    pub id: String,
    /// Job type (e.g., `"training"`, `"tuning"`).
    pub job_type: String,
    /// Arbitrary payload (JSON).
    pub payload: serde_json::Value,
    /// Current status.
    pub status: JobStatus,
    /// Unix timestamp of creation.
    pub created_at: i64,
}

/// Trait for an asynchronous job queue.
pub trait JobStore: Send + Sync {
    /// Enqueue a new job. Returns the job ID.
    fn enqueue(
        &self,
        job_type: &str,
        payload: serde_json::Value,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<String, ModelError>> + Send + '_>>;

    /// Dequeue the next pending job of the given type.
    fn dequeue(
        &self,
        job_type: &str,
    ) -> std::pin::Pin<
        Box<dyn std::future::Future<Output = Result<Option<Job>, ModelError>> + Send + '_>,
    >;

    /// Update the status of a job.
    fn update_status(
        &self,
        job_id: &str,
        status: JobStatus,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<(), ModelError>> + Send + '_>>;

    /// Get a job by its ID.
    fn get_job(
        &self,
        job_id: &str,
    ) -> std::pin::Pin<
        Box<dyn std::future::Future<Output = Result<Option<Job>, ModelError>> + Send + '_>,
    >;
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_job_status_serialization() {
        let statuses = vec![
            JobStatus::Pending,
            JobStatus::Running,
            JobStatus::Completed,
            JobStatus::Failed,
            JobStatus::Cancelled,
        ];
        for status in statuses {
            let json = serde_json::to_string(&status).unwrap();
            let de: JobStatus = serde_json::from_str(&json).unwrap();
            assert_eq!(status, de);
        }
    }

    #[test]
    fn test_metric_entry_serialization() {
        let entry = MetricEntry {
            name: "loss".into(),
            value: 0.42,
            step: 10,
            timestamp: 1700000000,
        };
        let json = serde_json::to_string(&entry).unwrap();
        let de: MetricEntry = serde_json::from_str(&json).unwrap();
        assert_eq!(de.name, "loss");
        assert_eq!(de.value, 0.42);
        assert_eq!(de.step, 10);
    }

    #[test]
    fn test_job_serialization() {
        let job = Job {
            id: "job-001".into(),
            job_type: "training".into(),
            payload: serde_json::json!({"model_kind": "linear-regression"}),
            status: JobStatus::Pending,
            created_at: 1700000000,
        };
        let json = serde_json::to_string(&job).unwrap();
        let de: Job = serde_json::from_str(&json).unwrap();
        assert_eq!(de.id, "job-001");
        assert_eq!(de.status, JobStatus::Pending);
    }

    #[test]
    fn test_run_summary_serialization() {
        let run = RunSummary {
            id: "run-001".into(),
            experiment_id: "exp-001".into(),
            config: serde_json::json!({"lr": 0.01}),
            status: "completed".into(),
            created_at: 1700000000,
        };
        let json = serde_json::to_string(&run).unwrap();
        let de: RunSummary = serde_json::from_str(&json).unwrap();
        assert_eq!(de.id, "run-001");
        assert_eq!(de.experiment_id, "exp-001");
    }
}
