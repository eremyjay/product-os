//! In-memory experiment store for testing and lightweight usage.
//!
//! [`InMemoryExperimentStore`] stores all data in memory using `RwLock`-protected
//! `HashMap`s. It is useful for:
//!
//! - Unit tests that need a fast, isolated store
//! - Single-session usage where persistence is not required
//! - Prototyping and development
//!
//! # Thread Safety
//!
//! The store is `Send + Sync` and safe for concurrent access from multiple
//! async tasks. All operations acquire the lock, perform the work, and release
//! it before returning the future.
//!
//! # Memory Limits
//!
//! The store evicts oldest experiments when exceeded to prevent unbounded
//! memory growth. Production deployments should use a persistent backend.

use std::collections::HashMap;
use std::pin::Pin;
use std::sync::RwLock;

use crate::core::storage::{ExperimentStore, MetricEntry as CoreMetricEntry, RunSummary};
use crate::core::types::ModelError;

use super::store::ExperimentStoreExt;
use super::types::{Experiment, MetricEntry, Run, RunStatus};

/// Maximum number of experiments to retain. When exceeded, oldest entries are
/// evicted to prevent unbounded memory growth.
const MAX_EXPERIMENTS: usize = 10_000;

/// In-memory implementation of [`ExperimentStore`] and [`ExperimentStoreExt`].
///
/// All data is stored in `HashMap`s behind `RwLock`s. Data does not survive
/// process restarts.
///
/// # Examples
///
/// ```rust,ignore
/// use product_os_models::experiments::memory_store::InMemoryExperimentStore;
/// use product_os_models::experiments::store::ExperimentStoreExt;
/// use product_os_models::experiments::types::Experiment;
///
/// let store = InMemoryExperimentStore::new();
/// let experiments = store.list_experiments().await.unwrap();
/// assert!(experiments.is_empty());
/// ```
pub struct InMemoryExperimentStore {
    experiments: RwLock<HashMap<String, Experiment>>,
    runs: RwLock<HashMap<String, Run>>,
    /// Metrics indexed by `run_id`.
    metrics: RwLock<HashMap<String, Vec<MetricEntry>>>,
}

impl InMemoryExperimentStore {
    /// Create a new empty in-memory store.
    pub fn new() -> Self {
        Self {
            experiments: RwLock::new(HashMap::new()),
            runs: RwLock::new(HashMap::new()),
            metrics: RwLock::new(HashMap::new()),
        }
    }
}

impl Default for InMemoryExperimentStore {
    fn default() -> Self {
        Self::new()
    }
}

// ---------------------------------------------------------------------------
// Core ExperimentStore trait (from core::storage)
// ---------------------------------------------------------------------------

