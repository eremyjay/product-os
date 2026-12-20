//! Custom computational graph builder.
//!
//! This module provides a DSL over Burn's autodiff for building custom ML
//! architectures from first principles. Users define computational graphs
//! with operations, activations, losses, and optimizers using mathematical
//! expressions.
//!
//! # Module Structure
//!
//! - `graph_spec` -- Core types: `GraphSpec`, `NodeSpec`, `EdgeSpec`
//! - `operations` -- All supported operation types (`OperationType`)
//! - `expression` -- Mini expression language for custom activations/losses/optimizers
//! - `compiler` -- Compiles a `GraphSpec` into a trainable Burn model
//! - `losses` -- Loss function specifications and evaluation
//! - `optimizers` -- Optimizer specifications and parameter update logic
//! - `validation` -- Graph validation (cycles, shapes, connectivity)
//! - `kind` -- `CustomGraphKind` implementing `ModelKind` + `Trainable`
//!
//! # Example
//!
//! ```rust,ignore
//! use product_os_models::custom::graph_spec::*;
//! use product_os_models::custom::operations::*;
//! use product_os_models::custom::losses::LossSpec;
//! use product_os_models::custom::optimizers::OptimizerSpec;
//!
//! let spec = GraphSpec {
//!     name: "Simple MLP".into(),
//!     description: Some("Two-layer MLP for classification".into()),
//!     nodes: vec![
//!         NodeSpec { id: "input".into(), name: "Input".into(), operation: OperationType::Input, position: None },
//!         NodeSpec { id: "linear1".into(), name: "Hidden".into(), operation: OperationType::Linear { in_features: 4, out_features: 16, bias: true }, position: None },
//!         NodeSpec { id: "relu".into(), name: "ReLU".into(), operation: OperationType::Activation { function: ActivationFunction::ReLU }, position: None },
//!         NodeSpec { id: "linear2".into(), name: "Output".into(), operation: OperationType::Linear { in_features: 16, out_features: 3, bias: true }, position: None },
//!         NodeSpec { id: "softmax".into(), name: "Softmax".into(), operation: OperationType::Softmax { dim: 1 }, position: None },
//!     ],
//!     edges: vec![
//!         EdgeSpec { from_node: "input".into(), from_port: 0, to_node: "linear1".into(), to_port: 0 },
//!         EdgeSpec { from_node: "linear1".into(), from_port: 0, to_node: "relu".into(), to_port: 0 },
//!         EdgeSpec { from_node: "relu".into(), from_port: 0, to_node: "linear2".into(), to_port: 0 },
//!         EdgeSpec { from_node: "linear2".into(), from_port: 0, to_node: "softmax".into(), to_port: 0 },
//!     ],
//!     input_shapes: vec![GraphInput { name: "features".into(), shape: vec![0, 4], dtype: "float32".into() }],
//!     output_node: "softmax".into(),
//!     loss: LossSpec::CrossEntropy,
//!     optimizer: OptimizerSpec::Adam { lr: 0.001, beta1: 0.9, beta2: 0.999, epsilon: 1e-8 },
//! };
//! ```

pub mod compiler;
pub mod expression;
pub mod graph_spec;
pub mod kind;
pub mod losses;
pub mod operations;
pub mod optimizers;
pub mod validation;

// Re-export key types for convenience.
pub use compiler::{CompiledGraph, GraphCompiler};
pub use graph_spec::{EdgeSpec, GraphInput, GraphSpec, NodeSpec};
pub use kind::CustomGraphKind;
pub use losses::LossSpec;
pub use operations::{ActivationFunction, OperationType};
pub use optimizers::OptimizerSpec;
