//! K-Nearest Neighbours: classification and regression.

use crate::classical::adapter::*;
use crate::core::traits::*;
use crate::core::types::ModelError;

/// Factory: create a KNN Classifier model kind.
pub fn knn_classifier_kind() -> ClassicalModelKind {
    ClassicalModelKind::new(
        "classical-knn-classifier",
        "K-Nearest Neighbours Classifier",
        ClassicalAlgorithm::KnnClassifier,
        super::super::education::knn::education(),
        knn_hyperparams(),
        DataRequirements {
            min_samples: 5,
            input_types: vec!["numeric".into()],
            target_type: Some("categorical".into()),
            supports_missing: false,
        },
    )
}

/// Factory: create a KNN Regressor model kind.
pub fn knn_regressor_kind() -> ClassicalModelKind {
    ClassicalModelKind::new(
        "classical-knn-regressor",
        "K-Nearest Neighbours Regressor",
        ClassicalAlgorithm::KnnRegressor,
        super::super::education::knn::education(),
        knn_hyperparams(),
        DataRequirements {
            min_samples: 5,
            input_types: vec!["numeric".into()],
            target_type: Some("numeric".into()),
            supports_missing: false,
        },
    )
}

fn knn_hyperparams() -> HyperparameterSchema {
    HyperparameterSchema {
        parameters: vec![
            HyperparameterDef {
                name: "k".into(),
                description: "Number of nearest neighbours.".into(),
                param_type: ParamType::Int,
                default: serde_json::json!(5),
                constraints: Some(ParamConstraints {
                    min: Some(1.0),
                    max: Some(100.0),
                    step: Some(1.0),
                }),
            },
            HyperparameterDef {
                name: "distance_metric".into(),
                description: "Distance metric to use.".into(),
                param_type: ParamType::Categorical(vec!["euclidean".into(), "manhattan".into()]),
                default: serde_json::json!("euclidean"),
                constraints: None,
            },
            HyperparameterDef {
                name: "weights".into(),
                description: "Weight function: 'uniform' or 'distance'.".into(),
                param_type: ParamType::Categorical(vec!["uniform".into(), "distance".into()]),
                default: serde_json::json!("uniform"),
                constraints: None,
            },
        ],
    }
}

/// Train KNN classifier (stores training data).
pub fn train_classifier(
    x_train: &[Vec<f64>],
    y_train: &[String],
    hyperparams: &serde_json::Value,
) -> Result<TrainedArtifact, ModelError> {
    let k = hyperparams.get("k").and_then(|v| v.as_u64()).unwrap_or(5) as usize;
    Ok(TrainedArtifact::Knn {
        x_train: x_train.to_vec(),
        y_train: y_train.to_vec(),
        k,
    })
}

/// Train KNN regressor (stores training data).
pub fn train_regressor(
    x_train: &[Vec<f64>],
    y_train: &[String],
    hyperparams: &serde_json::Value,
) -> Result<TrainedArtifact, ModelError> {
    let k = hyperparams.get("k").and_then(|v| v.as_u64()).unwrap_or(5) as usize;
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
    if k < 1 {
        return Err(ModelError::InvalidInput("k must be at least 1".into()));
    }
    if k > x_train.len() {
        return Err(ModelError::InvalidInput(format!(
            "k ({}) cannot exceed number of training samples ({})",
            k,
            x_train.len()
        )));
    }
    Ok(TrainedArtifact::Knn {
        x_train: x_train.to_vec(),
        y_train: y_train.to_vec(),
        k,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_knn_classifier() {
        let x = vec![
            vec![0.0, 0.0],
            vec![0.1, 0.1],
            vec![0.2, 0.0],
            vec![5.0, 5.0],
            vec![5.1, 5.1],
            vec![4.9, 4.9],
        ];
        let y: Vec<String> = vec!["A", "A", "A", "B", "B", "B"]
            .into_iter()
            .map(String::from)
            .collect();

        let artifact = train_classifier(&x, &y, &serde_json::json!({"k": 3})).unwrap();
        if let TrainedArtifact::Knn { k, x_train, .. } = &artifact {
            assert_eq!(*k, 3);
            assert_eq!(x_train.len(), 6);
        } else {
            unreachable!("Expected Knn artifact");
        }
    }

    #[test]
    fn test_knn_regressor() {
        let x = vec![vec![1.0], vec![2.0], vec![3.0], vec![4.0], vec![5.0]];
        let y: Vec<String> = vec!["2.0", "4.0", "6.0", "8.0", "10.0"]
            .into_iter()
            .map(String::from)
            .collect();

        let artifact = train_regressor(&x, &y, &serde_json::json!({"k": 2})).unwrap();
        assert!(matches!(artifact, TrainedArtifact::Knn { .. }));
    }
}
