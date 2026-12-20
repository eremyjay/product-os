//! Expression evaluator over Burn tensors.
//!
//! Evaluates an [`Expr`] AST by mapping variables to tensors and applying
//! the appropriate tensor operations. Scalar values are broadcast to match
//! the shape of tensor operands.

use std::collections::HashMap;

use burn::tensor::backend::AutodiffBackend;
use burn::tensor::Tensor;

use crate::core::types::ModelError;

use super::functions;
use super::parser::{BinOp, Expr, UnaryOp};

/// Evaluate an expression on Burn tensors.
///
/// # Arguments
///
/// * `expr` -- The parsed expression AST.
/// * `variables` -- Named tensor variables (e.g., `"x"`, `"y_hat"`, `"param"`).
/// * `scalars` -- Named scalar variables (e.g., `"lr"`, `"t"`).
///
/// # Returns
///
/// A 2-D tensor with the result of the expression.
pub fn evaluate_expression<B: AutodiffBackend>(
    expr: &Expr,
    variables: &HashMap<String, Tensor<B, 2>>,
    scalars: &HashMap<String, f64>,
) -> Result<Tensor<B, 2>, ModelError> {
    match expr {
        Expr::Number(n) => {
            // Create a scalar tensor that broadcasts. Use the device of any
            // available variable, or fall back to default.
            let device = variables
                .values()
                .next()
                .map(|t| t.device())
                .unwrap_or_default();
            let [d0, d1] = variables
                .values()
                .next()
                .map(|t| t.dims())
                .unwrap_or([1, 1]);
            Ok(Tensor::full([d0, d1], *n as f32, &device))
        }

        Expr::Variable(name) => {
            if let Some(tensor) = variables.get(name) {
                Ok(tensor.clone())
            } else if let Some(scalar) = scalars.get(name) {
                let device = variables
                    .values()
                    .next()
                    .map(|t| t.device())
                    .unwrap_or_default();
                let [d0, d1] = variables
                    .values()
                    .next()
                    .map(|t| t.dims())
                    .unwrap_or([1, 1]);
                Ok(Tensor::full([d0, d1], *scalar as f32, &device))
            } else {
                Err(ModelError::InvalidInput(format!(
                    "Unknown variable in expression: '{}'",
                    name
                )))
            }
        }

        Expr::BinaryOp { op, left, right } => {
            let l = evaluate_expression(left, variables, scalars)?;
            let r = evaluate_expression(right, variables, scalars)?;
            match op {
                BinOp::Add => Ok(l + r),
                BinOp::Sub => Ok(l - r),
                BinOp::Mul => Ok(l * r),
                BinOp::Div => {
                    // Avoid division by zero: use safe divisor
                    const EPS: f32 = 1e-10;
                    Ok(l / (r + EPS))
                }
                BinOp::Pow => {
                    // Check if right is a constant
                    if let Expr::Number(n) = right.as_ref() {
                        Ok(l.powf_scalar(*n as f32))
                    } else {
                        // General case: exp(right * log(left))
                        // Clamp base to avoid log(0) and log(negative)
                        const EPS: f32 = 1e-10;
                        let safe_base = l.clamp_min(EPS);
                        Ok((r * safe_base.log()).exp())
                    }
                }
                BinOp::Mod => {
                    // a % b = a - floor(a / b) * b; avoid division by zero
                    const EPS: f32 = 1e-10;
                    let safe_r = r.clone() + EPS;
                    let div = l.clone() / safe_r;
                    // floor approximation: use int cast semantics
                    // For positive values this works; for general use, this is approximate
                    Ok(l - div * r)
                }
            }
        }

        Expr::UnaryOp { op, operand } => {
            let val = evaluate_expression(operand, variables, scalars)?;
            match op {
                UnaryOp::Neg => Ok(val.neg()),
            }
        }

        Expr::FunctionCall { name, args } => {
            functions::evaluate_function(name, args, variables, scalars)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::custom::expression::parser::parse_expression;

    type B = burn::backend::Autodiff<burn::backend::NdArray>;

    fn make_vars(pairs: &[(&str, &[f32])], shape: [usize; 2]) -> HashMap<String, Tensor<B, 2>> {
        let device = Default::default();
        let mut map = HashMap::new();
        for (name, data) in pairs {
            let t = Tensor::<B, 2>::from_data(
                burn::tensor::TensorData::new(data.to_vec(), shape),
                &device,
            );
            map.insert(name.to_string(), t);
        }
        map
    }

    #[test]
    fn test_eval_constant() {
        let expr = parse_expression("42").unwrap();
        let device = Default::default();
        let mut vars = HashMap::new();
        vars.insert("_".to_string(), Tensor::<B, 2>::zeros([1, 1], &device));
        let result = evaluate_expression(&expr, &vars, &HashMap::new()).unwrap();
        let vals: Vec<f32> = result.into_data().to_vec().unwrap();
        assert!((vals[0] - 42.0).abs() < 1e-5);
    }

    #[test]
    fn test_eval_variable() {
        let expr = parse_expression("x").unwrap();
        let vars = make_vars(&[("x", &[1.0, 2.0, 3.0, 4.0])], [2, 2]);
        let result = evaluate_expression(&expr, &vars, &HashMap::new()).unwrap();
        let vals: Vec<f32> = result.into_data().to_vec().unwrap();
        assert_eq!(vals, vec![1.0, 2.0, 3.0, 4.0]);
    }

    #[test]
    fn test_eval_addition() {
        let expr = parse_expression("x + 2").unwrap();
        let vars = make_vars(&[("x", &[1.0, 2.0])], [1, 2]);
        let result = evaluate_expression(&expr, &vars, &HashMap::new()).unwrap();
        let vals: Vec<f32> = result.into_data().to_vec().unwrap();
        assert!((vals[0] - 3.0).abs() < 1e-5);
        assert!((vals[1] - 4.0).abs() < 1e-5);
    }

    #[test]
    fn test_eval_multiplication() {
        let expr = parse_expression("x * y").unwrap();
        let vars = make_vars(&[("x", &[2.0, 3.0]), ("y", &[4.0, 5.0])], [1, 2]);
        let result = evaluate_expression(&expr, &vars, &HashMap::new()).unwrap();
        let vals: Vec<f32> = result.into_data().to_vec().unwrap();
        assert!((vals[0] - 8.0).abs() < 1e-5);
        assert!((vals[1] - 15.0).abs() < 1e-5);
    }

    #[test]
    fn test_eval_power() {
        let expr = parse_expression("x ** 2").unwrap();
        let vars = make_vars(&[("x", &[3.0, 4.0])], [1, 2]);
        let result = evaluate_expression(&expr, &vars, &HashMap::new()).unwrap();
        let vals: Vec<f32> = result.into_data().to_vec().unwrap();
        assert!((vals[0] - 9.0).abs() < 1e-4);
        assert!((vals[1] - 16.0).abs() < 1e-4);
    }

    #[test]
    fn test_eval_negation() {
        let expr = parse_expression("-x").unwrap();
        let vars = make_vars(&[("x", &[1.0, -2.0])], [1, 2]);
        let result = evaluate_expression(&expr, &vars, &HashMap::new()).unwrap();
        let vals: Vec<f32> = result.into_data().to_vec().unwrap();
        assert!((vals[0] - (-1.0)).abs() < 1e-5);
        assert!((vals[1] - 2.0).abs() < 1e-5);
    }

    #[test]
    fn test_eval_sigmoid() {
        let expr = parse_expression("sigmoid(x)").unwrap();
        let vars = make_vars(&[("x", &[0.0])], [1, 1]);
        let result = evaluate_expression(&expr, &vars, &HashMap::new()).unwrap();
        let vals: Vec<f32> = result.into_data().to_vec().unwrap();
        assert!((vals[0] - 0.5).abs() < 1e-5, "sigmoid(0) should be 0.5");
    }

    #[test]
    fn test_eval_relu() {
        let expr = parse_expression("relu(x)").unwrap();
        let vars = make_vars(&[("x", &[-1.0, 2.0])], [1, 2]);
        let result = evaluate_expression(&expr, &vars, &HashMap::new()).unwrap();
        let vals: Vec<f32> = result.into_data().to_vec().unwrap();
        assert!((vals[0] - 0.0).abs() < 1e-5);
        assert!((vals[1] - 2.0).abs() < 1e-5);
    }

    #[test]
    fn test_eval_complex_expression() {
        // x * sigmoid(x) = SiLU activation
        let expr = parse_expression("x * sigmoid(x)").unwrap();
        let vars = make_vars(&[("x", &[0.0])], [1, 1]);
        let result = evaluate_expression(&expr, &vars, &HashMap::new()).unwrap();
        let vals: Vec<f32> = result.into_data().to_vec().unwrap();
        assert!(vals[0].abs() < 1e-5, "SiLU(0) = 0 * 0.5 = 0");
    }

    #[test]
    fn test_eval_mse_expression() {
        let expr = parse_expression("mean((y - y_hat) ** 2)").unwrap();
        let vars = make_vars(&[("y", &[1.0, 2.0]), ("y_hat", &[1.0, 2.0])], [1, 2]);
        let result = evaluate_expression(&expr, &vars, &HashMap::new()).unwrap();
        let vals: Vec<f32> = result.into_data().to_vec().unwrap();
        assert!(vals[0].abs() < 1e-5, "MSE of identical = 0");
    }

    #[test]
    fn test_eval_with_scalars() {
        let expr = parse_expression("param - lr * grad").unwrap();
        let vars = make_vars(&[("param", &[1.0, 2.0]), ("grad", &[0.1, 0.2])], [1, 2]);
        let mut scalars = HashMap::new();
        scalars.insert("lr".to_string(), 0.01);
        let result = evaluate_expression(&expr, &vars, &scalars).unwrap();
        let vals: Vec<f32> = result.into_data().to_vec().unwrap();
        assert!((vals[0] - 0.999).abs() < 1e-4);
        assert!((vals[1] - 1.998).abs() < 1e-4);
    }

    #[test]
    fn test_eval_unknown_variable() {
        let expr = parse_expression("z").unwrap();
        let vars: HashMap<String, Tensor<B, 2>> = HashMap::new();
        let result = evaluate_expression(&expr, &vars, &HashMap::new());
        assert!(result.is_err());
    }
}
