//! `product-os-store` backed experiment store implementation.
//!
//! This module provides [`StoreExperimentBackend`], a persistent experiment
//! store backed by `product-os-store` relational tables. It is gated behind
//! the `store` feature flag.
//!
//! # Database Schema
//!
//! The implementation uses three tables:
//!
//! | Table | Columns |
//! |-------|---------|
//! | `experiments` | `id`, `name`, `description`, `model_kind_id`, `created_at`, `updated_at`, `tags` |
//! | `runs` | `id`, `experiment_id`, `status`, `hyperparameters`, `dataset_id`, `pipeline_id`, `artifact_path`, `started_at`, `finished_at`, `error_message` |
//! | `metrics` | `id`, `run_id`, `name`, `value`, `step`, `timestamp` |
//!
//! # Feature Flag
//!
//! This module is only compiled when the `store` feature is enabled.
//! When `store` is not enabled, the module provides a placeholder struct.

#[cfg(feature = "store")]
mod implementation {
    use std::pin::Pin;

    use crate::core::storage::{ExperimentStore, MetricEntry, RunSummary};
    use crate::core::types::ModelError;
    use crate::experiments::store::ExperimentStoreExt;
    use crate::experiments::types::MetricEntry as ExperimentMetricEntry;
    use crate::experiments::types::{Experiment, Run, RunStatus};

    use product_os_store::{
        Expression, Fetch, Fields, Instruction, ProductOSRelationalStore, Query, RelationalStore,
        Table, Value,
    };

    /// Persistent experiment store backed by `product-os-store` relational tables.
    pub struct StoreExperimentBackend {
        store: ProductOSRelationalStore,
    }

    impl StoreExperimentBackend {
        /// Create a new store-backed experiment backend.
        ///
        /// Connects to the configured relational database and ensures the
        /// required tables (`experiments`, `runs`, `metrics`) exist.
        pub async fn new(config: &RelationalStore) -> Result<Self, ModelError> {
            let mut store = ProductOSRelationalStore::try_new(config)
                .map_err(|e| ModelError::Other(format!("Failed to create store: {e}")))?;
            store
                .connect()
                .await
                .map_err(|e| ModelError::Other(format!("Failed to connect: {e}")))?;

            let backend = Self { store };
            backend.ensure_tables().await?;
            Ok(backend)
        }

