//! PCA: Principal Component Analysis via eigendecomposition of the covariance matrix.

use crate::classical::adapter::*;
use crate::core::traits::*;
use crate::core::types::ModelError;

/// Factory: create a PCA model kind.
pub fn pca_kind() -> ClassicalModelKind {
    ClassicalModelKind::new(
        "classical-pca",
        "PCA",
        ClassicalAlgorithm::Pca,
        super::super::education::pca::education(),
        HyperparameterSchema {
            parameters: vec![HyperparameterDef {
                name: "n_components".into(),
                description: "Number of principal components to keep.".into(),
                param_type: ParamType::Int,
                default: serde_json::json!(2),
                constraints: Some(ParamConstraints {
                    min: Some(1.0),
                    max: Some(1000.0),
                    step: Some(1.0),
                }),
            }],
        },
        DataRequirements {
            min_samples: 2,
            input_types: vec!["numeric".into()],
            target_type: None,
            supports_missing: false,
        },
    )
}

/// Train PCA: compute mean, covariance, and eigenvectors.
pub fn train(
    x_train: &[Vec<f64>],
    hyperparams: &serde_json::Value,
) -> Result<TrainedArtifact, ModelError> {
    let n_components = hyperparams
        .get("n_components")
        .and_then(|v| v.as_u64())
        .unwrap_or(2) as usize;

    let n = x_train.len();
    if n < 2 {
        return Err(ModelError::InvalidInput(
            "PCA requires at least 2 samples".into(),
        ));
    }
    let d = x_train[0].len();
    let n_comp = n_components.min(d);

    // Compute mean
    let mean: Vec<f64> = (0..d)
        .map(|j| x_train.iter().map(|row| row[j]).sum::<f64>() / n as f64)
        .collect();

    // Center data
    let x_centered: Vec<Vec<f64>> = x_train
        .iter()
        .map(|row| row.iter().zip(mean.iter()).map(|(&x, &m)| x - m).collect())
        .collect();

    // Compute covariance matrix (d x d)
    let mut cov = vec![0.0; d * d];
    for row in &x_centered {
        for i in 0..d {
            for j in 0..d {
                cov[i * d + j] += row[i] * row[j];
            }
        }
    }
    for v in cov.iter_mut() {
        *v /= (n - 1) as f64;
    }

    // Power iteration to find top eigenvectors
    let (components, eigenvalues) = power_iteration_deflation(&cov, d, n_comp);

    // Explained variance ratio
    let total_var: f64 = (0..d).map(|i| cov[i * d + i]).sum();
    let explained_variance: Vec<f64> = eigenvalues
        .iter()
        .map(|&ev| if total_var > 0.0 { ev / total_var } else { 0.0 })
        .collect();

    Ok(TrainedArtifact::Pca {
        components,
        mean,
        explained_variance,
    })
}

/// Power iteration with deflation to find top-k eigenvectors.
fn power_iteration_deflation(cov: &[f64], d: usize, k: usize) -> (Vec<Vec<f64>>, Vec<f64>) {
    let mut matrix = cov.to_vec();
    let mut components = Vec::with_capacity(k);
    let mut eigenvalues = Vec::with_capacity(k);

    for _ in 0..k {
        // Power iteration for the dominant eigenvector
        let mut v = vec![1.0 / (d as f64).sqrt(); d];

        for _ in 0..200 {
            // Multiply matrix * v
            let mut mv = vec![0.0; d];
            for i in 0..d {
                for j in 0..d {
                    mv[i] += matrix[i * d + j] * v[j];
                }
            }

            // Normalise
            let norm: f64 = mv.iter().map(|x| x * x).sum::<f64>().sqrt();
            if norm < 1e-15 {
                break;
            }
            for x in mv.iter_mut() {
                *x /= norm;
            }

            // Check convergence
            let diff: f64 = mv
                .iter()
                .zip(v.iter())
                .map(|(a, b)| (a - b).powi(2))
                .sum::<f64>()
                .sqrt();
            v = mv;
            if diff < 1e-10 {
                break;
            }
        }

        // Eigenvalue = v^T * matrix * v
        let mut eigenvalue = 0.0;
        for i in 0..d {
            for j in 0..d {
                eigenvalue += v[i] * matrix[i * d + j] * v[j];
            }
        }

        // Deflate: matrix -= eigenvalue * v * v^T
        for i in 0..d {
            for j in 0..d {
                matrix[i * d + j] -= eigenvalue * v[i] * v[j];
            }
        }

        components.push(v);
        eigenvalues.push(eigenvalue.max(0.0));
    }

    (components, eigenvalues)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_pca_train() {
        // Data with clear primary axis along x
        let x = vec![
            vec![1.0, 0.1],
            vec![2.0, 0.2],
            vec![3.0, 0.3],
            vec![4.0, 0.4],
            vec![5.0, 0.5],
            vec![6.0, 0.6],
        ];
        let artifact = train(&x, &serde_json::json!({"n_components": 2})).unwrap();
        if let TrainedArtifact::Pca {
            components,
            explained_variance,
            ..
        } = &artifact
        {
            assert_eq!(components.len(), 2);
            // First component should capture most variance
            assert!(
                explained_variance[0] > 0.9,
                "First component variance: {}",
                explained_variance[0]
            );
        } else {
            unreachable!("Expected PCA artifact");
        }
    }
}
