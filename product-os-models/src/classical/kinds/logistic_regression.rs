//! Logistic Regression: multi-class one-vs-rest with gradient descent.

use crate::classical::adapter::*;
use crate::core::traits::*;
use crate::core::types::ModelError;

/// Factory: create a Logistic Regression model kind.
pub fn logistic_regression_kind() -> ClassicalModelKind {
    ClassicalModelKind::new(
        "classical-logistic-regression",
        "Logistic Regression",
        ClassicalAlgorithm::LogisticRegression,
        super::super::education::logistic_regression::education(),
        HyperparameterSchema {
            parameters: vec![
                HyperparameterDef {
                    name: "max_iterations".into(),
                    description: "Maximum number of gradient descent iterations.".into(),
                    param_type: ParamType::Int,
                    default: serde_json::json!(100),
                    constraints: Some(ParamConstraints {
                        min: Some(1.0),
                        max: Some(10000.0),
                        step: Some(1.0),
                    }),
                },
                HyperparameterDef {
                    name: "learning_rate".into(),
                    description: "Step size for gradient descent.".into(),
                    param_type: ParamType::Float,
                    default: serde_json::json!(0.1),
                    constraints: Some(ParamConstraints {
                        min: Some(0.0001),
                        max: Some(10.0),
                        step: Some(0.001),
                    }),
                },
                HyperparameterDef {
                    name: "alpha".into(),
                    description: "L2 regularization strength.".into(),
                    param_type: ParamType::Float,
                    default: serde_json::json!(0.01),
                    constraints: Some(ParamConstraints {
                        min: Some(0.0),
                        max: Some(100.0),
                        step: Some(0.01),
                    }),
                },
            ],
        },
        DataRequirements {
            min_samples: 10,
            input_types: vec!["numeric".into()],
            target_type: Some("categorical".into()),
            supports_missing: false,
        },
    )
}

/// Train logistic regression using one-vs-rest gradient descent.
pub fn train(
    x_train: &[Vec<f64>],
    y_train: &[String],
    hyperparams: &serde_json::Value,
) -> Result<TrainedArtifact, ModelError> {
    let max_iter = hyperparams
        .get("max_iterations")
        .and_then(|v| v.as_u64())
        .unwrap_or(100) as usize;
    let lr = hyperparams
        .get("learning_rate")
        .and_then(|v| v.as_f64())
        .unwrap_or(0.1);
    let alpha = hyperparams
        .get("alpha")
        .and_then(|v| v.as_f64())
        .unwrap_or(0.01);

    let n = x_train.len();
    if n == 0 {
        return Err(ModelError::InvalidInput("Empty training data".into()));
    }
    let d = x_train[0].len();

    // Discover classes
    let mut classes: Vec<String> = y_train.iter().cloned().collect();
    classes.sort();
    classes.dedup();

    // One-vs-rest: one weight vector per class
    let mut all_weights: Vec<Vec<f64>> = Vec::new();
    let mut all_intercepts: Vec<f64> = Vec::new();

    for class in &classes {
        let binary_y: Vec<f64> = y_train
            .iter()
            .map(|y| if y == class { 1.0 } else { 0.0 })
            .collect();

        let mut w = vec![0.0; d];
        let mut b = 0.0;

        for _ in 0..max_iter {
            let mut grad_w = vec![0.0; d];
            let mut grad_b = 0.0;

            for i in 0..n {
                let z: f64 = x_train[i]
                    .iter()
                    .zip(w.iter())
                    .map(|(&x, &wi)| x * wi)
                    .sum::<f64>()
                    + b;
                let p = sigmoid(z);
                let err = p - binary_y[i];

                for j in 0..d {
                    grad_w[j] += err * x_train[i][j] + alpha * w[j];
                }
                grad_b += err;
            }

            for j in 0..d {
                w[j] -= lr * grad_w[j] / n as f64;
            }
            b -= lr * grad_b / n as f64;
        }

        all_weights.push(w);
        all_intercepts.push(b);
    }

    Ok(TrainedArtifact::LogisticRegression {
        weights: all_weights,
        intercepts: all_intercepts,
        classes,
    })
}

fn sigmoid(z: f64) -> f64 {
    1.0 / (1.0 + (-z).exp())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_logistic_regression_binary() {
        // Simple linearly separable problem
        let x = vec![
            vec![0.0, 0.0],
            vec![0.1, 0.1],
            vec![0.2, 0.0],
            vec![1.0, 1.0],
            vec![1.1, 0.9],
            vec![0.9, 1.1],
        ];
        let y: Vec<String> = vec!["A", "A", "A", "B", "B", "B"]
            .into_iter()
            .map(String::from)
            .collect();

        let artifact = train(
            &x,
            &y,
            &serde_json::json!({"max_iterations": 200, "learning_rate": 1.0}),
        )
        .unwrap();
        if let TrainedArtifact::LogisticRegression { classes, .. } = &artifact {
            assert_eq!(classes.len(), 2);
        } else {
            unreachable!("Expected LogisticRegression artifact");
        }
    }

    #[test]
    fn test_sigmoid() {
        assert!((sigmoid(0.0) - 0.5).abs() < 1e-9);
        assert!(sigmoid(10.0) > 0.999);
        assert!(sigmoid(-10.0) < 0.001);
    }
}
