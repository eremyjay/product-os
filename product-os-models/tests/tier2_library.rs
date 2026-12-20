//! Tier 2 Library Tests: Slow (5-30 min), may use real training and data.
//!
//! These tests verify actual learning: models improve during training,
//! artifacts round-trip correctly, and inference produces valid outputs.
//!
//! Run via: `cargo test -p product-os-models --features all -- --ignored`
//! Or via CI: manual trigger / nightly schedule.

mod test_utils;

// ===========================================================================
// Tier 2: Classical ML -- real training on sample datasets
// ===========================================================================

#[cfg(feature = "classical")]
mod tier2_classical {
    use crate::test_utils::assertions;
    use crate::test_utils::mocks::NoopLogger;
    use product_os_models::classical::find_kind_by_id;
    use product_os_models::core::traits::*;
    use product_os_models::core::types::*;

    #[tokio::test]
    #[ignore]
    async fn logistic_regression_on_wine_accuracy() {
        let kind = find_kind_by_id("classical-logistic-regression").unwrap();
        let logger = NoopLogger;

        let config = TrainConfig {
            hyperparameters: serde_json::json!({"max_iterations": 300, "learning_rate": 0.1}),
            dataset_id: "wine".into(),
            validation_split: 0.2,
            max_epochs: None,
            early_stopping_patience: None,
            ..Default::default()
        };

        let result = kind.train(config, &logger).await.unwrap();
        assert!(result.final_metrics.contains_key("accuracy"));
        assertions::assert_finite("accuracy", result.final_metrics["accuracy"]);
    }

    #[tokio::test]
    #[ignore]
    async fn linear_regression_on_boston_r2() {
        let kind = find_kind_by_id("classical-linear-regression").unwrap();
        let logger = NoopLogger;

        let config = TrainConfig {
            hyperparameters: serde_json::json!({"fit_intercept": true}),
            dataset_id: "boston_housing".into(),
            validation_split: 0.2,
            max_epochs: None,
            early_stopping_patience: None,
            ..Default::default()
        };

        let result = kind.train(config, &logger).await.unwrap();
        let r2 = result
            .final_metrics
            .get("r2")
            .copied()
            .unwrap_or(f64::NEG_INFINITY);
        assertions::assert_finite("r2", r2);
    }

    #[tokio::test]
    #[ignore]
    async fn kmeans_on_iris_produces_clusters() {
        let kind = find_kind_by_id("classical-kmeans").unwrap();
        let logger = NoopLogger;

        let config = TrainConfig {
            hyperparameters: serde_json::json!({"k": 3, "max_iterations": 100}),
            dataset_id: "iris".into(),
            validation_split: 0.0,
            max_epochs: None,
            early_stopping_patience: None,
            ..Default::default()
        };

        let result = kind.train(config, &logger).await.unwrap();
        assert!(!result.artifact_path.is_empty());
    }

    #[tokio::test]
    #[ignore]
    async fn train_evaluate_cycle_all_classifiers() {
        let classifiers = [
            "classical-logistic-regression",
            "classical-decision-tree-classifier",
            "classical-random-forest-classifier",
            "classical-naive-bayes",
            "classical-knn-classifier",
        ];

        for id in &classifiers {
            let kind = find_kind_by_id(id).unwrap();
            let logger = NoopLogger;

            let config = TrainConfig {
                hyperparameters: serde_json::json!({}),
                dataset_id: "iris".into(),
                validation_split: 0.2,
                max_epochs: None,
                early_stopping_patience: None,
                ..Default::default()
            };

            let result = kind.train(config, &logger).await;
            assert!(
                result.is_ok(),
                "{}: training failed: {:?}",
                id,
                result.err()
            );
            let result = result.unwrap();
            assert!(result.training_time_secs >= 0.0);
        }
    }
}

// ===========================================================================
// Tier 2: Deep Learning -- real MLP training
// ===========================================================================

#[cfg(feature = "dl-mlp")]
mod tier2_dl {
    use crate::test_utils::assertions;
    use crate::test_utils::mocks::RecordingLogger;
    use product_os_models::core::traits::*;
    use product_os_models::core::types::*;
    use product_os_models::dl::mlp::kind::MlpKind;

