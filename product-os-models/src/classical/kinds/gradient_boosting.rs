//! Gradient Boosting: additive ensemble of shallow trees on residuals/gradients.

use super::SimpleRng;
use crate::classical::adapter::*;
use crate::core::traits::*;
use crate::core::types::ModelError;

/// Factory: create a Gradient Boosting Classifier model kind.
pub fn gradient_boosting_classifier_kind() -> ClassicalModelKind {
    ClassicalModelKind::new(
        "classical-gradient-boosting-classifier",
        "Gradient Boosting Classifier",
        ClassicalAlgorithm::GradientBoostingClassifier,
        super::super::education::gradient_boosting::education(),
        gb_hyperparams(),
        DataRequirements {
            min_samples: 10,
            input_types: vec!["numeric".into()],
            target_type: Some("categorical".into()),
            supports_missing: false,
        },
    )
}

/// Factory: create a Gradient Boosting Regressor model kind.
pub fn gradient_boosting_regressor_kind() -> ClassicalModelKind {
    ClassicalModelKind::new(
        "classical-gradient-boosting-regressor",
        "Gradient Boosting Regressor",
        ClassicalAlgorithm::GradientBoostingRegressor,
        super::super::education::gradient_boosting::education(),
        gb_hyperparams(),
        DataRequirements {
            min_samples: 10,
            input_types: vec!["numeric".into()],
            target_type: Some("numeric".into()),
            supports_missing: false,
        },
    )
}

fn gb_hyperparams() -> HyperparameterSchema {
    HyperparameterSchema {
        parameters: vec![
            HyperparameterDef {
                name: "n_estimators".into(),
                description: "Number of boosting stages (trees).".into(),
                param_type: ParamType::Int,
                default: serde_json::json!(100),
                constraints: Some(ParamConstraints {
                    min: Some(1.0),
                    max: Some(2000.0),
                    step: Some(1.0),
                }),
            },
            HyperparameterDef {
                name: "learning_rate".into(),
                description: "Shrinks the contribution of each tree.".into(),
                param_type: ParamType::Float,
                default: serde_json::json!(0.1),
                constraints: Some(ParamConstraints {
                    min: Some(0.01),
                    max: Some(1.0),
                    step: Some(0.01),
                }),
            },
            HyperparameterDef {
                name: "max_depth".into(),
                description: "Maximum depth of each tree.".into(),
                param_type: ParamType::Int,
                default: serde_json::json!(3),
                constraints: Some(ParamConstraints {
                    min: Some(1.0),
                    max: Some(20.0),
                    step: Some(1.0),
                }),
            },
            HyperparameterDef {
                name: "subsample".into(),
                description: "Fraction of samples to use for each tree (1.0 = no subsampling)."
                    .into(),
                param_type: ParamType::Float,
                default: serde_json::json!(1.0),
                constraints: Some(ParamConstraints {
                    min: Some(0.1),
                    max: Some(1.0),
                    step: Some(0.05),
                }),
            },
        ],
    }
}

/// Train a Gradient Boosting Classifier (one-vs-all, log-loss gradient).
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
    let n_estimators = hyperparams
        .get("n_estimators")
        .and_then(|v| v.as_u64())
        .unwrap_or(100) as usize;
    let learning_rate = hyperparams
        .get("learning_rate")
        .and_then(|v| v.as_f64())
        .unwrap_or(0.1);
    let max_depth = hyperparams
        .get("max_depth")
        .and_then(|v| v.as_u64())
        .unwrap_or(3) as usize;
    let subsample = hyperparams
        .get("subsample")
        .and_then(|v| v.as_f64())
        .unwrap_or(1.0);

    let mut classes: Vec<String> = y_train.iter().cloned().collect();
    classes.sort();
    classes.dedup();
    let k = classes.len();
    if k < 2 {
        return Err(ModelError::InvalidInput(
            "Need at least 2 classes for classification".into(),
        ));
    }

    let n = x_train.len();
    let mut rng = SimpleRng::new(42);

    // One-vs-all: for each class c, maintain F_c and fit trees on negative gradient
    let mut initial_f0: Vec<f64> = Vec::with_capacity(k);
    let mut trees_per_class: Vec<Vec<DecisionTreeNode>> = Vec::with_capacity(k);

    for c in 0..k {
        let class_label = &classes[c];
        let y_binary: Vec<f64> = y_train
            .iter()
            .map(|y| if y == class_label { 1.0 } else { 0.0 })
            .collect();
        let prior = y_binary.iter().sum::<f64>() / n as f64;
        let f0 = if prior <= 0.0 || prior >= 1.0 {
            0.0
        } else {
            (prior / (1.0 - prior)).ln()
        };
        initial_f0.push(f0);

        let mut f: Vec<f64> = vec![f0; n];
        let mut class_trees: Vec<DecisionTreeNode> = Vec::with_capacity(n_estimators);

        for _ in 0..n_estimators {
            // Subsample indices
            let indices: Vec<usize> = if subsample >= 1.0 {
                (0..n).collect()
            } else {
                let m = (n as f64 * subsample).ceil() as usize;
                (0..m).map(|_| (rng.next_u64() as usize) % n).collect()
            };

            // Negative gradient: r_i = y_binary_i - sigmoid(f_i)
            let residuals: Vec<String> = indices
                .iter()
                .map(|&i| {
                    let p = sigmoid(f[i]);
                    let r = y_binary[i] - p;
                    format!("{}", r)
                })
                .collect();

            let x_sub: Vec<Vec<f64>> = indices.iter().map(|&i| x_train[i].clone()).collect();

            let tree_artifact = super::decision_tree::train_regressor(
                &x_sub,
                &residuals,
                &serde_json::json!({"max_depth": max_depth, "min_samples_split": 2}),
            )?;
            if let TrainedArtifact::DecisionTreeRegressor { tree } = tree_artifact {
                class_trees.push(tree.clone());
                // Update F for all samples (not just subsample)
                for i in 0..n {
                    let pred: f64 = tree.predict(&x_train[i]).parse().unwrap_or(0.0);
                    f[i] += learning_rate * pred;
                }
            }
        }
        trees_per_class.push(class_trees);
    }

    Ok(TrainedArtifact::GradientBoostingClassifier {
        initial_f0,
        trees_per_class,
        learning_rate,
        classes,
    })
}