        async fn ensure_tables(&self) -> Result<(), ModelError> {
            let ddl = [
                "CREATE TABLE IF NOT EXISTS experiments (
                    id TEXT PRIMARY KEY,
                    name TEXT NOT NULL,
                    description TEXT,
                    model_kind_id TEXT NOT NULL,
                    created_at INTEGER NOT NULL,
                    updated_at INTEGER NOT NULL,
                    tags TEXT NOT NULL DEFAULT '[]'
                )",
                "CREATE TABLE IF NOT EXISTS runs (
                    id TEXT PRIMARY KEY,
                    experiment_id TEXT NOT NULL,
                    status TEXT NOT NULL DEFAULT 'pending',
                    hyperparameters TEXT NOT NULL DEFAULT '{}',
                    dataset_id TEXT NOT NULL DEFAULT '',
                    pipeline_id TEXT,
                    artifact_path TEXT,
                    started_at INTEGER NOT NULL,
                    finished_at INTEGER,
                    error_message TEXT,
                    FOREIGN KEY (experiment_id) REFERENCES experiments(id)
                )",
                "CREATE TABLE IF NOT EXISTS metrics (
                    id INTEGER PRIMARY KEY AUTOINCREMENT,
                    run_id TEXT NOT NULL,
                    name TEXT NOT NULL,
                    value REAL NOT NULL,
                    step INTEGER NOT NULL,
                    timestamp INTEGER NOT NULL,
                    FOREIGN KEY (run_id) REFERENCES runs(id)
                )",
            ];
            for sql in &ddl {
                self.store
                    .execute_raw(sql)
                    .await
                    .map_err(|e| ModelError::Other(format!("DDL failed: {e}")))?;
            }
            Ok(())
        }

        fn map_store_err(e: product_os_store::ProductOSStoreError) -> ModelError {
            ModelError::Other(format!("Store error: {e}"))
        }

        fn parse_run_status(s: &str) -> RunStatus {
            match s {
                "running" => RunStatus::Running,
                "completed" => RunStatus::Completed,
                "failed" => RunStatus::Failed,
                "cancelled" => RunStatus::Cancelled,
                _ => RunStatus::Pending,
            }
        }

        fn row_to_experiment(
            row: &product_os_store::sqlx_extension::RelationalRow,
        ) -> Result<Experiment, ModelError> {
            let id: String = row
                .try_get(0)
                .map_err(|e| ModelError::Other(format!("{e}")))?;
            let name: String = row
                .try_get(1)
                .map_err(|e| ModelError::Other(format!("{e}")))?;
            let description: String = row.try_get(2).unwrap_or_default();
            let model_kind_id: String = row
                .try_get(3)
                .map_err(|e| ModelError::Other(format!("{e}")))?;
            let created_at: i64 = row
                .try_get(4)
                .map_err(|e| ModelError::Other(format!("{e}")))?;
            let updated_at: i64 = row
                .try_get(5)
                .map_err(|e| ModelError::Other(format!("{e}")))?;
            let tags_json: String = row.try_get(6).unwrap_or_else(|_| "[]".to_string());
            let tags: Vec<String> = serde_json::from_str(&tags_json).unwrap_or_default();
            let desc = if description.is_empty() {
                None
            } else {
                Some(description)
            };
            Ok(Experiment {
                id,
                name,
                description: desc,
                model_kind_id,
                created_at,
                updated_at,
                tags,
            })
        }

        fn row_to_run(
            row: &product_os_store::sqlx_extension::RelationalRow,
        ) -> Result<Run, ModelError> {
            let id: String = row
                .try_get(0)
                .map_err(|e| ModelError::Other(format!("{e}")))?;
            let experiment_id: String = row
                .try_get(1)
                .map_err(|e| ModelError::Other(format!("{e}")))?;
            let status_str: String = row.try_get(2).unwrap_or_else(|_| "pending".to_string());
            let hp_json: String = row.try_get(3).unwrap_or_else(|_| "{}".to_string());
            let dataset_id: String = row.try_get(4).unwrap_or_default();
            let pipeline_id: String = row.try_get(5).unwrap_or_default();
            let artifact_path: String = row.try_get(6).unwrap_or_default();
            let started_at: i64 = row
                .try_get(7)
                .map_err(|e| ModelError::Other(format!("{e}")))?;
            let finished_at: i64 = row.try_get(8).unwrap_or(0);
            let error_message: String = row.try_get(9).unwrap_or_default();

            Ok(Run {
                id,
                experiment_id,
                status: Self::parse_run_status(&status_str),
                hyperparameters: serde_json::from_str(&hp_json).unwrap_or(serde_json::json!({})),
                dataset_id,
                preprocessing_pipeline_id: if pipeline_id.is_empty() {
                    None
                } else {
                    Some(pipeline_id)
                },
                metrics: vec![],
                artifact_path: if artifact_path.is_empty() {
                    None
                } else {
                    Some(artifact_path)
                },
                started_at,
                finished_at: if finished_at == 0 {
                    None
                } else {
                    Some(finished_at)
                },
                error_message: if error_message.is_empty() {
                    None
                } else {
                    Some(error_message)
                },
            })
        }

        fn row_to_metric(
            row: &product_os_store::sqlx_extension::RelationalRow,
        ) -> Result<MetricEntry, ModelError> {
            let name: String = row
                .try_get(2)
                .map_err(|e| ModelError::Other(format!("{e}")))?;
            let value: f64 = row
                .try_get(3)
                .map_err(|e| ModelError::Other(format!("{e}")))?;
            let step_i64: i64 = row
                .try_get(4)
                .map_err(|e| ModelError::Other(format!("{e}")))?;
            let timestamp: i64 = row
                .try_get(5)
                .map_err(|e| ModelError::Other(format!("{e}")))?;
            Ok(MetricEntry {
                name,
                value,
                step: step_i64 as usize,
                timestamp,
            })
        }

        fn escape_sql(s: &str) -> String {
            s.replace('\'', "''")
        }
    }

    impl ExperimentStore for StoreExperimentBackend {
        fn create_experiment(
            &self,
            name: &str,
        ) -> Pin<Box<dyn std::future::Future<Output = Result<String, ModelError>> + Send + '_>>
        {
            let name = name.to_string();
            Box::pin(async move {
                let id = format!("exp-{}", uuid_v4_simple());
                let now = now_millis();
                let insert = Instruction::Insert(
                    "experiments".to_string(),
                    Fields::SpecificString(vec![
                        "id".into(),
                        "name".into(),
                        "description".into(),
                        "model_kind_id".into(),
                        "created_at".into(),
                        "updated_at".into(),
                        "tags".into(),
                    ]),
                    vec![
                        Value::String(id.clone()),
                        Value::String(name),
                        Value::String(String::new()),
                        Value::String(String::new()),
                        Value::Number(now as f64),
                        Value::Number(now as f64),
                        Value::String("[]".to_string()),
                    ],
                    None,
                );
                self.store
                    .insert(&insert)
                    .await
                    .map_err(Self::map_store_err)?;
                Ok(id)
            })
        }

        fn create_run(
            &self,
            experiment_id: &str,
            config: &serde_json::Value,
        ) -> Pin<Box<dyn std::future::Future<Output = Result<String, ModelError>> + Send + '_>>
        {
            let experiment_id = experiment_id.to_string();
            let config = config.clone();
            Box::pin(async move {
                let id = format!("run-{}", uuid_v4_simple());
                let now = now_millis();
                let insert = Instruction::Insert(
                    "runs".to_string(),
                    Fields::SpecificString(vec![
                        "id".into(),
                        "experiment_id".into(),
                        "status".into(),
                        "hyperparameters".into(),
                        "started_at".into(),
                    ]),
                    vec![
                        Value::String(id.clone()),
                        Value::String(experiment_id),
                        Value::String("pending".into()),
                        Value::String(config.to_string()),
                        Value::Number(now as f64),
                    ],
                    None,
                );
                self.store
                    .insert(&insert)
                    .await
                    .map_err(Self::map_store_err)?;
                Ok(id)
            })
        }

        fn log_metric(
            &self,
            run_id: &str,
            name: &str,
            value: f64,
            step: usize,
        ) -> Pin<Box<dyn std::future::Future<Output = Result<(), ModelError>> + Send + '_>>
        {
            let run_id = run_id.to_string();
            let name = name.to_string();
            Box::pin(async move {
                let now = now_millis();
                let insert = Instruction::Insert(
                    "metrics".to_string(),
                    Fields::SpecificString(vec![
                        "run_id".into(),
                        "name".into(),
                        "value".into(),
                        "step".into(),
                        "timestamp".into(),
                    ]),
                    vec![
                        Value::String(run_id),
                        Value::String(name),
                        Value::Number(value),
                        Value::Number(step as f64),
                        Value::Number(now as f64),
                    ],
                    None,
                );
                self.store
                    .insert(&insert)
                    .await
                    .map_err(Self::map_store_err)?;
                Ok(())
            })
        }

        fn get_run_metrics(
            &self,
            run_id: &str,
        ) -> Pin<
            Box<dyn std::future::Future<Output = Result<Vec<MetricEntry>, ModelError>> + Send + '_>,
        > {
            let run_id = run_id.to_string();
            Box::pin(async move {
                let sql = format!(
                    "SELECT id, run_id, name, value, step, timestamp FROM metrics WHERE run_id = '{}' ORDER BY step ASC",
                    Self::escape_sql(&run_id)
                );
                let rows = self
                    .store
                    .get_all_raw(&sql)
                    .await
                    .map_err(Self::map_store_err)?;
                rows.iter().map(Self::row_to_metric).collect()
            })
        }

        fn list_runs(
            &self,
            experiment_id: &str,
        ) -> Pin<
            Box<dyn std::future::Future<Output = Result<Vec<RunSummary>, ModelError>> + Send + '_>,
        > {
            let experiment_id = experiment_id.to_string();
            Box::pin(async move {
                let sql = format!(
                    "SELECT id, experiment_id, status, hyperparameters, dataset_id, pipeline_id, artifact_path, started_at, finished_at, error_message FROM runs WHERE experiment_id = '{}' ORDER BY started_at DESC",
                    Self::escape_sql(&experiment_id)
                );
                let rows = self
                    .store
                    .get_all_raw(&sql)
                    .await
                    .map_err(Self::map_store_err)?;
                let mut summaries = Vec::new();
                for row in &rows {
                    let run = Self::row_to_run(row)?;
                    summaries.push(RunSummary {
                        id: run.id,
                        experiment_id: run.experiment_id,
                        config: run.hyperparameters,
                        status: run.status.to_string(),
                        created_at: run.started_at,
                    });
                }
                Ok(summaries)
            })
        }
    }

    impl ExperimentStoreExt for StoreExperimentBackend {
        fn create_experiment_full(
            &self,
            experiment: &Experiment,
        ) -> Pin<Box<dyn std::future::Future<Output = Result<String, ModelError>> + Send + '_>>
        {
            let exp = experiment.clone();
            Box::pin(async move {
                let tags_json = serde_json::to_string(&exp.tags).unwrap_or_else(|_| "[]".into());
                let insert = Instruction::Insert(
                    "experiments".to_string(),
                    Fields::SpecificString(vec![
                        "id".into(),
                        "name".into(),
                        "description".into(),
                        "model_kind_id".into(),
                        "created_at".into(),
                        "updated_at".into(),
                        "tags".into(),
                    ]),
                    vec![
                        Value::String(exp.id.clone()),
                        Value::String(exp.name),
                        Value::String(exp.description.unwrap_or_default()),
                        Value::String(exp.model_kind_id),
                        Value::Number(exp.created_at as f64),
                        Value::Number(exp.updated_at as f64),
                        Value::String(tags_json),
                    ],
                    None,
                );
                self.store
                    .insert(&insert)
                    .await
                    .map_err(Self::map_store_err)?;
                Ok(exp.id)
            })
        }

        fn get_experiment(
            &self,
            experiment_id: &str,
        ) -> Pin<
            Box<
                dyn std::future::Future<Output = Result<Option<Experiment>, ModelError>>
                    + Send
                    + '_,
            >,
        > {
            let id = experiment_id.to_string();
            Box::pin(async move {
                let sql = format!(
                    "SELECT id, name, description, model_kind_id, created_at, updated_at, tags FROM experiments WHERE id = '{}'",
                    Self::escape_sql(&id)
                );
                let row = self
                    .store
                    .get_one_raw(&sql)
                    .await
                    .map_err(Self::map_store_err)?;
                match row {
                    Some(r) => Ok(Some(Self::row_to_experiment(&r)?)),
                    None => Ok(None),
                }
            })
        }

        fn list_experiments(
            &self,
        ) -> Pin<
            Box<dyn std::future::Future<Output = Result<Vec<Experiment>, ModelError>> + Send + '_>,
        > {
            Box::pin(async move {
                let sql = "SELECT id, name, description, model_kind_id, created_at, updated_at, tags FROM experiments ORDER BY created_at DESC";
                let rows = self
                    .store
                    .get_all_raw(sql)
                    .await
                    .map_err(Self::map_store_err)?;
                rows.iter().map(Self::row_to_experiment).collect()
            })
        }

        fn delete_experiment(
            &self,
            experiment_id: &str,
        ) -> Pin<Box<dyn std::future::Future<Output = Result<(), ModelError>> + Send + '_>>
        {
            let id = experiment_id.to_string();
            Box::pin(async move {
                let escaped = Self::escape_sql(&id);
                // Delete metrics for all runs of this experiment
                let sql = format!(
                    "DELETE FROM metrics WHERE run_id IN (SELECT id FROM runs WHERE experiment_id = '{escaped}')"
                );
                self.store
                    .execute_raw(&sql)
                    .await
                    .map_err(Self::map_store_err)?;

                let del_runs = Instruction::Delete(
                    "runs".to_string(),
                    None,
                    Expression::EqualTo("experiment_id".into(), id.clone()),
                    None,
                );
                self.store
                    .delete(&del_runs)
                    .await
                    .map_err(Self::map_store_err)?;

                let del_exp = Instruction::Delete(
                    "experiments".to_string(),
                    None,
                    Expression::EqualTo("id".into(), id),
                    None,
                );
                self.store
                    .delete(&del_exp)
                    .await
                    .map_err(Self::map_store_err)?;
                Ok(())
            })
        }

        fn create_run_full(
            &self,
            run: &Run,
        ) -> Pin<Box<dyn std::future::Future<Output = Result<String, ModelError>> + Send + '_>>
        {
            let run = run.clone();
            Box::pin(async move {
                let insert = Instruction::Insert(
                    "runs".to_string(),
                    Fields::SpecificString(vec![
                        "id".into(),
                        "experiment_id".into(),
                        "status".into(),
                        "hyperparameters".into(),
                        "dataset_id".into(),
                        "pipeline_id".into(),
                        "artifact_path".into(),
                        "started_at".into(),
                        "finished_at".into(),
                        "error_message".into(),
                    ]),
                    vec![
                        Value::String(run.id.clone()),
                        Value::String(run.experiment_id),
                        Value::String(run.status.to_string()),
                        Value::String(run.hyperparameters.to_string()),
                        Value::String(run.dataset_id),
                        Value::String(run.preprocessing_pipeline_id.unwrap_or_default()),
                        Value::String(run.artifact_path.unwrap_or_default()),
                        Value::Number(run.started_at as f64),
                        Value::Number(run.finished_at.unwrap_or(0) as f64),
                        Value::String(run.error_message.unwrap_or_default()),
                    ],
                    None,
                );
                self.store
                    .insert(&insert)
                    .await
                    .map_err(Self::map_store_err)?;
                Ok(run.id)
            })
        }

        fn get_run(
            &self,
            run_id: &str,
        ) -> Pin<Box<dyn std::future::Future<Output = Result<Option<Run>, ModelError>> + Send + '_>>
        {
            let id = run_id.to_string();
            Box::pin(async move {
                let sql = format!(
                    "SELECT id, experiment_id, status, hyperparameters, dataset_id, pipeline_id, artifact_path, started_at, finished_at, error_message FROM runs WHERE id = '{}'",
                    Self::escape_sql(&id)
                );
                let row = self
                    .store
                    .get_one_raw(&sql)
                    .await
                    .map_err(Self::map_store_err)?;
                match row {
                    Some(r) => Ok(Some(Self::row_to_run(&r)?)),
                    None => Ok(None),
                }
            })
        }

        fn update_run_status(
            &self,
            run_id: &str,
            status: RunStatus,
            finished_at: Option<i64>,
            error_message: Option<String>,
        ) -> Pin<Box<dyn std::future::Future<Output = Result<(), ModelError>> + Send + '_>>
        {
            let id = run_id.to_string();
            Box::pin(async move {
                let mut cols = vec!["status".to_string()];
                let mut vals = vec![Value::String(status.to_string())];

                if let Some(ts) = finished_at {
                    cols.push("finished_at".into());
                    vals.push(Value::Number(ts as f64));
                }
                if let Some(msg) = error_message {
                    cols.push("error_message".into());
                    vals.push(Value::String(msg));
                }

                let update = Instruction::Update(
                    "runs".to_string(),
                    Fields::SpecificString(cols),
                    vals,
                    None,
                    Expression::EqualTo("id".into(), id),
                    None,
                );
                self.store
                    .update(&update)
                    .await
                    .map_err(Self::map_store_err)?;
                Ok(())
            })
        }

        fn get_run_metrics_by_name(
            &self,
            run_id: &str,
            metric_name: &str,
        ) -> Pin<
            Box<
                dyn std::future::Future<Output = Result<Vec<ExperimentMetricEntry>, ModelError>>
                    + Send
                    + '_,
            >,
        > {
            let run_id = run_id.to_string();
            let metric_name = metric_name.to_string();
            Box::pin(async move {
                let sql = format!(
                    "SELECT id, run_id, name, value, step, timestamp FROM metrics WHERE run_id = '{}' AND name = '{}' ORDER BY step ASC",
                    Self::escape_sql(&run_id),
                    Self::escape_sql(&metric_name),
                );
                let rows = self
                    .store
                    .get_all_raw(&sql)
                    .await
                    .map_err(Self::map_store_err)?;
                let mut entries = Vec::new();
                for row in &rows {
                    let m = Self::row_to_metric(row)?;
                    entries.push(ExperimentMetricEntry {
                        name: m.name,
                        value: m.value,
                        step: m.step,
                        timestamp: m.timestamp,
                    });
                }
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
                let order = if minimize { "ASC" } else { "DESC" };
                let sql = format!(
                    "SELECT r.id, r.experiment_id, r.status, r.hyperparameters, r.dataset_id, \
                     r.pipeline_id, r.artifact_path, r.started_at, r.finished_at, r.error_message \
                     FROM runs r \
                     INNER JOIN (SELECT run_id, value FROM metrics WHERE name = '{}' ORDER BY step DESC) m \
                     ON r.id = m.run_id \
                     WHERE r.experiment_id = '{}' \
                     GROUP BY r.id \
                     ORDER BY m.value {} \
                     LIMIT 1",
                    Self::escape_sql(&metric_name),
                    Self::escape_sql(&experiment_id),
                    order,
                );
                let row = self
                    .store
                    .get_one_raw(&sql)
                    .await
                    .map_err(Self::map_store_err)?;
                match row {
                    Some(r) => Ok(Some(Self::row_to_run(&r)?)),
                    None => Ok(None),
                }
            })
        }

        fn metric_series(
            &self,
            run_id: &str,
            metric_name: &str,
        ) -> Pin<
            Box<
                dyn std::future::Future<Output = Result<Vec<(usize, f64)>, ModelError>> + Send + '_,
            >,
        > {
            let run_id = run_id.to_string();
            let metric_name = metric_name.to_string();
            Box::pin(async move {
                let sql = format!(
                    "SELECT step, value FROM metrics WHERE run_id = '{}' AND name = '{}' ORDER BY step ASC",
                    Self::escape_sql(&run_id),
                    Self::escape_sql(&metric_name),
                );
                let rows = self
                    .store
                    .get_all_raw(&sql)
                    .await
                    .map_err(Self::map_store_err)?;
                let mut series = Vec::new();
                for row in &rows {
                    let step: i64 = row
                        .try_get(0)
                        .map_err(|e| ModelError::Other(format!("{e}")))?;
                    let value: f64 = row
                        .try_get(1)
                        .map_err(|e| ModelError::Other(format!("{e}")))?;
                    series.push((step as usize, value));
                }
                Ok(series)
            })
        }
    }

    fn now_millis() -> i64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as i64)
            .unwrap_or(0)
    }

    fn uuid_v4_simple() -> String {
        use std::time::{SystemTime, UNIX_EPOCH};
        let t = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default();
        let nanos = t.as_nanos();
        format!(
            "{:016x}{:016x}",
            nanos,
            nanos.wrapping_mul(6364136223846793005).wrapping_add(1)
        )
    }
}

#[cfg(feature = "store")]
pub use implementation::StoreExperimentBackend;

/// Stub for store-backed experiment backend when the `store` feature is disabled.
#[cfg(not(feature = "store"))]
pub struct StoreExperimentBackend {
    _private: (),
}

#[cfg(not(feature = "store"))]
impl StoreExperimentBackend {
    /// Create a new store-backed experiment backend.
    ///
    /// Returns `ModelError::NotSupported` when the `store` feature is not enabled.
    pub fn new() -> Result<Self, crate::core::types::ModelError> {
        Err(crate::core::types::ModelError::NotSupported(
            "product-os-store backend requires the 'store' feature. Use InMemoryExperimentStore instead."
                .to_string(),
        ))
    }
}
