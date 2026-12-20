//! Bayesian Linear Regression and Bayesian Logistic Regression.

use crate::classical::adapter::*;
use crate::core::traits::*;
use crate::core::types::ModelError;

/// Factory: create a Bayesian Linear Regression model kind.
pub fn bayesian_linear_regression_kind() -> ClassicalModelKind {
    ClassicalModelKind::new(
        "classical-bayesian-linear-regression",
        "Bayesian Linear Regression",
        ClassicalAlgorithm::BayesianLinearRegression,
        super::super::education::bayesian_regression::education(),
        HyperparameterSchema {
            parameters: vec![
                HyperparameterDef {
                    name: "prior_precision".into(),
                    description: "Prior precision (inverse variance) on weights.".into(),
                    param_type: ParamType::Float,
                    default: serde_json::json!(1.0),
                    constraints: Some(ParamConstraints {
                        min: Some(0.01),
                        max: Some(100.0),
                        step: Some(0.1),
                    }),
                },
                HyperparameterDef {
                    name: "noise_variance".into(),
                    description: "Noise variance (or estimate from data).".into(),
                    param_type: ParamType::Float,
                    default: serde_json::json!(1.0),
                    constraints: Some(ParamConstraints {
                        min: Some(0.01),
                        max: Some(100.0),
                        step: Some(0.1),
                    }),
                },
            ],
        },
        DataRequirements {
            min_samples: 2,
            input_types: vec!["numeric".into()],
            target_type: Some("numeric".into()),
            supports_missing: false,
        },
    )
}

/// Factory: create a Bayesian Logistic Regression model kind.
pub fn bayesian_logistic_regression_kind() -> ClassicalModelKind {
    ClassicalModelKind::new(
        "classical-bayesian-logistic-regression",
        "Bayesian Logistic Regression",
        ClassicalAlgorithm::BayesianLogisticRegression,
        super::super::education::bayesian_regression::education(),
        HyperparameterSchema {
            parameters: vec![HyperparameterDef {
                name: "prior_precision".into(),
                description: "Prior precision (regularization) on weights.".into(),
                param_type: ParamType::Float,
                default: serde_json::json!(1.0),
                constraints: Some(ParamConstraints {
                    min: Some(0.01),
                    max: Some(100.0),
                    step: Some(0.1),
                }),
            }],
        },
        DataRequirements {
            min_samples: 2,
            input_types: vec!["numeric".into()],
            target_type: Some("categorical".into()),
            supports_missing: false,
        },
    )
}

/// Train Bayesian linear regression.
pub fn train_linear(
    x_train: &[Vec<f64>],
    y_train: &[String],
    hyperparams: &serde_json::Value,
) -> Result<TrainedArtifact, ModelError> {
    let prior_precision = hyperparams
        .get("prior_precision")
        .and_then(|v| v.as_f64())
        .unwrap_or(1.0);
    let noise_variance = hyperparams
        .get("noise_variance")
        .and_then(|v| v.as_f64())
        .unwrap_or(1.0);

    let n = x_train.len();
    if n == 0 {
        return Err(ModelError::InvalidInput("Empty training data".into()));
    }

    let y: Vec<f64> = y_train
        .iter()
        .map(|s| s.parse::<f64>())
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| ModelError::InvalidInput(format!("Non-numeric target: {}", e)))?;

    let d = x_train[0].len();
    let dim = d + 1;

    // X with intercept column
    let mut xtx = vec![0.0; dim * dim];
    let mut xty = vec![0.0; dim];

    for i in 0..n {
        let row = &x_train[i];
        for j in 0..d {
            for k in 0..d {
                xtx[j * dim + k] += row[j] * row[k];
            }
            xtx[j * dim + d] += row[j];
            xtx[d * dim + j] += row[j];
            xty[j] += row[j] * y[i];
        }
        xtx[d * dim + d] += 1.0;
        xty[d] += y[i];
    }

    // Posterior precision: Sigma^{-1} = alpha*I + (1/sigma^2) X^T X
    let inv_sigma2 = 1.0 / noise_variance;
    for i in 0..dim {
        for j in 0..dim {
            xtx[i * dim + j] *= inv_sigma2;
        }
        xtx[i * dim + i] += prior_precision;
        xty[i] *= inv_sigma2;
    }

    let posterior_mean = solve_linear_system(&xtx, &xty, dim)?;

    let posterior_precision: Vec<f64> = (0..dim).map(|i| xtx[i * dim + i]).collect();

    Ok(TrainedArtifact::BayesianLinearRegression {
        posterior_mean,
        posterior_precision,
        noise_variance,
    })
}

