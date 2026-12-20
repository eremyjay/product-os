//! Isolation Forest: anomaly detection via random isolation trees.

use super::SimpleRng;
use crate::classical::adapter::*;
use crate::core::traits::*;
use crate::core::types::ModelError;

/// Factory: create an Isolation Forest model kind.
pub fn isolation_forest_kind() -> ClassicalModelKind {
    ClassicalModelKind::new(
        "classical-isolation-forest",
        "Isolation Forest",
        ClassicalAlgorithm::IsolationForest,
        super::super::education::isolation_forest::education(),
        HyperparameterSchema {
            parameters: vec![
                HyperparameterDef {
                    name: "n_estimators".into(),
                    description: "Number of isolation trees.".into(),
                    param_type: ParamType::Int,
                    default: serde_json::json!(100),
                    constraints: Some(ParamConstraints {
                        min: Some(1.0),
                        max: Some(1000.0),
                        step: Some(1.0),
                    }),
                },
                HyperparameterDef {
                    name: "contamination".into(),
                    description: "Expected fraction of outliers (0.0 to 0.5).".into(),
                    param_type: ParamType::Float,
                    default: serde_json::json!(0.1),
                    constraints: Some(ParamConstraints {
                        min: Some(0.0),
                        max: Some(0.5),
                        step: Some(0.01),
                    }),
                },
                HyperparameterDef {
                    name: "max_samples".into(),
                    description: "Max samples per tree (subsampling).".into(),
                    param_type: ParamType::Int,
                    default: serde_json::json!(256),
                    constraints: Some(ParamConstraints {
                        min: Some(2.0),
                        max: Some(10000.0),
                        step: Some(1.0),
                    }),
                },
            ],
        },
        DataRequirements {
            min_samples: 2,
            input_types: vec!["numeric".into()],
            target_type: None,
            supports_missing: false,
        },
    )
}

/// Train Isolation Forest.
pub fn train(
    x_train: &[Vec<f64>],
    hyperparams: &serde_json::Value,
) -> Result<TrainedArtifact, ModelError> {
    let n_estimators = hyperparams
        .get("n_estimators")
        .and_then(|v| v.as_u64())
        .unwrap_or(100) as usize;
    let contamination = hyperparams
        .get("contamination")
        .and_then(|v| v.as_f64())
        .unwrap_or(0.1)
        .clamp(0.0, 0.5);
    let max_samples = hyperparams
        .get("max_samples")
        .and_then(|v| v.as_u64())
        .unwrap_or(256) as usize;

    let n = x_train.len();
    if n < 2 {
        return Err(ModelError::InvalidInput(
            "Isolation Forest requires at least 2 samples".into(),
        ));
    }

    let d = x_train[0].len();
    let mut rng = SimpleRng::new(42);

    let trees: Vec<IsolationTreeNode> = (0..n_estimators)
        .map(|_| {
            let sample_size = max_samples.min(n);
            let indices: Vec<usize> = if sample_size >= n {
                (0..n).collect()
            } else {
                let mut idx: Vec<usize> = (0..n).collect();
                rng.shuffle(&mut idx);
                idx.truncate(sample_size);
                idx
            };
            let subsample: Vec<Vec<f64>> = indices.iter().map(|&i| x_train[i].clone()).collect();
            build_isolation_tree(&subsample, 0, d, &mut rng)
        })
        .collect();

    // Compute anomaly scores for training data to set threshold
    let c_n = |m: usize| -> f64 {
        if m <= 1 {
            0.0
        } else {
            2.0 * ((m - 1) as f64).ln() + 0.5772156649 - 2.0 * (m - 1) as f64 / m as f64
        }
    };

    let mut scores: Vec<f64> = x_train
        .iter()
        .map(|row| {
            let avg_path: f64 = trees
                .iter()
                .map(|t| path_length_recursive(row, t, 0))
                .sum::<f64>()
                / n_estimators as f64;
            2.0_f64.powf(-avg_path / c_n(n))
        })
        .collect();

    scores.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let n_outliers = (contamination * n as f64).ceil() as usize;
    let threshold = if n_outliers > 0 && n_outliers < scores.len() {
        scores[n - n_outliers]
    } else {
        0.5
    };

    Ok(TrainedArtifact::IsolationForest {
        trees,
        contamination,
        threshold,
    })
}

fn build_isolation_tree(
    data: &[Vec<f64>],
    depth: usize,
    n_features: usize,
    rng: &mut SimpleRng,
) -> IsolationTreeNode {
    if data.len() <= 1 || depth >= 64 {
        return IsolationTreeNode::Leaf {
            size: data.len().max(1),
        };
    }

    let feature_idx = (rng.next_u64() as usize) % n_features;
    let col: Vec<f64> = data
        .iter()
        .map(|r| r.get(feature_idx).copied().unwrap_or(0.0))
        .collect();
    let min_val = col.iter().cloned().fold(f64::INFINITY, f64::min);
    let max_val = col.iter().cloned().fold(f64::NEG_INFINITY, f64::max);

    if (max_val - min_val).abs() < 1e-12 {
        return IsolationTreeNode::Leaf {
            size: data.len().max(1),
        };
    }

    let threshold = min_val + rng.next_f64() * (max_val - min_val);

    let mut left = Vec::new();
    let mut right = Vec::new();
    for row in data {
        if row.get(feature_idx).copied().unwrap_or(0.0) <= threshold {
            left.push(row.clone());
        } else {
            right.push(row.clone());
        }
    }

    if left.is_empty() || right.is_empty() {
        return IsolationTreeNode::Leaf {
            size: data.len().max(1),
        };
    }

    IsolationTreeNode::Split {
        feature_idx,
        threshold,
        left: Box::new(build_isolation_tree(&left, depth + 1, n_features, rng)),
        right: Box::new(build_isolation_tree(&right, depth + 1, n_features, rng)),
    }
}

fn path_length_recursive(features: &[f64], node: &IsolationTreeNode, depth: usize) -> f64 {
    match node {
        IsolationTreeNode::Split {
            feature_idx,
            threshold,
            left,
            right,
        } => {
            let val = features.get(*feature_idx).copied().unwrap_or(0.0);
            if val <= *threshold {
                path_length_recursive(features, left, depth + 1)
            } else {
                path_length_recursive(features, right, depth + 1)
            }
        }
        IsolationTreeNode::Leaf { size } => {
            let depth = depth as f64;
            let size = *size as f64;
            let c = if size <= 1.0 {
                0.0
            } else {
                2.0 * (size - 1.0).ln() + 0.5772156649 - 2.0 * (size - 1.0) / size
            };
            depth + c
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_isolation_forest_train() {
        let x = vec![
            vec![0.0, 0.0],
            vec![0.1, 0.1],
            vec![0.2, 0.0],
            vec![10.0, 10.0],
            vec![10.1, 9.9],
            vec![100.0, 100.0], // outlier
        ];
        let artifact = train(
            &x,
            &serde_json::json!({"n_estimators": 10, "contamination": 0.2, "max_samples": 6}),
        )
        .unwrap();
        if let TrainedArtifact::IsolationForest {
            trees, threshold, ..
        } = &artifact
        {
            assert_eq!(trees.len(), 10);
            assert!(*threshold > 0.0 && *threshold <= 1.0);
        } else {
            unreachable!("Expected IsolationForest artifact");
        }
    }
}
