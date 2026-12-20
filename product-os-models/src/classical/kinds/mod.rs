//! Classical ML algorithm implementations.
//!
//! Each sub-module defines a factory function that returns a configured
//! [`ClassicalModelKind`](super::adapter::ClassicalModelKind) with the correct hyperparameter schema, data
//! requirements, and education content.
//!
//! The [`train_algorithm`] and [`evaluate_algorithm`] functions dispatch
//! to the appropriate algorithm implementation.

pub mod adaboost;
pub mod arima;
pub mod bayesian_regression;
pub mod dbscan;
pub mod decision_tree;
pub mod elasticnet;
pub mod gaussian_mixture;
pub mod gradient_boosting;
pub mod isolation_forest;
pub mod kmeans;
pub mod knn;
pub mod linear_regression;
pub mod logistic_regression;
pub mod naive_bayes;
pub mod pca;
pub mod random_forest;
pub mod spectral_clustering;
pub mod svm;
pub mod tsne;
pub mod umap;

use std::collections::HashMap;

use super::adapter::{ClassicalAlgorithm, TrainedArtifact};
use crate::core::types::{ModelError, ModelOutput};

// Re-export factory functions
pub use adaboost::{adaboost_classifier_kind, adaboost_regressor_kind};
pub use arima::arima_kind;
pub use bayesian_regression::{bayesian_linear_regression_kind, bayesian_logistic_regression_kind};
pub use dbscan::dbscan_kind;
pub use decision_tree::{decision_tree_classifier_kind, decision_tree_regressor_kind};
pub use elasticnet::elasticnet_kind;
pub use gaussian_mixture::gaussian_mixture_kind;
pub use gradient_boosting::{gradient_boosting_classifier_kind, gradient_boosting_regressor_kind};
pub use isolation_forest::isolation_forest_kind;
pub use kmeans::kmeans_kind;
pub use knn::{knn_classifier_kind, knn_regressor_kind};
pub use linear_regression::linear_regression_kind;
pub use logistic_regression::logistic_regression_kind;
pub use naive_bayes::naive_bayes_kind;
pub use pca::pca_kind;
pub use random_forest::{random_forest_classifier_kind, random_forest_regressor_kind};
pub use spectral_clustering::spectral_clustering_kind;
pub use svm::{svm_classifier_kind, svm_regressor_kind};
pub use tsne::tsne_kind;
pub use umap::umap_kind;

// ---------------------------------------------------------------------------
// Training dispatch
// ---------------------------------------------------------------------------

