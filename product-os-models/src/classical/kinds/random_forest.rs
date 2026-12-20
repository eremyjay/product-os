//! Random Forest: ensemble of decision trees with bagging.

use super::SimpleRng;
use crate::classical::adapter::*;
use crate::core::traits::*;
use crate::core::types::ModelError;

/// Factory: create a Random Forest Classifier model kind.
pub fn random_forest_classifier_kind() -> ClassicalModelKind {
    ClassicalModelKind::new(
        "classical-random-forest-classifier",
        "Random Forest Classifier",
        ClassicalAlgorithm::RandomForestClassifier,
        super::super::education::random_forest::education(),
        rf_hyperparams(),
        DataRequirements {
            min_samples: 10,
            input_types: vec!["numeric".into()],
            target_type: Some("categorical".into()),
            supports_missing: false,
        },
    )
}

/// Factory: create a Random Forest Regressor model kind.
pub fn random_forest_regressor_kind() -> ClassicalModelKind {
    ClassicalModelKind::new(
        "classical-random-forest-regressor",
        "Random Forest Regressor",
        ClassicalAlgorithm::RandomForestRegressor,
        super::super::education::random_forest::education(),
        rf_hyperparams(),
        DataRequirements {
            min_samples: 10,
            input_types: vec!["numeric".into()],
            target_type: Some("numeric".into()),
            supports_missing: false,
        },
    )
}

fn rf_hyperparams() -> HyperparameterSchema {
    HyperparameterSchema {
        parameters: vec![
            HyperparameterDef {
                name: "n_estimators".into(),
                description: "Number of trees in the forest.".into(),
                param_type: ParamType::Int,
                default: serde_json::json!(10),
                constraints: Some(ParamConstraints {
                    min: Some(1.0),
                    max: Some(1000.0),
                    step: Some(1.0),
                }),
            },
            HyperparameterDef {
                name: "max_depth".into(),
                description: "Maximum depth of each tree.".into(),
                param_type: ParamType::Int,
                default: serde_json::json!(8),
                constraints: Some(ParamConstraints {
                    min: Some(1.0),
                    max: Some(100.0),
                    step: Some(1.0),
                }),
            },
            HyperparameterDef {
                name: "max_features".into(),
                description: "Number of features to consider at each split ('sqrt' or integer)."
                    .into(),
                param_type: ParamType::Categorical(vec![
                    "sqrt".into(),
                    "log2".into(),
                    "all".into(),
                ]),
                default: serde_json::json!("sqrt"),
                constraints: None,
            },
            HyperparameterDef {
                name: "min_samples_split".into(),
                description: "Minimum samples to split a node.".into(),
                param_type: ParamType::Int,
                default: serde_json::json!(2),
                constraints: Some(ParamConstraints {
                    min: Some(2.0),
                    max: Some(100.0),
                    step: Some(1.0),
                }),
            },
        ],
    }
}

/// Train a Random Forest Classifier.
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
        .unwrap_or(10) as usize;
    let max_depth = hyperparams
        .get("max_depth")
        .and_then(|v| v.as_u64())
        .unwrap_or(8) as usize;
    let min_split = hyperparams
        .get("min_samples_split")
        .and_then(|v| v.as_u64())
        .unwrap_or(2) as usize;
    let max_features_str = hyperparams
        .get("max_features")
        .and_then(|v| v.as_str())
        .unwrap_or("sqrt");

    let n = x_train.len();
    let d = if n > 0 { x_train[0].len() } else { 0 };
    let max_features = compute_max_features(max_features_str, d);

    let mut rng = SimpleRng::new(42);
    let mut trees = Vec::with_capacity(n_estimators);

    for _ in 0..n_estimators {
        // Bootstrap sample
        let indices: Vec<usize> = (0..n).map(|_| (rng.next_u64() as usize) % n).collect();
        let x_boot: Vec<Vec<f64>> = indices
            .iter()
            .map(|&i| select_features(&x_train[i], d, max_features, &mut rng))
            .collect();
        let y_boot: Vec<String> = indices.iter().map(|&i| y_train[i].clone()).collect();

        // Build a tree on the bootstrap sample
        let tree_artifact = super::decision_tree::train_classifier(
            &x_boot,
            &y_boot,
            &serde_json::json!({"max_depth": max_depth, "min_samples_split": min_split, "criterion": "gini"}),
        )?;
        if let TrainedArtifact::DecisionTreeClassifier { tree, .. } = tree_artifact {
            trees.push(tree);
        }
    }

    let mut classes: Vec<String> = y_train.iter().cloned().collect();
    classes.sort();
    classes.dedup();

    Ok(TrainedArtifact::RandomForestClassifier { trees, classes })
}

