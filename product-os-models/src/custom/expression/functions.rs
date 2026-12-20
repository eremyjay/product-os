//! Built-in mathematical functions for the expression evaluator.
//!
//! All functions operate on 2-D Burn tensors. Single-argument functions
//! are element-wise; reduction functions collapse dimensions.

use std::collections::HashMap;

use burn::tensor::backend::AutodiffBackend;
use burn::tensor::Tensor;

use crate::core::types::ModelError;

use super::evaluator::evaluate_expression;
use super::parser::Expr;

/// Evaluate a built-in function call.
///
/// This is called by the evaluator when it encounters a `FunctionCall` node.
pub fn evaluate_function<B: AutodiffBackend>(
    name: &str,
    args: &[Expr],
    variables: &HashMap<String, Tensor<B, 2>>,
    scalars: &HashMap<String, f64>,
) -> Result<Tensor<B, 2>, ModelError> {
    match name {
        // -- Math functions --------------------------------------------------
        "exp" => {
            require_args(name, args, 1)?;
            let x = evaluate_expression(&args[0], variables, scalars)?;
            Ok(x.exp())
        }
        "log" | "ln" => {
            require_args(name, args, 1)?;
            let x = evaluate_expression(&args[0], variables, scalars)?;
            Ok(x.log())
        }
        "sqrt" => {
            require_args(name, args, 1)?;
            let x = evaluate_expression(&args[0], variables, scalars)?;
            Ok(x.sqrt())
        }
        "pow" => {
            require_args(name, args, 2)?;
            let base = evaluate_expression(&args[0], variables, scalars)?;
            let exp = evaluate_expression(&args[1], variables, scalars)?;
            // If exponent is a constant, use powf_scalar for efficiency
            if let Expr::Number(n) = &args[1] {
                Ok(base.powf_scalar(*n as f32))
            } else {
                Ok((exp * base.log()).exp())
            }
        }
        "abs" => {
            require_args(name, args, 1)?;
            let x = evaluate_expression(&args[0], variables, scalars)?;
            Ok(x.abs())
        }
        "sin" => {
            require_args(name, args, 1)?;
            let x = evaluate_expression(&args[0], variables, scalars)?;
            Ok(x.sin())
        }
        "cos" => {
            require_args(name, args, 1)?;
            let x = evaluate_expression(&args[0], variables, scalars)?;
            Ok(x.cos())
        }

        // -- Activation functions --------------------------------------------
        "sigmoid" => {
            require_args(name, args, 1)?;
            let x = evaluate_expression(&args[0], variables, scalars)?;
            // sigmoid(x) = 1 / (1 + exp(-x))
            let neg_x = x.neg();
            let exp_neg = neg_x.exp();
            Ok((exp_neg + 1.0).recip())
        }
        "tanh" => {
            require_args(name, args, 1)?;
            let x = evaluate_expression(&args[0], variables, scalars)?;
            Ok(x.tanh())
        }
        "relu" => {
            require_args(name, args, 1)?;
            let x = evaluate_expression(&args[0], variables, scalars)?;
            Ok(x.clamp_min(0.0))
        }
        "leaky_relu" => {
            // leaky_relu(x) or leaky_relu(x, slope)
            if args.is_empty() || args.len() > 2 {
                return Err(ModelError::InvalidInput(format!(
                    "leaky_relu expects 1-2 args, got {}",
                    args.len()
                )));
            }
            let x = evaluate_expression(&args[0], variables, scalars)?;
            let slope = if args.len() == 2 {
                if let Expr::Number(n) = &args[1] {
                    *n as f32
                } else {
                    0.01
                }
            } else {
                0.01
            };
            let pos = x.clone().clamp_min(0.0);
            let neg = x.clamp_max(0.0) * slope;
            Ok(pos + neg)
        }
        "gelu" => {
            require_args(name, args, 1)?;
            let x = evaluate_expression(&args[0], variables, scalars)?;
            // Approximate GELU: 0.5 * x * (1 + tanh(sqrt(2/pi) * (x + 0.044715 * x^3)))
            let x3 = x.clone().powf_scalar(3.0);
            let inner = (x.clone() + x3 * 0.044715) * 0.7978845608; // sqrt(2/pi)
            let tanh_inner = inner.tanh();
            Ok(x * (tanh_inner + 1.0) * 0.5)
        }
        "silu" | "swish" => {
            require_args(name, args, 1)?;
            let x = evaluate_expression(&args[0], variables, scalars)?;
            let neg_x = x.clone().neg();
            let sigmoid = (neg_x.exp() + 1.0).recip();
            Ok(x * sigmoid)
        }
        "softplus" => {
            require_args(name, args, 1)?;
            let x = evaluate_expression(&args[0], variables, scalars)?;
            // softplus(x) = log(1 + exp(x))
            Ok((x.exp() + 1.0).log())
        }

        // -- Reduction functions ---------------------------------------------
        "sum" => {
            require_args(name, args, 1)?;
            let x = evaluate_expression(&args[0], variables, scalars)?;
            let s = x.sum();
            // Return as [1, 1] tensor
            Ok(s.reshape([1, 1]))
        }
        "mean" => {
            require_args(name, args, 1)?;
            let x = evaluate_expression(&args[0], variables, scalars)?;
            let m = x.mean();
            Ok(m.reshape([1, 1]))
        }

        // -- Element-wise comparison functions --------------------------------
        "max" => {
            if args.len() == 1 {
                // max(x) -> scalar max
                let x = evaluate_expression(&args[0], variables, scalars)?;
                let m = x.max();
                Ok(m.reshape([1, 1]))
            } else if args.len() == 2 {
                // max(a, b) -> element-wise max
                let a = evaluate_expression(&args[0], variables, scalars)?;
                let b = evaluate_expression(&args[1], variables, scalars)?;
                let mask = a.clone().greater_equal(b.clone());
                Ok(mask.clone().float() * a + mask.bool_not().float() * b)
            } else {
                Err(ModelError::InvalidInput(
                    "max expects 1 or 2 arguments".into(),
                ))
            }
        }
        "min" => {
            if args.len() == 1 {
                let x = evaluate_expression(&args[0], variables, scalars)?;
                let m = x.min();
                Ok(m.reshape([1, 1]))
            } else if args.len() == 2 {
                let a = evaluate_expression(&args[0], variables, scalars)?;
                let b = evaluate_expression(&args[1], variables, scalars)?;
                let mask = a.clone().lower_equal(b.clone());
                Ok(mask.clone().float() * a + mask.bool_not().float() * b)
            } else {
                Err(ModelError::InvalidInput(
                    "min expects 1 or 2 arguments".into(),
                ))
            }
        }

        // -- Clamp -----------------------------------------------------------
        "clamp" => {
            require_args(name, args, 3)?;
            let x = evaluate_expression(&args[0], variables, scalars)?;
            let lo = if let Expr::Number(n) = &args[1] {
                *n as f32
            } else {
                return Err(ModelError::InvalidInput(
                    "clamp lower bound must be a number".into(),
                ));
            };
            let hi = if let Expr::Number(n) = &args[2] {
                *n as f32
            } else {
                return Err(ModelError::InvalidInput(
                    "clamp upper bound must be a number".into(),
                ));
            };
            Ok(x.clamp(lo, hi))
        }

        _ => Err(ModelError::NotSupported(format!(
            "Unknown function in expression: '{}'",
            name
        ))),
    }
}

