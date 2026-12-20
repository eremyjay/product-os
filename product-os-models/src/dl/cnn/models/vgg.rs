//! VGG-style CNN: deep stacked 3×3 convolution blocks.
//!
//! Architecture:
//! ```text
//! [Block_1: Conv3×3 × K -> MaxPool] ->
//! [Block_2: Conv3×3 × K -> MaxPool] ->
//! ...
//! [Block_N: Conv3×3 × K -> MaxPool] ->
//! Flatten -> FC -> Activation -> Dropout -> FC -> Activation -> Dropout -> FC (output)
//! ```
//!
//! Inspired by Simonyan & Zisserman, "Very Deep Convolutional Networks for
//! Large-Scale Image Recognition" (VGGNet, 2014). The key insight is that
//! stacking multiple 3×3 convolutions achieves the same receptive field as
//! larger kernels while using fewer parameters and more non-linearities.

use burn::tensor::{backend::Backend, Tensor};
use burn_nn as nn;

use super::{apply_activation_2d, apply_activation_4d, ActivationType};

/// Configuration for a VGG-style CNN.
///
/// The `block_channels` field defines the channel count for each block.
/// Each block has `convs_per_block` convolutions followed by a max-pool.
///
/// # Examples
///
/// ```rust
/// use product_os_models::dl::cnn::models::vgg::VggStyleConfig;
///
/// let config = VggStyleConfig::vgg11();
/// assert_eq!(config.n_classes, 10);
/// ```
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct VggStyleConfig {
    /// Number of input channels.
    pub input_channels: usize,
    /// Output channels per block.
    pub block_channels: Vec<usize>,
    /// Number of convolutions per block.
    pub convs_per_block: Vec<usize>,
    /// Pool kernel size (typically 2).
    pub pool_size: usize,
    /// Hidden sizes for the FC classifier layers.
    pub fc_hidden: Vec<usize>,
    /// Number of output classes.
    pub n_classes: usize,
    /// Dropout probability.
    pub dropout: f64,
    /// Activation function.
    pub activation: ActivationType,
    /// Input image height.
    pub image_height: usize,
    /// Input image width.
    pub image_width: usize,
}

impl VggStyleConfig {
    /// VGG-11 style (8 conv + 3 FC) -- adapted for small images.
    pub fn vgg11() -> Self {
        Self {
            input_channels: 1,
            block_channels: vec![64, 128, 256, 512],
            convs_per_block: vec![1, 1, 2, 2],
            pool_size: 2,
            fc_hidden: vec![512, 256],
            n_classes: 10,
            dropout: 0.5,
            activation: ActivationType::ReLU,
            image_height: 28,
            image_width: 28,
        }
    }

    /// VGG-13 style (10 conv + 3 FC) -- adapted for small images.
    pub fn vgg13() -> Self {
        Self {
            convs_per_block: vec![2, 2, 2, 2],
            ..Self::vgg11()
        }
    }

    /// VGG-16 style (13 conv + 3 FC) -- adapted for small images.
    pub fn vgg16() -> Self {
        Self {
            block_channels: vec![64, 128, 256, 512, 512],
            convs_per_block: vec![2, 2, 3, 3, 3],
            ..Self::vgg11()
        }
    }

    /// Minimal VGG for MNIST (fewer channels, suitable for 28×28).
    pub fn mnist_small() -> Self {
        Self {
            input_channels: 1,
            block_channels: vec![32, 64],
            convs_per_block: vec![2, 2],
            pool_size: 2,
            fc_hidden: vec![256],
            n_classes: 10,
            dropout: 0.25,
            activation: ActivationType::ReLU,
            image_height: 28,
            image_width: 28,
        }
    }

    /// Compute the flattened feature size after all blocks.
    pub fn flat_features(&self) -> usize {
        let mut h = self.image_height;
        let mut w = self.image_width;

        for _ in &self.block_channels {
            h /= self.pool_size;
            w /= self.pool_size;
        }

        let last_ch = self
            .block_channels
            .last()
            .copied()
            .unwrap_or(self.input_channels);
        last_ch * h * w
    }
}

