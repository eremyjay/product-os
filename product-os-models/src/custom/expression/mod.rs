//! Mini expression language for custom activations, losses, and optimizers.
//!
//! This module provides a simple expression language that can be parsed and
//! evaluated on Burn tensors. It supports:
//!
//! - Arithmetic: `+`, `-`, `*`, `/`, `**` (power), `%` (modulo)
//! - Unary: `-x`, `abs(x)`
//! - Functions: `exp`, `log`, `sqrt`, `pow`, `sin`, `cos`, `sigmoid`, `tanh`,
//!   `relu`, `gelu`, `silu`, `softplus`, `leaky_relu`, `sum`, `mean`, `max`, `min`
//! - Conditionals: `if(condition, then, else)` (via the `if` function)
//!
//! # Variable Contexts
//!
//! - **Activation**: `x` (input tensor)
//! - **Loss**: `y` (target), `y_hat` (prediction)
//! - **Optimizer**: `param`, `grad`, `lr`, `t`, `m`, `v`

pub mod evaluator;
pub mod functions;
pub mod parser;
