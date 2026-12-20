//! Custom assertion helpers for ML test suites.
//!
//! These helpers provide more descriptive error messages than standard
//! `assert!` macros, tailored for common ML testing patterns.

use std::collections::HashMap;

/// Assert that two f64 values are approximately equal within a given tolerance.
///
/// # Panics
///
/// Panics with a descriptive message if `|actual - expected| >= tolerance`.
pub fn assert_approx_eq(actual: f64, expected: f64, tolerance: f64) {
    assert!(
        (actual - expected).abs() < tolerance,
        "Expected {expected} ± {tolerance}, got {actual} (diff = {})",
        (actual - expected).abs()
    );
}

/// Assert that a metric value is within a valid range `[min, max]`.
///
/// # Panics
///
/// Panics if `value < min` or `value > max`.
pub fn assert_metric_in_range(name: &str, value: f64, min: f64, max: f64) {
    assert!(
        value >= min && value <= max,
        "Metric '{name}' = {value} is outside range [{min}, {max}]"
    );
}

/// Assert that all expected metrics are present in a metrics map, within tolerance.
///
/// # Panics
///
/// Panics if any expected key is missing or if a value differs by more than `tolerance`.
pub fn assert_metrics_within(
    actual: &HashMap<String, f64>,
    expected: &HashMap<String, f64>,
    tolerance: f64,
) {
    for (key, expected_val) in expected {
        let actual_val = actual.get(key).unwrap_or_else(|| {
            panic!(
                "Missing metric '{key}'. Available: {:?}",
                actual.keys().collect::<Vec<_>>()
            )
        });
        assert!(
            (actual_val - expected_val).abs() < tolerance,
            "Metric '{key}': expected {expected_val} ± {tolerance}, got {actual_val}"
        );
    }
}

/// Assert that a tensor (represented as a flat Vec with shape) has the expected shape.
///
/// # Panics
///
/// Panics if the shape doesn't match.
pub fn assert_shape(data_len: usize, shape: &[usize], expected_shape: &[usize]) {
    assert_eq!(
        shape, expected_shape,
        "Shape mismatch: expected {:?}, got {:?}",
        expected_shape, shape
    );

    let expected_len: usize = expected_shape.iter().product();
    assert_eq!(
        data_len, expected_len,
        "Data length {} doesn't match shape {:?} (expected {})",
        data_len, expected_shape, expected_len
    );
}

/// Assert that a metric value is finite (not NaN, not infinity).
///
/// # Panics
///
/// Panics if `value` is NaN or infinite.
pub fn assert_finite(name: &str, value: f64) {
    assert!(
        value.is_finite(),
        "Metric '{name}' should be finite, got {value}"
    );
}

/// Assert that a loss series is (generally) decreasing.
///
/// We check that the last value is less than the first value,
/// allowing for some noise in the middle.
///
/// # Panics
///
/// Panics if the final loss is >= the initial loss.
pub fn assert_loss_decreasing(series: &[f64]) {
    assert!(
        series.len() >= 2,
        "Need at least 2 values to check decreasing trend, got {}",
        series.len()
    );
    assert!(
        series.last().unwrap() < series.first().unwrap(),
        "Loss should decrease: first = {}, last = {}",
        series.first().unwrap(),
        series.last().unwrap()
    );
}

/// Assert that a probability distribution sums to approximately 1.0.
///
/// # Panics
///
/// Panics if the sum deviates from 1.0 by more than `tolerance`.
pub fn assert_probabilities_sum_to_one(probs: &[(String, f64)], tolerance: f64) {
    let sum: f64 = probs.iter().map(|(_, p)| p).sum();
    assert!(
        (sum - 1.0).abs() < tolerance,
        "Probabilities should sum to 1.0, got {} (diff = {})",
        sum,
        (sum - 1.0).abs()
    );
}

/// Assert that all probabilities are non-negative.
///
/// # Panics
///
/// Panics if any probability is negative.
pub fn assert_probabilities_non_negative(probs: &[(String, f64)]) {
    for (label, prob) in probs {
        assert!(
            *prob >= 0.0,
            "Probability for '{}' should be >= 0, got {}",
            label,
            prob
        );
    }
}
