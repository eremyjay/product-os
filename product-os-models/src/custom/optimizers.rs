//! Optimizer specifications and parameter update logic.
//!
//! [`OptimizerSpec`] describes how to update model parameters during training.
//! Built-in optimizers (SGD, Adam, AdamW) are implemented directly; the
//! `Custom` variant allows users to define arbitrary update rules via the
//! expression language.

use std::collections::HashMap;

use burn::tensor::backend::Backend;
use burn::tensor::Tensor;
use serde::{Deserialize, Serialize};

use super::expression::parser::{parse_expression, BinOp, Expr, UnaryOp};
use crate::core::types::ModelError;

/// Optimizer specification.
///
/// Determines how model parameters are updated during training.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum OptimizerSpec {
    /// Stochastic gradient descent with momentum.
    Sgd {
        /// Learning rate.
        lr: f64,
        /// Momentum factor (0 = no momentum).
        momentum: f64,
    },
    /// Adam optimizer.
    Adam {
        /// Learning rate.
        lr: f64,
        /// Exponential decay rate for first moment estimates.
        beta1: f64,
        /// Exponential decay rate for second moment estimates.
        beta2: f64,
        /// Small constant for numerical stability.
        epsilon: f64,
    },
    /// Adam with decoupled weight decay.
    AdamW {
        /// Learning rate.
        lr: f64,
        /// Exponential decay rate for first moment estimates.
        beta1: f64,
        /// Exponential decay rate for second moment estimates.
        beta2: f64,
        /// Small constant for numerical stability.
        epsilon: f64,
        /// Weight decay coefficient.
        weight_decay: f64,
    },
    /// Custom update rule defined by an expression.
    ///
    /// Available variables: `param`, `grad`, `lr`, `t`, `m`, `v`.
    /// Example: `"param - lr * grad"` is vanilla SGD.
    Custom {
        /// Expression defining the new parameter value.
        update_expression: String,
        /// Names of state variables this optimizer uses (e.g., `["m", "v"]`).
        state_vars: Vec<String>,
    },
}

/// Per-parameter optimizer state.
///
/// Tracks momentum, second moments, and step count for adaptive optimizers.
/// Uses [`Backend`] (not `AutodiffBackend`) because optimizer updates operate
/// on the inner (non-differentiable) parameter tensors.
#[derive(Debug, Clone)]
pub struct ParamOptimizerState<B: Backend> {
    /// First moment estimate (momentum / m).
    pub m: Option<Tensor<B, 2>>,
    /// Second moment estimate (v).
    pub v: Option<Tensor<B, 2>>,
    /// Step count.
    pub t: usize,
}

impl<B: Backend> Default for ParamOptimizerState<B> {
    fn default() -> Self {
        Self {
            m: None,
            v: None,
            t: 0,
        }
    }
}

impl OptimizerSpec {
    /// Get the learning rate from this optimizer spec.
    pub fn learning_rate(&self) -> f64 {
        match self {
            OptimizerSpec::Sgd { lr, .. } => *lr,
            OptimizerSpec::Adam { lr, .. } => *lr,
            OptimizerSpec::AdamW { lr, .. } => *lr,
            OptimizerSpec::Custom { .. } => 0.001, // default
        }
    }

