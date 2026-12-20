//! Gaussian Mixture Model: EM algorithm for soft clustering.

use super::SimpleRng;
use crate::classical::adapter::*;
use crate::core::traits::*;
use crate::core::types::ModelError;

/// Factory: create a Gaussian Mixture model kind.
pub fn gaussian_mixture_kind() -> ClassicalModelKind {
    ClassicalModelKind::new(
        "classical-gaussian-mixture",
        "Gaussian Mixture",
        ClassicalAlgorithm::GaussianMixture,
        super::super::education::gaussian_mixture::education(),
        HyperparameterSchema {
            parameters: vec![
                HyperparameterDef {
                    name: "n_components".into(),
                    description: "Number of mixture components.".into(),
                    param_type: ParamType::Int,
                    default: serde_json::json!(3),
                    constraints: Some(ParamConstraints {
                        min: Some(1.0),
                        max: Some(100.0),
                        step: Some(1.0),
                    }),
                },
                HyperparameterDef {
                    name: "max_iterations".into(),
                    description: "Maximum number of EM iterations.".into(),
                    param_type: ParamType::Int,
                    default: serde_json::json!(100),
                    constraints: Some(ParamConstraints {
                        min: Some(1.0),
                        max: Some(10000.0),
                        step: Some(1.0),
                    }),
                },
                HyperparameterDef {
                    name: "covariance_type".into(),
                    description: "Type of covariance matrix. 'diag' for diagonal covariance."
                        .into(),
                    param_type: ParamType::Categorical(vec!["diag".into(), "spherical".into()]),
                    default: serde_json::json!("diag"),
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

/// Train a Gaussian Mixture Model using the EM algorithm.
pub fn train(
    x_train: &[Vec<f64>],
    hyperparams: &serde_json::Value,
) -> Result<TrainedArtifact, ModelError> {
    let k = hyperparams
        .get("n_components")
        .and_then(|v| v.as_u64())
        .unwrap_or(3) as usize;
    let max_iter = hyperparams
        .get("max_iterations")
        .and_then(|v| v.as_u64())
        .unwrap_or(100) as usize;

    let n = x_train.len();
    if n == 0 {
        return Err(ModelError::InvalidInput("Empty training data".into()));
    }
    if n < k {
        return Err(ModelError::InvalidInput(format!(
            "Need at least {} samples for {} components, got {}",
            k, k, n
        )));
    }
    let d = x_train[0].len();

    let mut rng = SimpleRng::new(42);

    // Initialise: uniform weights, random means from data, unit variances
    let mut weights = vec![1.0 / k as f64; k];
    let mut means: Vec<Vec<f64>> = (0..k)
        .map(|_| x_train[(rng.next_u64() as usize) % n].clone())
        .collect();
    let mut covariances: Vec<Vec<f64>> = vec![vec![1.0; d]; k];

    for _ in 0..max_iter {
        // E-step: compute responsibilities
        let mut responsibilities = vec![vec![0.0; k]; n];

        for i in 0..n {
            let mut log_probs = Vec::with_capacity(k);
            for c in 0..k {
                let mut log_p = weights[c].max(1e-15).ln();
                for j in 0..d {
                    let mu = means[c][j];
                    let var = covariances[c][j].max(1e-9);
                    log_p += -0.5
                        * ((x_train[i][j] - mu).powi(2) / var
                            + var.ln()
                            + std::f64::consts::TAU.ln());
                }
                log_probs.push(log_p);
            }

            // Softmax over log_probs
            let max_lp = log_probs.iter().cloned().fold(f64::NEG_INFINITY, f64::max);
            let exps: Vec<f64> = log_probs.iter().map(|&lp| (lp - max_lp).exp()).collect();
            let sum: f64 = exps.iter().sum();
            for c in 0..k {
                responsibilities[i][c] = exps[c] / sum;
            }
        }

        // M-step
        let mut converged = true;
        for c in 0..k {
            let nk: f64 = responsibilities.iter().map(|r| r[c]).sum();
            if nk < 1e-10 {
                continue;
            }

            // Update weight
            let new_weight = nk / n as f64;
            if (new_weight - weights[c]).abs() > 1e-8 {
                converged = false;
            }
            weights[c] = new_weight;

            // Update mean
            let mut new_mean = vec![0.0; d];
            for i in 0..n {
                for j in 0..d {
                    new_mean[j] += responsibilities[i][c] * x_train[i][j];
                }
            }
            for j in 0..d {
                new_mean[j] /= nk;
            }
            if new_mean
                .iter()
                .zip(means[c].iter())
                .any(|(a, b)| (a - b).abs() > 1e-8)
            {
                converged = false;
            }
            means[c] = new_mean;

            // Update covariance (diagonal)
            let mut new_var = vec![0.0; d];
            for i in 0..n {
                for j in 0..d {
                    new_var[j] += responsibilities[i][c] * (x_train[i][j] - means[c][j]).powi(2);
                }
            }
            for j in 0..d {
                new_var[j] = (new_var[j] / nk).max(1e-6); // Floor variance
            }
            covariances[c] = new_var;
        }

        if converged {
            break;
        }
    }

    Ok(TrainedArtifact::GaussianMixture {
        weights,
        means,
        covariances,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_gmm_train() {
        let x = vec![
            vec![0.0, 0.0],
            vec![0.1, 0.1],
            vec![0.0, 0.1],
            vec![5.0, 5.0],
            vec![5.1, 5.0],
            vec![5.0, 5.1],
            vec![10.0, 0.0],
            vec![10.1, 0.1],
            vec![9.9, 0.0],
        ];
        let artifact = train(&x, &serde_json::json!({"n_components": 3})).unwrap();
        if let TrainedArtifact::GaussianMixture { weights, means, .. } = &artifact {
            assert_eq!(weights.len(), 3);
            assert_eq!(means.len(), 3);
        } else {
            unreachable!("Expected GaussianMixture artifact");
        }
    }
}