/// Train a Gradient Boosting Regressor (iterative residual fitting).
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
    let y_num: Vec<f64> = y_train
        .iter()
        .map(|s| s.parse::<f64>())
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| ModelError::InvalidInput(format!("Non-numeric target value: {}", e)))?;

    let n_estimators = hyperparams
        .get("n_estimators")
        .and_then(|v| v.as_u64())
        .unwrap_or(100) as usize;
    let learning_rate = hyperparams
        .get("learning_rate")
        .and_then(|v| v.as_f64())
        .unwrap_or(0.1);
    let max_depth = hyperparams
        .get("max_depth")
        .and_then(|v| v.as_u64())
        .unwrap_or(3) as usize;
    let subsample = hyperparams
        .get("subsample")
        .and_then(|v| v.as_f64())
        .unwrap_or(1.0);

    let n = x_train.len();
    let initial_mean = y_num.iter().sum::<f64>() / n as f64;
    let mut predictions: Vec<f64> = vec![initial_mean; n];
    let mut trees: Vec<DecisionTreeNode> = Vec::with_capacity(n_estimators);
    let mut rng = SimpleRng::new(42);

    for _ in 0..n_estimators {
        // Residuals
        let residuals: Vec<String> = y_num
            .iter()
            .zip(predictions.iter())
            .map(|(y, p)| format!("{}", y - p))
            .collect();

        // Subsample
        let (x_sub, res_sub): (Vec<Vec<f64>>, Vec<String>) = if subsample >= 1.0 {
            (x_train.to_vec(), residuals)
        } else {
            let m = (n as f64 * subsample).ceil() as usize;
            let indices: Vec<usize> = (0..m).map(|_| (rng.next_u64() as usize) % n).collect();
            let x_sub: Vec<Vec<f64>> = indices.iter().map(|&i| x_train[i].clone()).collect();
            let res_sub: Vec<String> = indices.iter().map(|&i| residuals[i].clone()).collect();
            (x_sub, res_sub)
        };

        let tree_artifact = super::decision_tree::train_regressor(
            &x_sub,
            &res_sub,
            &serde_json::json!({"max_depth": max_depth, "min_samples_split": 2}),
        )?;
        if let TrainedArtifact::DecisionTreeRegressor { tree } = tree_artifact {
            trees.push(tree.clone());
            for i in 0..n {
                let pred: f64 = tree.predict(&x_train[i]).parse().unwrap_or(0.0);
                predictions[i] += learning_rate * pred;
            }
        }
    }

    Ok(TrainedArtifact::GradientBoostingRegressor {
        initial_mean,
        trees,
        learning_rate,
    })
}

fn sigmoid(x: f64) -> f64 {
    1.0 / (1.0 + (-x).exp())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_gradient_boosting_classifier() {
        let x = vec![
            vec![1.0, 0.0],
            vec![2.0, 0.0],
            vec![3.0, 0.0],
            vec![4.0, 0.0],
            vec![5.0, 0.0],
            vec![6.0, 1.0],
            vec![7.0, 1.0],
            vec![8.0, 1.0],
            vec![9.0, 1.0],
            vec![10.0, 1.0],
        ];
        let y: Vec<String> = vec!["A", "A", "A", "A", "A", "B", "B", "B", "B", "B"]
            .into_iter()
            .map(String::from)
            .collect();

        let artifact = train_classifier(
            &x,
            &y,
            &serde_json::json!({"n_estimators": 10, "learning_rate": 0.1, "max_depth": 3}),
        )
        .unwrap();
        assert!(matches!(
            artifact,
            TrainedArtifact::GradientBoostingClassifier { .. }
        ));
    }

    #[test]
    fn test_gradient_boosting_regressor() {
        let x = vec![vec![1.0], vec![2.0], vec![3.0], vec![4.0], vec![5.0]];
        let y: Vec<String> = vec!["1.0", "2.0", "3.0", "4.0", "5.0"]
            .into_iter()
            .map(String::from)
            .collect();

        let artifact = train_regressor(
            &x,
            &y,
            &serde_json::json!({"n_estimators": 10, "learning_rate": 0.1}),
        )
        .unwrap();
        assert!(matches!(
            artifact,
            TrainedArtifact::GradientBoostingRegressor { .. }
        ));
    }
}
