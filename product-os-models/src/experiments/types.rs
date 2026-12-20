//! Data model types for experiment tracking.
//!
//! These types represent the core entities in the experiment tracking system:
//! experiments, runs, metric entries, and run status.

use serde::{Deserialize, Serialize};

/// An experiment groups related training runs for a particular model kind.
///
/// Each experiment has a unique ID, a human-readable name, and optional
/// metadata such as tags and a description.
///
/// # Examples
///
/// ```
/// use product_os_models::experiments::types::Experiment;
///
/// let experiment = Experiment {
///     id: "exp-001".to_string(),
///     name: "Linear Regression on Iris".to_string(),
///     description: Some("Trying different learning rates".to_string()),
///     model_kind_id: "classical-linear-regression".to_string(),
///     created_at: 1700000000,
///     updated_at: 1700000000,
///     tags: vec!["regression".to_string(), "iris".to_string()],
/// };
/// assert_eq!(experiment.name, "Linear Regression on Iris");
/// ```
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Experiment {
    /// Unique experiment identifier.
    pub id: String,
    /// Human-readable experiment name.
    pub name: String,
    /// Optional description of the experiment's purpose.
    pub description: Option<String>,
    /// The model kind used in this experiment (e.g., `"classical-linear-regression"`).
    pub model_kind_id: String,
    /// Unix timestamp (milliseconds) when the experiment was created.
    pub created_at: i64,
    /// Unix timestamp (milliseconds) when the experiment was last updated.
    pub updated_at: i64,
    /// Arbitrary tags for filtering and grouping.
    pub tags: Vec<String>,
}

/// A single training run within an experiment.
///
/// Runs capture hyperparameters, dataset information, status, metrics,
/// and timing for a single training session.
///
/// # Examples
///
/// ```
/// use product_os_models::experiments::types::{Run, RunStatus};
///
/// let run = Run {
///     id: "run-001".to_string(),
///     experiment_id: "exp-001".to_string(),
///     status: RunStatus::Completed,
///     hyperparameters: serde_json::json!({"lr": 0.01}),
///     dataset_id: "iris-001".to_string(),
///     preprocessing_pipeline_id: None,
///     metrics: vec![],
///     artifact_path: Some("./artifacts/run-001".to_string()),
///     started_at: 1700000000,
///     finished_at: Some(1700000060),
///     error_message: None,
/// };
/// assert_eq!(run.status, RunStatus::Completed);
/// ```
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Run {
    /// Unique run identifier.
    pub id: String,
    /// Parent experiment identifier.
    pub experiment_id: String,
    /// Current status of the run.
    pub status: RunStatus,
    /// Hyperparameter configuration (JSON object).
    pub hyperparameters: serde_json::Value,
    /// ID of the dataset used for training.
    pub dataset_id: String,
    /// Optional preprocessing pipeline applied before training.
    pub preprocessing_pipeline_id: Option<String>,
    /// Metric entries logged during training.
    pub metrics: Vec<MetricEntry>,
    /// Path to the saved model artifact (set after training completes).
    pub artifact_path: Option<String>,
    /// Unix timestamp (milliseconds) when the run started.
    pub started_at: i64,
    /// Unix timestamp (milliseconds) when the run finished (`None` if still running).
    pub finished_at: Option<i64>,
    /// Error message if the run failed.
    pub error_message: Option<String>,
}

/// Status of a training run.
///
/// Follows a linear state machine:
/// `Pending -> Running -> Completed | Failed | Cancelled`
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum RunStatus {
    /// Run is queued but has not started.
    Pending,
    /// Run is currently in progress.
    Running,
    /// Run completed successfully.
    Completed,
    /// Run terminated with an error.
    Failed,
    /// Run was cancelled by the user.
    Cancelled,
}