impl ExperimentStore for InMemoryExperimentStore {
    fn create_experiment(
        &self,
        name: &str,
    ) -> Pin<Box<dyn std::future::Future<Output = Result<String, ModelError>> + Send + '_>> {
        let name = name.to_string();
        Box::pin(async move {
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis() as i64;
            let id = format!("exp-{}", now);
            let experiment = Experiment {
                id: id.clone(),
                name,
                description: None,
                model_kind_id: String::new(),
                created_at: now,
                updated_at: now,
                tags: vec![],
            };
            let mut exps = self
                .experiments
                .write()
                .map_err(|e| ModelError::Other(format!("Lock poisoned: {}", e)))?;
            exps.insert(id.clone(), experiment);
            Ok(id)
        })
    }

    fn create_run(
        &self,
        experiment_id: &str,
        config: &serde_json::Value,
    ) -> Pin<Box<dyn std::future::Future<Output = Result<String, ModelError>> + Send + '_>> {
        let experiment_id = experiment_id.to_string();
        let config = config.clone();
        Box::pin(async move {
            // Verify experiment exists
            {
                let exps = self
                    .experiments
                    .read()
                    .map_err(|e| ModelError::Other(format!("Lock poisoned: {}", e)))?;
                if !exps.contains_key(&experiment_id) {
                    return Err(ModelError::InvalidInput(format!(
                        "Experiment '{}' not found",
                        experiment_id
                    )));
                }
            }

            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis() as i64;
            let id = format!("run-{}", now);
            let run = Run {
                id: id.clone(),
                experiment_id,
                status: RunStatus::Pending,
                hyperparameters: config,
                dataset_id: String::new(),
                preprocessing_pipeline_id: None,
                metrics: vec![],
                artifact_path: None,
                started_at: now,
                finished_at: None,
                error_message: None,
            };
            let mut runs = self
                .runs
                .write()
                .map_err(|e| ModelError::Other(format!("Lock poisoned: {}", e)))?;
            runs.insert(id.clone(), run);
            Ok(id)
        })
    }

    fn log_metric(
        &self,
        run_id: &str,
        name: &str,
        value: f64,
        step: usize,
    ) -> Pin<Box<dyn std::future::Future<Output = Result<(), ModelError>> + Send + '_>> {
        let run_id = run_id.to_string();
        let name = name.to_string();
        Box::pin(async move {
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis() as i64;
            let entry = MetricEntry {
                name,
                value,
                step,
                timestamp: now,
            };

            // Store in the metrics map
            let mut metrics = self
                .metrics
                .write()
                .map_err(|e| ModelError::Other(format!("Lock poisoned: {}", e)))?;
            metrics
                .entry(run_id.clone())
                .or_default()
                .push(entry.clone());

            // Also store in the run's inline metrics
            let mut runs = self
                .runs
                .write()
                .map_err(|e| ModelError::Other(format!("Lock poisoned: {}", e)))?;
            if let Some(run) = runs.get_mut(&run_id) {
                run.metrics.push(entry);
            }

            Ok(())
        })
    }

    fn get_run_metrics(
        &self,
        run_id: &str,
    ) -> Pin<
        Box<dyn std::future::Future<Output = Result<Vec<CoreMetricEntry>, ModelError>> + Send + '_>,
    > {
        let run_id = run_id.to_string();
        Box::pin(async move {
            let metrics = self
                .metrics
                .read()
                .map_err(|e| ModelError::Other(format!("Lock poisoned: {}", e)))?;
            let entries = metrics.get(&run_id).cloned().unwrap_or_default();
            // Convert to core MetricEntry type
            Ok(entries
                .into_iter()
                .map(|e| CoreMetricEntry {
                    name: e.name,
                    value: e.value,
                    step: e.step,
                    timestamp: e.timestamp,
                })
                .collect())
        })
    }

    fn list_runs(
        &self,
        experiment_id: &str,
    ) -> Pin<Box<dyn std::future::Future<Output = Result<Vec<RunSummary>, ModelError>> + Send + '_>>
    {
        let experiment_id = experiment_id.to_string();
        Box::pin(async move {
            let runs = self
                .runs
                .read()
                .map_err(|e| ModelError::Other(format!("Lock poisoned: {}", e)))?;
            let summaries = runs
                .values()
                .filter(|r| r.experiment_id == experiment_id)
                .map(|r| RunSummary {
                    id: r.id.clone(),
                    experiment_id: r.experiment_id.clone(),
                    config: r.hyperparameters.clone(),
                    status: r.status.to_string(),
                    created_at: r.started_at,
                })
                .collect();
            Ok(summaries)
        })
    }
}

// ---------------------------------------------------------------------------
// Extended ExperimentStoreExt trait
// ---------------------------------------------------------------------------