    /// Compute the updated parameter value.
    ///
    /// `param` and `grad` are 2-D tensors of matching shape. These operate
    /// on the **inner** (non-differentiable) backend since optimizer updates
    /// do not need to be tracked through autodiff.
    ///
    /// `state` is the per-parameter optimizer state (updated in place).
    pub fn step<B: Backend>(
        &self,
        param: Tensor<B, 2>,
        grad: Tensor<B, 2>,
        state: &mut ParamOptimizerState<B>,
    ) -> Result<Tensor<B, 2>, ModelError> {
        state.t += 1;
        let _device = param.device();

        match self {
            OptimizerSpec::Sgd { lr, momentum } => {
                let lr_f = *lr as f32;
                let momentum_f = *momentum as f32;

                if momentum_f > 0.0 {
                    let m = match state.m.take() {
                        Some(prev_m) => prev_m * momentum_f + grad.clone() * (1.0 - momentum_f),
                        None => grad.clone(),
                    };
                    let new_param = param - m.clone() * lr_f;
                    state.m = Some(m);
                    Ok(new_param)
                } else {
                    Ok(param - grad * lr_f)
                }
            }
            OptimizerSpec::Adam {
                lr,
                beta1,
                beta2,
                epsilon,
            } => {
                let lr_f = *lr as f32;
                let b1 = *beta1 as f32;
                let b2 = *beta2 as f32;
                let eps = *epsilon as f32;
                let t = state.t as f32;

                let m = match state.m.take() {
                    Some(prev) => prev * b1 + grad.clone() * (1.0 - b1),
                    None => grad.clone() * (1.0 - b1),
                };
                let v = match state.v.take() {
                    Some(prev) => prev * b2 + grad.clone() * grad.clone() * (1.0 - b2),
                    None => grad.clone() * grad.clone() * (1.0 - b2),
                };

                // Bias correction
                let m_hat = m.clone() / (1.0 - b1.powf(t));
                let v_hat = v.clone() / (1.0 - b2.powf(t));

                let update = m_hat / (v_hat.sqrt() + eps);
                let new_param = param - update * lr_f;

                state.m = Some(m);
                state.v = Some(v);
                Ok(new_param)
            }
            OptimizerSpec::AdamW {
                lr,
                beta1,
                beta2,
                epsilon,
                weight_decay,
            } => {
                let lr_f = *lr as f32;
                let b1 = *beta1 as f32;
                let b2 = *beta2 as f32;
                let eps = *epsilon as f32;
                let wd = *weight_decay as f32;
                let t = state.t as f32;

                // Decoupled weight decay
                let param_decayed = param.clone() * (1.0 - lr_f * wd);

                let m = match state.m.take() {
                    Some(prev) => prev * b1 + grad.clone() * (1.0 - b1),
                    None => grad.clone() * (1.0 - b1),
                };
                let v = match state.v.take() {
                    Some(prev) => prev * b2 + grad.clone() * grad.clone() * (1.0 - b2),
                    None => grad.clone() * grad.clone() * (1.0 - b2),
                };

                let m_hat = m.clone() / (1.0 - b1.powf(t));
                let v_hat = v.clone() / (1.0 - b2.powf(t));

                let update = m_hat / (v_hat.sqrt() + eps);
                let new_param = param_decayed - update * lr_f;

                state.m = Some(m);
                state.v = Some(v);
                Ok(new_param)
            }
            OptimizerSpec::Custom {
                update_expression,
                state_vars,
            } => {
                let expr = parse_expression(update_expression).map_err(|e| {
                    ModelError::InvalidInput(format!(
                        "Failed to parse custom optimizer expression: {}",
                        e
                    ))
                })?;

                let mut tensors: HashMap<String, Tensor<B, 2>> = HashMap::new();
                tensors.insert("param".into(), param);
                tensors.insert("grad".into(), grad);

                if state_vars.contains(&"m".to_string()) {
                    if let Some(ref m) = state.m {
                        tensors.insert("m".into(), m.clone());
                    }
                }
                if state_vars.contains(&"v".to_string()) {
                    if let Some(ref v) = state.v {
                        tensors.insert("v".into(), v.clone());
                    }
                }

                let mut scalars: HashMap<String, f64> = HashMap::new();
                scalars.insert("lr".into(), 0.001);
                scalars.insert("t".into(), state.t as f64);

                eval_optimizer_expr(&expr, &tensors, &scalars)
            }
        }
    }
}

