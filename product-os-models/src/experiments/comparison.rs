//! Run comparison utilities.
//!
//! This module provides functions for comparing multiple training runs within
//! an experiment. It identifies the best run per metric, computes per-run
//! summaries, and aggregates metrics across runs.
//!
//! # Examples
//!
//! ```rust
//! use product_os_models::experiments::comparison::{RunComparison, RunSummary};
//! use std::collections::HashMap;
//!
//! let summary = RunSummary {
//!     run_id: "run-001".to_string(),
//!     hyperparameters: serde_json::json!({"lr": 0.01}),
//!     final_metrics: HashMap::from([("loss".to_string(), 0.1)]),
//!     training_time_secs: 30.0,
//! };
//! assert_eq!(summary.run_id, "run-001");
//! ```

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use crate::core::storage::ExperimentStore;
use crate::core::types::ModelError;

use super::store::ExperimentStoreExt;

/// Result of comparing multiple runs within an experiment.
/// Contains per-run summaries and identifies the best run for each requested metric.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RunComparison {
    /// Per-run summary information.
    pub runs: Vec<RunSummary>,
    /// Names of the metrics that were compared.
    pub metric_names: Vec<String>,
    /// Best run per metric: `metric_name -> (run_id, best_value)`.
    pub best_by_metric: HashMap<String, (String, f64)>,
}

/// Summary of a single run for comparison purposes.
/// Holds run ID, hyperparameters, final metrics, and training time.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RunSummary {
    /// Run identifier.
    pub run_id: String,
    /// Hyperparameter configuration.
    pub hyperparameters: serde_json::Value,
    /// Final (last-step) value for each metric.
    pub final_metrics: HashMap<String, f64>,
    /// Total training time in seconds.
    pub training_time_secs: f64,
}

/// Compare multiple runs within an experiment.
///
/// Fetches all completed runs, extracts the final value of each requested
/// metric, and identifies the best run per metric (using minimisation by
/// default for loss-like metrics, maximisation for accuracy-like metrics).
///
/// # Metric Selection Strategy
///
/// For each metric, the "final" value is the metric entry with the highest
/// step number. The best run is chosen by:
///
/// - **Minimise** for metrics whose name contains `"loss"`, `"error"`, or `"mse"`
/// - **Maximise** for all other metrics (accuracy, f1, etc.)
///
/// # Arguments
///
/// * `store` -- The experiment store to query.
/// * `experiment_id` -- The experiment whose runs to compare.
/// * `metric_names` -- Which metrics to include in the comparison.
///
/// # Errors
///
/// Returns `ModelError` if the store cannot be queried.
///
/// # Examples
///
/// ```rust,no_run
/// use product_os_models::experiments::comparison::compare_runs;
/// use product_os_models::experiments::memory_store::InMemoryExperimentStore;
///
/// # async fn example() -> Result<(), Box<dyn std::error::Error>> {
/// let store = InMemoryExperimentStore::new();
/// let comparison = compare_runs(
///     &store,
///     "exp-001",
///     &["loss".to_string(), "accuracy".to_string()],
/// ).await?;
///
/// for run in &comparison.runs {
///     println!("Run {} -- metrics: {:?}", run.run_id, run.final_metrics);
/// }
/// # Ok(())
/// # }
/// ```
pub async fn compare_runs(
    store: &(impl ExperimentStoreExt + ExperimentStore),
    experiment_id: &str,
    metric_names: &[String],
) -> Result<RunComparison, ModelError> {
    // 1. Fetch all runs for the experiment
    let run_summaries = ExperimentStore::list_runs(store, experiment_id).await?;

    let mut runs = Vec::new();
    let mut best_by_metric: HashMap<String, (String, f64)> = HashMap::new();

    // 2. For each completed run, gather final metrics
    for summary in &run_summaries {
        if summary.status != "completed" {
            continue;
        }

        let core_metrics = ExperimentStore::get_run_metrics(store, &summary.id).await?;

        // Extract final value per metric (highest step)
        let mut final_metrics = HashMap::new();
        for metric_name in metric_names {
            let final_entry = core_metrics
                .iter()
                .filter(|m| m.name == *metric_name)
                .max_by_key(|m| m.step);

            if let Some(entry) = final_entry {
                final_metrics.insert(metric_name.clone(), entry.value);
            }
        }

        // Calculate training time
        let run_detail = store.get_run(&summary.id).await?;
        let training_time_secs = run_detail
            .as_ref()
            .and_then(|r| r.finished_at.map(|f| (f - r.started_at) as f64 / 1000.0))
            .unwrap_or(0.0);

        let hyperparameters = run_detail
            .map(|r| r.hyperparameters)
            .unwrap_or_else(|| summary.config.clone());

        let run_summary = RunSummary {
            run_id: summary.id.clone(),
            hyperparameters,
            final_metrics: final_metrics.clone(),
            training_time_secs,
        };

        // 3. Track best run per metric
        for (metric_name, value) in &final_metrics {
            let minimize = should_minimize(metric_name);
            let is_better = match best_by_metric.get(metric_name) {
                None => true,
                Some((_, best_val)) => {
                    if minimize {
                        *value < *best_val
                    } else {
                        *value > *best_val
                    }
                }
            };
            if is_better {
                best_by_metric.insert(metric_name.clone(), (summary.id.clone(), *value));
            }
        }

        runs.push(run_summary);
    }

    Ok(RunComparison {
        runs,
        metric_names: metric_names.to_vec(),
        best_by_metric,
    })
}

