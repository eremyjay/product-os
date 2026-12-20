//! Experiment store trait and extension helpers.
//!
//! The base [`ExperimentStore`] trait is defined in [`crate::core::storage`].
//! This module re-exports it and provides an [`ExperimentStoreExt`] blanket
//! implementation with higher-level convenience methods.

use std::pin::Pin;

use crate::core::storage::ExperimentStore;
use crate::core::types::ModelError;

use super::types::{Experiment, MetricEntry, Run, RunStatus};

// Re-export the core trait so consumers can import from experiments::store.
pub use crate::core::storage::ExperimentStore as BaseExperimentStore;

/// Extended experiment store with full CRUD and query operations.
///
/// This trait extends the minimal [`ExperimentStore`] from `core::storage` with
/// richer operations needed by the experiment tracking module: full experiment
/// objects, run lifecycle management, metric querying, and deletion.
pub trait ExperimentStoreExt: ExperimentStore {
    /// Create a new experiment from a full [`Experiment`] object.
    ///
    /// Returns the experiment ID.
    fn create_experiment_full(
        &self,
        experiment: &Experiment,
    ) -> Pin<Box<dyn std::future::Future<Output = Result<String, ModelError>> + Send + '_>>;

    /// Get an experiment by ID.
    fn get_experiment(
        &self,
        experiment_id: &str,
    ) -> Pin<
        Box<dyn std::future::Future<Output = Result<Option<Experiment>, ModelError>> + Send + '_>,
    >;

    /// List all experiments.
    fn list_experiments(
        &self,
    ) -> Pin<Box<dyn std::future::Future<Output = Result<Vec<Experiment>, ModelError>> + Send + '_>>;

    /// Delete an experiment and all associated runs and metrics.
    fn delete_experiment(
        &self,
        experiment_id: &str,
    ) -> Pin<Box<dyn std::future::Future<Output = Result<(), ModelError>> + Send + '_>>;

    /// Create a run from a full [`Run`] object.
    ///
    /// Returns the run ID.
    fn create_run_full(
        &self,
        run: &Run,
    ) -> Pin<Box<dyn std::future::Future<Output = Result<String, ModelError>> + Send + '_>>;

    /// Get a run by ID.
    fn get_run(
        &self,
        run_id: &str,
    ) -> Pin<Box<dyn std::future::Future<Output = Result<Option<Run>, ModelError>> + Send + '_>>;

    /// Update a run's status.
    fn update_run_status(
        &self,
        run_id: &str,
        status: RunStatus,
        finished_at: Option<i64>,
        error_message: Option<String>,
    ) -> Pin<Box<dyn std::future::Future<Output = Result<(), ModelError>> + Send + '_>>;

    /// Get all metrics for a run, filtered by metric name.
    fn get_run_metrics_by_name(
        &self,
        run_id: &str,
        metric_name: &str,
    ) -> Pin<Box<dyn std::future::Future<Output = Result<Vec<MetricEntry>, ModelError>> + Send + '_>>;

    /// Get the best run for an experiment by a given metric.
    ///
    /// If `minimize` is `true`, the run with the lowest final metric value
    /// is selected; otherwise the highest.
    fn best_run(
        &self,
        experiment_id: &str,
        metric_name: &str,
        minimize: bool,
    ) -> Pin<Box<dyn std::future::Future<Output = Result<Option<Run>, ModelError>> + Send + '_>>;

    /// Get the metric time series for a run, sorted by step.
    ///
    /// Returns `(step, value)` pairs.
    fn metric_series(
        &self,
        run_id: &str,
        metric_name: &str,
    ) -> Pin<Box<dyn std::future::Future<Output = Result<Vec<(usize, f64)>, ModelError>> + Send + '_>>;
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    // Verify the trait is object-safe (can be used as `dyn ExperimentStoreExt`).
    #[allow(dead_code)]
    fn assert_object_safe(_: &dyn ExperimentStoreExt) {}
}
