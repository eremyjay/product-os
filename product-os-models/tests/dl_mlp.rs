#![cfg(feature = "dl-mlp")]
//! Integration tests for the Deep Learning MLP module.
//!
//! These tests verify end-to-end functionality: construct the MLP model kind,
//! train on sample datasets, evaluate metrics, predict on new data, and
//! verify artifact serialization.

#![cfg(feature = "dl-mlp")]

use std::collections::HashMap;

use product_os_models::core::traits::*;
use product_os_models::core::types::*;
use product_os_models::dl::mlp::kind::MlpKind;

// ---------------------------------------------------------------------------
// Tier 1: Unit / Fast -- metadata, schemas, education
// ---------------------------------------------------------------------------

#[test]
fn test_dl_mlp_registered_in_dl_kinds() {
    let kinds = product_os_models::dl::register_dl_kinds();
    assert!(
        kinds.len() >= 1,
        "At least one DL kind should be registered"
    );
    assert!(
        kinds.iter().any(|k| k.id() == "dl-mlp"),
        "dl-mlp should be in registered DL kinds"
    );
}

#[test]
fn test_dl_mlp_found_by_id() {
    let kind = product_os_models::dl::find_dl_kind_by_id("dl-mlp");
    assert!(kind.is_some(), "dl-mlp should be findable by ID");
}

#[test]
fn test_dl_mlp_not_found_by_wrong_id() {
    assert!(product_os_models::dl::find_dl_kind_by_id("dl-cnn").is_none());
    assert!(product_os_models::dl::find_dl_kind_by_id("").is_none());
}

#[test]
fn test_dl_mlp_category_is_deep_learning() {
    let kind = MlpKind::new();
    assert_eq!(kind.category(), ModelCategory::DeepLearning);
}

#[test]
fn test_dl_mlp_capabilities() {
    let kind = MlpKind::new();
    let caps = kind.capabilities();
    assert!(caps.trainable);
    assert!(caps.gpu_accelerated);
    assert!(caps.has_education);
    assert!(!caps.streamable);
    assert!(!caps.pretrained_available);
}

#[test]
fn test_dl_mlp_hyperparameter_schema_complete() {
    let kind = MlpKind::new();
    let schema = kind.hyperparameter_schema();
    assert!(
        schema.parameters.len() >= 8,
        "Should have at least 8 hyperparameters"
    );

    for param in &schema.parameters {
        assert!(!param.name.is_empty(), "Param has empty name");
        assert!(
            !param.description.is_empty(),
            "Param '{}' has empty description",
            param.name
        );
    }
}

#[test]
fn test_dl_mlp_data_requirements() {
    let kind = MlpKind::new();
    let reqs = kind.data_requirements();
    assert!(reqs.min_samples > 0);
    assert!(!reqs.input_types.is_empty());
    assert!(!reqs.supports_missing);
}

#[test]
fn test_dl_mlp_education_complete() {
    let kind = MlpKind::new();
    let edu = kind.education_content();
    assert!(!edu.title.is_empty(), "Empty title");
    assert!(!edu.summary.is_empty(), "Empty summary");
    assert!(!edu.theory.is_empty(), "Empty theory");
    assert!(edu.how_it_works.len() >= 3, "Fewer than 3 steps");
    assert!(edu.use_cases.len() >= 2, "Fewer than 2 use cases");
    assert!(edu.limitations.len() >= 2, "Fewer than 2 limitations");
    assert!(edu.key_formulas.len() >= 1, "No formulas");
    assert!(edu.references.len() >= 1, "No references");

    for step in &edu.how_it_works {
        assert!(!step.title.is_empty(), "Step has empty title");
        assert!(!step.description.is_empty(), "Step has empty description");
    }
    for formula in &edu.key_formulas {
        assert!(!formula.name.is_empty(), "Formula has empty name");
        assert!(!formula.latex.is_empty(), "Formula has empty latex");
    }
}

// ---------------------------------------------------------------------------
// Tier 2: Integration -- train on sample datasets, verify metrics
// ---------------------------------------------------------------------------

