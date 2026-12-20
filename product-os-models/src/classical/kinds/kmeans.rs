//! K-Means clustering: Lloyd's algorithm with k-means++ initialisation.

use super::SimpleRng;
use crate::classical::adapter::*;
use crate::core::traits::*;
use crate::core::types::ModelError;

/// Factory: create a K-Means model kind.
pub fn kmeans_kind() -> ClassicalModelKind {
    ClassicalModelKind::new(
        "classical-kmeans",
        "K-Means",
        ClassicalAlgorithm::KMeans,
        super::super::education::kmeans::education(),
        HyperparameterSchema {
            parameters: vec![
                HyperparameterDef {
                    name: "k".into(),
                    description: "Number of clusters.".into(),
                    param_type: ParamType::Int,
                    default: serde_json::json!(3),
                    constraints: Some(ParamConstraints {
                        min: Some(2.0),
                        max: Some(100.0),
                        step: Some(1.0),
                    }),
                },
                HyperparameterDef {
                    name: "max_iterations".into(),
                    description: "Maximum number of Lloyd iterations.".into(),
                    param_type: ParamType::Int,
                    default: serde_json::json!(100),
                    constraints: Some(ParamConstraints {
                        min: Some(1.0),
                        max: Some(10000.0),
                        step: Some(1.0),
                    }),
                },
                HyperparameterDef {
                    name: "n_init".into(),
                    description: "Number of times to run with different initialisations.".into(),
                    param_type: ParamType::Int,
                    default: serde_json::json!(3),
                    constraints: Some(ParamConstraints {
                        min: Some(1.0),
                        max: Some(20.0),
                        step: Some(1.0),
                    }),
                },
                HyperparameterDef {
                    name: "init_method".into(),
                    description: "Centroid initialisation method.".into(),
                    param_type: ParamType::Categorical(vec!["kmeans++".into(), "random".into()]),
                    default: serde_json::json!("kmeans++"),
                    constraints: None,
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

/// Train K-Means clustering.
pub fn train(
    x_train: &[Vec<f64>],
    hyperparams: &serde_json::Value,
) -> Result<TrainedArtifact, ModelError> {
    let k = hyperparams.get("k").and_then(|v| v.as_u64()).unwrap_or(3) as usize;
    let max_iter = hyperparams
        .get("max_iterations")
        .and_then(|v| v.as_u64())
        .unwrap_or(100) as usize;
    let n_init = hyperparams
        .get("n_init")
        .and_then(|v| v.as_u64())
        .unwrap_or(3) as usize;
    let init_method = hyperparams
        .get("init_method")
        .and_then(|v| v.as_str())
        .unwrap_or("kmeans++");

    let n = x_train.len();
    if n < k {
        return Err(ModelError::InvalidInput(format!(
            "Need at least {} samples for {} clusters, got {}",
            k, k, n
        )));
    }

    let d = x_train[0].len();
    let mut best_centroids = vec![vec![0.0; d]; k];
    let mut best_inertia = f64::MAX;

    for init_run in 0..n_init {
        let mut rng = SimpleRng::new(42 + init_run as u64);

        // Initialise centroids
        let mut centroids = if init_method == "kmeans++" {
            kmeans_plus_plus(x_train, k, &mut rng)
        } else {
            random_init(x_train, k, &mut rng)
        };

        for _ in 0..max_iter {
            // Assign each point to nearest centroid
            let assignments: Vec<usize> = x_train
                .iter()
                .map(|row| {
                    centroids
                        .iter()
                        .enumerate()
                        .map(|(i, c)| (i, euclidean_distance(row, c)))
                        .min_by(|a, b| {
                            a.1.partial_cmp(&b.1).unwrap_or_else(|| {
                                if a.1.is_nan() {
                                    std::cmp::Ordering::Greater
                                } else {
                                    std::cmp::Ordering::Less
                                }
                            })
                        })
                        .map(|(i, _)| i)
                        .unwrap_or(0)
                })
                .collect();

            // Update centroids
            let mut new_centroids = vec![vec![0.0; d]; k];
            let mut counts = vec![0usize; k];

            for (i, row) in x_train.iter().enumerate() {
                let c = assignments[i];
                counts[c] += 1;
                for j in 0..d {
                    new_centroids[c][j] += row[j];
                }
            }

            let mut converged = true;
            for c in 0..k {
                if counts[c] > 0 {
                    for j in 0..d {
                        new_centroids[c][j] /= counts[c] as f64;
                    }
                    if euclidean_distance(&new_centroids[c], &centroids[c]) > 1e-6 {
                        converged = false;
                    }
                } else {
                    // Reinitialise empty cluster to a random point
                    let idx = (rng.next_u64() as usize) % n;
                    new_centroids[c] = x_train[idx].clone();
                    converged = false;
                }
            }

            centroids = new_centroids;
            if converged {
                break;
            }
        }

        // Compute inertia
        let inertia: f64 = x_train
            .iter()
            .map(|row| {
                centroids
                    .iter()
                    .map(|c| euclidean_distance(row, c))
                    .fold(f64::MAX, f64::min)
                    .powi(2)
            })
            .sum();

        if inertia < best_inertia {
            best_inertia = inertia;
            best_centroids = centroids;
        }
    }

    Ok(TrainedArtifact::KMeans {
        centroids: best_centroids,
    })
}

/// K-means++ initialisation.
fn kmeans_plus_plus(x: &[Vec<f64>], k: usize, rng: &mut SimpleRng) -> Vec<Vec<f64>> {
    let n = x.len();
    let mut centroids = Vec::with_capacity(k);

    // First centroid: random
    centroids.push(x[(rng.next_u64() as usize) % n].clone());

    for _ in 1..k {
        // Compute distances to nearest existing centroid
        let dists: Vec<f64> = x
            .iter()
            .map(|row| {
                centroids
                    .iter()
                    .map(|c| euclidean_distance(row, c))
                    .fold(f64::MAX, f64::min)
                    .powi(2)
            })
            .collect();

        let total: f64 = dists.iter().sum();
        if total < 1e-15 {
            centroids.push(x[(rng.next_u64() as usize) % n].clone());
            continue;
        }

        // Weighted random selection
        let threshold = rng.next_f64() * total;
        let mut cumulative = 0.0;
        let mut selected = 0;
        for (i, &d) in dists.iter().enumerate() {
            cumulative += d;
            if cumulative >= threshold {
                selected = i;
                break;
            }
        }
        centroids.push(x[selected].clone());
    }

    centroids
}

/// Random initialisation.
fn random_init(x: &[Vec<f64>], k: usize, rng: &mut SimpleRng) -> Vec<Vec<f64>> {
    let n = x.len();
    let mut indices: Vec<usize> = (0..n).collect();
    rng.shuffle(&mut indices);
    indices[..k].iter().map(|&i| x[i].clone()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_kmeans_train() {
        // Two clear clusters
        let x = vec![
            vec![0.0, 0.0],
            vec![0.1, 0.1],
            vec![0.2, 0.0],
            vec![10.0, 10.0],
            vec![10.1, 9.9],
            vec![9.9, 10.1],
        ];
        let artifact = train(&x, &serde_json::json!({"k": 2, "max_iterations": 50})).unwrap();
        if let TrainedArtifact::KMeans { centroids } = &artifact {
            assert_eq!(centroids.len(), 2);
            // One centroid should be near (0,0), the other near (10,10)
            let d0 = euclidean_distance(&centroids[0], &[0.1, 0.033]);
            let d1 = euclidean_distance(&centroids[1], &[0.1, 0.033]);
            assert!(d0 < 1.0 || d1 < 1.0, "One centroid should be near origin");
        } else {
            unreachable!("Expected KMeans artifact");
        }
    }
}
