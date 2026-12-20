//! Linear Regression: OLS with optional intercept.

use crate::classical::adapter::*;
use crate::core::traits::*;
use crate::core::types::ModelError;

/// Factory: create a Linear Regression model kind.
pub fn linear_regression_kind() -> ClassicalModelKind {
    ClassicalModelKind::new(
        "classical-linear-regression",
        "Linear Regression",
        ClassicalAlgorithm::LinearRegression,
        super::super::education::linear_regression::education(),
        HyperparameterSchema {
            parameters: vec![HyperparameterDef {
                name: "fit_intercept".into(),
                description: "Whether to fit an intercept (bias) term.".into(),
                param_type: ParamType::Bool,
                default: serde_json::json!(true),
                constraints: None,
            }],
        },
        DataRequirements {
            min_samples: 2,
            input_types: vec!["numeric".into()],
            target_type: Some("numeric".into()),
            supports_missing: false,
        },
    )
}

/// Train a linear regression model using OLS (normal equations).
pub fn train(
    x_train: &[Vec<f64>],
    y_train: &[String],
    hyperparams: &serde_json::Value,
) -> Result<TrainedArtifact, ModelError> {
    let fit_intercept = hyperparams
        .get("fit_intercept")
        .and_then(|v| v.as_bool())
        .unwrap_or(true);

    let n = x_train.len();
    if n == 0 {
        return Err(ModelError::InvalidInput("Empty training data".into()));
    }
    let d = x_train[0].len();

    let y: Vec<f64> = y_train
        .iter()
        .map(|s| s.parse::<f64>())
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| ModelError::InvalidInput(format!("Non-numeric target value: {}", e)))?;

    // Dimensions: d features + optional intercept
    let dim = if fit_intercept { d + 1 } else { d };

    // Build X^T X and X^T y using normal equations
    let mut xtx = vec![0.0; dim * dim];
    let mut xty = vec![0.0; dim];

    for i in 0..n {
        let row = &x_train[i];
        for j in 0..d {
            for k in 0..d {
                xtx[j * dim + k] += row[j] * row[k];
            }
            xty[j] += row[j] * y[i];
            if fit_intercept {
                xtx[j * dim + d] += row[j];
                xtx[d * dim + j] += row[j];
            }
        }
        if fit_intercept {
            xtx[d * dim + d] += 1.0;
            xty[d] += y[i];
        }
    }

    // Solve (X^T X) w = X^T y using Gaussian elimination
    let w = solve_linear_system(&xtx, &xty, dim)?;

    let weights = w[..d].to_vec();
    let intercept = if fit_intercept { w[d] } else { 0.0 };

    Ok(TrainedArtifact::LinearRegression { weights, intercept })
}

/// Solve a linear system Aw = b using Gaussian elimination with partial pivoting.
fn solve_linear_system(a: &[f64], b: &[f64], n: usize) -> Result<Vec<f64>, ModelError> {
    // Augmented matrix [A | b]
    let mut aug = vec![0.0; n * (n + 1)];
    for i in 0..n {
        for j in 0..n {
            aug[i * (n + 1) + j] = a[i * n + j];
        }
        aug[i * (n + 1) + n] = b[i];
    }

    // Forward elimination with partial pivoting
    for col in 0..n {
        // Find pivot
        let mut max_val = aug[col * (n + 1) + col].abs();
        let mut max_row = col;
        for row in (col + 1)..n {
            let val = aug[row * (n + 1) + col].abs();
            if val > max_val {
                max_val = val;
                max_row = row;
            }
        }

        if max_val < 1e-12 {
            // Add small regularisation to avoid singularity
            aug[col * (n + 1) + col] += 1e-8;
        }

        // Swap rows
        if max_row != col {
            for j in 0..=n {
                let tmp = aug[col * (n + 1) + j];
                aug[col * (n + 1) + j] = aug[max_row * (n + 1) + j];
                aug[max_row * (n + 1) + j] = tmp;
            }
        }

        let pivot = aug[col * (n + 1) + col];
        for row in (col + 1)..n {
            let factor = aug[row * (n + 1) + col] / pivot;
            for j in col..=n {
                aug[row * (n + 1) + j] -= factor * aug[col * (n + 1) + j];
            }
        }
    }

    // Back substitution
    let mut w = vec![0.0; n];
    for i in (0..n).rev() {
        let mut sum = aug[i * (n + 1) + n];
        for j in (i + 1)..n {
            sum -= aug[i * (n + 1) + j] * w[j];
        }
        let diag = aug[i * (n + 1) + i];
        w[i] = if diag.abs() > 1e-15 { sum / diag } else { 0.0 };
    }

    Ok(w)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_linear_regression_train() {
        // y = 2*x1 + 3*x2 + 1
        let x = vec![
            vec![1.0, 0.0],
            vec![0.0, 1.0],
            vec![1.0, 1.0],
            vec![2.0, 1.0],
            vec![1.0, 2.0],
        ];
        let y: Vec<String> = vec!["3.0", "4.0", "6.0", "8.0", "9.0"]
            .into_iter()
            .map(String::from)
            .collect();

        let artifact = train(&x, &y, &serde_json::json!({"fit_intercept": true})).unwrap();

        if let TrainedArtifact::LinearRegression { weights, intercept } = &artifact {
            // Should be close to w=[2,3], b=1
            assert!((weights[0] - 2.0).abs() < 0.1, "w0={}", weights[0]);
            assert!((weights[1] - 3.0).abs() < 0.1, "w1={}", weights[1]);
            assert!((intercept - 1.0).abs() < 0.1, "b={}", intercept);
        } else {
            unreachable!("Expected LinearRegression artifact");
        }
    }

    #[test]
    fn test_solve_linear_system_identity() {
        // I * w = [1, 2, 3]
        let a = vec![1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0];
        let b = vec![1.0, 2.0, 3.0];
        let w = solve_linear_system(&a, &b, 3).unwrap();
        assert!((w[0] - 1.0).abs() < 1e-9);
        assert!((w[1] - 2.0).abs() < 1e-9);
        assert!((w[2] - 3.0).abs() < 1e-9);
    }
}