/// Determine whether a metric should be minimised.
///
/// Returns `true` for loss/error metrics, `false` for accuracy/score metrics.
fn should_minimize(metric_name: &str) -> bool {
    let lower = metric_name.to_lowercase();
    lower.contains("loss")
        || lower.contains("error")
        || lower.contains("mse")
        || lower.contains("mae")
        || lower.contains("rmse")
}

/// Aggregate a metric across multiple runs, computing min, max, mean,
/// and standard deviation of the final values.
///
/// # Arguments
///
/// * `store` -- The experiment store to query.
/// * `experiment_id` -- The experiment whose runs to aggregate.
/// * `metric_name` -- The metric to aggregate.
///
/// # Returns
///
/// A [`MetricAggregation`] with summary statistics, or `None` if no
/// completed runs have the metric.
pub async fn aggregate_metric(
    store: &(impl ExperimentStoreExt + ExperimentStore),
    experiment_id: &str,
    metric_name: &str,
) -> Result<Option<MetricAggregation>, ModelError> {
    let run_summaries = ExperimentStore::list_runs(store, experiment_id).await?;

    let mut values = Vec::new();
    for summary in &run_summaries {
        if summary.status != "completed" {
            continue;
        }
        let metrics = ExperimentStore::get_run_metrics(store, &summary.id).await?;
        let final_value = metrics
            .iter()
            .filter(|m| m.name == metric_name)
            .max_by_key(|m| m.step)
            .map(|m| m.value);

        if let Some(v) = final_value {
            values.push(v);
        }
    }

    if values.is_empty() {
        return Ok(None);
    }

    let count = values.len();
    let min = values.iter().cloned().fold(f64::INFINITY, f64::min);
    let max = values.iter().cloned().fold(f64::NEG_INFINITY, f64::max);
    let mean = values.iter().sum::<f64>() / count as f64;
    let variance = values.iter().map(|v| (v - mean).powi(2)).sum::<f64>() / count as f64;
    let std_dev = variance.sqrt();

    Ok(Some(MetricAggregation {
        metric_name: metric_name.to_string(),
        count,
        min,
        max,
        mean,
        std_dev,
    }))
}

