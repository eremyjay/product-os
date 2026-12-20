//! SVM: Support Vector Machine (linear kernel) for classification and regression.

use crate::classical::adapter::*;
use crate::core::traits::*;
use crate::core::types::ModelError;

/// Factory: create an SVM Classifier model kind.
pub fn svm_classifier_kind() -> ClassicalModelKind {
    ClassicalModelKind::new(
        "classical-svm-classifier",
        "SVM Classifier",
        ClassicalAlgorithm::SvmClassifier,
        super::super::education::svm::education(),
        HyperparameterSchema {
            parameters: vec![
                HyperparameterDef {
                    name: "C".into(),
                    description: "Regularization parameter. Higher values = less regularization."
                        .into(),
                    param_type: ParamType::Float,
                    default: serde_json::json!(1.0),
                    constraints: Some(ParamConstraints {
                        min: Some(0.001),
                        max: Some(1000.0),
                        step: Some(0.1),
                    }),
                },
                HyperparameterDef {
                    name: "max_iterations".into(),
                    description: "Maximum number of iterations.".into(),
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
                    description: "Learning rate for SGD.".into(),
                    param_type: ParamType::Float,
                    default: serde_json::json!(0.01),
                    constraints: Some(ParamConstraints {
                        min: Some(0.0001),
                        max: Some(1.0),
                        step: Some(0.001),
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

/// Factory: create an SVM Regressor model kind.
pub fn svm_regressor_kind() -> ClassicalModelKind {
    ClassicalModelKind::new(
        "classical-svm-regressor",
        "SVM Regressor",
        ClassicalAlgorithm::SvmRegressor,
        super::super::education::svm::education(),
        HyperparameterSchema {
            parameters: vec![
                HyperparameterDef {
                    name: "C".into(),
                    description: "Regularization parameter.".into(),
                    param_type: ParamType::Float,
                    default: serde_json::json!(1.0),
                    constraints: Some(ParamConstraints {
                        min: Some(0.001),
                        max: Some(1000.0),
                        step: Some(0.1),
                    }),
                },
                HyperparameterDef {
                    name: "epsilon".into(),
                    description: "Epsilon-tube for SVR. No penalty within epsilon distance.".into(),
                    param_type: ParamType::Float,
                    default: serde_json::json!(0.1),
                    constraints: Some(ParamConstraints {
                        min: Some(0.0),
                        max: Some(10.0),
                        step: Some(0.01),
                    }),
                },
                HyperparameterDef {
                    name: "max_iterations".into(),
                    description: "Maximum number of iterations.".into(),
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
                    description: "Learning rate for SGD.".into(),
                    param_type: ParamType::Float,
                    default: serde_json::json!(0.01),
                    constraints: Some(ParamConstraints {
                        min: Some(0.0001),
                        max: Some(1.0),
                        step: Some(0.001),
                    }),
                },
            ],
        },
        DataRequirements {
            min_samples: 10,
            input_types: vec!["numeric".into()],
            target_type: Some("numeric".into()),
            supports_missing: false,
        },
    )
}

/// Train an SVM classifier using one-vs-rest SGD hinge loss.
pub fn train_classifier(
    x_train: &[Vec<f64>],
    y_train: &[String],
    hyperparams: &serde_json::Value,
) -> Result<TrainedArtifact, ModelError> {
    if x_train.is_empty() {
        return Err(ModelError::InvalidInput("Empty training data".into()));
    }
    if x_train.len() != y_train.len() {
        return Err(ModelError::InvalidInput(format!(
            "x_train and y_train length mismatch: {} vs {}",
            x_train.len(),
            y_train.len()
        )));
    }
    let c = hyperparams.get("C").and_then(|v| v.as_f64()).unwrap_or(1.0);
    let max_iter = hyperparams
        .get("max_iterations")
        .and_then(|v| v.as_u64())
        .unwrap_or(100) as usize;
    let lr = hyperparams
        .get("learning_rate")
        .and_then(|v| v.as_f64())
        .unwrap_or(0.01);

    let n = x_train.len();
    let d = if n > 0 { x_train[0].len() } else { 0 };

    let mut classes: Vec<String> = y_train.iter().cloned().collect();
    classes.sort();
    classes.dedup();

    let mut all_weights = Vec::new();
    let mut all_intercepts = Vec::new();

    for class in &classes {
        let binary_y: Vec<f64> = y_train
            .iter()
            .map(|y| if y == class { 1.0 } else { -1.0 })
            .collect();
        let mut w = vec![0.0; d];
        let mut b = 0.0;

        for _ in 0..max_iter {
            for i in 0..n {
                let score: f64 = x_train[i]
                    .iter()
                    .zip(w.iter())
                    .map(|(&x, &wi)| x * wi)
                    .sum::<f64>()
                    + b;
                let margin = binary_y[i] * score;

                if margin < 1.0 {
                    // Misclassified or within margin
                    for j in 0..d {
                        w[j] += lr * (c * binary_y[i] * x_train[i][j] - w[j] / (n as f64));
                    }
                    b += lr * c * binary_y[i];
                } else {
                    // Correctly classified, just regularize
                    for j in 0..d {
                        w[j] -= lr * w[j] / (n as f64);
                    }
                }
            }
        }

        all_weights.push(w);
        all_intercepts.push(b);
    }

    Ok(TrainedArtifact::SvmClassifier {
        weights: all_weights,
        intercepts: all_intercepts,
        classes,
    })
}

/// Train an SVM regressor using epsilon-insensitive loss SGD.
pub fn train_regressor(
    x_train: &[Vec<f64>],
    y_train: &[String],
    hyperparams: &serde_json::Value,
) -> Result<TrainedArtifact, ModelError> {
    if x_train.is_empty() {
        return Err(ModelError::InvalidInput("Empty training data".into()));
    }
    if x_train.len() != y_train.len() {
        return Err(ModelError::InvalidInput(format!(
            "x_train and y_train length mismatch: {} vs {}",
            x_train.len(),
            y_train.len()
        )));
    }
    let c = hyperparams.get("C").and_then(|v| v.as_f64()).unwrap_or(1.0);
    let epsilon = hyperparams
        .get("epsilon")
        .and_then(|v| v.as_f64())
        .unwrap_or(0.1);
    let max_iter = hyperparams
        .get("max_iterations")
        .and_then(|v| v.as_u64())
        .unwrap_or(100) as usize;
    let lr = hyperparams
        .get("learning_rate")
        .and_then(|v| v.as_f64())
        .unwrap_or(0.01);

    let n = x_train.len();
    let d = if n > 0 { x_train[0].len() } else { 0 };
    let y: Vec<f64> = y_train
        .iter()
        .map(|s| s.parse::<f64>().unwrap_or(0.0))
        .collect();

    let mut w = vec![0.0; d];
    let mut b = 0.0;

    for _ in 0..max_iter {
        for i in 0..n {
            let pred: f64 = x_train[i]
                .iter()
                .zip(w.iter())
                .map(|(&x, &wi)| x * wi)
                .sum::<f64>()
                + b;
            let diff = y[i] - pred;

            if diff.abs() > epsilon {
                let sign = if diff > 0.0 { 1.0 } else { -1.0 };
                for j in 0..d {
                    w[j] += lr * (c * sign * x_train[i][j] - w[j] / n as f64);
                }
                b += lr * c * sign;
            } else {
                for j in 0..d {
                    w[j] -= lr * w[j] / n as f64;
                }
            }
        }
    }

    Ok(TrainedArtifact::SvmRegressor {
        weights: w,
        intercept: b,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_svm_classifier() {
        let x = vec![
            vec![0.0, 0.0],
            vec![0.5, 0.0],
            vec![0.0, 0.5],
            vec![3.0, 3.0],
            vec![3.5, 3.0],
            vec![3.0, 3.5],
        ];
        let y: Vec<String> = vec!["A", "A", "A", "B", "B", "B"]
            .into_iter()
            .map(String::from)
            .collect();

        let artifact =
            train_classifier(&x, &y, &serde_json::json!({"C": 1.0, "max_iterations": 50})).unwrap();
        assert!(matches!(artifact, TrainedArtifact::SvmClassifier { .. }));
    }

    #[test]
    fn test_svm_regressor() {
        let x = vec![vec![1.0], vec![2.0], vec![3.0], vec![4.0], vec![5.0]];
        let y: Vec<String> = vec!["2.0", "4.0", "6.0", "8.0", "10.0"]
            .into_iter()
            .map(String::from)
            .collect();

        let artifact =
            train_regressor(&x, &y, &serde_json::json!({"C": 1.0, "epsilon": 0.1})).unwrap();
        assert!(matches!(artifact, TrainedArtifact::SvmRegressor { .. }));
    }
}
