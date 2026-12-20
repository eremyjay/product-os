//! AdaBoost: ensemble of decision stumps with adaptive reweighting.

use std::collections::HashMap;

use super::SimpleRng;
use crate::classical::adapter::*;
use crate::core::traits::*;
use crate::core::types::ModelError;

/// Factory: create an AdaBoost Classifier model kind.
pub fn adaboost_classifier_kind() -> ClassicalModelKind {
    ClassicalModelKind::new(
        "classical-adaboost-classifier",
        "AdaBoost Classifier",
        ClassicalAlgorithm::AdaBoostClassifier,
        super::super::education::adaboost::education(),
        ada_hyperparams(),
        DataRequirements {
            min_samples: 10,
            input_types: vec!["numeric".into()],
            target_type: Some("categorical".into()),
            supports_missing: false,
        },
    )
}

/// Factory: create an AdaBoost Regressor model kind.
pub fn adaboost_regressor_kind() -> ClassicalModelKind {
    ClassicalModelKind::new(
        "classical-adaboost-regressor",
        "AdaBoost Regressor",
        ClassicalAlgorithm::AdaBoostRegressor,
        super::super::education::adaboost::education(),
        ada_hyperparams(),
        DataRequirements {
            min_samples: 10,
            input_types: vec!["numeric".into()],
            target_type: Some("numeric".into()),
            supports_missing: false,
        },
    )
}

fn ada_hyperparams() -> HyperparameterSchema {
    HyperparameterSchema {
        parameters: vec![
            HyperparameterDef {
                name: "n_estimators".into(),
                description: "Number of weak learners (decision stumps).".into(),
                param_type: ParamType::Int,
                default: serde_json::json!(50),
                constraints: Some(ParamConstraints {
                    min: Some(1.0),
                    max: Some(500.0),
                    step: Some(1.0),
                }),
            },
            HyperparameterDef {
                name: "learning_rate".into(),
                description: "Shrinks the contribution of each stump.".into(),
                param_type: ParamType::Float,
                default: serde_json::json!(1.0),
                constraints: Some(ParamConstraints {
                    min: Some(0.01),
                    max: Some(2.0),
                    step: Some(0.01),
                }),
            },
        ],
    }
}

/// Train an AdaBoost Classifier (SAMME with decision stumps).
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
        .unwrap_or(50) as usize;
    let learning_rate = hyperparams
        .get("learning_rate")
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
    let mut weights: Vec<f64> = vec![1.0 / n as f64; n];
    let mut stumps: Vec<DecisionTreeNode> = Vec::with_capacity(n_estimators);
    let mut alphas: Vec<f64> = Vec::with_capacity(n_estimators);

    for _ in 0..n_estimators {
        let total_w: f64 = weights.iter().sum();
        let norm_weights: Vec<f64> = weights.iter().map(|w| w / total_w).collect();

        let stump = build_weighted_stump_classifier(x_train, y_train, &norm_weights, &classes)?;

        let mut weighted_err = 0.0;
        for i in 0..n {
            let pred = stump.predict(&x_train[i]);
            if pred != y_train[i] {
                weighted_err += norm_weights[i];
            }
        }

        if weighted_err >= 1.0 - 1e-10 || weighted_err <= 1e-10 {
            break;
        }

        let alpha = (1.0 - weighted_err) / weighted_err;
        let alpha = alpha.ln() + (k as f64 - 1.0).ln();
        let alpha = learning_rate * alpha;

        for i in 0..n {
            let pred = stump.predict(&x_train[i]);
            if pred != y_train[i] {
                weights[i] *= alpha.exp();
            }
        }

        stumps.push(stump);
        alphas.push(alpha);
    }

    Ok(TrainedArtifact::AdaBoostClassifier {
        stumps,
        alphas,
        classes,
    })
}

/// Build a decision stump (single split) that minimizes weighted classification error.
fn build_weighted_stump_classifier(
    x: &[Vec<f64>],
    y: &[String],
    weights: &[f64],
    _classes: &[String],
) -> Result<DecisionTreeNode, ModelError> {
    let n = x.len();
    if n == 0 {
        return Err(ModelError::InvalidInput("Empty data for stump".into()));
    }
    let n_features = x[0].len();
    let total_w: f64 = weights.iter().sum();
    if total_w <= 0.0 {
        return Err(ModelError::InvalidInput(
            "Total weight must be positive".into(),
        ));
    }

    let majority_all = weighted_majority_class(y, weights, &(0..n).collect::<Vec<_>>());
    let mut best_err = 1.0;
    let mut best_feature = 0;
    let mut best_threshold = 0.0;
    let mut best_left_pred = majority_all.clone();
    let mut best_right_pred = majority_all.clone();
    let mut best_left = Vec::new();
    let mut best_right = Vec::new();

    for feat in 0..n_features {
        let mut values: Vec<f64> = x
            .iter()
            .map(|r| r.get(feat).copied().unwrap_or(0.0))
            .collect();
        values.sort_by(|a, b| a.total_cmp(b));
        values.dedup();

        for window in values.windows(2) {
            let threshold = (window[0] + window[1]) / 2.0;
            let left: Vec<usize> = (0..n)
                .filter(|&i| x[i].get(feat).copied().unwrap_or(0.0) <= threshold)
                .collect();
            let right: Vec<usize> = (0..n)
                .filter(|&i| x[i].get(feat).copied().unwrap_or(0.0) > threshold)
                .collect();

            if left.is_empty() || right.is_empty() {
                continue;
            }

            let left_pred = weighted_majority_class(y, weights, &left);
            let right_pred = weighted_majority_class(y, weights, &right);

            let mut err = 0.0;
            for &i in &left {
                if y[i] != left_pred {
                    err += weights[i];
                }
            }
            for &i in &right {
                if y[i] != right_pred {
                    err += weights[i];
                }
            }
            let err = err / total_w;

            if err < best_err {
                best_err = err;
                best_feature = feat;
                best_threshold = threshold;
                best_left_pred = left_pred;
                best_right_pred = right_pred;
                best_left = left;
                best_right = right;
            }
        }
    }

    if best_left.is_empty() || best_right.is_empty() {
        return Ok(DecisionTreeNode::Leaf {
            value: majority_all,
        });
    }

    Ok(DecisionTreeNode::Split {
        feature_idx: best_feature,
        threshold: best_threshold,
        left: Box::new(DecisionTreeNode::Leaf {
            value: best_left_pred,
        }),
        right: Box::new(DecisionTreeNode::Leaf {
            value: best_right_pred,
        }),
    })
}

