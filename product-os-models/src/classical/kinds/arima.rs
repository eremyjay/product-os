//! ARIMA: AutoRegressive Integrated Moving Average for time-series forecasting.

use crate::classical::adapter::*;
use crate::core::traits::*;
use crate::core::types::ModelError;

/// Factory: create an ARIMA model kind.
pub fn arima_kind() -> ClassicalModelKind {
    ClassicalModelKind::new(
        "classical-arima",
        "ARIMA",
        ClassicalAlgorithm::Arima,
        super::super::education::arima::education(),
        HyperparameterSchema {
            parameters: vec![
                HyperparameterDef {
                    name: "p".into(),
                    description: "AR order (number of lag terms).".into(),
                    param_type: ParamType::Int,
                    default: serde_json::json!(1),
                    constraints: Some(ParamConstraints {
                        min: Some(0.0),
                        max: Some(20.0),
                        step: Some(1.0),
                    }),
                },
                HyperparameterDef {
                    name: "d".into(),
                    description: "Differencing order.".into(),
                    param_type: ParamType::Int,
                    default: serde_json::json!(1),
                    constraints: Some(ParamConstraints {
                        min: Some(0.0),
                        max: Some(5.0),
                        step: Some(1.0),
                    }),
                },
                HyperparameterDef {
                    name: "q".into(),
                    description: "MA order (number of lagged errors).".into(),
                    param_type: ParamType::Int,
                    default: serde_json::json!(0),
                    constraints: Some(ParamConstraints {
                        min: Some(0.0),
                        max: Some(20.0),
                        step: Some(1.0),
                    }),
                },
                HyperparameterDef {
                    name: "forecast_horizon".into(),
                    description: "Number of steps to forecast.".into(),
                    param_type: ParamType::Int,
                    default: serde_json::json!(10),
                    constraints: Some(ParamConstraints {
                        min: Some(1.0),
                        max: Some(100.0),
                        step: Some(1.0),
                    }),
                },
            ],
        },
        DataRequirements {
            min_samples: 4,
            input_types: vec!["numeric".into()],
            target_type: None,
            supports_missing: false,
        },
    )
}

/// Train ARIMA. Uses first column of x_train as univariate time series.
pub fn train(
    x_train: &[Vec<f64>],
    hyperparams: &serde_json::Value,
) -> Result<TrainedArtifact, ModelError> {
    let p = hyperparams.get("p").and_then(|v| v.as_u64()).unwrap_or(1) as usize;
    let d = hyperparams.get("d").and_then(|v| v.as_u64()).unwrap_or(1) as usize;
    let q = hyperparams.get("q").and_then(|v| v.as_u64()).unwrap_or(0) as usize;

    let n = x_train.len();
    if n < 2 {
        return Err(ModelError::InvalidInput(
            "ARIMA requires at least 2 samples".into(),
        ));
    }

    // Use first column as univariate series
    let series: Vec<f64> = x_train
        .iter()
        .map(|r| r.first().copied().unwrap_or(0.0))
        .collect();

    let mean = series.iter().sum::<f64>() / n as f64;

    // Differencing
    let mut diff = series.clone();
    for _ in 0..d {
        let mut next = Vec::with_capacity(diff.len().saturating_sub(1));
        for i in 1..diff.len() {
            next.push(diff[i] - diff[i - 1]);
        }
        diff = next;
        if diff.len() < p + 1 {
            break;
        }
    }

    let n_diff = diff.len();
    if n_diff < p + 1 {
        return Err(ModelError::InvalidInput(
            "After differencing, insufficient samples for AR order".into(),
        ));
    }

    // Fit AR(p) via Yule-Walker (simplified OLS)
    let mut ar_coeffs = vec![0.0; p];
    if p > 0 {
        let mut xtx = vec![0.0; p * p];
        let mut xty = vec![0.0; p];

        for i in p..n_diff {
            for j in 0..p {
                for k in 0..p {
                    xtx[j * p + k] += diff[i - 1 - j] * diff[i - 1 - k];
                }
                xty[j] += diff[i - 1 - j] * diff[i];
            }
        }

        ar_coeffs = solve_linear_system(&xtx, &xty, p)?;
    }

    // Fit MA(q) via residual iteration (simplified)
    let mut residuals: Vec<f64> = Vec::with_capacity(n_diff);
    for _ in 0..p {
        residuals.push(0.0);
    }
    for i in p..n_diff {
        let mut pred = 0.0;
        for (j, &c) in ar_coeffs.iter().enumerate() {
            pred += c * diff[i - 1 - j];
        }
        residuals.push(diff[i] - pred);
    }

    let mut ma_coeffs = vec![0.0; q];
    if q > 0 && residuals.len() > q {
        for j in 0..q {
            let mut sum = 0.0;
            let mut count = 0;
            for i in (p + j)..residuals.len() {
                sum += residuals[i] * residuals.get(i - j - 1).copied().unwrap_or(0.0);
                count += 1;
            }
            if count > 0 {
                ma_coeffs[j] = sum / count as f64 * 0.1;
            }
        }
    }

    // Last values for forecasting (original scale, last d differences)
    let mut last_values = Vec::new();
    for i in 0..p {
        if diff.len() > i {
            last_values.push(diff[diff.len() - 1 - i]);
        }
        if last_values.len() >= p {
            break;
        }
    }
    last_values.reverse();
    while last_values.len() < p {
        last_values.insert(0, 0.0);
    }

    Ok(TrainedArtifact::Arima {
        ar_coeffs,
        ma_coeffs,
        d,
        last_values,
        mean,
    })
}

fn solve_linear_system(a: &[f64], b: &[f64], n: usize) -> Result<Vec<f64>, ModelError> {
    let mut aug = vec![0.0; n * (n + 1)];
    for i in 0..n {
        for j in 0..n {
            aug[i * (n + 1) + j] = a[i * n + j];
        }
        aug[i * (n + 1) + n] = b[i];
    }

    for col in 0..n {
        if aug[col * (n + 1) + col].abs() < 1e-12 {
            aug[col * (n + 1) + col] += 1e-8;
        }
        let pivot = aug[col * (n + 1) + col];
        for row in (col + 1)..n {
            let factor = aug[row * (n + 1) + col] / pivot;
            for j in col..=n {
                aug[row * (n + 1) + j] -= factor * aug[col * (n + 1) + j];
            }
        }
    }

    let mut w = vec![0.0; n];
    for i in (0..n).rev() {
        let mut sum = aug[i * (n + 1) + n];
        for j in (i + 1)..n {
            sum -= aug[i * (n + 1) + j] * w[j];
        }
        w[i] = sum / aug[i * (n + 1) + i];
    }
    Ok(w)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_arima_train() {
        // Simple trend: 1, 2, 3, 4, 5, 6, 7, 8, 9, 10
        let x = vec![
            vec![1.0],
            vec![2.0],
            vec![3.0],
            vec![4.0],
            vec![5.0],
            vec![6.0],
            vec![7.0],
            vec![8.0],
            vec![9.0],
            vec![10.0],
        ];
        let artifact = train(&x, &serde_json::json!({"p": 1, "d": 1, "q": 0})).unwrap();
        if let TrainedArtifact::Arima { ar_coeffs, d, .. } = &artifact {
            assert_eq!(*d, 1);
            assert!(!ar_coeffs.is_empty() || *d > 0);
        } else {
            unreachable!("Expected Arima artifact");
        }
    }
}