/// Train the specified algorithm on the given data and return a serialisable artifact.
pub fn train_algorithm(
    algorithm: ClassicalAlgorithm,
    x_train: &[Vec<f64>],
    y_train: &[String],
    hyperparams: &serde_json::Value,
) -> Result<TrainedArtifact, ModelError> {
    match algorithm {
        ClassicalAlgorithm::LinearRegression => {
            linear_regression::train(x_train, y_train, hyperparams)
        }
        ClassicalAlgorithm::LogisticRegression => {
            logistic_regression::train(x_train, y_train, hyperparams)
        }
        ClassicalAlgorithm::DecisionTreeClassifier => {
            decision_tree::train_classifier(x_train, y_train, hyperparams)
        }
        ClassicalAlgorithm::DecisionTreeRegressor => {
            decision_tree::train_regressor(x_train, y_train, hyperparams)
        }
        ClassicalAlgorithm::RandomForestClassifier => {
            random_forest::train_classifier(x_train, y_train, hyperparams)
        }
        ClassicalAlgorithm::RandomForestRegressor => {
            random_forest::train_regressor(x_train, y_train, hyperparams)
        }
        ClassicalAlgorithm::GradientBoostingClassifier => {
            gradient_boosting::train_classifier(x_train, y_train, hyperparams)
        }
        ClassicalAlgorithm::GradientBoostingRegressor => {
            gradient_boosting::train_regressor(x_train, y_train, hyperparams)
        }
        ClassicalAlgorithm::AdaBoostClassifier => {
            adaboost::train_classifier(x_train, y_train, hyperparams)
        }
        ClassicalAlgorithm::AdaBoostRegressor => {
            adaboost::train_regressor(x_train, y_train, hyperparams)
        }
        ClassicalAlgorithm::SvmClassifier => svm::train_classifier(x_train, y_train, hyperparams),
        ClassicalAlgorithm::SvmRegressor => svm::train_regressor(x_train, y_train, hyperparams),
        ClassicalAlgorithm::KMeans => kmeans::train(x_train, hyperparams),
        ClassicalAlgorithm::Dbscan => dbscan::train(x_train, hyperparams),
        ClassicalAlgorithm::GaussianNaiveBayes => naive_bayes::train(x_train, y_train, hyperparams),
        ClassicalAlgorithm::ElasticNet => elasticnet::train(x_train, y_train, hyperparams),
        ClassicalAlgorithm::KnnClassifier => knn::train_classifier(x_train, y_train, hyperparams),
        ClassicalAlgorithm::KnnRegressor => knn::train_regressor(x_train, y_train, hyperparams),
        ClassicalAlgorithm::Pca => pca::train(x_train, hyperparams),
        ClassicalAlgorithm::GaussianMixture => gaussian_mixture::train(x_train, hyperparams),
        ClassicalAlgorithm::IsolationForest => isolation_forest::train(x_train, hyperparams),
        ClassicalAlgorithm::SpectralClustering => spectral_clustering::train(x_train, hyperparams),
        ClassicalAlgorithm::Tsne => tsne::train(x_train, hyperparams),
        ClassicalAlgorithm::Umap => umap::train(x_train, hyperparams),
        ClassicalAlgorithm::Arima => arima::train(x_train, hyperparams),
        ClassicalAlgorithm::BayesianLinearRegression => {
            bayesian_regression::train_linear(x_train, y_train, hyperparams)
        }
        ClassicalAlgorithm::BayesianLogisticRegression => {
            bayesian_regression::train_logistic(x_train, y_train, hyperparams)
        }
    }
}

// ---------------------------------------------------------------------------
// Evaluation dispatch
// ---------------------------------------------------------------------------

/// Evaluate a trained artifact on the given data and return metric values.
pub fn evaluate_algorithm(
    artifact: &TrainedArtifact,
    algorithm: ClassicalAlgorithm,
    x: &[Vec<f64>],
    y: &[String],
) -> Result<HashMap<String, f64>, ModelError> {
    if algorithm.is_classification() {
        evaluate_classification(artifact, x, y)
    } else if algorithm.is_regression() {
        evaluate_regression(artifact, x, y)
    } else {
        evaluate_unsupervised(artifact, algorithm, x)
    }
}

/// Evaluate a classification model.
fn evaluate_classification(
    artifact: &TrainedArtifact,
    x: &[Vec<f64>],
    y: &[String],
) -> Result<HashMap<String, f64>, ModelError> {
    if x.is_empty() {
        return Ok(HashMap::new());
    }

    let preds: Vec<String> = x.iter().map(|row| predict_class(artifact, row)).collect();

    let correct = preds.iter().zip(y.iter()).filter(|(p, t)| *p == *t).count();

    let accuracy = correct as f64 / y.len() as f64;

    // Compute precision, recall, F1 (macro-averaged)
    let classes: Vec<String> = {
        let mut c: Vec<String> = y.iter().cloned().collect();
        c.sort();
        c.dedup();
        c
    };

    let mut total_precision = 0.0;
    let mut total_recall = 0.0;
    let mut n_classes = 0;

    for class in &classes {
        let tp = preds
            .iter()
            .zip(y.iter())
            .filter(|(p, t)| *p == class && *t == class)
            .count();
        let fp = preds
            .iter()
            .zip(y.iter())
            .filter(|(p, t)| *p == class && *t != class)
            .count();
        let fn_ = preds
            .iter()
            .zip(y.iter())
            .filter(|(p, t)| *p != class && *t == class)
            .count();

        let precision = if tp + fp > 0 {
            tp as f64 / (tp + fp) as f64
        } else {
            0.0
        };
        let recall = if tp + fn_ > 0 {
            tp as f64 / (tp + fn_) as f64
        } else {
            0.0
        };

        total_precision += precision;
        total_recall += recall;
        n_classes += 1;
    }

    let macro_precision = if n_classes > 0 {
        total_precision / n_classes as f64
    } else {
        0.0
    };
    let macro_recall = if n_classes > 0 {
        total_recall / n_classes as f64
    } else {
        0.0
    };
    let macro_f1 = if macro_precision + macro_recall > 0.0 {
        2.0 * macro_precision * macro_recall / (macro_precision + macro_recall)
    } else {
        0.0
    };

    let mut metrics = HashMap::new();
    metrics.insert("accuracy".into(), accuracy);
    metrics.insert("precision".into(), macro_precision);
    metrics.insert("recall".into(), macro_recall);
    metrics.insert("f1".into(), macro_f1);
    Ok(metrics)
}