/// Train a Random Forest Regressor.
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
    let n_estimators = hyperparams
        .get("n_estimators")
        .and_then(|v| v.as_u64())
        .unwrap_or(10) as usize;
    let max_depth = hyperparams
        .get("max_depth")
        .and_then(|v| v.as_u64())
        .unwrap_or(8) as usize;
    let min_split = hyperparams
        .get("min_samples_split")
        .and_then(|v| v.as_u64())
        .unwrap_or(2) as usize;

    let n = x_train.len();
    let mut rng = SimpleRng::new(42);
    let mut trees = Vec::with_capacity(n_estimators);

    for _ in 0..n_estimators {
        let indices: Vec<usize> = (0..n).map(|_| (rng.next_u64() as usize) % n).collect();
        let x_boot: Vec<Vec<f64>> = indices.iter().map(|&i| x_train[i].clone()).collect();
        let y_boot: Vec<String> = indices.iter().map(|&i| y_train[i].clone()).collect();

        let tree_artifact = super::decision_tree::train_regressor(
            &x_boot,
            &y_boot,
            &serde_json::json!({"max_depth": max_depth, "min_samples_split": min_split}),
        )?;
        if let TrainedArtifact::DecisionTreeRegressor { tree } = tree_artifact {
            trees.push(tree);
        }
    }

    Ok(TrainedArtifact::RandomForestRegressor { trees })
}

fn compute_max_features(strategy: &str, n_features: usize) -> usize {
    match strategy {
        "sqrt" => (n_features as f64).sqrt().ceil() as usize,
        "log2" => (n_features as f64).log2().ceil().max(1.0) as usize,
        "all" => n_features,
        _ => n_features,
    }
}

/// Select a random subset of features from a row.
/// For simplicity, we select `max_features` features and zero out the rest.
fn select_features(
    row: &[f64],
    n_features: usize,
    max_features: usize,
    rng: &mut SimpleRng,
) -> Vec<f64> {
    if max_features >= n_features {
        return row.to_vec();
    }
    let mut selected: Vec<bool> = vec![false; n_features];
    let mut count = 0;
    while count < max_features {
        let idx = (rng.next_u64() as usize) % n_features;
        if !selected[idx] {
            selected[idx] = true;
            count += 1;
        }
    }
    row.iter()
        .enumerate()
        .map(|(i, &v)| if selected[i] { v } else { 0.0 })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_random_forest_classifier() {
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
            &serde_json::json!({"n_estimators": 5, "max_depth": 5}),
        )
        .unwrap();
        assert!(matches!(
            artifact,
            TrainedArtifact::RandomForestClassifier { .. }
        ));
    }

    #[test]
    fn test_random_forest_regressor() {
        let x = vec![vec![1.0], vec![2.0], vec![3.0], vec![4.0], vec![5.0]];
        let y: Vec<String> = vec!["1.0", "2.0", "3.0", "4.0", "5.0"]
            .into_iter()
            .map(String::from)
            .collect();

        let artifact = train_regressor(&x, &y, &serde_json::json!({"n_estimators": 5})).unwrap();
        assert!(matches!(
            artifact,
            TrainedArtifact::RandomForestRegressor { .. }
        ));
    }
}
