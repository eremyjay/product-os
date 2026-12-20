#![cfg(feature = "experiments")]
//! Integration tests for the experiment tracking module (SP5).
//!
//! These tests verify the full experiment lifecycle: creating experiments,
//! running training runs, logging metrics, and comparing results.

#![cfg(feature = "experiments")]

use std::collections::HashMap;
use std::sync::Arc;

use product_os_models::core::storage::ExperimentStore;
use product_os_models::core::traits::MetricLogger;
use product_os_models::experiments::comparison::{aggregate_metric, compare_runs};
use product_os_models::experiments::logger::ExperimentMetricLogger;
use product_os_models::experiments::memory_store::InMemoryExperimentStore;
use product_os_models::experiments::store::ExperimentStoreExt;
use product_os_models::experiments::types::{Experiment, MetricEntry, Run, RunStatus};

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64
}

fn make_experiment(id: &str, name: &str, model_kind: &str) -> Experiment {
    let now = now_ms();
    Experiment {
        id: id.to_string(),
        name: name.to_string(),
        description: Some(format!("Integration test experiment: {}", name)),
        model_kind_id: model_kind.to_string(),
        created_at: now,
        updated_at: now,
        tags: vec!["test".to_string(), "integration".to_string()],
    }
}

fn make_run(id: &str, experiment_id: &str, hp: serde_json::Value) -> Run {
    let now = now_ms();
    Run {
        id: id.to_string(),
        experiment_id: experiment_id.to_string(),
        status: RunStatus::Running,
        hyperparameters: hp,
        dataset_id: "iris".to_string(),
        preprocessing_pipeline_id: None,
        metrics: vec![],
        artifact_path: None,
        started_at: now,
        finished_at: None,
        error_message: None,
    }
}

// ---------------------------------------------------------------------------
// Tier 1: Unit / Fast tests
// ---------------------------------------------------------------------------

#[tokio::test]
async fn tier1_in_memory_store_crud_experiment() {
    let store = InMemoryExperimentStore::new();

    // Create
    let exp = make_experiment("exp-int-1", "CRUD Test", "linear-regression");
    let id = store.create_experiment_full(&exp).await.unwrap();
    assert_eq!(id, "exp-int-1");

    // Read
    let fetched = store.get_experiment("exp-int-1").await.unwrap().unwrap();
    assert_eq!(fetched.name, "CRUD Test");
    assert_eq!(fetched.model_kind_id, "linear-regression");
    assert!(fetched.description.is_some());
    assert_eq!(fetched.tags.len(), 2);

    // List
    let experiments = store.list_experiments().await.unwrap();
    assert_eq!(experiments.len(), 1);

    // Delete
    store.delete_experiment("exp-int-1").await.unwrap();
    let experiments = store.list_experiments().await.unwrap();
    assert!(experiments.is_empty());
}

#[tokio::test]
async fn tier1_in_memory_store_crud_run() {
    let store = InMemoryExperimentStore::new();

    let exp = make_experiment("exp-1", "Run Test", "logistic-regression");
    store.create_experiment_full(&exp).await.unwrap();

    // Create run
    let run = make_run(
        "run-1",
        "exp-1",
        serde_json::json!({"lr": 0.01, "epochs": 50}),
    );
    store.create_run_full(&run).await.unwrap();

    // Get run
    let fetched = store.get_run("run-1").await.unwrap().unwrap();
    assert_eq!(fetched.status, RunStatus::Running);
    assert_eq!(fetched.experiment_id, "exp-1");

    // Update status
    store
        .update_run_status("run-1", RunStatus::Completed, Some(now_ms()), None)
        .await
        .unwrap();

    let updated = store.get_run("run-1").await.unwrap().unwrap();
    assert_eq!(updated.status, RunStatus::Completed);
    assert!(updated.finished_at.is_some());

    // List runs
    let summaries = ExperimentStore::list_runs(&store, "exp-1").await.unwrap();
    assert_eq!(summaries.len(), 1);
}

