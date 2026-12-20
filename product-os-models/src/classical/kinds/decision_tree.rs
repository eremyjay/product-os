//! Decision Tree: classification and regression via recursive splitting.

use std::collections::HashMap;

use crate::classical::adapter::*;
use crate::core::traits::*;
use crate::core::types::ModelError;

/// Factory: create a Decision Tree Classifier model kind.
pub fn decision_tree_classifier_kind() -> ClassicalModelKind {
    ClassicalModelKind::new(
        "classical-decision-tree-classifier",
        "Decision Tree Classifier",
        ClassicalAlgorithm::DecisionTreeClassifier,
        super::super::education::decision_tree::education(),
        tree_hyperparams(true),
        DataRequirements {
            min_samples: 5,
            input_types: vec!["numeric".into()],
            target_type: Some("categorical".into()),
            supports_missing: false,
        },
    )
}

/// Factory: create a Decision Tree Regressor model kind.
pub fn decision_tree_regressor_kind() -> ClassicalModelKind {
    ClassicalModelKind::new(
        "classical-decision-tree-regressor",
        "Decision Tree Regressor",
        ClassicalAlgorithm::DecisionTreeRegressor,
        super::super::education::decision_tree::education(),
        tree_hyperparams(false),
        DataRequirements {
            min_samples: 5,
            input_types: vec!["numeric".into()],
            target_type: Some("numeric".into()),
            supports_missing: false,
        },
    )
}

fn tree_hyperparams(is_classifier: bool) -> HyperparameterSchema {
    let mut params = vec![
        HyperparameterDef {
            name: "max_depth".into(),
            description: "Maximum depth of the tree. None means unlimited.".into(),
            param_type: ParamType::Int,
            default: serde_json::json!(10),
            constraints: Some(ParamConstraints {
                min: Some(1.0),
                max: Some(100.0),
                step: Some(1.0),
            }),
        },
        HyperparameterDef {
            name: "min_samples_split".into(),
            description: "Minimum samples required to split an internal node.".into(),
            param_type: ParamType::Int,
            default: serde_json::json!(2),
            constraints: Some(ParamConstraints {
                min: Some(2.0),
                max: Some(100.0),
                step: Some(1.0),
            }),
        },
    ];
    if is_classifier {
        params.push(HyperparameterDef {
            name: "criterion".into(),
            description: "Split criterion.".into(),
            param_type: ParamType::Categorical(vec!["gini".into(), "entropy".into()]),
            default: serde_json::json!("gini"),
            constraints: None,
        });
    }
    HyperparameterSchema { parameters: params }
}

/// Train a classification decision tree.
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
    let max_depth = hyperparams
        .get("max_depth")
        .and_then(|v| v.as_u64())
        .unwrap_or(10) as usize;
    let min_split = hyperparams
        .get("min_samples_split")
        .and_then(|v| v.as_u64())
        .unwrap_or(2) as usize;
    let criterion = hyperparams
        .get("criterion")
        .and_then(|v| v.as_str())
        .unwrap_or("gini");

    let indices: Vec<usize> = (0..x_train.len()).collect();
    let tree = build_classification_tree(
        x_train, y_train, &indices, max_depth, min_split, criterion, 0,
    );

    let mut classes: Vec<String> = y_train.iter().cloned().collect();
    classes.sort();
    classes.dedup();

    Ok(TrainedArtifact::DecisionTreeClassifier { tree, classes })
}

/// Train a regression decision tree.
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
    let max_depth = hyperparams
        .get("max_depth")
        .and_then(|v| v.as_u64())
        .unwrap_or(10) as usize;
    let min_split = hyperparams
        .get("min_samples_split")
        .and_then(|v| v.as_u64())
        .unwrap_or(2) as usize;

    let y_num: Vec<f64> = y_train
        .iter()
        .map(|s| s.parse::<f64>())
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| ModelError::InvalidInput(format!("Non-numeric target value: {}", e)))?;
    let indices: Vec<usize> = (0..x_train.len()).collect();
    let tree = build_regression_tree(x_train, &y_num, &indices, max_depth, min_split, 0);

    Ok(TrainedArtifact::DecisionTreeRegressor { tree })
}

// ---------------------------------------------------------------------------
// Classification tree building
// ---------------------------------------------------------------------------