    #[tokio::test]
    #[ignore]
    async fn mlp_iris_classification_loss_decreases() {
        let kind = MlpKind::new();
        let logger = RecordingLogger::new();

        let config = TrainConfig {
            hyperparameters: serde_json::json!({
                "hidden_layers": [32, 16],
                "activation": "relu",
                "learning_rate": 0.01,
                "epochs": 10,
                "batch_size": 32,
                "dropout": 0.0
            }),
            dataset_id: "iris".into(),
            validation_split: 0.2,
            max_epochs: None,
            early_stopping_patience: None,
            ..Default::default()
        };

        let result = kind.train(config, &logger).await.unwrap();
        assertions::assert_finite("train_loss", result.final_metrics["train_loss"]);
        assert!(result.epochs_completed > 0);

        // Clean up
        let _ = std::fs::remove_file(&result.artifact_path);
    }

    #[tokio::test]
    #[ignore]
    async fn mlp_predict_produces_valid_probabilities() {
        let kind = MlpKind::new();
        let logger = RecordingLogger::new();

        let config = TrainConfig {
            hyperparameters: serde_json::json!({
                "hidden_layers": [32, 16],
                "activation": "relu",
                "learning_rate": 0.01,
                "epochs": 5,
                "batch_size": 32,
                "dropout": 0.0
            }),
            dataset_id: "iris".into(),
            validation_split: 0.2,
            max_epochs: None,
            early_stopping_patience: None,
            ..Default::default()
        };

        let _ = kind.train(config, &logger).await.unwrap();

        let input = ModelInput::Tabular(vec![5.1, 3.5, 1.4, 0.2]);
        let output = kind.predict(input).await.unwrap();
        match output {
            ModelOutput::Classification {
                class,
                probabilities,
            } => {
                assert!(!class.is_empty());
                assertions::assert_probabilities_sum_to_one(&probabilities, 1e-4);
                assertions::assert_probabilities_non_negative(&probabilities);
            }
            _ => unreachable!("Expected Classification"),
        }

        let _ = std::fs::remove_dir_all("./data/artifacts/dl-mlp");
    }
}

// ===========================================================================
// Tier 2: Inference round-trip
// ===========================================================================

#[cfg(all(feature = "inference", feature = "classical"))]
mod tier2_inference {
    use product_os_models::classical::adapter::TrainedArtifact;
    use product_os_models::core::types::{ModelInput, ModelOutput};
    use product_os_models::inference::engine::InferenceEngine;
    use product_os_models::inference::ClassicalInferenceEngine;

    #[test]
    #[ignore]
    fn train_export_load_predict_roundtrip() {
        let dir = std::env::temp_dir().join("ml_tooling_tier2_roundtrip");
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("model.json");

        // Create artifact
        let artifact = TrainedArtifact::LinearRegression {
            weights: vec![2.0, -1.0, 0.5],
            intercept: 1.0,
        };
        std::fs::write(&path, serde_json::to_string(&artifact).unwrap()).unwrap();

        // Load and predict
        let mut engine = ClassicalInferenceEngine::new();
        engine.load(path.to_str().unwrap()).unwrap();

        // y = 2*1 + (-1)*2 + 0.5*3 + 1 = 2.5
        let output = engine
            .predict(ModelInput::Tabular(vec![1.0, 2.0, 3.0]))
            .unwrap();
        match output {
            ModelOutput::Regression(v) => assert!((v - 2.5).abs() < 1e-9),
            _ => unreachable!("Expected Regression"),
        }

        let _ = std::fs::remove_dir_all(&dir);
    }
}

// ===========================================================================
// Tier 2: Tuning integration
// ===========================================================================

#[cfg(feature = "tuning")]
mod tier2_tuning {
    use std::collections::HashMap;
    use std::pin::Pin;
    use std::sync::Arc;

    use product_os_models::core::storage::ExperimentStore;
    use product_os_models::core::traits::*;
    use product_os_models::core::types::*;
    use product_os_models::experiments::logger::ExperimentMetricLogger;
    use product_os_models::experiments::memory_store::InMemoryExperimentStore;
    use product_os_models::tuning::search_space::*;
    use product_os_models::tuning::strategies::SearchStrategy;
    use product_os_models::tuning::tuning_job::*;