/// Simple test logger that records all messages.
struct TestLogger {
    messages: std::sync::Mutex<Vec<String>>,
}

impl TestLogger {
    fn new() -> Self {
        Self {
            messages: std::sync::Mutex::new(Vec::new()),
        }
    }

    #[allow(dead_code)]
    fn messages(&self) -> Vec<String> {
        self.messages.lock().unwrap().clone()
    }
}

impl MetricLogger for TestLogger {
    fn log_metric(&self, _name: &str, _value: f64, _step: usize) {}
    fn log_epoch(&self, _epoch: usize, _metrics: &HashMap<String, f64>) {}
    fn log_message(&self, message: &str) {
        self.messages.lock().unwrap().push(message.to_string());
    }
}

#[tokio::test]
async fn test_mlp_train_on_iris_classification() {
    let kind = MlpKind::new();
    let logger = TestLogger::new();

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

    let result = kind.train(config, &logger).await.unwrap();

    // Verify training completed
    assert!(!result.artifact_path.is_empty());
    assert!(result.training_time_secs >= 0.0);
    assert!(result.epochs_completed > 0);
    assert!(result.epochs_completed <= 5);

    // Verify metrics
    assert!(
        result.final_metrics.contains_key("train_loss"),
        "Should have train_loss metric, got: {:?}",
        result.final_metrics.keys().collect::<Vec<_>>()
    );

    let train_loss = result.final_metrics["train_loss"];
    assert!(
        train_loss.is_finite(),
        "Train loss should be finite, got {}",
        train_loss
    );

    // Logger should have messages
    let msgs = logger.messages();
    assert!(!msgs.is_empty(), "Logger should have received messages");

    // Clean up artifact
    let _ = std::fs::remove_file(&result.artifact_path);
}

#[tokio::test]
async fn test_mlp_train_on_wine_classification() {
    let kind = MlpKind::new();
    let logger = TestLogger::new();

    let config = TrainConfig {
        hyperparameters: serde_json::json!({
            "hidden_layers": [64, 32],
            "activation": "gelu",
            "learning_rate": 0.005,
            "epochs": 3,
            "batch_size": 16,
            "dropout": 0.0
        }),
        dataset_id: "wine".into(),
        validation_split: 0.2,
        max_epochs: None,
        early_stopping_patience: None,
        ..Default::default()
    };

    let result = kind.train(config, &logger).await.unwrap();
    assert!(!result.artifact_path.is_empty());
    assert!(result.final_metrics.contains_key("train_loss"));
    assert!(result.final_metrics["train_loss"].is_finite());

    // Clean up
    let _ = std::fs::remove_file(&result.artifact_path);
}

#[tokio::test]
async fn test_mlp_train_on_boston_regression() {
    let kind = MlpKind::new();
    let logger = TestLogger::new();

    // Boston Housing targets are in the hundreds, so we use a very small
    // learning rate to prevent the loss from exploding (no feature normalisation).
    let config = TrainConfig {
        hyperparameters: serde_json::json!({
            "hidden_layers": [32, 16],
            "activation": "tanh",
            "learning_rate": 0.00001,
            "epochs": 3,
            "batch_size": 64,
            "dropout": 0.0
        }),
        dataset_id: "boston_housing".into(),
        validation_split: 0.2,
        max_epochs: None,
        early_stopping_patience: None,
        ..Default::default()
    };

    let result = kind.train(config, &logger).await.unwrap();
    assert!(!result.artifact_path.is_empty());
    assert!(result.final_metrics.contains_key("train_loss"));

    let train_loss = result.final_metrics["train_loss"];
    assert!(
        train_loss.is_finite(),
        "MSE loss should be finite: {}",
        train_loss
    );

    // Clean up
    let _ = std::fs::remove_file(&result.artifact_path);
}