/// Verify that a function received the expected number of arguments.
fn require_args(name: &str, args: &[Expr], expected: usize) -> Result<(), ModelError> {
    if args.len() != expected {
        Err(ModelError::InvalidInput(format!(
            "Function '{}' expects {} argument(s), got {}",
            name,
            expected,
            args.len()
        )))
    } else {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::custom::expression::parser::parse_expression;

    type B = burn::backend::Autodiff<burn::backend::NdArray>;

    fn eval(expr_str: &str, x_data: &[f32]) -> Vec<f32> {
        let expr = parse_expression(expr_str).unwrap();
        let device = Default::default();
        let n = x_data.len();
        let x = Tensor::<B, 2>::from_data(
            burn::tensor::TensorData::new(x_data.to_vec(), [1, n]),
            &device,
        );
        let mut vars = HashMap::new();
        vars.insert("x".to_string(), x);
        let result = evaluate_expression(&expr, &vars, &HashMap::new()).unwrap();
        result.into_data().to_vec().unwrap()
    }

    #[test]
    fn test_exp() {
        let vals = eval("exp(x)", &[0.0, 1.0]);
        assert!((vals[0] - 1.0).abs() < 1e-5);
        assert!((vals[1] - std::f32::consts::E).abs() < 1e-4);
    }

    #[test]
    fn test_log() {
        let vals = eval("log(x)", &[1.0, std::f32::consts::E]);
        assert!((vals[0] - 0.0).abs() < 1e-5);
        assert!((vals[1] - 1.0).abs() < 1e-4);
    }

    #[test]
    fn test_sqrt() {
        let vals = eval("sqrt(x)", &[4.0, 9.0]);
        assert!((vals[0] - 2.0).abs() < 1e-5);
        assert!((vals[1] - 3.0).abs() < 1e-5);
    }

    #[test]
    fn test_pow() {
        let vals = eval("pow(x, 3)", &[2.0]);
        assert!((vals[0] - 8.0).abs() < 1e-4);
    }

    #[test]
    fn test_abs() {
        let vals = eval("abs(x)", &[-3.0, 2.0]);
        assert!((vals[0] - 3.0).abs() < 1e-5);
        assert!((vals[1] - 2.0).abs() < 1e-5);
    }

    #[test]
    fn test_sigmoid() {
        let vals = eval("sigmoid(x)", &[0.0]);
        assert!((vals[0] - 0.5).abs() < 1e-5);
    }

    #[test]
    fn test_tanh() {
        let vals = eval("tanh(x)", &[0.0]);
        assert!((vals[0] - 0.0).abs() < 1e-5);
    }

    #[test]
    fn test_relu() {
        let vals = eval("relu(x)", &[-2.0, 3.0]);
        assert!((vals[0] - 0.0).abs() < 1e-5);
        assert!((vals[1] - 3.0).abs() < 1e-5);
    }

    #[test]
    fn test_gelu() {
        let vals = eval("gelu(x)", &[0.0]);
        assert!(vals[0].abs() < 1e-5, "GELU(0) ~= 0");
    }

    #[test]
    fn test_silu() {
        let vals = eval("silu(x)", &[0.0]);
        assert!(vals[0].abs() < 1e-5, "SiLU(0) = 0");
    }

    #[test]
    fn test_sum() {
        let vals = eval("sum(x)", &[1.0, 2.0, 3.0]);
        assert!((vals[0] - 6.0).abs() < 1e-5);
    }

    #[test]
    fn test_mean() {
        let vals = eval("mean(x)", &[1.0, 2.0, 3.0]);
        assert!((vals[0] - 2.0).abs() < 1e-5);
    }

    #[test]
    fn test_unknown_function() {
        let expr = parse_expression("foobar(x)").unwrap();
        let device = Default::default();
        let x = Tensor::<B, 2>::from_floats([[1.0]], &device);
        let mut vars = HashMap::new();
        vars.insert("x".to_string(), x);
        let result = evaluate_expression(&expr, &vars, &HashMap::new());
        assert!(result.is_err());
    }
}