impl Default for VggStyleConfig {
    fn default() -> Self {
        Self::mnist_small()
    }
}

/// A single VGG block: `K` stacked 3×3 convolutions with batch norm and activation.
pub(crate) struct VggBlock<B: Backend> {
    pub convs: Vec<nn::conv::Conv2d<B>>,
    pub bns: Vec<nn::BatchNorm<B>>,
}

impl<B: Backend> VggBlock<B> {
    fn new(device: &B::Device, in_channels: usize, out_channels: usize, n_convs: usize) -> Self {
        let mut convs = Vec::new();
        let mut bns = Vec::new();
        let mut in_ch = in_channels;

        for _ in 0..n_convs {
            let conv = nn::conv::Conv2dConfig::new([in_ch, out_channels], [3, 3])
                .with_padding(nn::PaddingConfig2d::Explicit(1, 1))
                .init(device);
            convs.push(conv);
            bns.push(nn::BatchNormConfig::new(out_channels).init(device));
            in_ch = out_channels;
        }

        Self { convs, bns }
    }

    fn forward(&self, x: Tensor<B, 4>, activation: ActivationType) -> Tensor<B, 4> {
        let mut h = x;
        for (conv, bn) in self.convs.iter().zip(self.bns.iter()) {
            h = conv.forward(h);
            h = bn.forward(h);
            h = apply_activation_4d(h, activation);
        }
        h
    }
}

/// VGG-style CNN model.
pub struct VggStyleCnn<B: Backend> {
    /// VGG blocks (conv stacks).
    pub(crate) blocks: Vec<VggBlock<B>>,
    /// Max pool layer.
    pub pool: nn::pool::MaxPool2d,
    /// FC classifier layers.
    pub fc_layers: Vec<nn::Linear<B>>,
    /// Output layer.
    pub output_layer: nn::Linear<B>,
    /// Dropout.
    pub dropout: nn::Dropout,
    /// Activation type.
    pub activation: ActivationType,
    /// Whether the model is in training mode (dropout applied when true).
    pub training: bool,
}

impl<B: Backend> VggStyleCnn<B> {
    /// Create a new VGG-style CNN on the given device.
    pub fn new(device: &B::Device, config: &VggStyleConfig) -> Self {
        let mut blocks = Vec::new();
        let mut in_ch = config.input_channels;

        for (i, &out_ch) in config.block_channels.iter().enumerate() {
            let n_convs = config.convs_per_block.get(i).copied().unwrap_or(2);
            blocks.push(VggBlock::new(device, in_ch, out_ch, n_convs));
            in_ch = out_ch;
        }

        let pool = nn::pool::MaxPool2dConfig::new([config.pool_size, config.pool_size])
            .with_strides([config.pool_size, config.pool_size])
            .init();

        let flat = config.flat_features();
        let mut fc_layers = Vec::new();
        let mut prev_dim = flat;
        for &hidden in &config.fc_hidden {
            fc_layers.push(nn::LinearConfig::new(prev_dim, hidden).init(device));
            prev_dim = hidden;
        }

        let output_layer = nn::LinearConfig::new(prev_dim, config.n_classes).init(device);
        let dropout = nn::DropoutConfig::new(config.dropout).init();

        Self {
            blocks,
            pool,
            fc_layers,
            output_layer,
            dropout,
            activation: config.activation,
            training: true,
        }
    }

    /// Set training mode. When `false`, dropout is skipped during forward.
    pub fn set_training(&mut self, mode: bool) {
        self.training = mode;
    }

