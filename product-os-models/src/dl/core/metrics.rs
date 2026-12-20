//! DL-specific metric computation utilities.
//!
//! Provides functions to compute common metrics from prediction and target
//! tensors: accuracy, cross-entropy loss, MSE loss, etc.

use std::collections::HashMap;

/// Compute classification accuracy from prediction probabilities and one-hot targets.
///
/// # Arguments
///
/// * `predictions` - Predicted class probabilities `[n_samples, n_classes]` as flat `f32`.
/// * `targets` - One-hot encoded targets `[n_samples, n_classes]` as flat `f32`.
/// * `n_samples` - Number of samples.
/// * `n_classes` - Number of classes.
pub fn accuracy(predictions: &[f32], targets: &[f32], n_samples: usize, n_classes: usize) -> f64 {
    let mut correct = 0;
    for i in 0..n_samples {
        let pred_offset = i * n_classes;
        let tgt_offset = i * n_classes;

        let pred_class = (0..n_classes)
            .max_by(|&a, &b| {
                predictions[pred_offset + a]
                    .partial_cmp(&predictions[pred_offset + b])
                    .unwrap_or(std::cmp::Ordering::Equal)
            })
            .unwrap_or(0);
        let tgt_class = (0..n_classes)
            .max_by(|&a, &b| {
                targets[tgt_offset + a]
                    .partial_cmp(&targets[tgt_offset + b])
                    .unwrap_or(std::cmp::Ordering::Equal)
            })
            .unwrap_or(0);

        if pred_class == tgt_class {
            correct += 1;
        }
    }
    correct as f64 / n_samples as f64
}

/// Compute mean squared error from predictions and targets.
pub fn mse(predictions: &[f32], targets: &[f32]) -> f64 {
    if predictions.is_empty() {
        return 0.0;
    }
    let sum: f64 = predictions
        .iter()
        .zip(targets.iter())
        .map(|(&p, &t)| ((p as f64) - (t as f64)).powi(2))
        .sum();
    sum / predictions.len() as f64
}

/// Compute cross-entropy loss from predictions (logits) and one-hot targets.
///
/// Applies softmax internally, so predictions should be raw logits.
pub fn cross_entropy_loss(
    predictions: &[f32],
    targets: &[f32],
    n_samples: usize,
    n_classes: usize,
) -> f64 {
    let mut total_loss = 0.0;
    for i in 0..n_samples {
        let offset = i * n_classes;
        let logits = &predictions[offset..offset + n_classes];
        let tgt = &targets[offset..offset + n_classes];

        // Numerically stable softmax
        let max_logit = logits.iter().cloned().fold(f32::NEG_INFINITY, f32::max);
        let exp_sum: f64 = logits.iter().map(|&l| ((l - max_logit) as f64).exp()).sum();
        let log_sum = exp_sum.ln();

        for c in 0..n_classes {
            if tgt[c] > 0.5 {
                total_loss += -((logits[c] - max_logit) as f64 - log_sum);
            }
        }
    }
    total_loss / n_samples as f64
}

/// Compute a dictionary of classification metrics.
pub fn classification_metrics(
    predictions: &[f32],
    targets: &[f32],
    n_samples: usize,
    n_classes: usize,
) -> HashMap<String, f64> {
    let mut metrics = HashMap::new();
    metrics.insert(
        "accuracy".into(),
        accuracy(predictions, targets, n_samples, n_classes),
    );
    metrics.insert(
        "loss".into(),
        cross_entropy_loss(predictions, targets, n_samples, n_classes),
    );
    metrics
}

/// Compute a dictionary of regression metrics.
pub fn regression_metrics(predictions: &[f32], targets: &[f32]) -> HashMap<String, f64> {
    let mut metrics = HashMap::new();
    metrics.insert("mse".into(), mse(predictions, targets));
    metrics.insert("loss".into(), mse(predictions, targets));
    metrics
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_accuracy_perfect() {
        // 3 samples, 2 classes; perfect predictions
        let preds = vec![0.9, 0.1, 0.1, 0.9, 0.9, 0.1];
        let targets = vec![1.0, 0.0, 0.0, 1.0, 1.0, 0.0];
        assert!((accuracy(&preds, &targets, 3, 2) - 1.0).abs() < 1e-9);
    }

    #[test]
    fn test_accuracy_half() {
        // 2 samples, 2 classes; one wrong
        let preds = vec![0.9, 0.1, 0.9, 0.1]; // both predict class 0
        let targets = vec![1.0, 0.0, 0.0, 1.0]; // second is class 1
        assert!((accuracy(&preds, &targets, 2, 2) - 0.5).abs() < 1e-9);
    }

    #[test]
    fn test_mse() {
        let preds = vec![1.0, 2.0, 3.0];
        let targets = vec![1.0, 2.0, 3.0];
        assert!((mse(&preds, &targets)).abs() < 1e-9);

        let preds = vec![1.0, 2.0, 3.0];
        let targets = vec![2.0, 3.0, 4.0];
        assert!((mse(&preds, &targets) - 1.0).abs() < 1e-9);
    }

    #[test]
    fn test_cross_entropy_perfect() {
        // Perfect prediction: low loss
        let preds = vec![10.0, -10.0, -10.0, 10.0];
        let targets = vec![1.0, 0.0, 0.0, 1.0];
        let loss = cross_entropy_loss(&preds, &targets, 2, 2);
        assert!(loss < 0.01);
    }

    #[test]
    fn test_classification_metrics() {
        let preds = vec![0.9, 0.1, 0.1, 0.9];
        let targets = vec![1.0, 0.0, 0.0, 1.0];
        let metrics = classification_metrics(&preds, &targets, 2, 2);
        assert!(metrics.contains_key("accuracy"));
        assert!(metrics.contains_key("loss"));
        assert!((metrics["accuracy"] - 1.0).abs() < 1e-9);
    }

    #[test]
    fn test_regression_metrics() {
        let preds = vec![1.0, 2.0, 3.0];
        let targets = vec![1.0, 2.0, 3.0];
        let metrics = regression_metrics(&preds, &targets);
        assert!(metrics.contains_key("mse"));
        assert!(metrics["mse"] < 1e-9);
    }
}