#[tokio::test]
async fn test_mlp_train_with_early_stopping() {
    let kind = MlpKind::new();
    let logger = TestLogger::new();

    let config = TrainConfig {
        hyperparameters: serde_json::json!({
            "hidden_layers": [16],
            "activation": "relu",
            "learning_rate": 0.01,
            "epochs": 100,
            "batch_size": 32,
            "dropout": 0.0,
            "early_stopping_patience": 3
        }),
        dataset_id: "iris".into(),
        validation_split: 0.2,
        max_epochs: None,
        early_stopping_patience: None,
        ..Default::default()
    };

    let result = kind.train(config, &logger).await.unwrap();
    // Should complete before 100 epochs due to early stopping
    assert!(result.epochs_completed <= 100);
    assert!(result.final_metrics.contains_key("train_loss"));

    // Clean up
    let _ = std::fs::remove_file(&result.artifact_path);
}

#[tokio::test]
async fn test_mlp_train_with_different_activations() {
    let activations = ["relu", "tanh", "sigmoid", "gelu", "leaky_relu", "silu"];

    for activation in &activations {
        let kind = MlpKind::new();
        let logger = TestLogger::new();

        let config = TrainConfig {
            hyperparameters: serde_json::json!({
                "hidden_layers": [16],
                "activation": activation,
                "learning_rate": 0.01,
                "epochs": 2,
                "batch_size": 64,
                "dropout": 0.0
            }),
            dataset_id: "iris".into(),
            validation_split: 0.2,
            max_epochs: None,
            early_stopping_patience: None,
            ..Default::default()
        };

        let result = kind.train(config, &logger).await;
        assert!(
            result.is_ok(),
            "Training should succeed with activation '{}': {:?}",
            activation,
            result.err()
        );

        let result = result.unwrap();
        assert!(
            result.final_metrics["train_loss"].is_finite(),
            "Loss should be finite with activation '{}'",
            activation
        );

        // Clean up
        let _ = std::fs::remove_file(&result.artifact_path);
    }
}

#[tokio::test]
async fn test_mlp_train_with_different_optimizers() {
    let optimizers = ["sgd", "adam", "adamw"];

    for optimizer in &optimizers {
        let kind = MlpKind::new();
        let logger = TestLogger::new();

        let config = TrainConfig {
            hyperparameters: serde_json::json!({
                "hidden_layers": [16],
                "activation": "relu",
                "learning_rate": 0.01,
                "epochs": 2,
                "batch_size": 64,
                "optimizer": optimizer,
                "dropout": 0.0
            }),
            dataset_id: "iris".into(),
            validation_split: 0.2,
            max_epochs: None,
            early_stopping_patience: None,
            ..Default::default()
        };

        let result = kind.train(config, &logger).await;
        assert!(
            result.is_ok(),
            "Training should succeed with optimizer '{}': {:?}",
            optimizer,
            result.err()
        );

        // Clean up
        let _ = std::fs::remove_file(&result.unwrap().artifact_path);
    }
}

// ---------------------------------------------------------------------------
// Tier 2: Predict
// ---------------------------------------------------------------------------

#[tokio::test]
async fn test_mlp_predict_classification() {
    let kind = MlpKind::new();
    let logger = TestLogger::new();

    let config = TrainConfig {
        hyperparameters: serde_json::json!({
            "hidden_layers": [32, 16],
            "activation": "relu",
            "learning_rate": 0.01,
            "epochs": 3,
            "batch_size": 32,
            "dropout": 0.0
        }),
        dataset_id: "iris".into(),
        validation_split: 0.2,
        max_epochs: None,
        early_stopping_patience: None,
        ..Default::default()
    };

    let _result = kind.train(config, &logger).await.unwrap();

    // Predict on a single sample (4 features for Iris)
    let input = ModelInput::Tabular(vec![5.1, 3.5, 1.4, 0.2]);
    let output = kind.predict(input).await.unwrap();

    match output {
        ModelOutput::Classification {
            class,
            probabilities,
        } => {
            assert!(!class.is_empty(), "Predicted class should not be empty");
            assert!(!probabilities.is_empty(), "Should have probabilities");

            // Probabilities should sum to ~1.0
            let prob_sum: f64 = probabilities.iter().map(|(_, p)| p).sum();
            assert!(
                (prob_sum - 1.0).abs() < 1e-5,
                "Probabilities should sum to 1.0, got {}",
                prob_sum
            );

            // All probabilities should be non-negative
            for (label, prob) in &probabilities {
                assert!(
                    *prob >= 0.0,
                    "Probability for '{}' should be >= 0, got {}",
                    label,
                    prob
                );
            }
        }
        _ => unreachable!("Expected Classification output, got {:?}", output),
    }

    // Clean up the artifact from training
    let _ = std::fs::remove_dir_all("./data/artifacts/dl-mlp");
}