impl ExperimentStoreExt for InMemoryExperimentStore {
    fn create_experiment_full(
        &self,
        experiment: &Experiment,
    ) -> Pin<Box<dyn std::future::Future<Output = Result<String, ModelError>> + Send + '_>> {
        let experiment = experiment.clone();
        Box::pin(async move {
            loop {
                let to_evict = {
                    let exps = self
                        .experiments
                        .read()
                        .map_err(|e| ModelError::Other(format!("Lock poisoned: {}", e)))?;
                    if exps.len() < MAX_EXPERIMENTS {
                        break;
                    }
                    exps.iter()
                        .min_by_key(|(_, e)| e.created_at)
                        .map(|(id, _)| id.clone())
                };
                if let Some(id) = to_evict {
                    self.delete_experiment(&id).await?;
                } else {
                    break;
                }
            }
            let mut exps = self
                .experiments
                .write()
                .map_err(|e| ModelError::Other(format!("Lock poisoned: {}", e)))?;
            let id = experiment.id.clone();
            exps.insert(id.clone(), experiment);
            Ok(id)
        })
    }

    fn get_experiment(
        &self,
        experiment_id: &str,
    ) -> Pin<
        Box<dyn std::future::Future<Output = Result<Option<Experiment>, ModelError>> + Send + '_>,
    > {
        let experiment_id = experiment_id.to_string();
        Box::pin(async move {
            let exps = self
                .experiments
                .read()
                .map_err(|e| ModelError::Other(format!("Lock poisoned: {}", e)))?;
            Ok(exps.get(&experiment_id).cloned())
        })
    }

    fn list_experiments(
        &self,
    ) -> Pin<Box<dyn std::future::Future<Output = Result<Vec<Experiment>, ModelError>> + Send + '_>>
    {
        Box::pin(async move {
            let exps = self
                .experiments
                .read()
                .map_err(|e| ModelError::Other(format!("Lock poisoned: {}", e)))?;
            let mut experiments: Vec<Experiment> = exps.values().cloned().collect();
            experiments.sort_by(|a, b| b.created_at.cmp(&a.created_at));
            Ok(experiments)
        })
    }

    fn delete_experiment(
        &self,
        experiment_id: &str,
    ) -> Pin<Box<dyn std::future::Future<Output = Result<(), ModelError>> + Send + '_>> {
        let experiment_id = experiment_id.to_string();
        Box::pin(async move {
            // Remove the experiment
            {
                let mut exps = self
                    .experiments
                    .write()
                    .map_err(|e| ModelError::Other(format!("Lock poisoned: {}", e)))?;
                exps.remove(&experiment_id);
            }

            // Collect run IDs to remove
            let run_ids: Vec<String> = {
                let runs = self
                    .runs
                    .read()
                    .map_err(|e| ModelError::Other(format!("Lock poisoned: {}", e)))?;
                runs.values()
                    .filter(|r| r.experiment_id == experiment_id)
                    .map(|r| r.id.clone())
                    .collect()
            };

            // Remove runs and their metrics
            {
                let mut runs = self
                    .runs
                    .write()
                    .map_err(|e| ModelError::Other(format!("Lock poisoned: {}", e)))?;
                let mut metrics = self
                    .metrics
                    .write()
                    .map_err(|e| ModelError::Other(format!("Lock poisoned: {}", e)))?;
                for run_id in &run_ids {
                    runs.remove(run_id);
                    metrics.remove(run_id);
                }
            }

            Ok(())
        })
    }

    fn create_run_full(
        &self,
        run: &Run,
    ) -> Pin<Box<dyn std::future::Future<Output = Result<String, ModelError>> + Send + '_>> {
        let run = run.clone();
        Box::pin(async move {
            let id = run.id.clone();

            // Store any existing metrics
            if !run.metrics.is_empty() {
                let mut metrics = self
                    .metrics
                    .write()
                    .map_err(|e| ModelError::Other(format!("Lock poisoned: {}", e)))?;
                metrics.insert(id.clone(), run.metrics.clone());
            }

            let mut runs = self
                .runs
                .write()
                .map_err(|e| ModelError::Other(format!("Lock poisoned: {}", e)))?;
            runs.insert(id.clone(), run);
            Ok(id)
        })
    }

    fn get_run(
        &self,
        run_id: &str,
    ) -> Pin<Box<dyn std::future::Future<Output = Result<Option<Run>, ModelError>> + Send + '_>>
    {
        let run_id = run_id.to_string();
        Box::pin(async move {
            let runs = self
                .runs
                .read()
                .map_err(|e| ModelError::Other(format!("Lock poisoned: {}", e)))?;
            Ok(runs.get(&run_id).cloned())
        })
    }

    fn update_run_status(
        &self,
        run_id: &str,
        status: RunStatus,
        finished_at: Option<i64>,
        error_message: Option<String>,
    ) -> Pin<Box<dyn std::future::Future<Output = Result<(), ModelError>> + Send + '_>> {
        let run_id = run_id.to_string();
        Box::pin(async move {
            let mut runs = self
                .runs
                .write()
                .map_err(|e| ModelError::Other(format!("Lock poisoned: {}", e)))?;
            if let Some(run) = runs.get_mut(&run_id) {
                run.status = status;
                if let Some(ts) = finished_at {
                    run.finished_at = Some(ts);
                }
                if let Some(msg) = error_message {
                    run.error_message = Some(msg);
                }
                Ok(())
            } else {
                Err(ModelError::InvalidInput(format!(
                    "Run '{}' not found",
                    run_id
                )))
            }
        })
    }

    fn get_run_metrics_by_name(
        &self,
        run_id: &str,
        metric_name: &str,
    ) -> Pin<Box<dyn std::future::Future<Output = Result<Vec<MetricEntry>, ModelError>> + Send + '_>>
    {
        let run_id = run_id.to_string();
        let metric_name = metric_name.to_string();
        Box::pin(async move {
            let metrics = self
                .metrics
                .read()
                .map_err(|e| ModelError::Other(format!("Lock poisoned: {}", e)))?;
            let entries = metrics
                .get(&run_id)
                .map(|entries| {
                    entries
                        .iter()
                        .filter(|e| e.name == metric_name)
                        .cloned()
                        .collect()
                })
                .unwrap_or_default();
            Ok(entries)
        })
    }

    fn best_run(
        &self,
        experiment_id: &str,
        metric_name: &str,
        minimize: bool,
    ) -> Pin<Box<dyn std::future::Future<Output = Result<Option<Run>, ModelError>> + Send + '_>>
    {
        let experiment_id = experiment_id.to_string();
        let metric_name = metric_name.to_string();
        Box::pin(async move {
            let runs = self
                .runs
                .read()
                .map_err(|e| ModelError::Other(format!("Lock poisoned: {}", e)))?;
            let metrics = self
                .metrics
                .read()
                .map_err(|e| ModelError::Other(format!("Lock poisoned: {}", e)))?;

            let completed_runs: Vec<&Run> = runs
                .values()
                .filter(|r| r.experiment_id == experiment_id && r.status == RunStatus::Completed)
                .collect();

            let mut best: Option<(&Run, f64)> = None;
            for run in completed_runs {
                if let Some(run_metrics) = metrics.get(&run.id) {
                    // Get the final (last step) value for this metric
                    let final_value = run_metrics
                        .iter()
                        .filter(|m| m.name == metric_name)
                        .max_by_key(|m| m.step)
                        .map(|m| m.value);

                    if let Some(value) = final_value {
                        let is_better = match best {
                            None => true,
                            Some((_, best_val)) => {
                                if minimize {
                                    value < best_val
                                } else {
                                    value > best_val
                                }
                            }
                        };
                        if is_better {
                            best = Some((run, value));
                        }
                    }
                }
            }

            Ok(best.map(|(run, _)| run.clone()))
        })
    }

    fn metric_series(
        &self,
        run_id: &str,
        metric_name: &str,
    ) -> Pin<Box<dyn std::future::Future<Output = Result<Vec<(usize, f64)>, ModelError>> + Send + '_>>
    {
        let run_id = run_id.to_string();
        let metric_name = metric_name.to_string();
        Box::pin(async move {
            let metrics = self
                .metrics
                .read()
                .map_err(|e| ModelError::Other(format!("Lock poisoned: {}", e)))?;
            let mut series: Vec<(usize, f64)> = metrics
                .get(&run_id)
                .map(|entries| {
                    entries
                        .iter()
                        .filter(|e| e.name == metric_name)
                        .map(|e| (e.step, e.value))
                        .collect()
                })
                .unwrap_or_default();
            series.sort_by_key(|(step, _)| *step);
            Ok(series)
        })
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    fn make_experiment(id: &str, name: &str) -> Experiment {
        Experiment {
            id: id.to_string(),
            name: name.to_string(),
            description: None,
            model_kind_id: "test-model".to_string(),
            created_at: 1700000000,
            updated_at: 1700000000,
            tags: vec![],
        }
    }

    fn make_run(id: &str, experiment_id: &str, status: RunStatus) -> Run {
        Run {
            id: id.to_string(),
            experiment_id: experiment_id.to_string(),
            status,
            hyperparameters: serde_json::json!({"lr": 0.01}),
            dataset_id: "test-dataset".to_string(),
            preprocessing_pipeline_id: None,
            metrics: vec![],
            artifact_path: None,
            started_at: 1700000000,
            finished_at: if status == RunStatus::Completed {
                Some(1700000060)
            } else {
                None
            },
            error_message: None,
        }
    }

    #[tokio::test]
    async fn test_create_and_get_experiment() {
        let store = InMemoryExperimentStore::new();
        let exp = make_experiment("exp-1", "Test Experiment");
        let id = store.create_experiment_full(&exp).await.unwrap();
        assert_eq!(id, "exp-1");

        let fetched = store.get_experiment("exp-1").await.unwrap();
        assert!(fetched.is_some());
        assert_eq!(fetched.unwrap().name, "Test Experiment");
    }

    #[tokio::test]
    async fn test_list_experiments() {
        let store = InMemoryExperimentStore::new();
        store
            .create_experiment_full(&make_experiment("exp-1", "First"))
            .await
            .unwrap();
        store
            .create_experiment_full(&make_experiment("exp-2", "Second"))
            .await
            .unwrap();

        let experiments = store.list_experiments().await.unwrap();
        assert_eq!(experiments.len(), 2);
    }

    #[tokio::test]
    async fn test_delete_experiment_cascades() {
        let store = InMemoryExperimentStore::new();
        store
            .create_experiment_full(&make_experiment("exp-1", "Test"))
            .await
            .unwrap();
        store
            .create_run_full(&make_run("run-1", "exp-1", RunStatus::Completed))
            .await
            .unwrap();
        ExperimentStore::log_metric(&store, "run-1", "loss", 0.5, 1)
            .await
            .unwrap();

        store.delete_experiment("exp-1").await.unwrap();

        assert!(store.get_experiment("exp-1").await.unwrap().is_none());
        assert!(store.get_run("run-1").await.unwrap().is_none());

        let metrics = ExperimentStore::get_run_metrics(&store, "run-1")
            .await
            .unwrap();
        assert!(metrics.is_empty());
    }

    #[tokio::test]
    async fn test_create_and_get_run() {
        let store = InMemoryExperimentStore::new();
        store
            .create_experiment_full(&make_experiment("exp-1", "Test"))
            .await
            .unwrap();
        let run = make_run("run-1", "exp-1", RunStatus::Running);
        store.create_run_full(&run).await.unwrap();

        let fetched = store.get_run("run-1").await.unwrap();
        assert!(fetched.is_some());
        assert_eq!(fetched.unwrap().status, RunStatus::Running);
    }

    #[tokio::test]
    async fn test_update_run_status() {
        let store = InMemoryExperimentStore::new();
        store
            .create_experiment_full(&make_experiment("exp-1", "Test"))
            .await
            .unwrap();
        store
            .create_run_full(&make_run("run-1", "exp-1", RunStatus::Running))
            .await
            .unwrap();

        store
            .update_run_status("run-1", RunStatus::Completed, Some(1700000060), None)
            .await
            .unwrap();

        let run = store.get_run("run-1").await.unwrap().unwrap();
        assert_eq!(run.status, RunStatus::Completed);
        assert_eq!(run.finished_at, Some(1700000060));
    }

    #[tokio::test]
    async fn test_log_and_get_metrics() {
        let store = InMemoryExperimentStore::new();
        store
            .create_experiment_full(&make_experiment("exp-1", "Test"))
            .await
            .unwrap();
        store
            .create_run_full(&make_run("run-1", "exp-1", RunStatus::Running))
            .await
            .unwrap();

        ExperimentStore::log_metric(&store, "run-1", "loss", 1.0, 0)
            .await
            .unwrap();
        ExperimentStore::log_metric(&store, "run-1", "loss", 0.5, 1)
            .await
            .unwrap();
        ExperimentStore::log_metric(&store, "run-1", "accuracy", 0.8, 1)
            .await
            .unwrap();

        let all_metrics = ExperimentStore::get_run_metrics(&store, "run-1")
            .await
            .unwrap();
        assert_eq!(all_metrics.len(), 3);

        let loss_metrics = store
            .get_run_metrics_by_name("run-1", "loss")
            .await
            .unwrap();
        assert_eq!(loss_metrics.len(), 2);
    }

    #[tokio::test]
    async fn test_metric_series() {
        let store = InMemoryExperimentStore::new();
        store
            .create_experiment_full(&make_experiment("exp-1", "Test"))
            .await
            .unwrap();
        store
            .create_run_full(&make_run("run-1", "exp-1", RunStatus::Running))
            .await
            .unwrap();

        ExperimentStore::log_metric(&store, "run-1", "loss", 1.0, 0)
            .await
            .unwrap();
        ExperimentStore::log_metric(&store, "run-1", "loss", 0.5, 1)
            .await
            .unwrap();
        ExperimentStore::log_metric(&store, "run-1", "loss", 0.2, 2)
            .await
            .unwrap();

        let series = store.metric_series("run-1", "loss").await.unwrap();
        assert_eq!(series.len(), 3);
        assert_eq!(series[0], (0, 1.0));
        assert_eq!(series[1], (1, 0.5));
        assert_eq!(series[2], (2, 0.2));
    }

    #[tokio::test]
    async fn test_best_run() {
        let store = InMemoryExperimentStore::new();
        store
            .create_experiment_full(&make_experiment("exp-1", "Test"))
            .await
            .unwrap();

        // Create three completed runs
        store
            .create_run_full(&make_run("run-1", "exp-1", RunStatus::Completed))
            .await
            .unwrap();
        store
            .create_run_full(&make_run("run-2", "exp-1", RunStatus::Completed))
            .await
            .unwrap();
        store
            .create_run_full(&make_run("run-3", "exp-1", RunStatus::Completed))
            .await
            .unwrap();

        // Log final loss metrics
        ExperimentStore::log_metric(&store, "run-1", "loss", 0.5, 10)
            .await
            .unwrap();
        ExperimentStore::log_metric(&store, "run-2", "loss", 0.2, 10)
            .await
            .unwrap();
        ExperimentStore::log_metric(&store, "run-3", "loss", 0.8, 10)
            .await
            .unwrap();

        // Best by minimising loss
        let best = store.best_run("exp-1", "loss", true).await.unwrap();
        assert!(best.is_some());
        assert_eq!(best.unwrap().id, "run-2");

        // Best by maximising loss
        let best = store.best_run("exp-1", "loss", false).await.unwrap();
        assert!(best.is_some());
        assert_eq!(best.unwrap().id, "run-3");
    }

    #[tokio::test]
    async fn test_list_runs() {
        let store = InMemoryExperimentStore::new();
        store
            .create_experiment_full(&make_experiment("exp-1", "Test"))
            .await
            .unwrap();
        store
            .create_run_full(&make_run("run-1", "exp-1", RunStatus::Completed))
            .await
            .unwrap();
        store
            .create_run_full(&make_run("run-2", "exp-1", RunStatus::Running))
            .await
            .unwrap();

        let summaries = ExperimentStore::list_runs(&store, "exp-1").await.unwrap();
        assert_eq!(summaries.len(), 2);
    }

    #[tokio::test]
    async fn test_core_create_experiment() {
        let store = InMemoryExperimentStore::new();
        let id = ExperimentStore::create_experiment(&store, "Test Experiment")
            .await
            .unwrap();
        assert!(id.starts_with("exp-"));
    }

    #[tokio::test]
    async fn test_core_create_run_requires_experiment() {
        let store = InMemoryExperimentStore::new();
        let result =
            ExperimentStore::create_run(&store, "nonexistent", &serde_json::json!({})).await;
        assert!(result.is_err());
    }
}