/// Evaluate a regression model.
fn evaluate_regression(
    artifact: &TrainedArtifact,
    x: &[Vec<f64>],
    y: &[String],
) -> Result<HashMap<String, f64>, ModelError> {
    if x.is_empty() {
        return Ok(HashMap::new());
    }

    let y_true: Vec<f64> = y
        .iter()
        .map(|s| s.parse::<f64>())
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| ModelError::InvalidInput(format!("Non-numeric target value: {}", e)))?;
    let y_pred: Vec<f64> = x.iter().map(|row| predict_value(artifact, row)).collect();

    let n = y_true.len() as f64;
    let mse: f64 = y_true
        .iter()
        .zip(y_pred.iter())
        .map(|(&t, &p)| (t - p).powi(2))
        .sum::<f64>()
        / n;
    let rmse = mse.sqrt();
    let mae: f64 = y_true
        .iter()
        .zip(y_pred.iter())
        .map(|(&t, &p)| (t - p).abs())
        .sum::<f64>()
        / n;

    let y_mean = y_true.iter().sum::<f64>() / n;
    let ss_tot: f64 = y_true.iter().map(|&t| (t - y_mean).powi(2)).sum();
    let ss_res: f64 = y_true
        .iter()
        .zip(y_pred.iter())
        .map(|(&t, &p)| (t - p).powi(2))
        .sum();
    let r2 = if ss_tot > 0.0 {
        1.0 - ss_res / ss_tot
    } else {
        0.0
    };

    let mut metrics = HashMap::new();
    metrics.insert("mse".into(), mse);
    metrics.insert("rmse".into(), rmse);
    metrics.insert("mae".into(), mae);
    metrics.insert("r2".into(), r2);
    Ok(metrics)
}

/// Evaluate an unsupervised model.
fn evaluate_unsupervised(
    artifact: &TrainedArtifact,
    algorithm: ClassicalAlgorithm,
    x: &[Vec<f64>],
) -> Result<HashMap<String, f64>, ModelError> {
    let mut metrics = HashMap::new();

    match algorithm {
        ClassicalAlgorithm::KMeans => {
            if let TrainedArtifact::KMeans { centroids } = artifact {
                // Compute inertia (sum of squared distances to closest centroid)
                let mut inertia = 0.0;
                for row in x {
                    let min_dist = centroids
                        .iter()
                        .map(|c| super::adapter::euclidean_distance(row, c))
                        .fold(f64::MAX, f64::min);
                    inertia += min_dist * min_dist;
                }
                metrics.insert("inertia".into(), inertia);
                metrics.insert("n_clusters".into(), centroids.len() as f64);

                // Silhouette score
                let silhouette = compute_silhouette_kmeans(x, centroids);
                metrics.insert("silhouette".into(), silhouette);
            }
        }
        ClassicalAlgorithm::Dbscan => {
            if let TrainedArtifact::Dbscan { core_labels, .. } = artifact {
                let n_clusters = {
                    let mut labels: Vec<i32> =
                        core_labels.iter().filter(|&&l| l >= 0).cloned().collect();
                    labels.sort();
                    labels.dedup();
                    labels.len()
                };
                let noise_count = core_labels.iter().filter(|&&l| l < 0).count();
                metrics.insert("n_clusters".into(), n_clusters as f64);
                metrics.insert("noise_points".into(), noise_count as f64);
            }
        }
        ClassicalAlgorithm::Pca => {
            if let TrainedArtifact::Pca {
                explained_variance, ..
            } = artifact
            {
                let total: f64 = explained_variance.iter().sum();
                metrics.insert("total_explained_variance".into(), total);
                metrics.insert("n_components".into(), explained_variance.len() as f64);
                if let Some(&first) = explained_variance.first() {
                    metrics.insert("first_component_variance".into(), first);
                }
            }
        }
        ClassicalAlgorithm::GaussianMixture => {
            if let TrainedArtifact::GaussianMixture {
                weights,
                means,
                covariances,
            } = artifact
            {
                metrics.insert("n_components".into(), weights.len() as f64);
                // Approximate log-likelihood
                let ll = compute_gmm_log_likelihood(x, weights, means, covariances);
                metrics.insert("log_likelihood".into(), ll);
                let n = x.len() as f64;
                let k = weights.len() as f64;
                let d = if !means.is_empty() {
                    means[0].len() as f64
                } else {
                    0.0
                };
                let n_params = k * d + k * d + k - 1.0;
                metrics.insert("bic".into(), n_params * n.ln() - 2.0 * ll);
                metrics.insert("aic".into(), 2.0 * n_params - 2.0 * ll);
            }
        }
        _ => {}
    }

    Ok(metrics)
}

