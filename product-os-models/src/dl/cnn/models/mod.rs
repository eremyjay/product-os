//! CNN model architectures.
//!
//! Provides three convolutional neural network designs of increasing
//! complexity:
//!
//! - [`simple_cnn`] -- Basic CNN with configurable conv/pool/FC layers
//! - [`vgg`] -- VGG-style deep stacked 3×3 convolution blocks
//! - [`resnet`] -- ResNet-style with residual (skip) connections

pub mod resnet;
pub mod simple_cnn;
pub mod vgg;

pub use resnet::{ResNetStyleCnn, ResNetStyleConfig};
pub use simple_cnn::{SimpleCnn, SimpleCnnConfig};
pub use vgg::{VggStyleCnn, VggStyleConfig};

/// Activation function types shared across CNN models.
/// Re-uses the same activation set as the MLP module for consistency.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum ActivationType {
    /// Rectified Linear Unit: max(0, x)
    ReLU,
    /// Leaky ReLU with small negative slope
    LeakyReLU,
    /// Gaussian Error Linear Unit
    GELU,
    /// Sigmoid Linear Unit (Swish)
    SiLU,
}

impl Default for ActivationType {
    fn default() -> Self {
        Self::ReLU
    }
}

/// Apply the given activation function to a 4D tensor.
pub(crate) fn apply_activation_4d<B: burn::tensor::backend::Backend>(
    x: burn::tensor::Tensor<B, 4>,
    activation: ActivationType,
) -> burn::tensor::Tensor<B, 4> {
    use burn::tensor::activation as act;
    match activation {
        ActivationType::ReLU => act::relu(x),
        ActivationType::LeakyReLU => act::leaky_relu(x, 0.01),
        ActivationType::GELU => act::gelu(x),
        ActivationType::SiLU => {
            let sig = act::sigmoid(x.clone());
            x * sig
        }
    }
}

/// Apply the given activation function to a 2D tensor.
pub(crate) fn apply_activation_2d<B: burn::tensor::backend::Backend>(
    x: burn::tensor::Tensor<B, 2>,
    activation: ActivationType,
) -> burn::tensor::Tensor<B, 2> {
    use burn::tensor::activation as act;
    match activation {
        ActivationType::ReLU => act::relu(x),
        ActivationType::LeakyReLU => act::leaky_relu(x, 0.01),
        ActivationType::GELU => act::gelu(x),
        ActivationType::SiLU => {
            let sig = act::sigmoid(x.clone());
            x * sig
        }
    }
}
