#![cfg(feature = "tuning")]
//! Integration tests for the hyperparameter tuning module (SP12).
//!
//! These tests verify the complete tuning lifecycle: defining search spaces,
//! running each strategy, integrating with experiment tracking, and tuning
//! a mock "model" to find optimal hyperparameters.

#![cfg(feature = "tuning")]

use std::collections::HashMap;
use std::pin::Pin;
use std::sync::Arc;

use product_os_models::core::storage::ExperimentStore;
use product_os_models::core::traits::{
    DataRequirements, EvalConfig, EvalResult, HyperparameterSchema, MetricLogger,
    ModelCapabilities, ModelCategory, ModelKind, TrainConfig, TrainResult, Trainable,
};
use product_os_models::core::types::{ModelError, ModelInput, ModelOutput};
use product_os_models::experiments::logger::ExperimentMetricLogger;
use product_os_models::experiments::memory_store::InMemoryExperimentStore;
use product_os_models::experiments::store::ExperimentStoreExt;
use product_os_models::experiments::types::RunStatus;
use product_os_models::tuning::early_termination::EarlyTerminationConfig;
use product_os_models::tuning::search_space::{DimensionType, SearchDimension, SearchSpace};
use product_os_models::tuning::strategies::bayesian::AcquisitionFunction;
use product_os_models::tuning::strategies::{GridSearch, RandomSearch, SearchStrategy};
use product_os_models::tuning::tuning_job::{
    create_tuning_experiment, StrategyType, TuningConfig, TuningJob,
};

// ---------------------------------------------------------------------------
// Mock trainable model for integration tests
// ---------------------------------------------------------------------------

/// A fake model whose "accuracy" is determined by how close `lr` is to 0.01
/// and how close `n_estimators` is to 50.
struct MockTrainable;

impl ModelKind for MockTrainable {
    fn id(&self) -> &str {
        "mock-model"
    }
    fn name(&self) -> &str {
        "Mock Model"
    }
    fn category(&self) -> ModelCategory {
        ModelCategory::Classical
    }
    fn capabilities(&self) -> ModelCapabilities {
        ModelCapabilities {
            trainable: true,
            ..Default::default()
        }
    }
    fn predict(
        &self,
        _input: ModelInput,
    ) -> Pin<Box<dyn std::future::Future<Output = Result<ModelOutput, ModelError>> + Send + '_>>
    {
        Box::pin(async { Ok(ModelOutput::Regression(0.0)) })
    }
}

impl Trainable for MockTrainable {
    fn hyperparameter_schema(&self) -> HyperparameterSchema {
        HyperparameterSchema { parameters: vec![] }
    }

    fn data_requirements(&self) -> DataRequirements {
        DataRequirements {
            min_samples: 1,
            input_types: vec!["numeric".to_string()],
            target_type: Some("numeric".to_string()),
            supports_missing: false,
        }
    }

    fn train(
        &self,
        config: TrainConfig,
        logger: &dyn MetricLogger,
    ) -> Pin<Box<dyn std::future::Future<Output = Result<TrainResult, ModelError>> + Send + '_>>
    {
        let hp = config.hyperparameters.clone();
        logger.log_message(&format!("Training with params: {}", hp));

        // Extract hyperparameters with defaults.
        let lr = hp.get("lr").and_then(|v| v.as_f64()).unwrap_or(0.01);
        let n_est = hp
            .get("n_estimators")
            .and_then(|v| v.as_i64())
            .unwrap_or(50);

        // Mock accuracy: best when lr ≈ 0.01 and n_estimators ≈ 50.
        let lr_penalty = (lr - 0.01).powi(2) * 100.0;
        let n_penalty = ((n_est - 50) as f64).powi(2) / 1000.0;
        let accuracy = (1.0 - lr_penalty - n_penalty).clamp(0.0, 1.0);
        let loss = 1.0 - accuracy;

        logger.log_metric("accuracy", accuracy, 0);
        logger.log_metric("loss", loss, 0);

        let mut metrics = HashMap::new();
        metrics.insert("accuracy".to_string(), accuracy);
        metrics.insert("loss".to_string(), loss);

        Box::pin(async move {
            Ok(TrainResult {
                artifact_path: format!("mock-artifact-{}", lr),
                final_metrics: metrics,
                epochs_completed: 1,
                training_time_secs: 0.001,
            })
        })
    }