fn build_classification_tree(
    x: &[Vec<f64>],
    y: &[String],
    indices: &[usize],
    max_depth: usize,
    min_split: usize,
    criterion: &str,
    depth: usize,
) -> DecisionTreeNode {
    // Majority class
    let majority = majority_class(y, indices);

    // Stop conditions
    if depth >= max_depth || indices.len() < min_split || is_pure(y, indices) {
        return DecisionTreeNode::Leaf { value: majority };
    }

    let n_features = if indices.is_empty() {
        0
    } else {
        x[indices[0]].len()
    };
    let mut best_gain = f64::NEG_INFINITY;
    let mut best_feature = 0;
    let mut best_threshold = 0.0;
    let mut best_left = Vec::new();
    let mut best_right = Vec::new();

    let parent_impurity = if criterion == "entropy" {
        entropy(y, indices)
    } else {
        gini(y, indices)
    };

    for feat in 0..n_features {
        let mut values: Vec<f64> = indices.iter().map(|&i| x[i][feat]).collect();
        values.sort_by(|a, b| a.total_cmp(b));
        values.dedup();

        for window in values.windows(2) {
            let threshold = (window[0] + window[1]) / 2.0;
            let left: Vec<usize> = indices
                .iter()
                .filter(|&&i| x[i][feat] <= threshold)
                .cloned()
                .collect();
            let right: Vec<usize> = indices
                .iter()
                .filter(|&&i| x[i][feat] > threshold)
                .cloned()
                .collect();

            if left.is_empty() || right.is_empty() {
                continue;
            }

            let left_impurity = if criterion == "entropy" {
                entropy(y, &left)
            } else {
                gini(y, &left)
            };
            let right_impurity = if criterion == "entropy" {
                entropy(y, &right)
            } else {
                gini(y, &right)
            };
            let n = indices.len() as f64;
            let weighted =
                left.len() as f64 / n * left_impurity + right.len() as f64 / n * right_impurity;
            let gain = parent_impurity - weighted;

            if gain > best_gain {
                best_gain = gain;
                best_feature = feat;
                best_threshold = threshold;
                best_left = left;
                best_right = right;
            }
        }
    }

    if best_gain <= 0.0 || best_left.is_empty() || best_right.is_empty() {
        return DecisionTreeNode::Leaf { value: majority };
    }

    DecisionTreeNode::Split {
        feature_idx: best_feature,
        threshold: best_threshold,
        left: Box::new(build_classification_tree(
            x,
            y,
            &best_left,
            max_depth,
            min_split,
            criterion,
            depth + 1,
        )),
        right: Box::new(build_classification_tree(
            x,
            y,
            &best_right,
            max_depth,
            min_split,
            criterion,
            depth + 1,
        )),
    }
}

fn gini(y: &[String], indices: &[usize]) -> f64 {
    let n = indices.len() as f64;
    if n == 0.0 {
        return 0.0;
    }
    let mut counts: HashMap<&str, usize> = HashMap::new();
    for &i in indices {
        *counts.entry(&y[i]).or_insert(0) += 1;
    }
    1.0 - counts
        .values()
        .map(|&c| (c as f64 / n).powi(2))
        .sum::<f64>()
}

fn entropy(y: &[String], indices: &[usize]) -> f64 {
    let n = indices.len() as f64;
    if n == 0.0 {
        return 0.0;
    }
    let mut counts: HashMap<&str, usize> = HashMap::new();
    for &i in indices {
        *counts.entry(&y[i]).or_insert(0) += 1;
    }
    -counts
        .values()
        .map(|&c| {
            let p = c as f64 / n;
            if p > 0.0 {
                p * p.ln()
            } else {
                0.0
            }
        })
        .sum::<f64>()
}

fn majority_class(y: &[String], indices: &[usize]) -> String {
    let mut counts: HashMap<&str, usize> = HashMap::new();
    for &i in indices {
        *counts.entry(&y[i]).or_insert(0) += 1;
    }
    counts
        .into_iter()
        .max_by_key(|&(_, c)| c)
        .map(|(cls, _)| cls.to_string())
        .unwrap_or_default()
}

fn is_pure(y: &[String], indices: &[usize]) -> bool {
    if indices.is_empty() {
        return true;
    }
    let first = &y[indices[0]];
    indices.iter().all(|&i| &y[i] == first)
}

// ---------------------------------------------------------------------------
// Regression tree building
// ---------------------------------------------------------------------------

