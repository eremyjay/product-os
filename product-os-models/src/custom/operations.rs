//! Operation types for custom computational graph nodes.
//!
//! Each [`OperationType`] variant describes a single operation that a graph
//! node can perform, such as a linear layer, convolution, activation, or
//! shape manipulation.

use serde::{Deserialize, Serialize};

/// All supported operations in a custom computational graph.
///
/// Each variant specifies the operation's parameters. The graph compiler
/// uses these to create the corresponding Burn modules or tensor ops.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum OperationType {
    // -- Input placeholder ---------------------------------------------------
    /// Placeholder for a graph input tensor. Must be connected as a source.
    Input,

    // -- Layer operations ----------------------------------------------------
    /// Fully-connected linear layer: `y = x @ W^T + b`.
    Linear {
        /// Number of input features.
        in_features: usize,
        /// Number of output features.
        out_features: usize,
        /// Whether to include a bias term.
        bias: bool,
    },
    /// 2-D convolution layer.
    Conv2d {
        /// Number of input channels.
        in_channels: usize,
        /// Number of output channels (filters).
        out_channels: usize,
        /// Kernel size (square).
        kernel_size: usize,
        /// Stride.
        stride: usize,
        /// Padding.
        padding: usize,
    },

    // -- Activation functions ------------------------------------------------
    /// Standard activation function.
    Activation {
        /// Which activation function to apply.
        function: ActivationFunction,
    },

    // -- Regularisation ------------------------------------------------------
    /// Dropout with the given drop probability.
    Dropout {
        /// Probability of an element being zeroed (0.0–1.0).
        rate: f64,
    },
    /// Batch normalisation.
    BatchNorm {
        /// Number of features (channels).
        num_features: usize,
    },
    /// Layer normalisation.
    LayerNorm {
        /// Shape of the normalised dimensions.
        normalized_shape: Vec<usize>,
    },

    // -- Pooling -------------------------------------------------------------
    /// Max pooling 2-D.
    MaxPool2d {
        /// Kernel size (square).
        kernel_size: usize,
        /// Stride.
        stride: usize,
    },
    /// Average pooling 2-D.
    AvgPool2d {
        /// Kernel size (square).
        kernel_size: usize,
        /// Stride.
        stride: usize,
    },
    /// Adaptive average pooling 2-D with target output size.
    AdaptiveAvgPool2d {
        /// Target `(height, width)`.
        output_size: (usize, usize),
    },
    /// Global average pooling (reduce spatial dims to 1×1).
    GlobalAvgPool,

    // -- Shape manipulation --------------------------------------------------
    /// Flatten dimensions starting from `start_dim`.
    Flatten {
        /// First dimension to flatten (0 = batch, 1 = first feature dim).
        start_dim: usize,
    },
    /// Reshape to the given shape. Use `-1` for one inferred dimension.
    Reshape {
        /// Target shape.
        shape: Vec<i64>,
    },
    /// Transpose two dimensions.
    Transpose {
        /// First dimension.
        dim0: usize,
        /// Second dimension.
        dim1: usize,
    },

    // -- Merge operations (multi-input) --------------------------------------
    /// Element-wise addition of two inputs.
    Add,
    /// Element-wise multiplication of two inputs.
    Multiply,
    /// Concatenate inputs along a dimension.
    Concat {
        /// Dimension along which to concatenate.
        dim: usize,
    },

    // -- Output operations ---------------------------------------------------
    /// Softmax along a dimension.
    Softmax {
        /// Dimension.
        dim: usize,
    },
    /// Log-softmax along a dimension.
    LogSoftmax {
        /// Dimension.
        dim: usize,
    },

    // -- Custom expression ---------------------------------------------------
    /// An operation defined by a mathematical expression over input `x`.
    CustomExpression {
        /// Expression string, e.g. `"x * sigmoid(x)"`.
        expression: String,
    },

    // -- Recurrent -----------------------------------------------------------
    /// Simple RNN cell.
    RnnCell {
        /// Input dimensionality.
        input_dim: usize,
        /// Hidden state dimensionality.
        hidden_dim: usize,
    },
    /// LSTM cell.
    LstmCell {
        /// Input dimensionality.
        input_dim: usize,
        /// Hidden state dimensionality.
        hidden_dim: usize,
    },

    // -- Attention -----------------------------------------------------------
    /// Multi-head self-attention.
    SelfAttention {
        /// Model dimensionality.
        d_model: usize,
        /// Number of attention heads.
        n_heads: usize,
    },
}

