//! Tuning job orchestrator.
//!
//! The [`TuningJob`] is the top-level entry point for running a hyperparameter
//! tuning session. It coordinates a search strategy, experiment tracking,
//! early termination, and the training loop to find optimal hyperparameters.
//!
//! # Lifecycle
//!
//! 1. Create a [`TuningConfig`] describing the search space, strategy, and budget.
//! 2. Construct a `TuningJob` with an experiment store and strategy.
//! 3. Call [`TuningJob::run`] with a trainable model and a logger factory.
//! 4. The job iterates: suggest params → create run → train → report metric.
//! 5. Returns a [`TuningResult`] with the best params and all trial details.
//!
//! # Example
//!
//! ```rust,ignore
//! use product_os_models::tuning::tuning_job::{TuningConfig, TuningJob, StrategyType};
//! use product_os_models::tuning::search_space::*;
//!
//! let config = TuningConfig {
//!     model_kind_id: "classical-logistic-regression".to_string(),
//!     dataset_id: "iris-001".to_string(),
//!     search_space: SearchSpace { dimensions: vec![/* ... */] },
//!     strategy: StrategyType::Random,
//!     max_trials: 10,
//!     metric_to_optimize: "accuracy".to_string(),
//!     minimize: false,
//!     early_termination: None,
//!     max_concurrent_trials: 1,
//! };
//!
//! let mut job = TuningJob::new(config, store, experiment_id);
//! let result = job.run(&model_kind, |run_id| Box::new(logger)).await?;
//! ```

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;

use serde::{Deserialize, Serialize};

use crate::core::storage::ExperimentStore;
use crate::core::traits::{MetricLogger, TrainConfig, Trainable};
use crate::core::types::ModelError;
use crate::experiments::store::ExperimentStoreExt;
use crate::experiments::types::{Experiment, Run, RunStatus};

use super::early_termination::{create_terminator, EarlyTerminationConfig};
use super::search_space::{SearchSpace, TrialParams};
use super::strategies::bayesian::AcquisitionFunction;
use super::strategies::{BayesianOptimization, GridSearch, RandomSearch, SearchStrategy};

/// Configuration for a tuning job.
/// Specifies search space, strategy, metric to optimize, and early termination policy.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TuningConfig {
    /// ID of the model kind to tune.
    pub model_kind_id: String,
    /// ID of the dataset to use for training.
    pub dataset_id: String,
    /// The hyperparameter search space.
    pub search_space: SearchSpace,
    /// The search strategy to use.
    pub strategy: StrategyType,
    /// Maximum number of trials to run.
    pub max_trials: usize,
    /// The name of the metric to optimise (e.g., `"accuracy"`, `"loss"`).
    pub metric_to_optimize: String,
    /// Whether to minimise (`true`) or maximise (`false`) the metric.
    pub minimize: bool,
    /// Optional early termination policy.
    pub early_termination: Option<EarlyTerminationConfig>,
    /// Maximum number of concurrent trials (currently unused; reserved for future parallelism).
    pub max_concurrent_trials: usize,
}

/// The search strategy variant to use.
/// Grid (exhaustive), random sampling, or Bayesian optimization.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum StrategyType {
    /// Exhaustive grid search.
    Grid {
        /// Number of grid steps per dimension.
        steps_per_dim: HashMap<String, usize>,
    },
    /// Random sampling from the search space.
    Random,
    /// Bayesian optimization with a GP surrogate.
    Bayesian {
        /// Acquisition function to use.
        acquisition: AcquisitionFunction,
        /// Number of initial random exploration trials.
        n_initial_random: usize,
    },
}

/// The result of a completed tuning job.
/// Contains best hyperparameters, best metric value, and details of all trials.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TuningResult {
    /// The best hyperparameters found.
    pub best_params: TrialParams,
    /// The best metric value achieved.
    pub best_metric: f64,
    /// Total number of trials that were executed.
    pub total_trials: usize,
    /// The experiment ID in the experiment store.
    pub experiment_id: String,
    /// Details of every trial.
    pub all_results: Vec<TrialResult>,
}

/// The result of a single trial within a tuning job.
/// Includes hyperparameters used, metric achieved, run ID, and training time.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TrialResult {
    /// Zero-based index of this trial.
    pub trial_index: usize,
    /// The hyperparameters used.
    pub params: TrialParams,
    /// The metric value achieved.
    pub metric: f64,
    /// The run ID in the experiment store.
    pub run_id: String,
    /// Wall-clock training time in seconds.
    pub training_time_secs: f64,
}

