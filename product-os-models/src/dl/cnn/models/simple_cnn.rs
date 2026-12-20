//! Simple CNN: configurable convolutional layers with pooling and FC head.
//!
//! Architecture:
//! ```text
//! [Conv2d -> BatchNorm -> Activation -> MaxPool2d] × N
//!     -> Flatten -> Linear -> Activation -> Dropout -> Linear (output)
//! ```
//!
//! Suitable for small-to-medium image classification tasks like MNIST, CIFAR-10.

use burn::tensor::{backend::Backend, Tensor};
use burn_nn as nn;

use super::{apply_activation_2d, apply_activation_4d, ActivationType};

/// Configuration for a Simple CNN model.
///
/// # Examples
///
/// ```rust
/// use product_os_models::dl::cnn::models::simple_cnn::SimpleCnnConfig;
///
/// let config = SimpleCnnConfig::mnist_default();
/// assert_eq!(config.input_channels, 1);
/// assert_eq!(config.n_classes, 10);
/// ```
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct SimpleCnnConfig {
    /// Number of input channels (1 for greyscale, 3 for RGB).
    pub input_channels: usize,
    /// Number of output channels for each convolutional layer.
    pub conv_channels: Vec<usize>,
    /// Kernel size for each convolutional layer.
    pub kernel_sizes: Vec<usize>,
    /// Max-pool kernel size (applied after each conv block).
    pub pool_size: usize,
    /// Number of hidden units in the FC layer.
    pub fc_hidden: usize,
    /// Number of output classes.
    pub n_classes: usize,
    /// Dropout probability for the FC layer.
    pub dropout: f64,
    /// Activation function.
    pub activation: ActivationType,
    /// Input image height.
    pub image_height: usize,
    /// Input image width.
    pub image_width: usize,
}

impl SimpleCnnConfig {
    /// Default configuration for MNIST (28×28 greyscale, 10 classes).
    pub fn mnist_default() -> Self {
        Self {
            input_channels: 1,
            conv_channels: vec![32, 64],
            kernel_sizes: vec![3, 3],
            pool_size: 2,
            fc_hidden: 128,
            n_classes: 10,
            dropout: 0.25,
            activation: ActivationType::ReLU,
            image_height: 28,
            image_width: 28,
        }
    }

    /// Default configuration for CIFAR-10 (32×32 RGB, 10 classes).
    pub fn cifar10_default() -> Self {
        Self {
            input_channels: 3,
            conv_channels: vec![32, 64, 128],
            kernel_sizes: vec![3, 3, 3],
            pool_size: 2,
            fc_hidden: 256,
            n_classes: 10,
            dropout: 0.25,
            activation: ActivationType::ReLU,
            image_height: 32,
            image_width: 32,
        }
    }

    /// Compute the flattened feature size after all conv + pool layers.
    ///
    /// After each conv (with `same` padding) + 2×2 max-pool, spatial dims halve.
    pub fn flat_features(&self) -> usize {
        let mut h = self.image_height;
        let mut w = self.image_width;

        for _ in &self.conv_channels {
            // Conv with padding=1 preserves spatial dims, then pool halves them
            h /= self.pool_size;
            w /= self.pool_size;
        }

        let last_channels = self
            .conv_channels
            .last()
            .copied()
            .unwrap_or(self.input_channels);
        last_channels * h * w
    }
}

impl Default for SimpleCnnConfig {
    fn default() -> Self {
        Self::mnist_default()
    }
}

/// Simple CNN model with configurable convolutional layers, pooling, and FC head.
pub struct SimpleCnn<B: Backend> {
    /// Convolutional layers.
    pub conv_layers: Vec<nn::conv::Conv2d<B>>,
    /// Batch normalization layers (one per conv).
    pub batch_norms: Vec<nn::BatchNorm<B>>,
    /// Max pooling layer.
    pub pool: nn::pool::MaxPool2d,
    /// First fully-connected layer.
    pub fc1: nn::Linear<B>,
    /// Output fully-connected layer.
    pub fc2: nn::Linear<B>,
    /// Dropout layer.
    pub dropout: nn::Dropout,
    /// Activation function type.
    pub activation: ActivationType,
    /// Whether the model is in training mode (dropout applied when true).
    pub training: bool,
}

