//! ElasticNet: L1 + L2 regularised linear regression via coordinate descent.

use crate::classical::adapter::*;
use crate::core::traits::*;
use crate::core::types::ModelError;

/// Factory: create an ElasticNet model kind.
pub fn elasticnet_kind() -> ClassicalModelKind {
    ClassicalModelKind::new(
        "classical-elasticnet",
        "ElasticNet",
        ClassicalAlgorithm::ElasticNet,
        super::super::education::elasticnet::education(),
        HyperparameterSchema {
            parameters: vec![
                HyperparameterDef {
                    name: "alpha".into(),
                    description: "Overall regularization strength.".into(),
                    param_type: ParamType::Float,
                    default: serde_json::json!(1.0),
                    constraints: Some(ParamConstraints {
                        min: Some(0.0),
                        max: Some(100.0),
                        step: Some(0.01),
                    }),
                },
                HyperparameterDef {
                    name: "l1_ratio".into(),
                    description: "Mix between L1 (1.0) and L2 (0.0) regularization.".into(),
                    param_type: ParamType::Float,
                    default: serde_json::json!(0.5),
                    constraints: Some(ParamConstraints {
                        min: Some(0.0),
                        max: Some(1.0),
                        step: Some(0.01),
                    }),
                },
                HyperparameterDef {
                    name: "max_iterations".into(),
                    description: "Maximum number of coordinate descent iterations.".into(),
                    param_type: ParamType::Int,
                    default: serde_json::json!(1000),
                    constraints: Some(ParamConstraints {
                        min: Some(1.0),
                        max: Some(100000.0),
                        step: Some(1.0),
                    }),
                },
            ],
        },
        DataRequirements {
            min_samples: 2,
            input_types: vec!["numeric".into()],
            target_type: Some("numeric".into()),
            supports_missing: false,
        },
    )
}

/// Train ElasticNet using coordinate descent.
pub fn train(
    x_train: &[Vec<f64>],
    y_train: &[String],
    hyperparams: &serde_json::Value,
) -> Result<TrainedArtifact, ModelError> {
    let alpha = hyperparams
        .get("alpha")
        .and_then(|v| v.as_f64())
        .unwrap_or(1.0);
    let l1_ratio = hyperparams
        .get("l1_ratio")
        .and_then(|v| v.as_f64())
        .unwrap_or(0.5);
    let max_iter = hyperparams
        .get("max_iterations")
        .and_then(|v| v.as_u64())
        .unwrap_or(1000) as usize;

    let n = x_train.len();
    if n == 0 {
        return Err(ModelError::InvalidInput("Empty training data".into()));
    }
    let d = x_train[0].len();

    let y: Vec<f64> = y_train
        .iter()
        .map(|s| s.parse::<f64>())
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| ModelError::InvalidInput(format!("Non-numeric target value: {}", e)))?;

    // Center the data
    let x_mean: Vec<f64> = (0..d)
        .map(|j| x_train.iter().map(|row| row[j]).sum::<f64>() / n as f64)
        .collect();
    let y_mean = y.iter().sum::<f64>() / n as f64;

    let x_centered: Vec<Vec<f64>> = x_train
        .iter()
        .map(|row| {
            row.iter()
                .zip(x_mean.iter())
                .map(|(&x, &m)| x - m)
                .collect()
        })
        .collect();
    let y_centered: Vec<f64> = y.iter().map(|&yi| yi - y_mean).collect();

    let l1_penalty = alpha * l1_ratio;
    let l2_penalty = alpha * (1.0 - l1_ratio);

    let mut w = vec![0.0; d];

    for _ in 0..max_iter {
        let mut max_change = 0.0f64;

        for j in 0..d {
            // Compute partial residual
            let mut rho = 0.0;
            let mut norm_sq = 0.0;
            for i in 0..n {
                let pred_without_j: f64 = (0..d)
                    .filter(|&k| k != j)
                    .map(|k| x_centered[i][k] * w[k])
                    .sum();
                let residual = y_centered[i] - pred_without_j;
                rho += x_centered[i][j] * residual;
                norm_sq += x_centered[i][j] * x_centered[i][j];
            }

            // Coordinate descent update with elastic net penalty
            let denom = norm_sq + l2_penalty * n as f64;
            let new_w = if denom < 1e-15 {
                0.0
            } else if rho.abs() <= l1_penalty * n as f64 {
                0.0
            } else {
                let sign = if rho > 0.0 { 1.0 } else { -1.0 };
                sign * (rho.abs() - l1_penalty * n as f64) / denom
            };

            max_change = max_change.max((new_w - w[j]).abs());
            w[j] = new_w;
        }

        if max_change < 1e-8 {
            break;
        }
    }

    // Compute intercept
    let intercept = y_mean
        - w.iter()
            .zip(x_mean.iter())
            .map(|(&wi, &mi)| wi * mi)
            .sum::<f64>();

    Ok(TrainedArtifact::ElasticNet {
        weights: w,
        intercept,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_elasticnet_train() {
        // y = 2*x1 + 3*x2
        let x = vec![
            vec![1.0, 0.0],
            vec![0.0, 1.0],
            vec![1.0, 1.0],
            vec![2.0, 1.0],
            vec![1.0, 2.0],
            vec![3.0, 0.0],
        ];
        let y: Vec<String> = vec!["2.0", "3.0", "5.0", "7.0", "8.0", "6.0"]
            .into_iter()
            .map(String::from)
            .collect();

        let artifact = train(
            &x,
            &y,
            &serde_json::json!({"alpha": 0.001, "l1_ratio": 0.5}),
        )
        .unwrap();
        if let TrainedArtifact::ElasticNet { weights, intercept } = &artifact {
            // With small alpha, should be close to [2, 3]
            assert!((weights[0] - 2.0).abs() < 0.5, "w0={}", weights[0]);
            assert!((weights[1] - 3.0).abs() < 0.5, "w1={}", weights[1]);
            assert!(intercept.abs() < 1.0, "b={}", intercept);
        } else {
            unreachable!("Expected ElasticNet artifact");
        }
    }
}
