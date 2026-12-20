//! UMAP: Uniform Manifold Approximation and Projection.

use crate::classical::adapter::*;
use crate::core::traits::*;
use crate::core::types::ModelError;

/// Factory: create a UMAP model kind.
pub fn umap_kind() -> ClassicalModelKind {
    ClassicalModelKind::new(
        "classical-umap",
        "UMAP",
        ClassicalAlgorithm::Umap,
        super::super::education::umap::education(),
        HyperparameterSchema {
            parameters: vec![
                HyperparameterDef {
                    name: "n_components".into(),
                    description: "Number of output dimensions.".into(),
                    param_type: ParamType::Int,
                    default: serde_json::json!(2),
                    constraints: Some(ParamConstraints {
                        min: Some(1.0),
                        max: Some(10.0),
                        step: Some(1.0),
                    }),
                },
                HyperparameterDef {
                    name: "n_neighbors".into(),
                    description: "Number of nearest neighbours for graph.".into(),
                    param_type: ParamType::Int,
                    default: serde_json::json!(15),
                    constraints: Some(ParamConstraints {
                        min: Some(2.0),
                        max: Some(200.0),
                        step: Some(1.0),
                    }),
                },
                HyperparameterDef {
                    name: "min_dist".into(),
                    description: "Minimum distance in low-dim space (0-1).".into(),
                    param_type: ParamType::Float,
                    default: serde_json::json!(0.1),
                    constraints: Some(ParamConstraints {
                        min: Some(0.0),
                        max: Some(1.0),
                        step: Some(0.01),
                    }),
                },
                HyperparameterDef {
                    name: "n_epochs".into(),
                    description: "Number of optimization epochs.".into(),
                    param_type: ParamType::Int,
                    default: serde_json::json!(200),
                    constraints: Some(ParamConstraints {
                        min: Some(10.0),
                        max: Some(2000.0),
                        step: Some(10.0),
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

/// Train UMAP.
pub fn train(
    x_train: &[Vec<f64>],
    hyperparams: &serde_json::Value,
) -> Result<TrainedArtifact, ModelError> {
    let n_components = hyperparams
        .get("n_components")
        .and_then(|v| v.as_u64())
        .unwrap_or(2) as usize;
    let n_neighbors = hyperparams
        .get("n_neighbors")
        .and_then(|v| v.as_u64())
        .unwrap_or(15) as usize;
    let _min_dist = hyperparams
        .get("min_dist")
        .and_then(|v| v.as_f64())
        .unwrap_or(0.1);
    let n_epochs = hyperparams
        .get("n_epochs")
        .and_then(|v| v.as_u64())
        .unwrap_or(200) as usize;

    let n = x_train.len();
    if n < 2 {
        return Err(ModelError::InvalidInput(
            "UMAP requires at least 2 samples".into(),
        ));
    }

    let k = n_neighbors.min(n - 1).max(1);
    let n_comp = n_components.min(10).max(1);

    // Compute k-NN distances and build fuzzy simplicial set (simplified)
    let mut dists: Vec<Vec<(usize, f64)>> = Vec::with_capacity(n);
    for i in 0..n {
        let mut row: Vec<(usize, f64)> = (0..n)
            .filter(|&j| j != i)
            .map(|j| (j, euclidean_distance(&x_train[i], &x_train[j])))
            .collect();
        row.sort_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal));
        row.truncate(k);
        dists.push(row);
    }

    // High-dim affinity p_ij (simplified: use 1/d for neighbours)
    let mut p = vec![0.0; n * n];
    for i in 0..n {
        let sigma = dists[i]
            .get(k / 2)
            .map(|(_, d)| d.max(1e-10))
            .unwrap_or(1.0);
        for (j, d) in &dists[i] {
            p[i * n + *j] = (-(d / sigma).powi(2)).exp();
        }
        let row_sum: f64 = p[i * n..(i + 1) * n].iter().sum();
        if row_sum > 1e-20 {
            for j in 0..n {
                p[i * n + j] /= row_sum;
            }
        }
    }

    // Symmetrise
    for i in 0..n {
        for j in (i + 1)..n {
            let s = p[i * n + j] + p[j * n + i];
            p[i * n + j] = s;
            p[j * n + i] = s;
        }
    }

    // Initialise embedding
    let mut rng_state: u64 = 42;
    let mut y: Vec<Vec<f64>> = (0..n)
        .map(|_| {
            (0..n_comp)
                .map(|_| {
                    rng_state = rng_state
                        .wrapping_mul(6364136223846793005)
                        .wrapping_add(1442695040888963407);
                    ((rng_state >> 11) as f64 / (1u64 << 53) as f64 - 0.5) * 0.01
                })
                .collect()
        })
        .collect();

    // SGD optimisation (simplified UMAP)
    for epoch in 0..n_epochs {
        let lr = 1.0 - (epoch as f64 / n_epochs as f64) * 0.9;

        for i in 0..n {
            for (j, _) in &dists[i] {
                let j = *j;
                let d2: f64 = (0..n_comp).map(|c| (y[i][c] - y[j][c]).powi(2)).sum();
                let q = 1.0 / (1.0 + d2);
                let pq = p[i * n + j] - q;
                let factor = pq * 2.0 / (1.0 + d2) * lr;

                for c in 0..n_comp {
                    let diff = y[i][c] - y[j][c];
                    y[i][c] -= factor * diff;
                    y[j][c] += factor * diff;
                }
            }
        }
    }

    Ok(TrainedArtifact::Umap {
        embedding: y,
        x_train: x_train.to_vec(),
        n_components: n_comp,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_umap_train() {
        let x = vec![
            vec![1.0, 0.0],
            vec![2.0, 0.1],
            vec![3.0, 0.2],
            vec![4.0, 0.3],
            vec![5.0, 0.4],
        ];
        let artifact = train(
            &x,
            &serde_json::json!({
                "n_components": 2,
                "n_neighbors": 3,
                "min_dist": 0.1,
                "n_epochs": 50
            }),
        )
        .unwrap();
        if let TrainedArtifact::Umap {
            embedding,
            n_components,
            ..
        } = &artifact
        {
            assert_eq!(embedding.len(), 5);
            assert_eq!(*n_components, 2);
        } else {
            unreachable!("Expected Umap artifact");
        }
    }
}