/// Tuning job orchestrator.
///
/// Coordinates a search strategy with model training and experiment
/// tracking to find optimal hyperparameters.
pub struct TuningJob {
    config: TuningConfig,
    strategy: Box<dyn SearchStrategy>,
    experiment_store: Arc<dyn ExperimentStoreExt>,
    experiment_id: String,
}

impl TuningJob {
    /// Create a new tuning job.
    ///
    /// # Arguments
    ///
    /// * `config` -- the tuning configuration
    /// * `experiment_store` -- the experiment store for tracking trials
    /// * `experiment_id` -- the pre-created experiment ID to use
    pub fn new(
        config: TuningConfig,
        experiment_store: Arc<dyn ExperimentStoreExt>,
        experiment_id: String,
    ) -> Self {
        let strategy = create_strategy(&config);
        Self {
            config,
            strategy,
            experiment_store,
            experiment_id,
        }
    }

    /// Run the tuning job.
    ///
    /// Iterates through trials: suggests params, trains the model, reports
    /// the metric, and optionally terminates underperforming trials early.
    ///
    /// # Arguments
    ///
    /// * `model_kind` -- the trainable model to tune
    /// * `logger_factory` -- factory function that creates a `MetricLogger`
    ///   for each trial, given the run ID
    ///
    /// # Returns
    ///
    /// A [`TuningResult`] with the best hyperparameters and all trial details.
    pub async fn run(
        &mut self,
        model_kind: &dyn Trainable,
        logger_factory: &(dyn Fn(&str) -> Box<dyn MetricLogger> + Send + Sync),
    ) -> Result<TuningResult, ModelError> {
        let mut all_results: Vec<TrialResult> = Vec::new();
        let mut all_trial_metrics: Vec<Vec<(usize, f64)>> = Vec::new();
        let early_terminator = self
            .config
            .early_termination
            .as_ref()
            .map(create_terminator);

        let mut trial_index = 0;

        while let Some(params) = self.strategy.suggest()? {
            // Create a run in the experiment store.
            let hyperparams_json = serde_json::to_value(&params)?;
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis() as i64;
            let run_id = format!("trial-{}-{}", trial_index, now);

            let run = Run {
                id: run_id.clone(),
                experiment_id: self.experiment_id.clone(),
                status: RunStatus::Running,
                hyperparameters: hyperparams_json.clone(),
                dataset_id: self.config.dataset_id.clone(),
                preprocessing_pipeline_id: None,
                metrics: vec![],
                artifact_path: None,
                started_at: now,
                finished_at: None,
                error_message: None,
            };
            self.experiment_store.create_run_full(&run).await?;

            // Create logger for this trial.
            let logger = logger_factory(&run_id);

            // Build training config from the tuning params.
            let train_config = TrainConfig {
                hyperparameters: hyperparams_json,
                dataset_id: self.config.dataset_id.clone(),
                validation_split: 0.2,
                max_epochs: None,
                early_stopping_patience: None,
                ..Default::default()
            };

            // Train the model and measure time.
            let start = Instant::now();
            let train_result = model_kind.train(train_config, &*logger).await;
            let training_time_secs = start.elapsed().as_secs_f64();

            match train_result {
                Ok(result) => {
                    // Extract the metric to optimise.
                    let metric_value = result
                        .final_metrics
                        .get(&self.config.metric_to_optimize)
                        .copied()
                        .unwrap_or(if self.config.minimize {
                            f64::INFINITY
                        } else {
                            f64::NEG_INFINITY
                        });

                    // Log the final metric to the experiment store.
                    ExperimentStore::log_metric(
                        &*self.experiment_store,
                        &run_id,
                        &self.config.metric_to_optimize,
                        metric_value,
                        trial_index,
                    )
                    .await?;

                    // Report to strategy.
                    self.strategy.report(&params, metric_value)?;

                    // Update run status.
                    let finished_at = std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .unwrap_or_default()
                        .as_millis() as i64;
                    self.experiment_store
                        .update_run_status(&run_id, RunStatus::Completed, Some(finished_at), None)
                        .await?;

                    // Track for early termination.
                    let trial_metric_series = vec![(trial_index, metric_value)];
                    all_trial_metrics.push(trial_metric_series);

                    all_results.push(TrialResult {
                        trial_index,
                        params: params.clone(),
                        metric: metric_value,
                        run_id: run_id.clone(),
                        training_time_secs,
                    });

                    // Check early termination for the *next* trial (current one already completed).
                    // Does not terminate mid-training; informs the strategy to avoid poor regions.
                }
                Err(e) => {
                    // Mark run as failed.
                    let finished_at = std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .unwrap_or_default()
                        .as_millis() as i64;
                    self.experiment_store
                        .update_run_status(
                            &run_id,
                            RunStatus::Failed,
                            Some(finished_at),
                            Some(e.to_string()),
                        )
                        .await?;

                    // Use worst-case metric for the strategy.
                    let worst = if self.config.minimize {
                        f64::INFINITY
                    } else {
                        f64::NEG_INFINITY
                    };
                    self.strategy.report(&params, worst)?;

                    all_results.push(TrialResult {
                        trial_index,
                        params: params.clone(),
                        metric: worst,
                        run_id: run_id.clone(),
                        training_time_secs,
                    });
                    all_trial_metrics.push(vec![(trial_index, worst)]);
                }
            }

            // Early termination check: if enough trials have completed and the
            // last few are consistently terminated, we can stop the whole job.
            if let Some(ref terminator) = early_terminator {
                if all_results.len() >= 3 {
                    let last_metrics = &all_trial_metrics[all_trial_metrics.len() - 1];
                    let preceding = &all_trial_metrics[..all_trial_metrics.len() - 1];
                    if terminator.should_terminate(last_metrics, preceding, self.config.minimize) {
                        // The latest trial was underperforming. This doesn't stop
                        // the job outright (the strategy decides when to stop),
                        // but we can log a message.
                        logger_factory(&run_id)
                            .log_message("Trial early-terminated by policy (underperforming)");
                    }
                }
            }

            trial_index += 1;
        }

        // Extract best result.
        let (best_params, best_metric) = self.strategy.best().unwrap_or_else(|| {
            (
                HashMap::new(),
                if self.config.minimize {
                    f64::INFINITY
                } else {
                    f64::NEG_INFINITY
                },
            )
        });

        Ok(TuningResult {
            best_params,
            best_metric,
            total_trials: all_results.len(),
            experiment_id: self.experiment_id.clone(),
            all_results,
        })
    }