#[tokio::test]
async fn tier1_in_memory_store_log_and_retrieve_metrics() {
    let store = InMemoryExperimentStore::new();

    store
        .create_experiment_full(&make_experiment("exp-1", "Metrics Test", "svm"))
        .await
        .unwrap();
    store
        .create_run_full(&make_run("run-1", "exp-1", serde_json::json!({})))
        .await
        .unwrap();

    // Log metrics at different steps
    for step in 0..10 {
        let loss = 1.0 - (step as f64 * 0.1);
        let acc = step as f64 * 0.1;
        ExperimentStore::log_metric(&store, "run-1", "loss", loss, step)
            .await
            .unwrap();
        ExperimentStore::log_metric(&store, "run-1", "accuracy", acc, step)
            .await
            .unwrap();
    }

    // Retrieve all metrics
    let all_metrics = ExperimentStore::get_run_metrics(&store, "run-1")
        .await
        .unwrap();
    assert_eq!(all_metrics.len(), 20); // 10 loss + 10 accuracy

    // Retrieve by name
    let loss_metrics = store
        .get_run_metrics_by_name("run-1", "loss")
        .await
        .unwrap();
    assert_eq!(loss_metrics.len(), 10);

    // Verify metric series ordering
    let loss_series = store.metric_series("run-1", "loss").await.unwrap();
    assert_eq!(loss_series.len(), 10);
    assert_eq!(loss_series[0], (0, 1.0));
    assert_eq!(loss_series[9], (9, 0.09999999999999998)); // ~0.1

    let acc_series = store.metric_series("run-1", "accuracy").await.unwrap();
    assert_eq!(acc_series.len(), 10);
    assert_eq!(acc_series[0], (0, 0.0));
    assert_eq!(acc_series[9], (9, 0.9));
}

#[tokio::test]
async fn tier1_metric_logger_writes_to_store() {
    let store = Arc::new(InMemoryExperimentStore::new());

    store
        .create_experiment_full(&make_experiment("exp-1", "Logger Test", "mlp"))
        .await
        .unwrap();
    store
        .create_run_full(&make_run("run-1", "exp-1", serde_json::json!({})))
        .await
        .unwrap();

    let logger = ExperimentMetricLogger::new("run-1".to_string(), store.clone());
    assert_eq!(logger.run_id(), "run-1");

    // Log individual metrics
    logger.log_metric("loss", 0.8, 1);
    logger.log_metric("loss", 0.5, 2);
    logger.log_metric("loss", 0.3, 3);

    // Log an epoch's worth of metrics
    let mut epoch_metrics = HashMap::new();
    epoch_metrics.insert("loss".to_string(), 0.2);
    epoch_metrics.insert("accuracy".to_string(), 0.85);
    logger.log_epoch(4, &epoch_metrics);

    // Log a message (should not panic)
    logger.log_message("Training epoch 4 complete");

    // Allow spawned tasks to complete
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;

    let all = ExperimentStore::get_run_metrics(&*store, "run-1")
        .await
        .unwrap();

    // 3 individual + 2 epoch = 5 metrics
    assert_eq!(all.len(), 5);

    let loss_count = all.iter().filter(|m| m.name == "loss").count();
    let acc_count = all.iter().filter(|m| m.name == "accuracy").count();
    assert_eq!(loss_count, 4); // 3 individual + 1 from epoch
    assert_eq!(acc_count, 1);
}