/// Train Bayesian logistic regression (Laplace approximation).
pub fn train_logistic(
    x_train: &[Vec<f64>],
    y_train: &[String],
    hyperparams: &serde_json::Value,
) -> Result<TrainedArtifact, ModelError> {
    let prior_precision = hyperparams
        .get("prior_precision")
        .and_then(|v| v.as_f64())
        .unwrap_or(1.0);

    let n = x_train.len();
    if n == 0 {
        return Err(ModelError::InvalidInput("Empty training data".into()));
    }

    let classes: Vec<String> = {
        let mut c: Vec<String> = y_train.iter().cloned().collect();
        c.sort();
        c.dedup();
        c
    };

    let d = x_train[0].len();
    let n_classes = classes.len();

    let mut weights = Vec::with_capacity(n_classes);
    let mut intercepts = Vec::with_capacity(n_classes);
    let mut hessian_diag = Vec::with_capacity(n_classes);

    for (_class_idx, class_label) in classes.iter().enumerate() {
        let y_binary: Vec<f64> = y_train
            .iter()
            .map(|y| if y == class_label { 1.0 } else { 0.0 })
            .collect();

        let dim = d + 1;

        // One-vs-rest: fit logistic regression with L2 prior
        let mut w = vec![0.0; dim];

        for _ in 0..500 {
            let mut grad = vec![0.0; dim];
            let mut hess = vec![0.0; dim * dim];

            for i in 0..n {
                let mut xa = vec![1.0];
                xa.extend(x_train[i].iter().cloned());
                let score = dot(&w, &xa);
                let p = 1.0 / (1.0 + (-score).exp());
                let err = p - y_binary[i];

                for j in 0..dim {
                    grad[j] += err * xa[j];
                    for k in 0..dim {
                        hess[j * dim + k] += p * (1.0 - p) * xa[j] * xa[k];
                    }
                }
            }

            for j in 0..dim {
                grad[j] += prior_precision * w[j];
                hess[j * dim + j] += prior_precision;
            }

            let dw = solve_linear_system(&hess, &grad.iter().map(|g| -g).collect::<Vec<_>>(), dim)?;
            for j in 0..dim {
                w[j] += dw[j] * 0.5;
            }
        }

        let weight_vec: Vec<f64> = w[1..].to_vec();
        let intercept = w[0];

        let mut diag = vec![0.0; dim];
        for i in 0..n {
            let mut xa = vec![1.0];
            xa.extend(x_train[i].iter().cloned());
            let score = dot(&w, &xa);
            let p = (1.0 / (1.0 + (-score).exp())).max(1e-15).min(1.0 - 1e-15);
            for j in 0..dim {
                diag[j] += p * (1.0 - p) * xa[j] * xa[j];
            }
        }
        for j in 0..dim {
            diag[j] += prior_precision;
        }

        weights.push(weight_vec);
        intercepts.push(intercept);
        hessian_diag.push(diag);
    }

    Ok(TrainedArtifact::BayesianLogisticRegression {
        weights,
        intercepts,
        classes,
        hessian_diag,
    })
}

fn solve_linear_system(a: &[f64], b: &[f64], n: usize) -> Result<Vec<f64>, ModelError> {
    let mut aug = vec![0.0; n * (n + 1)];
    for i in 0..n {
        for j in 0..n {
            aug[i * (n + 1) + j] = a[i * n + j];
        }
        aug[i * (n + 1) + n] = b[i];
    }

    for col in 0..n {
        if aug[col * (n + 1) + col].abs() < 1e-12 {
            aug[col * (n + 1) + col] += 1e-8;
        }
        let pivot = aug[col * (n + 1) + col];
        for row in (col + 1)..n {
            let factor = aug[row * (n + 1) + col] / pivot;
            for j in col..=n {
                aug[row * (n + 1) + j] -= factor * aug[col * (n + 1) + j];
            }
        }
    }

    let mut w = vec![0.0; n];
    for i in (0..n).rev() {
        let mut sum = aug[i * (n + 1) + n];
        for j in (i + 1)..n {
            sum -= aug[i * (n + 1) + j] * w[j];
        }
        w[i] = sum / aug[i * (n + 1) + i];
    }
    Ok(w)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_bayesian_linear_train() {
        let x = vec![
            vec![1.0, 0.0],
            vec![0.0, 1.0],
            vec![1.0, 1.0],
            vec![2.0, 1.0],
        ];
        let y: Vec<String> = vec!["3.0", "4.0", "6.0", "8.0", "9.0"]
            .into_iter()
            .take(4)
            .map(String::from)
            .collect();
        let artifact = train_linear(&x, &y, &serde_json::json!({"prior_precision": 1.0})).unwrap();
        if let TrainedArtifact::BayesianLinearRegression { posterior_mean, .. } = &artifact {
            assert_eq!(posterior_mean.len(), 3);
        } else {
            unreachable!("Expected BayesianLinearRegression artifact");
        }
    }

    #[test]
    fn test_bayesian_logistic_train() {
        let x = vec![
            vec![0.0, 0.0],
            vec![1.0, 0.0],
            vec![0.0, 1.0],
            vec![1.0, 1.0],
        ];
        let y = vec![
            "A".to_string(),
            "B".to_string(),
            "A".to_string(),
            "B".to_string(),
        ];
        let artifact =
            train_logistic(&x, &y, &serde_json::json!({"prior_precision": 1.0})).unwrap();
        if let TrainedArtifact::BayesianLogisticRegression {
            weights, classes, ..
        } = &artifact
        {
            assert_eq!(weights.len(), 2);
            assert_eq!(classes.len(), 2);
        } else {
            unreachable!("Expected BayesianLogisticRegression artifact");
        }
    }
}
