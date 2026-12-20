//! DBSCAN: Density-Based Spatial Clustering of Applications with Noise.

use crate::classical::adapter::*;
use crate::core::traits::*;
use crate::core::types::ModelError;

/// Factory: create a DBSCAN model kind.
pub fn dbscan_kind() -> ClassicalModelKind {
    ClassicalModelKind::new(
        "classical-dbscan",
        "DBSCAN",
        ClassicalAlgorithm::Dbscan,
        super::super::education::dbscan::education(),
        HyperparameterSchema {
            parameters: vec![
                HyperparameterDef {
                    name: "eps".into(),
                    description:
                        "Maximum distance between two samples to be considered neighbours.".into(),
                    param_type: ParamType::Float,
                    default: serde_json::json!(0.5),
                    constraints: Some(ParamConstraints {
                        min: Some(0.001),
                        max: Some(100.0),
                        step: Some(0.01),
                    }),
                },
                HyperparameterDef {
                    name: "min_samples".into(),
                    description:
                        "Minimum number of samples in a neighbourhood to form a core point.".into(),
                    param_type: ParamType::Int,
                    default: serde_json::json!(5),
                    constraints: Some(ParamConstraints {
                        min: Some(1.0),
                        max: Some(100.0),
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

/// Train DBSCAN clustering.
pub fn train(
    x_train: &[Vec<f64>],
    hyperparams: &serde_json::Value,
) -> Result<TrainedArtifact, ModelError> {
    let eps = hyperparams
        .get("eps")
        .and_then(|v| v.as_f64())
        .unwrap_or(0.5);
    let min_samples = hyperparams
        .get("min_samples")
        .and_then(|v| v.as_u64())
        .unwrap_or(5) as usize;

    let n = x_train.len();
    let mut labels = vec![-1i32; n]; // -1 = noise
    let mut cluster_id = 0i32;

    for i in 0..n {
        if labels[i] != -1 {
            continue; // Already processed
        }

        let neighbours = region_query(x_train, i, eps);
        if neighbours.len() < min_samples {
            continue; // Noise point (for now)
        }

        // Expand cluster
        labels[i] = cluster_id;
        let mut seed_set: Vec<usize> = neighbours.clone();
        let mut j = 0;
        while j < seed_set.len() {
            let q = seed_set[j];
            if labels[q] == -1 {
                labels[q] = cluster_id; // Was noise, now border
            }
            if labels[q] != -1 && labels[q] != cluster_id {
                j += 1;
                continue; // Already belongs to another cluster
            }
            labels[q] = cluster_id;

            let q_neighbours = region_query(x_train, q, eps);
            if q_neighbours.len() >= min_samples {
                for &nn in &q_neighbours {
                    if labels[nn] == -1 || labels[nn] == -1 {
                        if !seed_set.contains(&nn) {
                            seed_set.push(nn);
                        }
                    }
                }
            }
            j += 1;
        }

        cluster_id += 1;
    }

    // Extract core points and their labels
    let mut core_points = Vec::new();
    let mut core_labels = Vec::new();
    for i in 0..n {
        core_points.push(x_train[i].clone());
        core_labels.push(labels[i]);
    }

    Ok(TrainedArtifact::Dbscan {
        core_points,
        core_labels,
        eps,
    })
}

/// Find all points within `eps` distance of point `idx`.
fn region_query(x: &[Vec<f64>], idx: usize, eps: f64) -> Vec<usize> {
    x.iter()
        .enumerate()
        .filter(|(i, row)| *i != idx && euclidean_distance(&x[idx], row) <= eps)
        .map(|(i, _)| i)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_dbscan_two_clusters() {
        let x = vec![
            vec![0.0, 0.0],
            vec![0.1, 0.0],
            vec![0.0, 0.1],
            vec![0.1, 0.1],
            vec![0.05, 0.05],
            vec![5.0, 5.0],
            vec![5.1, 5.0],
            vec![5.0, 5.1],
            vec![5.1, 5.1],
            vec![5.05, 5.05],
        ];
        let artifact = train(&x, &serde_json::json!({"eps": 0.5, "min_samples": 3})).unwrap();
        if let TrainedArtifact::Dbscan { core_labels, .. } = &artifact {
            // Should have 2 clusters
            let mut unique: Vec<i32> = core_labels.iter().filter(|&&l| l >= 0).cloned().collect();
            unique.sort();
            unique.dedup();
            assert!(
                unique.len() >= 2,
                "Expected at least 2 clusters, got {:?}",
                unique
            );
        } else {
            unreachable!("Expected Dbscan artifact");
        }
    }
}