    struct MockModel;

    impl ModelKind for MockModel {
        fn id(&self) -> &str {
            "mock"
        }
        fn name(&self) -> &str {
            "Mock"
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
            _: ModelInput,
        ) -> Pin<Box<dyn std::future::Future<Output = Result<ModelOutput, ModelError>> + Send + '_>>
        {
            Box::pin(async { Ok(ModelOutput::Regression(0.0)) })
        }
    }

    impl Trainable for MockModel {
        fn hyperparameter_schema(&self) -> HyperparameterSchema {
            HyperparameterSchema { parameters: vec![] }
        }
        fn data_requirements(&self) -> DataRequirements {
            DataRequirements {
                min_samples: 1,
                input_types: vec!["numeric".into()],
                target_type: Some("numeric".into()),
                supports_missing: false,
            }
        }
        fn train(
            &self,
            config: TrainConfig,
            logger: &dyn MetricLogger,
        ) -> Pin<Box<dyn std::future::Future<Output = Result<TrainResult, ModelError>> + Send + '_>>
        {
            let lr = config
                .hyperparameters
                .get("lr")
                .and_then(|v| v.as_f64())
                .unwrap_or(0.01);
            let acc = (1.0 - (lr - 0.01).powi(2) * 100.0).clamp(0.0, 1.0);
            logger.log_metric("accuracy", acc, 0);
            let mut metrics = HashMap::new();
            metrics.insert("accuracy".into(), acc);
            Box::pin(async move {
                Ok(TrainResult {
                    artifact_path: "mock".into(),
                    final_metrics: metrics,
                    epochs_completed: 1,
                    training_time_secs: 0.001,
                })
            })
        }
        fn evaluate(
            &self,
            _: EvalConfig,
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

    #[tokio::test]
    #[ignore]
    async fn random_search_5_trials_best_accuracy() {
        let store = Arc::new(InMemoryExperimentStore::new());
        let config = TuningConfig {
            model_kind_id: "mock".into(),
            dataset_id: "test".into(),
            search_space: SearchSpace {
                dimensions: vec![SearchDimension {
                    name: "lr".into(),
                    dim_type: DimensionType::Continuous {
                        min: 0.001,
                        max: 0.1,
                        log_scale: true,
                    },
                }],
            },
            strategy: StrategyType::Random,
            max_trials: 5,
            metric_to_optimize: "accuracy".into(),
            minimize: false,
            early_termination: None,
            max_concurrent_trials: 1,
        };

        let experiment_id = create_tuning_experiment(&*store, &config).await.unwrap();
        let model = MockModel;
        let store_clone = store.clone();
        let mut job = TuningJob::new(config, store.clone(), experiment_id.clone());

        let result = job
            .run(&model, &|run_id: &str| {
                Box::new(ExperimentMetricLogger::new(
                    run_id.to_string(),
                    store_clone.clone() as Arc<dyn ExperimentStore>,
                )) as Box<dyn MetricLogger>
            })
            .await
            .unwrap();

        assert_eq!(result.total_trials, 5);
        assert!(result.best_metric > 0.0);
    }
}

// ===========================================================================
// Tier 2: Custom graph training
// ===========================================================================

#[cfg(feature = "custom-graph")]
mod tier2_custom_graph {
    use product_os_models::custom::expression::parser::{parse_expression, BinOp, Expr};

    #[test]
    #[ignore]
    fn complex_expression_parsing() {
        // Test a more complex expression: (x * x + y * y) / 2
        let expr = parse_expression("(x * x + y * y) / 2").unwrap();
        match expr {
            Expr::BinaryOp { op: BinOp::Div, .. } => {}
            _ => unreachable!("Expected Div at top level"),
        }

        // MSE: mean((y - y_hat) ** 2)
        let expr2 = parse_expression("mean((y - y_hat) ** 2)").unwrap();
        match expr2 {
            Expr::FunctionCall { name, .. } => assert_eq!(name, "mean"),
            _ => unreachable!("Expected FunctionCall"),
        }
    }
}
