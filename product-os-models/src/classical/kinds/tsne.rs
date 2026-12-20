//! t-SNE: t-Distributed Stochastic Neighbor Embedding.

use crate::classical::adapter::*;
use crate::core::traits::*;
use crate::core::types::ModelError;

/// Factory: create a t-SNE model kind.
pub fn tsne_kind() -> ClassicalModelKind {
    ClassicalModelKind::new(
        "classical-tsne",
        "t-SNE",
        ClassicalAlgorithm::Tsne,
        super::super::education::tsne::education(),
        HyperparameterSchema {
            parameters: vec![
                HyperparameterDef {
                    name: "n_components".into(),
                    description: "Number of output dimensions.".into(),
                    param_type: ParamType::Int,
                    default: serde_json::json!(2),
                    constraints: Some(ParamConstraints {
                        min: Some(1.0),
                        max: Some(3.0),
                        step: Some(1.0),
                    }),
                },
                HyperparameterDef {
                    name: "perplexity".into(),
                    description: "Effective number of neighbours (5-50).".into(),
                    param_type: ParamType::Float,
                    default: serde_json::json!(30.0),
                    constraints: Some(ParamConstraints {
                        min: Some(5.0),
                        max: Some(50.0),
                        step: Some(1.0),
                    }),
                },
                HyperparameterDef {
                    name: "learning_rate".into(),
                    description: "Gradient descent step size.".into(),
                    param_type: ParamType::Float,
                    default: serde_json::json!(200.0),
                    constraints: Some(ParamConstraints {
                        min: Some(10.0),
                        max: Some(1000.0),
                        step: Some(10.0),
                    }),
                },
                HyperparameterDef {
                    name: "n_iter".into(),
                    description: "Number of optimization iterations.".into(),
                    param_type: ParamType::Int,
                    default: serde_json::json!(1000),
                    constraints: Some(ParamConstraints {
                        min: Some(100.0),
                        max: Some(10000.0),
                        step: Some(100.0),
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

/// Train t-SNE.
pub fn train(
    x_train: &[Vec<f64>],
    hyperparams: &serde_json::Value,
) -> Result<TrainedArtifact, ModelError> {
    let n_components = hyperparams
        .get("n_components")
        .and_then(|v| v.as_u64())
        .unwrap_or(2) as usize;
    let perplexity = hyperparams
        .get("perplexity")
        .and_then(|v| v.as_f64())
        .unwrap_or(30.0);
    let learning_rate = hyperparams
        .get("learning_rate")
        .and_then(|v| v.as_f64())
        .unwrap_or(200.0);
    let n_iter = hyperparams
        .get("n_iter")
        .and_then(|v| v.as_u64())
        .unwrap_or(1000) as usize;

    let n = x_train.len();
    if n < 2 {
        return Err(ModelError::InvalidInput(
            "t-SNE requires at least 2 samples".into(),
        ));
    }

    let n_comp = n_components.min(3).max(1);

    // Compute pairwise squared distances
    let mut dist2 = vec![0.0; n * n];
    for i in 0..n {
        for j in 0..n {
            dist2[i * n + j] = euclidean_distance(&x_train[i], &x_train[j]).powi(2);
        }
    }

    // Binary search for sigma to achieve target perplexity
    let target_entropy = perplexity.ln();
    let mut p_sym = vec![0.0; n * n];

    for i in 0..n {
        let mut lo: f64 = 1e-10;
        let mut hi: f64 = 1e10;
        for _ in 0..50 {
            let sigma = (lo * hi).sqrt();
            let mut row_sum = 0.0;
            for j in 0..n {
                if i != j {
                    let v = (-dist2[i * n + j] / (2.0 * sigma * sigma)).exp();
                    p_sym[i * n + j] = v;
                    row_sum += v;
                }
            }
            p_sym[i * n + i] = 0.0;
            for j in 0..n {
                if i != j {
                    p_sym[i * n + j] /= row_sum.max(1e-20);
                }
            }
            let mut entropy = 0.0;
            for j in 0..n {
                if i != j && p_sym[i * n + j] > 1e-20 {
                    entropy -= p_sym[i * n + j] * (p_sym[i * n + j].ln());
                }
            }
            if entropy < target_entropy {
                lo = sigma;
            } else {
                hi = sigma;
            }
        }
    }

    // Symmetrise: p_ij = (p_j|i + p_i|j) / (2n)
    let mut p = vec![0.0; n * n];
    for i in 0..n {
        for j in 0..n {
            if i != j {
                p[i * n + j] = (p_sym[i * n + j] + p_sym[j * n + i]) / (2.0 * n as f64);
            }
        }
    }

    // Initialise embedding randomly
    let mut rng_state: u64 = 42;
    let mut y: Vec<Vec<f64>> = (0..n)
        .map(|_| {
            (0..n_comp)
                .map(|_| {
                    rng_state = rng_state
                        .wrapping_mul(6364136223846793005)
                        .wrapping_add(1442695040888963407);
                    ((rng_state >> 11) as f64 / (1u64 << 53) as f64 - 0.5) * 0.0001
                })
                .collect()
        })
        .collect();

    // Gradient descent
    let mut momentum = 0.5;
    let mut gains = vec![vec![1.0; n_comp]; n];

    for iter in 0..n_iter {
        if iter == 20 {
            momentum = 0.8;
        }

        // Compute q_ij (Student-t)
        let mut q = vec![0.0; n * n];
        let mut q_sum = 0.0;
        for i in 0..n {
            for j in 0..n {
                if i != j {
                    let d2: f64 = (0..n_comp).map(|c| (y[i][c] - y[j][c]).powi(2)).sum();
                    q[i * n + j] = 1.0 / (1.0 + d2);
                    q_sum += q[i * n + j];
                }
            }
        }
        q_sum = q_sum.max(1e-20);
        for i in 0..n {
            for j in 0..n {
                if i != j {
                    q[i * n + j] /= q_sum;
                }
            }
        }

        // Gradient
        let mut grad = vec![vec![0.0; n_comp]; n];
        for i in 0..n {
            for j in 0..n {
                if i != j {
                    let pq = p[i * n + j] - q[i * n + j];
                    let d2: f64 = (0..n_comp).map(|c| (y[i][c] - y[j][c]).powi(2)).sum();
                    let factor = pq * 2.0 / (1.0 + d2);
                    for c in 0..n_comp {
                        grad[i][c] += factor * (y[i][c] - y[j][c]);
                    }
                }
            }
        }

        // Update with momentum
        for i in 0..n {
            for c in 0..n_comp {
                let g = grad[i][c];
                gains[i][c] = if (g > 0.0) == (gains[i][c] > 0.0) {
                    gains[i][c] * 0.2
                } else {
                    gains[i][c] + 0.8
                };
                let delta = momentum * (gains[i][c] * g) + (1.0 - momentum) * g;
                y[i][c] += learning_rate * delta;
            }
        }
    }

    Ok(TrainedArtifact::Tsne {
        embedding: y,
        x_train: x_train.to_vec(),
        n_components: n_comp,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_tsne_train() {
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
                "perplexity": 3.0,
                "learning_rate": 200.0,
                "n_iter": 100
            }),
        )
        .unwrap();
        if let TrainedArtifact::Tsne {
            embedding,
            n_components,
            ..
        } = &artifact
        {
            assert_eq!(embedding.len(), 5);
            assert_eq!(*n_components, 2);
        } else {
            unreachable!("Expected Tsne artifact");
        }
    }
}