/// Summary statistics for a metric aggregated across runs.
/// Computes min, max, mean, and standard deviation of final values.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MetricAggregation {
    /// Name of the metric.
    pub metric_name: String,
    /// Number of runs that contributed.
    pub count: usize,
    /// Minimum final value.
    pub min: f64,
    /// Maximum final value.
    pub max: f64,
    /// Mean final value.
    pub mean: f64,
    /// Standard deviation of final values.
    pub std_dev: f64,
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::experiments::memory_store::InMemoryExperimentStore;
    use crate::experiments::store::ExperimentStoreExt;
    use crate::experiments::types::{Experiment, Run, RunStatus};

    fn make_experiment() -> Experiment {
        Experiment {
            id: "exp-1".to_string(),
            name: "Comparison Test".to_string(),
            description: None,
            model_kind_id: "test".to_string(),
            created_at: 1700000000,
            updated_at: 1700000000,
            tags: vec![],
        }
    }

    fn make_run(id: &str, hp: serde_json::Value) -> Run {
        Run {
            id: id.to_string(),
            experiment_id: "exp-1".to_string(),
            status: RunStatus::Completed,
            hyperparameters: hp,
            dataset_id: "ds-1".to_string(),
            preprocessing_pipeline_id: None,
            metrics: vec![],
            artifact_path: None,
            started_at: 1700000000,
            finished_at: Some(1700000060),
            error_message: None,
        }
    }

    #[tokio::test]
    async fn test_compare_runs_basic() {
        let store = InMemoryExperimentStore::new();
        store
            .create_experiment_full(&make_experiment())
            .await
            .unwrap();

        // Create three runs with different metrics
        store
            .create_run_full(&make_run("run-1", serde_json::json!({"lr": 0.01})))
            .await
            .unwrap();
        store
            .create_run_full(&make_run("run-2", serde_json::json!({"lr": 0.001})))
            .await
            .unwrap();
        store
            .create_run_full(&make_run("run-3", serde_json::json!({"lr": 0.1})))
            .await
            .unwrap();

        // Log metrics
        ExperimentStore::log_metric(&store, "run-1", "loss", 0.5, 10)
            .await
            .unwrap();
        ExperimentStore::log_metric(&store, "run-1", "accuracy", 0.85, 10)
            .await
            .unwrap();

        ExperimentStore::log_metric(&store, "run-2", "loss", 0.2, 10)
            .await
            .unwrap();
        ExperimentStore::log_metric(&store, "run-2", "accuracy", 0.92, 10)
            .await
            .unwrap();

        ExperimentStore::log_metric(&store, "run-3", "loss", 0.8, 10)
            .await
            .unwrap();
        ExperimentStore::log_metric(&store, "run-3", "accuracy", 0.70, 10)
            .await
            .unwrap();

        let comparison = compare_runs(
            &store,
            "exp-1",
            &["loss".to_string(), "accuracy".to_string()],
        )
        .await
        .unwrap();

        assert_eq!(comparison.runs.len(), 3);
        assert_eq!(comparison.metric_names.len(), 2);

        // Best loss (minimize) should be run-2 (0.2)
        let (best_loss_run, best_loss_val) = comparison.best_by_metric.get("loss").unwrap();
        assert_eq!(best_loss_run, "run-2");
        assert_eq!(*best_loss_val, 0.2);

        // Best accuracy (maximize) should be run-2 (0.92)
        let (best_acc_run, best_acc_val) = comparison.best_by_metric.get("accuracy").unwrap();
        assert_eq!(best_acc_run, "run-2");
        assert_eq!(*best_acc_val, 0.92);
    }

    #[tokio::test]
    async fn test_compare_runs_skips_non_completed() {
        let store = InMemoryExperimentStore::new();
        store
            .create_experiment_full(&make_experiment())
            .await
            .unwrap();

        let mut running_run = make_run("run-1", serde_json::json!({}));
        running_run.status = RunStatus::Running;
        running_run.finished_at = None;
        store.create_run_full(&running_run).await.unwrap();

        store
            .create_run_full(&make_run("run-2", serde_json::json!({})))
            .await
            .unwrap();
        ExperimentStore::log_metric(&store, "run-2", "loss", 0.3, 10)
            .await
            .unwrap();

        let comparison = compare_runs(&store, "exp-1", &["loss".to_string()])
            .await
            .unwrap();

        // Only the completed run should appear
        assert_eq!(comparison.runs.len(), 1);
        assert_eq!(comparison.runs[0].run_id, "run-2");
    }

    #[tokio::test]
    async fn test_compare_runs_empty_experiment() {
        let store = InMemoryExperimentStore::new();
        store
            .create_experiment_full(&make_experiment())
            .await
            .unwrap();

        let comparison = compare_runs(&store, "exp-1", &["loss".to_string()])
            .await
            .unwrap();
        assert!(comparison.runs.is_empty());
        assert!(comparison.best_by_metric.is_empty());
    }

    #[tokio::test]
    async fn test_aggregate_metric() {
        let store = InMemoryExperimentStore::new();
        store
            .create_experiment_full(&make_experiment())
            .await
            .unwrap();

        store
            .create_run_full(&make_run("run-1", serde_json::json!({})))
            .await
            .unwrap();
        store
            .create_run_full(&make_run("run-2", serde_json::json!({})))
            .await
            .unwrap();
        store
            .create_run_full(&make_run("run-3", serde_json::json!({})))
            .await
            .unwrap();

        ExperimentStore::log_metric(&store, "run-1", "loss", 0.2, 10)
            .await
            .unwrap();
        ExperimentStore::log_metric(&store, "run-2", "loss", 0.4, 10)
            .await
            .unwrap();
        ExperimentStore::log_metric(&store, "run-3", "loss", 0.6, 10)
            .await
            .unwrap();

        let agg = aggregate_metric(&store, "exp-1", "loss")
            .await
            .unwrap()
            .unwrap();

        assert_eq!(agg.count, 3);
        assert_eq!(agg.min, 0.2);
        assert_eq!(agg.max, 0.6);
        assert!((agg.mean - 0.4).abs() < 1e-10);
    }

    #[tokio::test]
    async fn test_aggregate_metric_empty() {
        let store = InMemoryExperimentStore::new();
        store
            .create_experiment_full(&make_experiment())
            .await
            .unwrap();

        let agg = aggregate_metric(&store, "exp-1", "loss").await.unwrap();
        assert!(agg.is_none());
    }

    #[test]
    fn test_should_minimize() {
        assert!(should_minimize("loss"));
        assert!(should_minimize("val_loss"));
        assert!(should_minimize("training_error"));
        assert!(should_minimize("mse"));
        assert!(should_minimize("rmse"));
        assert!(should_minimize("mae"));
        assert!(!should_minimize("accuracy"));
        assert!(!should_minimize("f1_score"));
        assert!(!should_minimize("precision"));
    }
}