    fn evaluate(
        &self,
        _config: EvalConfig,
    ) -> Pin<Box<dyn std::future::Future<Output = Result<EvalResult, ModelError>> + Send + '_>>
    {
        Box::pin(async {
            Ok(EvalResult {
                metrics: HashMap::new(),
                confusion_matrix: None,
                per_class_metrics: None,
            })
        })
    }
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

fn lr_space() -> SearchSpace {
    SearchSpace {
        dimensions: vec![
            SearchDimension {
                name: "lr".to_string(),
                dim_type: DimensionType::Continuous {
                    min: 0.001,
                    max: 0.1,
                    log_scale: true,
                },
            },
            SearchDimension {
                name: "n_estimators".to_string(),
                dim_type: DimensionType::Integer {
                    min: 10,
                    max: 100,
                    log_scale: false,
                },
            },
        ],
    }
}

// ===========================================================================
// Tier 1: Unit-level integration tests (search space + strategies)
// ===========================================================================

#[test]
fn test_search_space_grid_2_params_3_values() {
    let space = SearchSpace {
        dimensions: vec![
            SearchDimension {
                name: "a".to_string(),
                dim_type: DimensionType::Integer {
                    min: 1,
                    max: 3,
                    log_scale: false,
                },
            },
            SearchDimension {
                name: "b".to_string(),
                dim_type: DimensionType::Categorical {
                    values: vec![
                        serde_json::json!("x"),
                        serde_json::json!("y"),
                        serde_json::json!("z"),
                    ],
                },
            },
        ],
    };

    let mut steps = HashMap::new();
    steps.insert("a".to_string(), 3);
    let points = space.grid_points(&steps);
    assert_eq!(points.len(), 9, "2 params x 3 values = 9 combinations");

    // Verify all values are valid.
    for p in &points {
        let a = p["a"].as_i64().unwrap();
        assert!(a >= 1 && a <= 3);
        let b = p["b"].as_str().unwrap();
        assert!(["x", "y", "z"].contains(&b));
    }
}

#[test]
fn test_grid_search_exhaustive_9_combinations() {
    let space = SearchSpace {
        dimensions: vec![
            SearchDimension {
                name: "a".to_string(),
                dim_type: DimensionType::Integer {
                    min: 1,
                    max: 3,
                    log_scale: false,
                },
            },
            SearchDimension {
                name: "b".to_string(),
                dim_type: DimensionType::Categorical {
                    values: vec![
                        serde_json::json!("x"),
                        serde_json::json!("y"),
                        serde_json::json!("z"),
                    ],
                },
            },
        ],
    };

    let mut steps = HashMap::new();
    steps.insert("a".to_string(), 3);
    let mut grid = GridSearch::new(space, steps, true);

    let mut count = 0;
    while let Some(params) = grid.suggest().unwrap() {
        grid.report(&params, count as f64 * 0.1).unwrap();
        count += 1;
    }
    assert_eq!(count, 9);
    assert_eq!(grid.n_trials(), 9);
}

#[test]
fn test_random_search_20_trials_in_bounds() {
    let mut search = RandomSearch::new(lr_space(), 20, true, Some(42));

    while let Some(params) = search.suggest().unwrap() {
        let lr = params["lr"].as_f64().unwrap();
        assert!(lr >= 0.001 && lr <= 0.1, "lr={} out of range", lr);

        let n = params["n_estimators"].as_i64().unwrap();
        assert!(n >= 10 && n <= 100, "n={} out of range", n);

        search.report(&params, lr * lr + n as f64 / 1000.0).unwrap();
    }
    assert_eq!(search.n_trials(), 20);
}

#[test]
fn test_bayesian_converges_on_mock_objective() {
    use product_os_models::tuning::strategies::BayesianOptimization;

    let space = SearchSpace {
        dimensions: vec![SearchDimension {
            name: "x".to_string(),
            dim_type: DimensionType::Continuous {
                min: -5.0,
                max: 5.0,
                log_scale: false,
            },
        }],
    };

    let mut bo = BayesianOptimization::new(
        space,
        25,
        AcquisitionFunction::ExpectedImprovement,
        true,
        5,
        Some(42),
    );

    while let Some(params) = bo.suggest().unwrap() {
        let x = params["x"].as_f64().unwrap();
        // Objective: f(x) = (x - 2)^2, minimum at x = 2.
        let metric = (x - 2.0).powi(2);
        bo.report(&params, metric).unwrap();
    }

    let (best_params, best_metric) = bo.best().unwrap();
    let best_x = best_params["x"].as_f64().unwrap();
    assert!(
        best_metric < 2.0,
        "Expected metric < 2.0, got {} at x={}",
        best_metric,
        best_x
    );
}

#[test]
fn test_median_stopping_terminates_underperformer() {
    use product_os_models::tuning::early_termination::{EarlyTerminator, MedianStopping};

    let policy = MedianStopping::new(3);

    let trial = vec![(0, 1.0), (1, 0.9)];
    let others = vec![
        vec![(0, 0.5), (1, 0.3)],
        vec![(0, 0.6), (1, 0.4)],
        vec![(0, 0.7), (1, 0.5)],
    ];

    assert!(policy.should_terminate(&trial, &others, true));
}

// ===========================================================================
// Tier 2: Integration tests with experiment tracking
// ===========================================================================

#[tokio::test]
async fn test_tuning_job_with_random_search_and_experiment_tracking() {
    let store = Arc::new(InMemoryExperimentStore::new());

    let config = TuningConfig {
        model_kind_id: "mock-model".to_string(),
        dataset_id: "test-dataset".to_string(),
        search_space: lr_space(),
        strategy: StrategyType::Random,
        max_trials: 10,
        metric_to_optimize: "accuracy".to_string(),
        minimize: false,
        early_termination: None,
        max_concurrent_trials: 1,
    };

    // Create the experiment in the store.
    let experiment_id = create_tuning_experiment(&*store, &config).await.unwrap();
    assert!(!experiment_id.is_empty());

    // Verify experiment was created.
    let experiment = store.get_experiment(&experiment_id).await.unwrap();
    assert!(experiment.is_some());
    let exp = experiment.unwrap();
    assert!(exp.name.contains("mock-model"));
    assert!(exp.tags.contains(&"tuning".to_string()));

    // Run the tuning job.
    let model = MockTrainable;
    let store_for_logger = store.clone();
    let mut job = TuningJob::new(config, store.clone(), experiment_id.clone());

    let result = job
        .run(&model, &|run_id: &str| {
            Box::new(ExperimentMetricLogger::new(
                run_id.to_string(),
                store_for_logger.clone() as Arc<dyn ExperimentStore>,
            )) as Box<dyn MetricLogger>
        })
        .await
        .unwrap();

    // Verify the result.
    assert_eq!(result.total_trials, 10);
    assert_eq!(result.experiment_id, experiment_id);
    assert!(!result.all_results.is_empty());
    assert!(result.best_metric > 0.0, "Best accuracy should be positive");

    // Verify all trials were logged as runs in the experiment.
    let runs = ExperimentStore::list_runs(&*store, &experiment_id)
        .await
        .unwrap();
    assert_eq!(
        runs.len(),
        10,
        "Expected 10 runs in experiment, got {}",
        runs.len()
    );

    // Verify each run has a completed status.
    for trial_result in &result.all_results {
        let run = store.get_run(&trial_result.run_id).await.unwrap();
        assert!(run.is_some(), "Run {} should exist", trial_result.run_id);
        let run = run.unwrap();
        assert_eq!(
            run.status,
            RunStatus::Completed,
            "Run {} should be completed",
            trial_result.run_id
        );
    }

    // Verify best accuracy is better than a random guess.
    assert!(
        result.best_metric > 0.5,
        "Best accuracy {} should be > 0.5 (better than random)",
        result.best_metric
    );
}

#[tokio::test]
async fn test_tuning_job_with_grid_search() {
    let store = Arc::new(InMemoryExperimentStore::new());

    let mut steps = HashMap::new();
    steps.insert("lr".to_string(), 3);
    steps.insert("n_estimators".to_string(), 3);

    let config = TuningConfig {
        model_kind_id: "mock-model".to_string(),
        dataset_id: "test-dataset".to_string(),
        search_space: lr_space(),
        strategy: StrategyType::Grid {
            steps_per_dim: steps,
        },
        max_trials: 100, // Grid will stop at 9 (3x3)
        metric_to_optimize: "accuracy".to_string(),
        minimize: false,
        early_termination: None,
        max_concurrent_trials: 1,
    };

    let experiment_id = create_tuning_experiment(&*store, &config).await.unwrap();
    let model = MockTrainable;
    let store_for_logger = store.clone();
    let mut job = TuningJob::new(config, store.clone(), experiment_id.clone());

    let result = job
        .run(&model, &|run_id: &str| {
            Box::new(ExperimentMetricLogger::new(
                run_id.to_string(),
                store_for_logger.clone() as Arc<dyn ExperimentStore>,
            )) as Box<dyn MetricLogger>
        })
        .await
        .unwrap();

    // Grid search with 3 steps for 2 dims = 9 trials.
    assert_eq!(result.total_trials, 9);
    assert!(result.best_metric > 0.0);
}

#[tokio::test]
async fn test_tuning_job_with_bayesian_optimization() {
    let store = Arc::new(InMemoryExperimentStore::new());

    let config = TuningConfig {
        model_kind_id: "mock-model".to_string(),
        dataset_id: "test-dataset".to_string(),
        search_space: lr_space(),
        strategy: StrategyType::Bayesian {
            acquisition: AcquisitionFunction::ExpectedImprovement,
            n_initial_random: 5,
        },
        max_trials: 15,
        metric_to_optimize: "accuracy".to_string(),
        minimize: false,
        early_termination: None,
        max_concurrent_trials: 1,
    };

    let experiment_id = create_tuning_experiment(&*store, &config).await.unwrap();
    let model = MockTrainable;
    let store_for_logger = store.clone();
    let mut job = TuningJob::new(config, store.clone(), experiment_id.clone());

    let result = job
        .run(&model, &|run_id: &str| {
            Box::new(ExperimentMetricLogger::new(
                run_id.to_string(),
                store_for_logger.clone() as Arc<dyn ExperimentStore>,
            )) as Box<dyn MetricLogger>
        })
        .await
        .unwrap();

    assert_eq!(result.total_trials, 15);
    assert!(
        result.best_metric > 0.0,
        "Bayesian optimization should find positive accuracy"
    );

    // Bayesian should generally do at least as well as random.
    // We just check it produced a reasonable result.
    assert!(result.best_metric > 0.3);
}

#[tokio::test]
async fn test_tuning_job_with_early_termination() {
    let store = Arc::new(InMemoryExperimentStore::new());

    let config = TuningConfig {
        model_kind_id: "mock-model".to_string(),
        dataset_id: "test-dataset".to_string(),
        search_space: lr_space(),
        strategy: StrategyType::Random,
        max_trials: 10,
        metric_to_optimize: "loss".to_string(),
        minimize: true,
        early_termination: Some(EarlyTerminationConfig::MedianStopping { min_trials: 3 }),
        max_concurrent_trials: 1,
    };

    let experiment_id = create_tuning_experiment(&*store, &config).await.unwrap();
    let model = MockTrainable;
    let store_for_logger = store.clone();
    let mut job = TuningJob::new(config, store.clone(), experiment_id.clone());

    let result = job
        .run(&model, &|run_id: &str| {
            Box::new(ExperimentMetricLogger::new(
                run_id.to_string(),
                store_for_logger.clone() as Arc<dyn ExperimentStore>,
            )) as Box<dyn MetricLogger>
        })
        .await
        .unwrap();

    // All trials should complete (early termination doesn't stop the job,
    // it just flags underperformers).
    assert_eq!(result.total_trials, 10);
    assert!(result.best_metric < 1.0);
}

#[tokio::test]
async fn test_tuning_result_contains_all_trial_details() {
    let store = Arc::new(InMemoryExperimentStore::new());

    let config = TuningConfig {
        model_kind_id: "mock-model".to_string(),
        dataset_id: "test-dataset".to_string(),
        search_space: lr_space(),
        strategy: StrategyType::Random,
        max_trials: 5,
        metric_to_optimize: "accuracy".to_string(),
        minimize: false,
        early_termination: None,
        max_concurrent_trials: 1,
    };

    let experiment_id = create_tuning_experiment(&*store, &config).await.unwrap();
    let model = MockTrainable;
    let store_for_logger = store.clone();
    let mut job = TuningJob::new(config, store.clone(), experiment_id.clone());

    let result = job
        .run(&model, &|run_id: &str| {
            Box::new(ExperimentMetricLogger::new(
                run_id.to_string(),
                store_for_logger.clone() as Arc<dyn ExperimentStore>,
            )) as Box<dyn MetricLogger>
        })
        .await
        .unwrap();

    // Verify structure of TuningResult.
    assert_eq!(result.all_results.len(), 5);
    for (i, trial) in result.all_results.iter().enumerate() {
        assert_eq!(trial.trial_index, i);
        assert!(!trial.run_id.is_empty());
        assert!(!trial.params.is_empty());
        assert!(trial.training_time_secs >= 0.0);
        // Each trial should have lr and n_estimators.
        assert!(trial.params.contains_key("lr"));
        assert!(trial.params.contains_key("n_estimators"));
    }

    // best_params should contain the expected keys.
    assert!(result.best_params.contains_key("lr"));
    assert!(result.best_params.contains_key("n_estimators"));
}

#[tokio::test]
async fn test_tuning_config_serialization_roundtrip() {
    let config = TuningConfig {
        model_kind_id: "mock-model".to_string(),
        dataset_id: "test-dataset".to_string(),
        search_space: lr_space(),
        strategy: StrategyType::Bayesian {
            acquisition: AcquisitionFunction::UpperConfidenceBound { kappa: 2.5 },
            n_initial_random: 5,
        },
        max_trials: 20,
        metric_to_optimize: "loss".to_string(),
        minimize: true,
        early_termination: Some(EarlyTerminationConfig::MedianStopping { min_trials: 5 }),
        max_concurrent_trials: 2,
    };

    let json = serde_json::to_string_pretty(&config).unwrap();
    let deserialized: TuningConfig = serde_json::from_str(&json).unwrap();

    assert_eq!(deserialized.model_kind_id, "mock-model");
    assert_eq!(deserialized.max_trials, 20);
    assert!(deserialized.minimize);
    assert_eq!(deserialized.search_space.dimensions.len(), 2);
}

// ===========================================================================
// Cross-module integration: verify experiment store has correct data
// ===========================================================================

#[tokio::test]
async fn test_experiment_store_has_metrics_after_tuning() {
    let store = Arc::new(InMemoryExperimentStore::new());

    let config = TuningConfig {
        model_kind_id: "mock-model".to_string(),
        dataset_id: "test-dataset".to_string(),
        search_space: SearchSpace {
            dimensions: vec![SearchDimension {
                name: "lr".to_string(),
                dim_type: DimensionType::Continuous {
                    min: 0.001,
                    max: 0.1,
                    log_scale: false,
                },
            }],
        },
        strategy: StrategyType::Random,
        max_trials: 3,
        metric_to_optimize: "accuracy".to_string(),
        minimize: false,
        early_termination: None,
        max_concurrent_trials: 1,
    };

    let experiment_id = create_tuning_experiment(&*store, &config).await.unwrap();
    let model = MockTrainable;
    let store_for_logger = store.clone();
    let mut job = TuningJob::new(config, store.clone(), experiment_id.clone());

    let result = job
        .run(&model, &|run_id: &str| {
            Box::new(ExperimentMetricLogger::new(
                run_id.to_string(),
                store_for_logger.clone() as Arc<dyn ExperimentStore>,
            )) as Box<dyn MetricLogger>
        })
        .await
        .unwrap();

    // Each trial should have a logged metric in the experiment store.
    for trial in &result.all_results {
        let metrics = ExperimentStore::get_run_metrics(&*store, &trial.run_id)
            .await
            .unwrap();
        // The TuningJob logs the optimised metric; the ExperimentMetricLogger
        // also logs accuracy and loss from the mock model's train() method.
        // At minimum, the TuningJob logs one metric per trial.
        assert!(
            !metrics.is_empty(),
            "Run {} should have metrics, got none",
            trial.run_id
        );
    }

    // Verify we can find the best run through the experiment store.
    let best = store
        .best_run(&experiment_id, "accuracy", false)
        .await
        .unwrap();
    assert!(best.is_some(), "Should find a best run by accuracy");
}