// ---------------------------------------------------------------------------
// Helper predict functions (single sample)
// ---------------------------------------------------------------------------

/// Predict class label from artifact.
fn predict_class(artifact: &TrainedArtifact, features: &[f64]) -> String {
    use crate::core::types::ModelInput;
    let input = ModelInput::Tabular(features.iter().map(|&x| x as f32).collect());
    match super::adapter::predict_with_artifact(artifact, features, &input) {
        Ok(ModelOutput::Classification { class, .. }) => class,
        _ => String::new(),
    }
}

/// Predict numeric value from artifact.
fn predict_value(artifact: &TrainedArtifact, features: &[f64]) -> f64 {
    use crate::core::types::ModelInput;
    let input = ModelInput::Tabular(features.iter().map(|&x| x as f32).collect());
    match super::adapter::predict_with_artifact(artifact, features, &input) {
        Ok(ModelOutput::Regression(v)) => v,
        _ => 0.0,
    }
}

// ---------------------------------------------------------------------------
// Confusion matrix
// ---------------------------------------------------------------------------

/// Compute confusion matrix for a classification model.
pub fn compute_confusion_matrix(
    artifact: &TrainedArtifact,
    x: &[Vec<f64>],
    y: &[String],
) -> Vec<Vec<usize>> {
    let classes: Vec<String> = {
        let mut c: Vec<String> = y.iter().cloned().collect();
        c.sort();
        c.dedup();
        c
    };
    let n = classes.len();
    let mut matrix = vec![vec![0usize; n]; n];

    for (row, label) in x.iter().zip(y.iter()) {
        let pred = predict_class(artifact, row);
        if let (Some(true_idx), Some(pred_idx)) = (
            classes.iter().position(|c| c == label),
            classes.iter().position(|c| c == &pred),
        ) {
            matrix[true_idx][pred_idx] += 1;
        }
    }

    matrix
}

// ---------------------------------------------------------------------------
// Silhouette score for K-Means
// ---------------------------------------------------------------------------