/// Evaluate an optimizer expression using non-autodiff `Backend` tensors.
///
/// Supports basic arithmetic, `sqrt`, `abs`, and `clamp_min` -- sufficient
/// for standard optimiser update rules (SGD, Adam, etc.).
fn eval_optimizer_expr<B: Backend>(
    expr: &Expr,
    tensors: &HashMap<String, Tensor<B, 2>>,
    scalars: &HashMap<String, f64>,
) -> Result<Tensor<B, 2>, ModelError> {
    match expr {
        Expr::Number(n) => {
            let device = tensors
                .values()
                .next()
                .map(|t| t.device())
                .unwrap_or_default();
            let [d0, d1] = tensors.values().next().map(|t| t.dims()).unwrap_or([1, 1]);
            Ok(Tensor::full([d0, d1], *n as f32, &device))
        }
        Expr::Variable(name) => {
            if let Some(t) = tensors.get(name) {
                Ok(t.clone())
            } else if let Some(s) = scalars.get(name) {
                let device = tensors
                    .values()
                    .next()
                    .map(|t| t.device())
                    .unwrap_or_default();
                let [d0, d1] = tensors.values().next().map(|t| t.dims()).unwrap_or([1, 1]);
                Ok(Tensor::full([d0, d1], *s as f32, &device))
            } else {
                Err(ModelError::InvalidInput(format!(
                    "Unknown variable in optimizer expression: '{name}'"
                )))
            }
        }
        Expr::BinaryOp { op, left, right } => {
            let l = eval_optimizer_expr(left, tensors, scalars)?;
            let r = eval_optimizer_expr(right, tensors, scalars)?;
            match op {
                BinOp::Add => Ok(l + r),
                BinOp::Sub => Ok(l - r),
                BinOp::Mul => Ok(l * r),
                BinOp::Div => Ok(l / (r + 1e-10)),
                BinOp::Pow => {
                    if let Expr::Number(n) = right.as_ref() {
                        Ok(l.powf_scalar(*n as f32))
                    } else {
                        Err(ModelError::InvalidInput(
                            "Custom optimizer: non-constant exponent not supported".into(),
                        ))
                    }
                }
                BinOp::Mod => Err(ModelError::InvalidInput(
                    "Modulo not supported in optimizer expressions".into(),
                )),
            }
        }
        Expr::UnaryOp { op, operand } => {
            let val = eval_optimizer_expr(operand, tensors, scalars)?;
            match op {
                UnaryOp::Neg => Ok(val.neg()),
            }
        }
        Expr::FunctionCall { name, args } => {
            if args.len() != 1 {
                return Err(ModelError::InvalidInput(format!(
                    "Optimizer function '{}' expects 1 argument, got {}",
                    name,
                    args.len()
                )));
            }
            let arg = eval_optimizer_expr(&args[0], tensors, scalars)?;
            match name.as_str() {
                "sqrt" => Ok(arg.sqrt()),
                "abs" => Ok(arg.abs()),
                "exp" => Ok(arg.exp()),
                "log" => Ok(arg.log()),
                "clamp_min" => Ok(arg.clamp_min(1e-8)),
                _ => Err(ModelError::InvalidInput(format!(
                    "Unknown function in optimizer expression: '{name}'"
                ))),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_optimizer_spec_serialization() {
        let specs = vec![
            OptimizerSpec::Sgd {
                lr: 0.01,
                momentum: 0.9,
            },
            OptimizerSpec::Adam {
                lr: 0.001,
                beta1: 0.9,
                beta2: 0.999,
                epsilon: 1e-8,
            },
            OptimizerSpec::AdamW {
                lr: 0.001,
                beta1: 0.9,
                beta2: 0.999,
                epsilon: 1e-8,
                weight_decay: 0.01,
            },
            OptimizerSpec::Custom {
                update_expression: "param - lr * grad".into(),
                state_vars: vec![],
            },
        ];

        for spec in &specs {
            let json = serde_json::to_string(spec).unwrap();
            let de: OptimizerSpec = serde_json::from_str(&json).unwrap();
            let json2 = serde_json::to_string(&de).unwrap();
            assert_eq!(json, json2);
        }
    }

    #[test]
    fn test_learning_rate() {
        assert!(
            (OptimizerSpec::Sgd {
                lr: 0.01,
                momentum: 0.0
            }
            .learning_rate()
                - 0.01)
                .abs()
                < 1e-9
        );
        assert!(
            (OptimizerSpec::Adam {
                lr: 0.001,
                beta1: 0.9,
                beta2: 0.999,
                epsilon: 1e-8
            }
            .learning_rate()
                - 0.001)
                .abs()
                < 1e-9
        );
    }

    #[test]
    fn test_sgd_step() {
        use burn::backend::NdArray;
        type B = NdArray;

        let device = Default::default();
        let param = Tensor::<B, 2>::from_floats([[1.0, 2.0]], &device);
        let grad = Tensor::<B, 2>::from_floats([[0.1, 0.2]], &device);
        let mut state = ParamOptimizerState::default();

        let opt = OptimizerSpec::Sgd {
            lr: 0.1,
            momentum: 0.0,
        };
        let new_param = opt.step(param, grad, &mut state).unwrap();
        let vals: Vec<f32> = new_param.into_data().to_vec().unwrap();
        // param - lr * grad = [1.0 - 0.01, 2.0 - 0.02] = [0.99, 1.98]
        assert!((vals[0] - 0.99).abs() < 1e-5);
        assert!((vals[1] - 1.98).abs() < 1e-5);
    }

    #[test]
    fn test_adam_step() {
        use burn::backend::NdArray;
        type B = NdArray;

        let device = Default::default();
        let param = Tensor::<B, 2>::from_floats([[1.0, 2.0]], &device);
        let grad = Tensor::<B, 2>::from_floats([[0.1, 0.2]], &device);
        let mut state = ParamOptimizerState::default();

        let opt = OptimizerSpec::Adam {
            lr: 0.001,
            beta1: 0.9,
            beta2: 0.999,
            epsilon: 1e-8,
        };
        let new_param = opt.step(param, grad, &mut state).unwrap();
        let vals: Vec<f32> = new_param.into_data().to_vec().unwrap();
        // After one Adam step, params should decrease slightly
        assert!(vals[0] < 1.0);
        assert!(vals[1] < 2.0);
        assert!(state.m.is_some());
        assert!(state.v.is_some());
        assert_eq!(state.t, 1);
    }
}