/// Activation function variants.
///
/// Standard activation functions are built-in. The `Custom` variant allows
/// users to define arbitrary activations via the expression language.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub enum ActivationFunction {
    /// Rectified Linear Unit: `max(0, x)`.
    ReLU,
    /// Leaky ReLU: `max(negative_slope * x, x)`.
    LeakyReLU {
        /// Slope for negative inputs.
        negative_slope: f64,
    },
    /// Sigmoid: `1 / (1 + exp(-x))`.
    Sigmoid,
    /// Hyperbolic tangent.
    Tanh,
    /// Gaussian Error Linear Unit.
    GELU,
    /// Sigmoid Linear Unit (a.k.a. Swish): `x * sigmoid(x)`.
    SiLU,
    /// Softplus: `log(1 + exp(x))`.
    Softplus,
    /// Exponential Linear Unit.
    ELU {
        /// Alpha parameter.
        alpha: f64,
    },
    /// Custom activation from a mathematical expression over `x`.
    Custom {
        /// Expression string, e.g. `"x * sigmoid(x)"`.
        expression: String,
    },
}

impl OperationType {
    /// Returns the number of input ports this operation expects.
    pub fn num_input_ports(&self) -> usize {
        match self {
            OperationType::Input => 0,
            OperationType::Add | OperationType::Multiply => 2,
            OperationType::Concat { .. } => 2, // at least 2
            _ => 1,
        }
    }

    /// Returns the number of output ports this operation produces.
    pub fn num_output_ports(&self) -> usize {
        1 // all operations produce a single output tensor
    }

    /// Whether this operation has trainable parameters.
    pub fn has_parameters(&self) -> bool {
        matches!(
            self,
            OperationType::Linear { .. }
                | OperationType::Conv2d { .. }
                | OperationType::BatchNorm { .. }
                | OperationType::LayerNorm { .. }
                | OperationType::RnnCell { .. }
                | OperationType::LstmCell { .. }
                | OperationType::SelfAttention { .. }
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_operation_type_serialization() {
        let ops = vec![
            OperationType::Input,
            OperationType::Linear {
                in_features: 10,
                out_features: 20,
                bias: true,
            },
            OperationType::Conv2d {
                in_channels: 3,
                out_channels: 16,
                kernel_size: 3,
                stride: 1,
                padding: 1,
            },
            OperationType::Activation {
                function: ActivationFunction::ReLU,
            },
            OperationType::Dropout { rate: 0.5 },
            OperationType::BatchNorm { num_features: 64 },
            OperationType::MaxPool2d {
                kernel_size: 2,
                stride: 2,
            },
            OperationType::Flatten { start_dim: 1 },
            OperationType::Add,
            OperationType::Softmax { dim: 1 },
        ];

        for op in &ops {
            let json = serde_json::to_string(op).unwrap();
            let de: OperationType = serde_json::from_str(&json).unwrap();
            let json2 = serde_json::to_string(&de).unwrap();
            assert_eq!(json, json2);
        }
    }

    #[test]
    fn test_activation_function_serialization() {
        let funcs = vec![
            ActivationFunction::ReLU,
            ActivationFunction::LeakyReLU {
                negative_slope: 0.01,
            },
            ActivationFunction::Sigmoid,
            ActivationFunction::Tanh,
            ActivationFunction::GELU,
            ActivationFunction::SiLU,
            ActivationFunction::Custom {
                expression: "x * sigmoid(x)".into(),
            },
        ];

        for f in &funcs {
            let json = serde_json::to_string(f).unwrap();
            let de: ActivationFunction = serde_json::from_str(&json).unwrap();
            assert_eq!(f, &de);
        }
    }

    #[test]
    fn test_num_input_ports() {
        assert_eq!(OperationType::Input.num_input_ports(), 0);
        assert_eq!(
            OperationType::Linear {
                in_features: 1,
                out_features: 1,
                bias: true
            }
            .num_input_ports(),
            1
        );
        assert_eq!(OperationType::Add.num_input_ports(), 2);
        assert_eq!(OperationType::Multiply.num_input_ports(), 2);
        assert_eq!(OperationType::Concat { dim: 1 }.num_input_ports(), 2);
    }

    #[test]
    fn test_has_parameters() {
        assert!(OperationType::Linear {
            in_features: 1,
            out_features: 1,
            bias: true
        }
        .has_parameters());
        assert!(OperationType::BatchNorm { num_features: 64 }.has_parameters());
        assert!(!OperationType::Activation {
            function: ActivationFunction::ReLU
        }
        .has_parameters());
        assert!(!OperationType::Dropout { rate: 0.5 }.has_parameters());
        assert!(!OperationType::Add.has_parameters());
    }
}