    /// Forward pass.
    ///
    /// # Arguments
    ///
    /// * `x` - Input tensor of shape `[batch_size, channels, height, width]`
    ///
    /// # Returns
    ///
    /// Logits tensor of shape `[batch_size, n_classes]`
    pub fn forward(&self, x: Tensor<B, 4>) -> Tensor<B, 2> {
        let mut h = x;

        // VGG blocks with pooling
        for block in &self.blocks {
            h = block.forward(h, self.activation);
            h = self.pool.forward(h);
        }

        // Flatten
        let batch_size = h.dims()[0];
        let flat_size = h.dims()[1] * h.dims()[2] * h.dims()[3];
        let flat: Tensor<B, 2> = h.reshape([batch_size, flat_size]);

        // FC classifier
        let mut h2 = flat;
        for fc in &self.fc_layers {
            h2 = fc.forward(h2);
            h2 = apply_activation_2d(h2, self.activation);
            if self.training {
                h2 = self.dropout.forward(h2);
            }
        }

        self.output_layer.forward(h2)
    }

    /// Count total trainable parameters.
    pub fn num_params(&self) -> usize {
        let mut total = 0;

        for block in &self.blocks {
            for conv in &block.convs {
                let w = conv.weight.val().dims();
                total += w.iter().product::<usize>();
                if let Some(ref b) = conv.bias {
                    total += b.val().dims()[0];
                }
            }
            for bn in &block.bns {
                total += bn.gamma.val().dims()[0];
                total += bn.beta.val().dims()[0];
            }
        }

        for fc in &self.fc_layers {
            let w = fc.weight.val().dims();
            total += w[0] * w[1];
            if let Some(ref b) = fc.bias {
                total += b.val().dims()[0];
            }
        }

        let w = self.output_layer.weight.val().dims();
        total += w[0] * w[1];
        if let Some(ref b) = self.output_layer.bias {
            total += b.val().dims()[0];
        }

        total
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dl::core::backend::CpuBackend;
    use burn::tensor::backend::Backend;

    #[test]
    fn test_vgg_config_vgg11() {
        let config = VggStyleConfig::vgg11();
        assert_eq!(config.block_channels.len(), 4);
        assert_eq!(config.convs_per_block, vec![1, 1, 2, 2]);
    }

    #[test]
    fn test_vgg_config_mnist_small() {
        let config = VggStyleConfig::mnist_small();
        assert_eq!(config.block_channels, vec![32, 64]);
        assert_eq!(config.convs_per_block, vec![2, 2]);
        // 28 / 2 / 2 = 7, flat = 64 * 7 * 7 = 3136
        assert_eq!(config.flat_features(), 64 * 7 * 7);
    }

    #[test]
    fn test_vgg_forward_mnist_small() {
        type B = CpuBackend;
        let device = <<B as Backend>::Device>::default();

        let config = VggStyleConfig::mnist_small();
        let model = VggStyleCnn::<B>::new(&device, &config);

        let input = Tensor::<B, 4>::zeros([2, 1, 28, 28], &device);
        let output = model.forward(input);

        assert_eq!(output.dims()[0], 2);
        assert_eq!(output.dims()[1], 10);
    }

    #[test]
    fn test_vgg_forward_single_sample() {
        type B = CpuBackend;
        let device = <<B as Backend>::Device>::default();

        let config = VggStyleConfig::mnist_small();
        let model = VggStyleCnn::<B>::new(&device, &config);

        let input = Tensor::<B, 4>::ones([1, 1, 28, 28], &device);
        let output = model.forward(input);

        assert_eq!(output.dims(), [1, 10]);
    }

    #[test]
    fn test_vgg_num_params() {
        type B = CpuBackend;
        let device = <<B as Backend>::Device>::default();

        let config = VggStyleConfig::mnist_small();
        let model = VggStyleCnn::<B>::new(&device, &config);
        let params = model.num_params();
        assert!(params > 0, "Model should have parameters");
    }

    #[test]
    fn test_vgg_config_serialization() {
        let config = VggStyleConfig::vgg11();
        let json = serde_json::to_string(&config).unwrap();
        let de: VggStyleConfig = serde_json::from_str(&json).unwrap();
        assert_eq!(de.block_channels, config.block_channels);
        assert_eq!(de.n_classes, 10);
    }
}