#[tokio::test]
async fn tier1_comparison_three_runs() {
    let store = InMemoryExperimentStore::new();

    store
        .create_experiment_full(&make_experiment(
            "exp-1",
            "Comparison Test",
            "random-forest",
        ))
        .await
        .unwrap();

    // Create three completed runs with different hyperparameters
    let configs = vec![
        ("run-1", serde_json::json!({"n_trees": 10, "max_depth": 5})),
        ("run-2", serde_json::json!({"n_trees": 50, "max_depth": 10})),
        (
            "run-3",
            serde_json::json!({"n_trees": 100, "max_depth": 15}),
        ),
    ];

    for (id, hp) in &configs {
        let mut run = make_run(id, "exp-1", hp.clone());
        run.status = RunStatus::Completed;
        run.finished_at = Some(run.started_at + 60_000);
        store.create_run_full(&run).await.unwrap();
    }

    // Log metrics -- run-2 has best loss, run-3 has best accuracy
    let metrics_data = vec![
        ("run-1", "loss", 0.5, "accuracy", 0.80),
        ("run-2", "loss", 0.2, "accuracy", 0.90),
        ("run-3", "loss", 0.3, "accuracy", 0.95),
    ];

    for (run_id, loss_name, loss_val, acc_name, acc_val) in &metrics_data {
        ExperimentStore::log_metric(&store, run_id, loss_name, *loss_val, 10)
            .await
            .unwrap();
        ExperimentStore::log_metric(&store, run_id, acc_name, *acc_val, 10)
            .await
            .unwrap();
    }

    let comparison = compare_runs(
        &store,
        "exp-1",
        &["loss".to_string(), "accuracy".to_string()],
    )
    .await
    .unwrap();

    // All three completed runs should be in the comparison
    assert_eq!(comparison.runs.len(), 3);

    // Best loss (minimize) = run-2 (0.2)
    let (best_loss_run, best_loss_val) = comparison.best_by_metric.get("loss").unwrap();
    assert_eq!(best_loss_run, "run-2");
    assert_eq!(*best_loss_val, 0.2);

    // Best accuracy (maximize) = run-3 (0.95)
    let (best_acc_run, best_acc_val) = comparison.best_by_metric.get("accuracy").unwrap();
    assert_eq!(best_acc_run, "run-3");
    assert_eq!(*best_acc_val, 0.95);

    // Each run should have final_metrics populated
    for run_summary in &comparison.runs {
        assert!(run_summary.final_metrics.contains_key("loss"));
        assert!(run_summary.final_metrics.contains_key("accuracy"));
        assert!(run_summary.training_time_secs >= 0.0);
    }
}

#[tokio::test]
async fn tier1_best_run_selection() {
    let store = InMemoryExperimentStore::new();

    store
        .create_experiment_full(&make_experiment("exp-1", "Best Run Test", "knn"))
        .await
        .unwrap();

    // Create completed runs
    for i in 1..=5 {
        let mut run = make_run(&format!("run-{}", i), "exp-1", serde_json::json!({"k": i}));
        run.status = RunStatus::Completed;
        run.finished_at = Some(run.started_at + 10_000);
        store.create_run_full(&run).await.unwrap();

        // Loss decreases, accuracy increases
        let loss = 1.0 - (i as f64 * 0.15);
        let acc = i as f64 * 0.15;
        ExperimentStore::log_metric(&store, &format!("run-{}", i), "loss", loss, 10)
            .await
            .unwrap();
        ExperimentStore::log_metric(&store, &format!("run-{}", i), "accuracy", acc, 10)
            .await
            .unwrap();
    }

    // Best by minimising loss
    let best_loss = store.best_run("exp-1", "loss", true).await.unwrap();
    assert!(best_loss.is_some());
    assert_eq!(best_loss.unwrap().id, "run-5"); // lowest loss

    // Best by maximising accuracy
    let best_acc = store.best_run("exp-1", "accuracy", false).await.unwrap();
    assert!(best_acc.is_some());
    assert_eq!(best_acc.unwrap().id, "run-5"); // highest accuracy
}