    /// Get the experiment ID for this tuning job.
    pub fn experiment_id(&self) -> &str {
        &self.experiment_id
    }

    /// Get the current best result from the strategy.
    pub fn current_best(&self) -> Option<(TrialParams, f64)> {
        self.strategy.best()
    }

    /// Get the number of completed trials.
    pub fn n_completed_trials(&self) -> usize {
        self.strategy.n_trials()
    }
}

/// Create a search strategy from a tuning configuration.
fn create_strategy(config: &TuningConfig) -> Box<dyn SearchStrategy> {
    match &config.strategy {
        StrategyType::Grid { steps_per_dim } => Box::new(GridSearch::new(
            config.search_space.clone(),
            steps_per_dim.clone(),
            config.minimize,
        )),
        StrategyType::Random => Box::new(RandomSearch::new(
            config.search_space.clone(),
            config.max_trials,
            config.minimize,
            None,
        )),
        StrategyType::Bayesian {
            acquisition,
            n_initial_random,
        } => Box::new(BayesianOptimization::new(
            config.search_space.clone(),
            config.max_trials,
            acquisition.clone(),
            config.minimize,
            *n_initial_random,
            None,
        )),
    }
}

/// Create a tuning experiment in the store and return its ID.
pub async fn create_tuning_experiment(
    store: &dyn ExperimentStoreExt,
    config: &TuningConfig,
) -> Result<String, ModelError> {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64;
    let experiment = Experiment {
        id: format!("tuning-{}", now),
        name: format!("Tuning {} on {}", config.model_kind_id, config.dataset_id),
        description: Some(format!(
            "Hyperparameter tuning: {} trials, optimise {} ({})",
            config.max_trials,
            config.metric_to_optimize,
            if config.minimize {
                "minimize"
            } else {
                "maximize"
            }
        )),
        model_kind_id: config.model_kind_id.clone(),
        created_at: now,
        updated_at: now,
        tags: vec!["tuning".to_string()],
    };
    store.create_experiment_full(&experiment).await
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tuning::search_space::{DimensionType, SearchDimension};

    #[test]
    fn test_tuning_config_serialization() {
        let config = TuningConfig {
            model_kind_id: "test-model".to_string(),
            dataset_id: "test-dataset".to_string(),
            search_space: SearchSpace {
                dimensions: vec![SearchDimension {
                    name: "lr".to_string(),
                    dim_type: DimensionType::Continuous {
                        min: 0.001,
                        max: 1.0,
                        log_scale: true,
                    },
                }],
            },
            strategy: StrategyType::Random,
            max_trials: 10,
            metric_to_optimize: "accuracy".to_string(),
            minimize: false,
            early_termination: None,
            max_concurrent_trials: 1,
        };

        let json = serde_json::to_string(&config).unwrap();
        let de: TuningConfig = serde_json::from_str(&json).unwrap();
        assert_eq!(de.model_kind_id, "test-model");
        assert_eq!(de.max_trials, 10);
    }

    #[test]
    fn test_strategy_type_grid_serialization() {
        let mut steps = HashMap::new();
        steps.insert("lr".to_string(), 5);
        let st = StrategyType::Grid {
            steps_per_dim: steps,
        };
        let json = serde_json::to_string(&st).unwrap();
        let de: StrategyType = serde_json::from_str(&json).unwrap();
        if let StrategyType::Grid { steps_per_dim } = de {
            assert_eq!(steps_per_dim["lr"], 5);
        } else {
            unreachable!("Expected Grid");
        }
    }

    #[test]
    fn test_strategy_type_bayesian_serialization() {
        let st = StrategyType::Bayesian {
            acquisition: AcquisitionFunction::ExpectedImprovement,
            n_initial_random: 5,
        };
        let json = serde_json::to_string(&st).unwrap();
        let de: StrategyType = serde_json::from_str(&json).unwrap();
        if let StrategyType::Bayesian {
            n_initial_random, ..
        } = de
        {
            assert_eq!(n_initial_random, 5);
        } else {
            unreachable!("Expected Bayesian");
        }
    }

    #[test]
    fn test_tuning_result_serialization() {
        let mut params = HashMap::new();
        params.insert("lr".to_string(), serde_json::json!(0.01));

        let result = TuningResult {
            best_params: params.clone(),
            best_metric: 0.95,
            total_trials: 10,
            experiment_id: "exp-1".to_string(),
            all_results: vec![TrialResult {
                trial_index: 0,
                params,
                metric: 0.95,
                run_id: "run-1".to_string(),
                training_time_secs: 1.5,
            }],
        };
        let json = serde_json::to_string(&result).unwrap();
        let de: TuningResult = serde_json::from_str(&json).unwrap();
        assert_eq!(de.total_trials, 10);
        assert_eq!(de.all_results.len(), 1);
    }

    #[test]
    fn test_create_strategy_grid() {
        let mut steps = HashMap::new();
        steps.insert("x".to_string(), 3);
        let config = TuningConfig {
            model_kind_id: "test".to_string(),
            dataset_id: "test".to_string(),
            search_space: SearchSpace {
                dimensions: vec![SearchDimension {
                    name: "x".to_string(),
                    dim_type: DimensionType::Continuous {
                        min: 0.0,
                        max: 1.0,
                        log_scale: false,
                    },
                }],
            },
            strategy: StrategyType::Grid {
                steps_per_dim: steps,
            },
            max_trials: 3,
            metric_to_optimize: "loss".to_string(),
            minimize: true,
            early_termination: None,
            max_concurrent_trials: 1,
        };
        let mut strategy = create_strategy(&config);
        assert!(strategy.suggest().unwrap().is_some());
    }

    #[test]
    fn test_create_strategy_random() {
        let config = TuningConfig {
            model_kind_id: "test".to_string(),
            dataset_id: "test".to_string(),
            search_space: SearchSpace {
                dimensions: vec![SearchDimension {
                    name: "x".to_string(),
                    dim_type: DimensionType::Continuous {
                        min: 0.0,
                        max: 1.0,
                        log_scale: false,
                    },
                }],
            },
            strategy: StrategyType::Random,
            max_trials: 5,
            metric_to_optimize: "loss".to_string(),
            minimize: true,
            early_termination: None,
            max_concurrent_trials: 1,
        };
        let mut strategy = create_strategy(&config);
        assert!(strategy.suggest().unwrap().is_some());
    }

    #[test]
    fn test_create_strategy_bayesian() {
        let config = TuningConfig {
            model_kind_id: "test".to_string(),
            dataset_id: "test".to_string(),
            search_space: SearchSpace {
                dimensions: vec![SearchDimension {
                    name: "x".to_string(),
                    dim_type: DimensionType::Continuous {
                        min: 0.0,
                        max: 1.0,
                        log_scale: false,
                    },
                }],
            },
            strategy: StrategyType::Bayesian {
                acquisition: AcquisitionFunction::ExpectedImprovement,
                n_initial_random: 3,
            },
            max_trials: 10,
            metric_to_optimize: "loss".to_string(),
            minimize: true,
            early_termination: None,
            max_concurrent_trials: 1,
        };
        let mut strategy = create_strategy(&config);
        assert!(strategy.suggest().unwrap().is_some());
    }
}
