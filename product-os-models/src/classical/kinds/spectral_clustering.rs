//! Spectral Clustering: clustering via graph Laplacian eigenvectors.

use crate::classical::adapter::*;
use crate::core::traits::*;
use crate::core::types::ModelError;

/// Factory: create a Spectral Clustering model kind.
pub fn spectral_clustering_kind() -> ClassicalModelKind {
    ClassicalModelKind::new(
        "classical-spectral-clustering",
        "Spectral Clustering",
        ClassicalAlgorithm::SpectralClustering,
        super::super::education::spectral_clustering::education(),
        HyperparameterSchema {
            parameters: vec![
                HyperparameterDef {
                    name: "n_clusters".into(),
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
                    name: "gamma".into(),
                    description: "RBF kernel width (inverse of variance).".into(),
                    param_type: ParamType::Float,
                    default: serde_json::json!(1.0),
                    constraints: Some(ParamConstraints {
                        min: Some(0.01),
                        max: Some(100.0),
                        step: Some(0.1),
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

/// Train Spectral Clustering.
pub fn train(
    x_train: &[Vec<f64>],
    hyperparams: &serde_json::Value,
) -> Result<TrainedArtifact, ModelError> {
    let n_clusters = hyperparams
        .get("n_clusters")
        .and_then(|v| v.as_u64())
        .unwrap_or(3) as usize;
    let gamma = hyperparams
        .get("gamma")
        .and_then(|v| v.as_f64())
        .unwrap_or(1.0);

    let n = x_train.len();
    if n < n_clusters {
        return Err(ModelError::InvalidInput(format!(
            "Need at least {} samples for {} clusters, got {}",
            n_clusters, n_clusters, n
        )));
    }

    // Build RBF similarity matrix W
    let mut w = vec![0.0; n * n];
    for i in 0..n {
        for j in 0..n {
            let d2 = euclidean_distance(&x_train[i], &x_train[j]).powi(2);
            w[i * n + j] = (-gamma * d2).exp();
        }
    }

    // Degree matrix D (diagonal)
    let mut d = vec![0.0; n];
    for i in 0..n {
        for j in 0..n {
            d[i] += w[i * n + j];
        }
        d[i] = d[i].max(1e-12);
    }

    // Normalised Laplacian: L = I - D^{-1/2} W D^{-1/2}
    let mut l = vec![0.0; n * n];
    for i in 0..n {
        for j in 0..n {
            l[i * n + j] = if i == j {
                1.0 - w[i * n + j] / d[i]
            } else {
                -w[i * n + j] / (d[i] * d[j]).sqrt()
            };
        }
    }

    // Power iteration for top-k eigenvectors (smallest eigenvalues of L)
    // Use largest eigenvalues of -L instead
    let mut neg_l = vec![0.0; n * n];
    for i in 0..n * n {
        neg_l[i] = -l[i];
    }

    let eigenvectors = power_iteration_topk(&neg_l, n, n_clusters);
    // Transpose: eigenvectors are (k x n), we need (n x k) for n points in k-dim space
    let embedding: Vec<Vec<f64>> = (0..n)
        .map(|j| eigenvectors.iter().map(|ev| ev[j]).collect())
        .collect();

    // K-Means on embedding
    let (labels, cluster_centers) = kmeans_on_embedding(&embedding, n_clusters);

    Ok(TrainedArtifact::SpectralClustering {
        cluster_centers,
        x_train: x_train.to_vec(),
        labels,
        gamma,
    })
}

fn power_iteration_topk(matrix: &[f64], n: usize, k: usize) -> Vec<Vec<f64>> {
    let mut vectors = Vec::with_capacity(k);
    let mut mat = matrix.to_vec();

    for _ in 0..k {
        let mut v = vec![1.0 / (n as f64).sqrt(); n];

        for _ in 0..100 {
            let mut mv = vec![0.0; n];
            for i in 0..n {
                for j in 0..n {
                    mv[i] += mat[i * n + j] * v[j];
                }
            }
            let norm: f64 = mv.iter().map(|x| x * x).sum::<f64>().sqrt();
            if norm < 1e-15 {
                break;
            }
            for x in mv.iter_mut() {
                *x /= norm;
            }
            v = mv;
        }

        // Deflate
        let mut eigenvalue = 0.0;
        for i in 0..n {
            for j in 0..n {
                eigenvalue += v[i] * mat[i * n + j] * v[j];
            }
        }
        for i in 0..n {
            for j in 0..n {
                mat[i * n + j] -= eigenvalue * v[i] * v[j];
            }
        }

        vectors.push(v);
    }

    vectors
}

fn kmeans_on_embedding(embedding: &[Vec<f64>], k: usize) -> (Vec<usize>, Vec<Vec<f64>>) {
    let n = embedding.len();
    let d = embedding[0].len();
    let mut centroids: Vec<Vec<f64>> = embedding[..k.min(n)].iter().cloned().collect();
    let mut labels = vec![0usize; n];

    for _ in 0..50 {
        for (i, row) in embedding.iter().enumerate() {
            let (closest, _) = centroids
                .iter()
                .enumerate()
                .map(|(i, c)| (i, euclidean_distance(row, c)))
                .min_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal))
                .unwrap_or((0, 0.0));
            labels[i] = closest;
        }

        let mut new_centroids = vec![vec![0.0; d]; k];
        let mut counts = vec![0usize; k];
        for (i, row) in embedding.iter().enumerate() {
            let c = labels[i];
            counts[c] += 1;
            for j in 0..d {
                new_centroids[c][j] += row[j];
            }
        }
        for c in 0..k {
            if counts[c] > 0 {
                for j in 0..d {
                    new_centroids[c][j] /= counts[c] as f64;
                }
            }
        }
        centroids = new_centroids;
    }

    (labels, centroids)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_spectral_clustering_train() {
        let x = vec![
            vec![0.0, 0.0],
            vec![0.1, 0.1],
            vec![0.2, 0.0],
            vec![5.0, 5.0],
            vec![5.1, 5.1],
            vec![5.2, 5.0],
        ];
        let artifact = train(&x, &serde_json::json!({"n_clusters": 2, "gamma": 1.0})).unwrap();
        if let TrainedArtifact::SpectralClustering { labels, .. } = &artifact {
            assert_eq!(labels.len(), 6);
            let mut unique: Vec<usize> = labels.iter().cloned().collect();
            unique.sort();
            unique.dedup();
            assert!(unique.len() >= 2);
        } else {
            unreachable!("Expected SpectralClustering artifact");
        }
    }
}