#[tokio::test]
async fn tier1_metric_aggregation() {
    let store = InMemoryExperimentStore::new();

    store
        .create_experiment_full(&make_experiment("exp-1", "Aggregation Test", "svm"))
        .await
        .unwrap();

    let loss_values = vec![0.2, 0.4, 0.6, 0.8, 1.0];
    for (i, loss) in loss_values.iter().enumerate() {
        let mut run = make_run(&format!("run-{}", i + 1), "exp-1", serde_json::json!({}));
        run.status = RunStatus::Completed;
        run.finished_at = Some(run.started_at + 5000);
        store.create_run_full(&run).await.unwrap();
        ExperimentStore::log_metric(&store, &format!("run-{}", i + 1), "loss", *loss, 10)
            .await
            .unwrap();
    }

    let agg = aggregate_metric(&store, "exp-1", "loss")
        .await
        .unwrap()
        .unwrap();

    assert_eq!(agg.count, 5);
    assert_eq!(agg.min, 0.2);
    assert_eq!(agg.max, 1.0);
    assert!((agg.mean - 0.6).abs() < 1e-10);
    assert!(agg.std_dev > 0.0);
}

// ---------------------------------------------------------------------------
// Tier 2: Integration / multi-step tests
// ---------------------------------------------------------------------------

#[tokio::test]
async fn tier2_full_experiment_lifecycle() {
    let store = Arc::new(InMemoryExperimentStore::new());

    // 1. Create an experiment
    let exp = make_experiment("exp-lifecycle", "Full Lifecycle", "linear-regression");
    store.create_experiment_full(&exp).await.unwrap();

    // 2. Start multiple runs with different hyperparameters
    let run_configs = vec![
        ("run-a", serde_json::json!({"lr": 0.01})),
        ("run-b", serde_json::json!({"lr": 0.001})),
        ("run-c", serde_json::json!({"lr": 0.1})),
    ];

    for (run_id, hp) in &run_configs {
        let run = make_run(run_id, "exp-lifecycle", hp.clone());
        store.create_run_full(&run).await.unwrap();
    }

    // 3. Simulate training with metric loggers
    for (run_id, _) in &run_configs {
        let logger = ExperimentMetricLogger::new(run_id.to_string(), store.clone());

        // Simulate 5 epochs
        for epoch in 0..5 {
            let base_loss = match *run_id {
                "run-a" => 0.8,
                "run-b" => 0.5,
                _ => 1.2,
            };
            let loss = base_loss * (1.0 - epoch as f64 * 0.15);
            let acc = 1.0 - loss;

            let mut metrics = HashMap::new();
            metrics.insert("loss".to_string(), loss);
            metrics.insert("accuracy".to_string(), acc);
            logger.log_epoch(epoch, &metrics);
        }
    }

    // Allow spawned tasks to complete
    tokio::time::sleep(std::time::Duration::from_millis(200)).await;

    // 4. Mark runs as completed
    for (run_id, _) in &run_configs {
        store
            .update_run_status(run_id, RunStatus::Completed, Some(now_ms()), None)
            .await
            .unwrap();
    }

    // 5. Verify metrics were logged
    for (run_id, _) in &run_configs {
        let metrics = ExperimentStore::get_run_metrics(&*store, run_id)
            .await
            .unwrap();
        assert_eq!(
            metrics.len(),
            10, // 5 epochs * 2 metrics each
            "Expected 10 metrics for {}, got {}",
            run_id,
            metrics.len()
        );
    }

    // 6. Compare runs
    let comparison = compare_runs(
        &*store,
        "exp-lifecycle",
        &["loss".to_string(), "accuracy".to_string()],
    )
    .await
    .unwrap();
    assert_eq!(comparison.runs.len(), 3);

    // Run-b (lr=0.001) should have the lowest final loss
    let (best_loss_run, _) = comparison.best_by_metric.get("loss").unwrap();
    assert_eq!(best_loss_run, "run-b");

    // 7. Get best run
    let best = store.best_run("exp-lifecycle", "loss", true).await.unwrap();
    assert!(best.is_some());
    assert_eq!(best.unwrap().id, "run-b");

    // 8. Aggregate metrics
    let agg = aggregate_metric(&*store, "exp-lifecycle", "loss")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(agg.count, 3);
    assert!(agg.min > 0.0);
    assert!(agg.max > agg.min);

    // 9. Clean up
    store.delete_experiment("exp-lifecycle").await.unwrap();
    assert!(store.list_experiments().await.unwrap().is_empty());
}