impl<B: Backend> SimpleCnn<B> {
    /// Create a new Simple CNN model on the given device.
    pub fn new(device: &B::Device, config: &SimpleCnnConfig) -> Self {
        let mut conv_layers = Vec::new();
        let mut batch_norms = Vec::new();
        let mut in_ch = config.input_channels;

        for (i, &out_ch) in config.conv_channels.iter().enumerate() {
            let ks = config.kernel_sizes.get(i).copied().unwrap_or(3);
            let padding = ks / 2; // same-padding

            let conv = nn::conv::Conv2dConfig::new([in_ch, out_ch], [ks, ks])
                .with_padding(nn::PaddingConfig2d::Explicit(padding, padding))
                .init(device);
            conv_layers.push(conv);

            let bn = nn::BatchNormConfig::new(out_ch).init(device);
            batch_norms.push(bn);

            in_ch = out_ch;
        }

        let pool = nn::pool::MaxPool2dConfig::new([config.pool_size, config.pool_size])
            .with_strides([config.pool_size, config.pool_size])
            .init();

        let flat_features = config.flat_features();
        let fc1 = nn::LinearConfig::new(flat_features, config.fc_hidden).init(device);
        let fc2 = nn::LinearConfig::new(config.fc_hidden, config.n_classes).init(device);
        let dropout = nn::DropoutConfig::new(config.dropout).init();

        Self {
            conv_layers,
            batch_norms,
            pool,
            fc1,
            fc2,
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

        // Conv blocks: Conv -> BN -> Activation -> MaxPool
        for (conv, bn) in self.conv_layers.iter().zip(self.batch_norms.iter()) {
            h = conv.forward(h);
            h = bn.forward(h);
            h = apply_activation_4d(h, self.activation);
            h = self.pool.forward(h);
        }

        // Flatten: [B, C, H, W] -> [B, C*H*W]
        let batch_size = h.dims()[0];
        let flat_size = h.dims()[1] * h.dims()[2] * h.dims()[3];
        let flat: Tensor<B, 2> = h.reshape([batch_size, flat_size]);

        // FC head
        let mut h2 = self.fc1.forward(flat);
        h2 = apply_activation_2d(h2, self.activation);
        if self.training {
            h2 = self.dropout.forward(h2);
        }
        self.fc2.forward(h2)
    }

    /// Count the total number of trainable parameters.
    pub fn num_params(&self) -> usize {
        let mut total = 0;

        for conv in &self.conv_layers {
            let w_dims = conv.weight.val().dims();
            total += w_dims.iter().product::<usize>();
            if let Some(ref b) = conv.bias {
                total += b.val().dims()[0];
            }
        }

        for bn in &self.batch_norms {
            total += bn.gamma.val().dims()[0]; // scale
            total += bn.beta.val().dims()[0]; // bias
        }

        let fc1_w = self.fc1.weight.val().dims();
        total += fc1_w[0] * fc1_w[1];
        if let Some(ref b) = self.fc1.bias {
            total += b.val().dims()[0];
        }

        let fc2_w = self.fc2.weight.val().dims();
        total += fc2_w[0] * fc2_w[1];
        if let Some(ref b) = self.fc2.bias {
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
    fn test_simple_cnn_config_default() {
        let config = SimpleCnnConfig::mnist_default();
        assert_eq!(config.input_channels, 1);
        assert_eq!(config.conv_channels, vec![32, 64]);
        assert_eq!(config.n_classes, 10);
    }

    #[test]
    fn test_simple_cnn_config_flat_features() {
        let config = SimpleCnnConfig::mnist_default();
        // After 2 conv+pool layers on 28x28: 28/2/2 = 7, so 64*7*7 = 3136
        assert_eq!(config.flat_features(), 64 * 7 * 7);
    }

    #[test]
    fn test_simple_cnn_config_cifar() {
        let config = SimpleCnnConfig::cifar10_default();
        // After 3 conv+pool layers on 32x32: 32/2/2/2 = 4, so 128*4*4 = 2048
        assert_eq!(config.flat_features(), 128 * 4 * 4);
    }

    #[test]
    fn test_simple_cnn_forward_mnist() {
        type B = CpuBackend;
        let device = <<B as Backend>::Device>::default();

        let config = SimpleCnnConfig::mnist_default();
        let model = SimpleCnn::<B>::new(&device, &config);

        // Batch of 4 MNIST images: [4, 1, 28, 28]
        let input = Tensor::<B, 4>::zeros([4, 1, 28, 28], &device);
        let output = model.forward(input);

        assert_eq!(output.dims()[0], 4); // batch size
        assert_eq!(output.dims()[1], 10); // n_classes
    }

    #[test]
    fn test_simple_cnn_forward_cifar() {
        type B = CpuBackend;
        let device = <<B as Backend>::Device>::default();

        let config = SimpleCnnConfig::cifar10_default();
        let model = SimpleCnn::<B>::new(&device, &config);

        // Batch of 2 CIFAR images: [2, 3, 32, 32]
        let input = Tensor::<B, 4>::zeros([2, 3, 32, 32], &device);
        let output = model.forward(input);

        assert_eq!(output.dims()[0], 2);
        assert_eq!(output.dims()[1], 10);
    }

    #[test]
    fn test_simple_cnn_num_params() {
        type B = CpuBackend;
        let device = <<B as Backend>::Device>::default();

        let config = SimpleCnnConfig::mnist_default();
        let model = SimpleCnn::<B>::new(&device, &config);
        assert!(model.num_params() > 0);
    }

    #[test]
    fn test_simple_cnn_config_serialization() {
        let config = SimpleCnnConfig::mnist_default();
        let json = serde_json::to_string(&config).unwrap();
        let de: SimpleCnnConfig = serde_json::from_str(&json).unwrap();
        assert_eq!(de.n_classes, 10);
        assert_eq!(de.conv_channels, vec![32, 64]);
    }

    #[test]
    fn test_simple_cnn_single_sample() {
        type B = CpuBackend;
        let device = <<B as Backend>::Device>::default();

        let config = SimpleCnnConfig::mnist_default();
        let model = SimpleCnn::<B>::new(&device, &config);

        // Single image: [1, 1, 28, 28]
        let input = Tensor::<B, 4>::ones([1, 1, 28, 28], &device);
        let output = model.forward(input);

        assert_eq!(output.dims(), [1, 10]);
    }
}