fn weighted_majority_class(y: &[String], weights: &[f64], indices: &[usize]) -> String {
    let mut weighted_counts: HashMap<String, f64> = HashMap::new();
    for &i in indices {
        *weighted_counts.entry(y[i].clone()).or_insert(0.0) += weights[i];
    }
    weighted_counts
        .into_iter()
        .max_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal))
        .map(|(c, _)| c)
        .unwrap_or_default()
}

/// Train an AdaBoost Regressor (AdaBoost.R2 with resampling).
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
        .unwrap_or(50) as usize;
    let learning_rate = hyperparams
        .get("learning_rate")
        .and_then(|v| v.as_f64())
        .unwrap_or(1.0);

    let n = x_train.len();
    let mut weights: Vec<f64> = vec![1.0 / n as f64; n];
    let mut stumps: Vec<DecisionTreeNode> = Vec::with_capacity(n_estimators);
    let mut alphas: Vec<f64> = Vec::with_capacity(n_estimators);
    let mut rng = SimpleRng::new(42);

    for _ in 0..n_estimators {
        let total_w: f64 = weights.iter().sum();
        if total_w <= 0.0 {
            break;
        }

        let cumsum: Vec<f64> = weights
            .iter()
            .scan(0.0, |acc, &w| {
                *acc += w / total_w;
                Some(*acc)
            })
            .collect();

        let indices: Vec<usize> = (0..n)
            .map(|_| {
                let u = rng.next_f64();
                cumsum.iter().position(|&c| c >= u).unwrap_or(n - 1)
            })
            .collect();

        let x_boot: Vec<Vec<f64>> = indices.iter().map(|&i| x_train[i].clone()).collect();
        let y_boot: Vec<String> = indices.iter().map(|&i| format!("{}", y_num[i])).collect();

        let tree_artifact = super::decision_tree::train_regressor(
            &x_boot,
            &y_boot,
            &serde_json::json!({"max_depth": 1, "min_samples_split": 2}),
        )?;

        if let TrainedArtifact::DecisionTreeRegressor { tree } = tree_artifact {
            let preds: Vec<f64> = x_train
                .iter()
                .map(|row| tree.predict(row).parse().unwrap_or(0.0))
                .collect();

            let max_err = y_num
                .iter()
                .zip(preds.iter())
                .map(|(a, b)| (a - b).abs())
                .fold(0.0_f64, f64::max)
                .max(1e-10);

            let losses: Vec<f64> = y_num
                .iter()
                .zip(preds.iter())
                .map(|(yi, pi)| (yi - pi).abs() / max_err)
                .collect();

            let mut weighted_err = 0.0;
            for i in 0..n {
                weighted_err += weights[i] * losses[i];
            }
            weighted_err /= total_w;

            if weighted_err >= 1.0 - 1e-10 || weighted_err <= 1e-10 {
                break;
            }

            let beta = weighted_err / (1.0 - weighted_err);
            let alpha = learning_rate * (1.0 / beta).ln();

            for i in 0..n {
                weights[i] *= beta.powf(1.0 - losses[i]);
            }

            stumps.push(tree);
            alphas.push(alpha);
        }
    }

    Ok(TrainedArtifact::AdaBoostRegressor { stumps, alphas })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_adaboost_classifier() {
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
            &serde_json::json!({"n_estimators": 10, "learning_rate": 1.0}),
        )
        .unwrap();
        assert!(matches!(
            artifact,
            TrainedArtifact::AdaBoostClassifier { .. }
        ));
    }

    #[test]
    fn test_adaboost_regressor() {
        let x = vec![vec![1.0], vec![2.0], vec![3.0], vec![4.0], vec![5.0]];
        let y: Vec<String> = vec!["1.0", "2.0", "3.0", "4.0", "5.0"]
            .into_iter()
            .map(String::from)
            .collect();

        let artifact = train_regressor(
            &x,
            &y,
            &serde_json::json!({"n_estimators": 10, "learning_rate": 1.0}),
        )
        .unwrap();
        assert!(matches!(
            artifact,
            TrainedArtifact::AdaBoostRegressor { .. }
        ));
    }
}