#[tokio::test]
async fn tier2_failed_run_excluded_from_comparison() {
    let store = InMemoryExperimentStore::new();

    store
        .create_experiment_full(&make_experiment("exp-fail", "Failed Run Test", "mlp"))
        .await
        .unwrap();

    // Successful run
    let mut success_run = make_run("run-ok", "exp-fail", serde_json::json!({"lr": 0.01}));
    success_run.status = RunStatus::Completed;
    success_run.finished_at = Some(success_run.started_at + 30_000);
    store.create_run_full(&success_run).await.unwrap();
    ExperimentStore::log_metric(&store, "run-ok", "loss", 0.3, 10)
        .await
        .unwrap();

    // Failed run
    let mut failed_run = make_run("run-fail", "exp-fail", serde_json::json!({"lr": 1.0}));
    failed_run.status = RunStatus::Failed;
    failed_run.finished_at = Some(failed_run.started_at + 5_000);
    failed_run.error_message = Some("Learning rate too high".to_string());
    store.create_run_full(&failed_run).await.unwrap();
    ExperimentStore::log_metric(&store, "run-fail", "loss", 999.0, 1)
        .await
        .unwrap();

    // Cancelled run
    let mut cancelled_run = make_run("run-cancel", "exp-fail", serde_json::json!({"lr": 0.5}));
    cancelled_run.status = RunStatus::Cancelled;
    store.create_run_full(&cancelled_run).await.unwrap();

    // Compare should only include the successful run
    let comparison = compare_runs(&store, "exp-fail", &["loss".to_string()])
        .await
        .unwrap();
    assert_eq!(comparison.runs.len(), 1);
    assert_eq!(comparison.runs[0].run_id, "run-ok");
}

#[tokio::test]
async fn tier2_multi_step_metric_series() {
    let store = InMemoryExperimentStore::new();

    store
        .create_experiment_full(&make_experiment("exp-series", "Series Test", "cnn"))
        .await
        .unwrap();
    store
        .create_run_full(&make_run("run-1", "exp-series", serde_json::json!({})))
        .await
        .unwrap();

    // Log a decreasing loss curve
    let expected: Vec<(usize, f64)> = (0..20)
        .map(|step| (step, 1.0 / (1.0 + step as f64)))
        .collect();

    for (step, value) in &expected {
        ExperimentStore::log_metric(&store, "run-1", "loss", *value, *step)
            .await
            .unwrap();
    }

    let series = store.metric_series("run-1", "loss").await.unwrap();
    assert_eq!(series.len(), 20);

    // Verify order and values
    for (i, (step, value)) in series.iter().enumerate() {
        assert_eq!(*step, expected[i].0);
        assert!((value - expected[i].1).abs() < 1e-10);
    }
}

// ---------------------------------------------------------------------------
// Type and serialization tests
// ---------------------------------------------------------------------------

#[test]
fn test_run_status_roundtrip() {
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
fn test_experiment_json_roundtrip() {
    let exp = make_experiment("exp-json", "JSON Test", "linear-regression");
    let json = serde_json::to_string_pretty(&exp).unwrap();
    let de: Experiment = serde_json::from_str(&json).unwrap();
    assert_eq!(de.id, "exp-json");
    assert_eq!(de.name, "JSON Test");
    assert_eq!(de.tags.len(), 2);
}

#[test]
fn test_run_json_roundtrip() {
    let mut run = make_run("run-json", "exp-1", serde_json::json!({"k": 5}));
    run.metrics.push(MetricEntry {
        name: "loss".to_string(),
        value: 0.42,
        step: 1,
        timestamp: now_ms(),
    });

    let json = serde_json::to_string_pretty(&run).unwrap();
    let de: Run = serde_json::from_str(&json).unwrap();
    assert_eq!(de.id, "run-json");
    assert_eq!(de.metrics.len(), 1);
    assert_eq!(de.metrics[0].name, "loss");
}