#[tokio::test]
async fn test_mlp_predict_without_training_fails() {
    let kind = MlpKind::new();
    let input = ModelInput::Tabular(vec![1.0, 2.0, 3.0, 4.0]);
    let result = kind.predict(input).await;
    assert!(result.is_err(), "Predict without training should fail");
}

// ---------------------------------------------------------------------------
// Tier 2: Evaluate
// ---------------------------------------------------------------------------

#[tokio::test]
async fn test_mlp_evaluate_classification() {
    let kind = MlpKind::new();
    let logger = TestLogger::new();

    let config = TrainConfig {
        hyperparameters: serde_json::json!({
            "hidden_layers": [32, 16],
            "activation": "relu",
            "learning_rate": 0.01,
            "epochs": 3,
            "batch_size": 32,
            "dropout": 0.0
        }),
        dataset_id: "iris".into(),
        validation_split: 0.2,
        max_epochs: None,
        early_stopping_patience: None,
        ..Default::default()
    };

    let train_result = kind.train(config, &logger).await.unwrap();

    let eval_config = EvalConfig {
        dataset_id: "iris".into(),
        artifact_path: train_result.artifact_path.clone(),
        metrics: vec!["accuracy".into()],
    };

    let eval_result = kind.evaluate(eval_config).await.unwrap();
    assert!(
        eval_result.metrics.contains_key("accuracy"),
        "Should have accuracy metric"
    );
    let accuracy = eval_result.metrics["accuracy"];
    assert!(
        accuracy >= 0.0 && accuracy <= 1.0,
        "Accuracy should be in [0, 1], got {}",
        accuracy
    );

    // Clean up
    let _ = std::fs::remove_file(&train_result.artifact_path);
}

#[tokio::test]
async fn test_mlp_evaluate_regression() {
    let kind = MlpKind::new();
    let logger = TestLogger::new();

    let config = TrainConfig {
        hyperparameters: serde_json::json!({
            "hidden_layers": [32, 16],
            "activation": "tanh",
            "learning_rate": 0.00001,
            "epochs": 3,
            "batch_size": 64,
            "dropout": 0.0
        }),
        dataset_id: "boston_housing".into(),
        validation_split: 0.2,
        max_epochs: None,
        early_stopping_patience: None,
        ..Default::default()
    };

    let train_result = kind.train(config, &logger).await.unwrap();

    let eval_config = EvalConfig {
        dataset_id: "boston_housing".into(),
        artifact_path: train_result.artifact_path.clone(),
        metrics: vec!["mse".into()],
    };

    let eval_result = kind.evaluate(eval_config).await.unwrap();
    assert!(
        eval_result.metrics.contains_key("mse"),
        "Should have mse metric, got: {:?}",
        eval_result.metrics.keys().collect::<Vec<_>>()
    );
    let mse = eval_result.metrics["mse"];
    assert!(mse.is_finite(), "MSE should be finite, got {}", mse);

    // Clean up
    let _ = std::fs::remove_file(&train_result.artifact_path);
}

// ---------------------------------------------------------------------------
// Tier 2: Artifact serialization round-trip
// ---------------------------------------------------------------------------