fn compute_silhouette_kmeans(x: &[Vec<f64>], centroids: &[Vec<f64>]) -> f64 {
    if x.len() < 2 || centroids.len() < 2 {
        return 0.0;
    }

    // Assign each point to its nearest centroid
    let assignments: Vec<usize> = x
        .iter()
        .map(|row| {
            centroids
                .iter()
                .enumerate()
                .map(|(i, c)| (i, super::adapter::euclidean_distance(row, c)))
                .min_by(|a, b| {
                    a.1.partial_cmp(&b.1).unwrap_or_else(|| {
                        if a.1.is_nan() {
                            std::cmp::Ordering::Greater
                        } else {
                            std::cmp::Ordering::Less
                        }
                    })
                })
                .map(|(i, _)| i)
                .unwrap_or(0)
        })
        .collect();

    // For a sample of points (to keep it fast), compute silhouette
    let sample_size = x.len().min(200);
    let step = x.len() / sample_size;
    let mut total = 0.0;
    let mut count = 0;

    for idx in (0..x.len()).step_by(step.max(1)).take(sample_size) {
        let cluster = assignments[idx];

        // a(i) = mean distance to same-cluster points
        let same_cluster: Vec<f64> = x
            .iter()
            .enumerate()
            .filter(|(j, _)| *j != idx && assignments[*j] == cluster)
            .map(|(_, other)| super::adapter::euclidean_distance(&x[idx], other))
            .collect();
        let a = if same_cluster.is_empty() {
            0.0
        } else {
            same_cluster.iter().sum::<f64>() / same_cluster.len() as f64
        };

        // b(i) = min mean distance to other clusters
        let mut b = f64::MAX;
        for c in 0..centroids.len() {
            if c == cluster {
                continue;
            }
            let other_cluster: Vec<f64> = x
                .iter()
                .enumerate()
                .filter(|(j, _)| assignments[*j] == c)
                .map(|(_, other)| super::adapter::euclidean_distance(&x[idx], other))
                .collect();
            if !other_cluster.is_empty() {
                let mean = other_cluster.iter().sum::<f64>() / other_cluster.len() as f64;
                b = b.min(mean);
            }
        }

        if b == f64::MAX {
            b = 0.0;
        }

        let s = if a.max(b) > 0.0 {
            (b - a) / a.max(b)
        } else {
            0.0
        };
        total += s;
        count += 1;
    }

    if count > 0 {
        total / count as f64
    } else {
        0.0
    }
}

// ---------------------------------------------------------------------------
// GMM log-likelihood
// ---------------------------------------------------------------------------

fn compute_gmm_log_likelihood(
    x: &[Vec<f64>],
    weights: &[f64],
    means: &[Vec<f64>],
    covariances: &[Vec<f64>],
) -> f64 {
    let k = weights.len();
    let mut ll = 0.0;

    for row in x {
        let mut log_sum = f64::NEG_INFINITY;
        for i in 0..k {
            let mut log_prob = weights[i].max(1e-15).ln();
            let n_features = means[i].len();
            for j in 0..n_features.min(row.len()) {
                let mu = means[i][j];
                let var = covariances[i].get(j).copied().unwrap_or(1.0).max(1e-9);
                log_prob +=
                    -0.5 * ((row[j] - mu).powi(2) / var + var.ln() + std::f64::consts::TAU.ln());
            }
            // log-sum-exp
            if log_prob > log_sum {
                log_sum = log_prob + (1.0 + (log_sum - log_prob).exp()).ln();
            } else {
                log_sum = log_sum + (1.0 + (log_prob - log_sum).exp()).ln();
            }
        }
        ll += log_sum;
    }

    ll
}

// ---------------------------------------------------------------------------
// Shared helper: simple deterministic RNG (for reproducibility without rand)
// ---------------------------------------------------------------------------

pub(crate) struct SimpleRng {
    state: u64,
}

impl SimpleRng {
    pub fn new(seed: u64) -> Self {
        Self { state: seed }
    }

    pub fn next_u64(&mut self) -> u64 {
        self.state = self
            .state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        self.state
    }

    pub fn next_f64(&mut self) -> f64 {
        (self.next_u64() >> 11) as f64 / (1u64 << 53) as f64
    }

    /// Sample from a standard normal distribution (Box-Muller transform).
    ///
    /// Used by Gaussian Mixture Models and any algorithm requiring normal sampling.
    #[allow(dead_code)]
    pub fn next_gaussian(&mut self) -> f64 {
        let u1 = self.next_f64().max(1e-15);
        let u2 = self.next_f64();
        (-2.0 * u1.ln()).sqrt() * (2.0 * std::f64::consts::PI * u2).cos()
    }

    /// Shuffle a slice in place (Fisher-Yates).
    pub fn shuffle<T>(&mut self, slice: &mut [T]) {
        let n = slice.len();
        for i in (1..n).rev() {
            let j = (self.next_u64() as usize) % (i + 1);
            slice.swap(i, j);
        }
    }
}