impl std::fmt::Display for RunStatus {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            RunStatus::Pending => write!(f, "pending"),
            RunStatus::Running => write!(f, "running"),
            RunStatus::Completed => write!(f, "completed"),
            RunStatus::Failed => write!(f, "failed"),
            RunStatus::Cancelled => write!(f, "cancelled"),
        }
    }
}

/// A single logged metric data point.
///
/// Each entry records the metric name, value, training step (epoch or
/// iteration), and a timestamp for when the measurement was taken.
///
/// # Examples
///
/// ```
/// use product_os_models::experiments::types::MetricEntry;
///
/// let entry = MetricEntry {
///     name: "loss".to_string(),
///     value: 0.42,
///     step: 10,
///     timestamp: 1700000000,
/// };
/// assert_eq!(entry.name, "loss");
/// ```
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MetricEntry {
    /// Metric name (e.g., `"loss"`, `"accuracy"`, `"f1_score"`).
    pub name: String,
    /// Metric value.
    pub value: f64,
    /// Training step or epoch number at which this metric was recorded.
    pub step: usize,
    /// Unix timestamp (milliseconds) when this metric was logged.
    pub timestamp: i64,
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_experiment_serialization() {
        let experiment = Experiment {
            id: "exp-001".to_string(),
            name: "Test Experiment".to_string(),
            description: Some("A test".to_string()),
            model_kind_id: "linear-regression".to_string(),
            created_at: 1700000000,
            updated_at: 1700000000,
            tags: vec!["test".to_string()],
        };
        let json = serde_json::to_string(&experiment).unwrap();
        let de: Experiment = serde_json::from_str(&json).unwrap();
        assert_eq!(de.id, "exp-001");
        assert_eq!(de.name, "Test Experiment");
        assert_eq!(de.tags, vec!["test"]);
    }

    #[test]
    fn test_run_serialization() {
        let run = Run {
            id: "run-001".to_string(),
            experiment_id: "exp-001".to_string(),
            status: RunStatus::Completed,
            hyperparameters: serde_json::json!({"lr": 0.01}),
            dataset_id: "iris".to_string(),
            preprocessing_pipeline_id: None,
            metrics: vec![MetricEntry {
                name: "loss".to_string(),
                value: 0.1,
                step: 1,
                timestamp: 1700000000,
            }],
            artifact_path: Some("./model.bin".to_string()),
            started_at: 1700000000,
            finished_at: Some(1700000060),
            error_message: None,
        };
        let json = serde_json::to_string(&run).unwrap();
        let de: Run = serde_json::from_str(&json).unwrap();
        assert_eq!(de.id, "run-001");
        assert_eq!(de.status, RunStatus::Completed);
        assert_eq!(de.metrics.len(), 1);
    }

    #[test]
    fn test_run_status_serialization() {
        let statuses = vec![
            RunStatus::Pending,
            RunStatus::Running,
            RunStatus::Completed,
            RunStatus::Failed,
            RunStatus::Cancelled,
        ];
        for status in statuses {
            let json = serde_json::to_string(&status).unwrap();
            let de: RunStatus = serde_json::from_str(&json).unwrap();
            assert_eq!(status, de);
        }
    }

    #[test]
    fn test_run_status_display() {
        assert_eq!(RunStatus::Pending.to_string(), "pending");
        assert_eq!(RunStatus::Running.to_string(), "running");
        assert_eq!(RunStatus::Completed.to_string(), "completed");
        assert_eq!(RunStatus::Failed.to_string(), "failed");
        assert_eq!(RunStatus::Cancelled.to_string(), "cancelled");
    }

    #[test]
    fn test_metric_entry_serialization() {
        let entry = MetricEntry {
            name: "accuracy".to_string(),
            value: 0.95,
            step: 50,
            timestamp: 1700000000,
        };
        let json = serde_json::to_string(&entry).unwrap();
        let de: MetricEntry = serde_json::from_str(&json).unwrap();
        assert_eq!(de.name, "accuracy");
        assert_eq!(de.value, 0.95);
        assert_eq!(de.step, 50);
    }
}