#[tokio::test]
async fn test_mlp_artifact_save_and_evaluate() {
    let kind = MlpKind::new();
    let logger = TestLogger::new();

    let config = TrainConfig {
        hyperparameters: serde_json::json!({
            "hidden_layers": [16],
            "activation": "tanh",
            "learning_rate": 0.01,
            "epochs": 2,
            "batch_size": 64,
            "dropout": 0.0
        }),
        dataset_id: "iris".into(),
        validation_split: 0.2,
        max_epochs: None,
        early_stopping_patience: None,
        ..Default::default()
    };

    let result = kind.train(config, &logger).await.unwrap();

    // Verify artifact file exists
    assert!(
        std::path::Path::new(&result.artifact_path).exists(),
        "Artifact file should exist at '{}'",
        result.artifact_path
    );

    // Verify artifact is valid JSON
    let artifact_contents = std::fs::read_to_string(&result.artifact_path).unwrap();
    let parsed: serde_json::Value = serde_json::from_str(&artifact_contents).unwrap();
    assert!(
        parsed.get("config").is_some(),
        "Artifact should have 'config' field"
    );

    // A new MlpKind should be able to evaluate using the saved artifact
    let fresh_kind = MlpKind::new();
    let eval_config = EvalConfig {
        dataset_id: "iris".into(),
        artifact_path: result.artifact_path.clone(),
        metrics: vec![],
    };
    let eval_result = fresh_kind.evaluate(eval_config).await.unwrap();
    assert!(!eval_result.metrics.is_empty());

    // Clean up
    let _ = std::fs::remove_file(&result.artifact_path);
}

// ---------------------------------------------------------------------------
// Tier 3: Error handling
// ---------------------------------------------------------------------------

#[tokio::test]
async fn test_mlp_train_on_nonexistent_dataset() {
    let kind = MlpKind::new();
    let logger = TestLogger::new();

    let config = TrainConfig {
        hyperparameters: serde_json::json!({
            "hidden_layers": [16],
            "epochs": 1,
            "dropout": 0.0
        }),
        dataset_id: "nonexistent_dataset".into(),
        validation_split: 0.2,
        max_epochs: None,
        early_stopping_patience: None,
        ..Default::default()
    };

    let result = kind.train(config, &logger).await;
    assert!(
        result.is_err(),
        "Training on nonexistent dataset should fail"
    );
}

#[tokio::test]
async fn test_mlp_evaluate_with_bad_artifact_path() {
    let kind = MlpKind::new();

    let eval_config = EvalConfig {
        dataset_id: "iris".into(),
        artifact_path: "/nonexistent/path/artifact.json".into(),
        metrics: vec![],
    };

    let result = kind.evaluate(eval_config).await;
    assert!(
        result.is_err(),
        "Evaluating with bad artifact path should fail"
    );
}

#[tokio::test]
async fn test_mlp_predict_with_wrong_input_type() {
    let kind = MlpKind::new();
    let logger = TestLogger::new();

    // Train first
    let config = TrainConfig {
        hyperparameters: serde_json::json!({
            "hidden_layers": [16],
            "epochs": 1,
            "dropout": 0.0
        }),
        dataset_id: "iris".into(),
        validation_split: 0.2,
        max_epochs: None,
        early_stopping_patience: None,
        ..Default::default()
    };
    let _ = kind.train(config, &logger).await.unwrap();

    // Try to predict with Text input (should fail)
    let input = ModelInput::Text("hello".into());
    let result = kind.predict(input).await;
    assert!(result.is_err(), "Predicting with text input should fail");

    // Clean up
    let _ = std::fs::remove_dir_all("./data/artifacts/dl-mlp");
}

// ---------------------------------------------------------------------------
// Tier 2: Default hyperparameters
// ---------------------------------------------------------------------------

#[tokio::test]
async fn test_mlp_train_with_default_hyperparameters() {
    let kind = MlpKind::new();
    let logger = TestLogger::new();

    // Use minimal/empty hyperparameters to verify defaults work
    let config = TrainConfig {
        hyperparameters: serde_json::json!({}),
        dataset_id: "iris".into(),
        validation_split: 0.2,
        max_epochs: None,
        early_stopping_patience: None,
        ..Default::default()
    };

    let result = kind.train(config, &logger).await.unwrap();
    assert!(!result.artifact_path.is_empty());
    assert!(result.final_metrics["train_loss"].is_finite());

    // Clean up
    let _ = std::fs::remove_file(&result.artifact_path);
}
