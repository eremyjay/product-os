//! Loss function specifications and evaluation.
//!
//! [`LossSpec`] describes which loss function to use for training. Built-in
//! losses (MSE, cross-entropy, etc.) are implemented directly; the `Custom`
//! variant delegates to the expression evaluator.

use std::collections::HashMap;

use burn::tensor::backend::AutodiffBackend;
use burn::tensor::Tensor;
use serde::{Deserialize, Serialize};

use crate::core::types::ModelError;

use super::expression::evaluator::evaluate_expression;
use super::expression::parser::parse_expression;

/// Loss function specification.
///
/// Can be one of the built-in losses or a custom expression-based loss.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum LossSpec {
    /// Mean Squared Error: `mean((y - y_hat)^2)`.
    MSE,
    /// Categorical cross-entropy loss.
    CrossEntropy,
    /// Binary cross-entropy loss.
    BinaryCrossEntropy,
    /// Huber loss (smooth L1).
    HuberLoss {
        /// Threshold where loss transitions from quadratic to linear.
        delta: f64,
    },
    /// Custom loss from a mathematical expression.
    ///
    /// Available variables: `y` (target), `y_hat` (prediction).
    /// Example: `"mean((y - y_hat) ** 2)"` is equivalent to MSE.
    Custom {
        /// Expression string.
        expression: String,
    },
}

impl LossSpec {
    /// Compute the loss given predictions and targets.
    ///
    /// Both tensors have shape `[batch_size, num_outputs]`.
    /// Returns a scalar loss tensor of shape `[1]`.
    pub fn compute<B: AutodiffBackend>(
        &self,
        predictions: Tensor<B, 2>,
        targets: Tensor<B, 2>,
    ) -> Result<Tensor<B, 1>, ModelError> {
        match self {
            LossSpec::MSE => {
                let diff = predictions - targets;
                let sq = diff.clone() * diff;
                Ok(sq.mean().reshape([1]))
            }
            LossSpec::CrossEntropy => {
                // Numerically stable cross-entropy:
                // loss = -sum(targets * log_softmax(predictions)) / batch_size
                let [batch_size, _n_classes] = predictions.dims();
                let max_vals = predictions.clone().max_dim(1);
                let shifted = predictions - max_vals;
                let exp_shifted = shifted.clone().exp();
                let log_sum_exp = exp_shifted.sum_dim(1).log();
                let log_softmax = shifted - log_sum_exp;
                let loss = -(targets * log_softmax).sum() / (batch_size as f32);
                Ok(loss.reshape([1]))
            }
            LossSpec::BinaryCrossEntropy => {
                // loss = -mean(y * log(y_hat + eps) + (1 - y) * log(1 - y_hat + eps))
                let eps: f32 = 1e-7;
                let pred_clamped = predictions.clone().clamp(eps, 1.0 - eps);
                let loss = -(targets.clone() * pred_clamped.clone().log()
                    + (targets.clone().neg() + 1.0) * (pred_clamped.neg() + 1.0).log())
                .mean();
                Ok(loss.reshape([1]))
            }
            LossSpec::HuberLoss { delta } => {
                let delta_f = *delta as f32;
                let diff = predictions - targets;
                let abs_diff = diff.clone().abs();
                // Where |diff| <= delta: 0.5 * diff^2
                // Where |diff| > delta: delta * (|diff| - 0.5 * delta)
                let quadratic = diff.clone() * diff * 0.5;
                let linear = abs_diff.clone() * delta_f - 0.5 * delta_f * delta_f;
                // Use a smooth approximation: select based on threshold
                let mask = abs_diff.clone().lower_equal_elem(delta_f);
                let loss = mask.clone().float() * quadratic + (mask.bool_not()).float() * linear;
                Ok(loss.mean().reshape([1]))
            }
            LossSpec::Custom { expression } => {
                let expr = parse_expression(expression)?;
                let mut variables = HashMap::new();
                variables.insert("y".to_string(), targets);
                variables.insert("y_hat".to_string(), predictions);
                let scalars = HashMap::new();
                let result = evaluate_expression(&expr, &variables, &scalars)?;
                // Reduce to scalar if needed
                let [d0, _d1] = result.dims();
                if d0 > 1 {
                    Ok(result.mean().reshape([1]))
                } else {
                    Ok(result.reshape([1]))
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_loss_spec_serialization() {
        let specs = vec![
            LossSpec::MSE,
            LossSpec::CrossEntropy,
            LossSpec::BinaryCrossEntropy,
            LossSpec::HuberLoss { delta: 1.0 },
            LossSpec::Custom {
                expression: "mean((y - y_hat) ** 2)".into(),
            },
        ];

        for spec in &specs {
            let json = serde_json::to_string(spec).unwrap();
            let de: LossSpec = serde_json::from_str(&json).unwrap();
            let json2 = serde_json::to_string(&de).unwrap();
            assert_eq!(json, json2);
        }
    }

    #[test]
    fn test_mse_loss() {
        use burn_autodiff::Autodiff;
        use burn_ndarray::NdArray;
        type B = Autodiff<NdArray>;

        let device = Default::default();
        let predictions = Tensor::<B, 2>::from_floats([[1.0, 2.0, 3.0]], &device);
        let targets = Tensor::<B, 2>::from_floats([[1.0, 2.0, 3.0]], &device);

        let loss = LossSpec::MSE.compute(predictions, targets).unwrap();
        let val: Vec<f32> = loss.into_data().to_vec().unwrap();
        assert!(val[0].abs() < 1e-6, "MSE of identical tensors should be ~0");
    }

    #[test]
    fn test_mse_loss_nonzero() {
        use burn_autodiff::Autodiff;
        use burn_ndarray::NdArray;
        type B = Autodiff<NdArray>;

        let device = Default::default();
        let predictions = Tensor::<B, 2>::from_floats([[1.0, 0.0]], &device);
        let targets = Tensor::<B, 2>::from_floats([[0.0, 1.0]], &device);

        let loss = LossSpec::MSE.compute(predictions, targets).unwrap();
        let val: Vec<f32> = loss.into_data().to_vec().unwrap();
        // MSE = mean((1-0)^2 + (0-1)^2) = mean(1 + 1) = 1.0
        assert!(
            (val[0] - 1.0).abs() < 1e-5,
            "Expected MSE ~1.0, got {}",
            val[0]
        );
    }

    #[test]
    fn test_cross_entropy_loss() {
        use burn_autodiff::Autodiff;
        use burn_ndarray::NdArray;
        type B = Autodiff<NdArray>;

        let device = Default::default();
        // Perfect prediction (one-hot target matches softmax peak)
        let predictions = Tensor::<B, 2>::from_floats([[10.0, -10.0, -10.0]], &device);
        let targets = Tensor::<B, 2>::from_floats([[1.0, 0.0, 0.0]], &device);

        let loss = LossSpec::CrossEntropy
            .compute(predictions, targets)
            .unwrap();
        let val: Vec<f32> = loss.into_data().to_vec().unwrap();
        // Cross-entropy of near-perfect prediction should be close to 0
        assert!(val[0] < 0.1, "Expected low CE loss, got {}", val[0]);
    }
}