fn build_regression_tree(
    x: &[Vec<f64>],
    y: &[f64],
    indices: &[usize],
    max_depth: usize,
    min_split: usize,
    depth: usize,
) -> DecisionTreeNode {
    let mean_val = mean(y, indices);

    if depth >= max_depth || indices.len() < min_split {
        return DecisionTreeNode::Leaf {
            value: format!("{}", mean_val),
        };
    }

    let n_features = if indices.is_empty() {
        0
    } else {
        x[indices[0]].len()
    };
    let parent_mse = mse(y, indices, mean_val);
    let mut best_reduction = f64::NEG_INFINITY;
    let mut best_feature = 0;
    let mut best_threshold = 0.0;
    let mut best_left = Vec::new();
    let mut best_right = Vec::new();

    for feat in 0..n_features {
        let mut values: Vec<f64> = indices.iter().map(|&i| x[i][feat]).collect();
        values.sort_by(|a, b| a.total_cmp(b));
        values.dedup();

        for window in values.windows(2) {
            let threshold = (window[0] + window[1]) / 2.0;
            let left: Vec<usize> = indices
                .iter()
                .filter(|&&i| x[i][feat] <= threshold)
                .cloned()
                .collect();
            let right: Vec<usize> = indices
                .iter()
                .filter(|&&i| x[i][feat] > threshold)
                .cloned()
                .collect();

            if left.is_empty() || right.is_empty() {
                continue;
            }

            let left_mean = mean(y, &left);
            let right_mean = mean(y, &right);
            let n = indices.len() as f64;
            let weighted_mse = left.len() as f64 / n * mse(y, &left, left_mean)
                + right.len() as f64 / n * mse(y, &right, right_mean);
            let reduction = parent_mse - weighted_mse;

            if reduction > best_reduction {
                best_reduction = reduction;
                best_feature = feat;
                best_threshold = threshold;
                best_left = left;
                best_right = right;
            }
        }
    }

    if best_reduction <= 0.0 || best_left.is_empty() || best_right.is_empty() {
        return DecisionTreeNode::Leaf {
            value: format!("{}", mean_val),
        };
    }

    DecisionTreeNode::Split {
        feature_idx: best_feature,
        threshold: best_threshold,
        left: Box::new(build_regression_tree(
            x,
            y,
            &best_left,
            max_depth,
            min_split,
            depth + 1,
        )),
        right: Box::new(build_regression_tree(
            x,
            y,
            &best_right,
            max_depth,
            min_split,
            depth + 1,
        )),
    }
}

fn mean(y: &[f64], indices: &[usize]) -> f64 {
    if indices.is_empty() {
        return 0.0;
    }
    indices.iter().map(|&i| y[i]).sum::<f64>() / indices.len() as f64
}

fn mse(y: &[f64], indices: &[usize], mean_val: f64) -> f64 {
    if indices.is_empty() {
        return 0.0;
    }
    indices
        .iter()
        .map(|&i| (y[i] - mean_val).powi(2))
        .sum::<f64>()
        / indices.len() as f64
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_decision_tree_classifier() {
        let x = vec![
            vec![1.0],
            vec![2.0],
            vec![3.0],
            vec![4.0],
            vec![5.0],
            vec![6.0],
            vec![7.0],
            vec![8.0],
            vec![9.0],
            vec![10.0],
        ];
        let y: Vec<String> = vec!["A", "A", "A", "A", "A", "B", "B", "B", "B", "B"]
            .into_iter()
            .map(String::from)
            .collect();

        let artifact = train_classifier(&x, &y, &serde_json::json!({"max_depth": 5})).unwrap();
        if let TrainedArtifact::DecisionTreeClassifier { tree, classes } = &artifact {
            assert_eq!(classes.len(), 2);
            assert_eq!(tree.predict(&[2.0]), "A");
            assert_eq!(tree.predict(&[9.0]), "B");
        } else {
            unreachable!("Expected DecisionTreeClassifier");
        }
    }

    #[test]
    fn test_decision_tree_regressor() {
        let x = vec![vec![1.0], vec![2.0], vec![3.0], vec![4.0], vec![5.0]];
        let y: Vec<String> = vec!["1.0", "2.0", "3.0", "4.0", "5.0"]
            .into_iter()
            .map(String::from)
            .collect();

        let artifact = train_regressor(&x, &y, &serde_json::json!({"max_depth": 5})).unwrap();
        assert!(matches!(
            artifact,
            TrainedArtifact::DecisionTreeRegressor { .. }
        ));
    }
}
