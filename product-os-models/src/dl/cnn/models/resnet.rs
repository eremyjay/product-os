//! ResNet-style CNN: residual blocks with skip connections.
//!
//! Architecture:
//! ```text
//! Initial Conv -> BN -> Activation ->
//! [ResBlock_1] × N1 ->
//! [ResBlock_2] × N2 (with downsampling) ->
//! [ResBlock_3] × N3 (with downsampling) ->
//! [ResBlock_4] × N4 (with downsampling) ->
//! Global Average Pool -> FC (output)
//! ```
//!
//! Each residual block implements: `y = F(x) + x` (or `y = F(x) + project(x)`
//! when the dimensions change). This skip connection design enables training
//! very deep networks by allowing gradients to flow directly through the
//! identity path.
//!
//! Inspired by He et al., "Deep Residual Learning for Image Recognition" (2015).

use burn::tensor::{backend::Backend, Tensor};
use burn_nn as nn;

use super::{apply_activation_4d, ActivationType};

/// Configuration for a ResNet-style CNN.
///
/// # Examples
///
/// ```rust
/// use product_os_models::dl::cnn::models::resnet::ResNetStyleConfig;
///
/// let config = ResNetStyleConfig::resnet18();
/// assert_eq!(config.n_classes, 10);
/// ```
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct ResNetStyleConfig {
    /// Number of input channels.
    pub input_channels: usize,
    /// Initial conv output channels.
    pub initial_channels: usize,
    /// Channel count per stage.
    pub stage_channels: Vec<usize>,
    /// Number of residual blocks per stage.
    pub blocks_per_stage: Vec<usize>,
    /// Number of output classes.
    pub n_classes: usize,
    /// Activation function.
    pub activation: ActivationType,
    /// Input image height.
    pub image_height: usize,
    /// Input image width.
    pub image_width: usize,
}

impl ResNetStyleConfig {
    /// ResNet-18 style (adapted for small images).
    pub fn resnet18() -> Self {
        Self {
            input_channels: 1,
            initial_channels: 64,
            stage_channels: vec![64, 128, 256, 512],
            blocks_per_stage: vec![2, 2, 2, 2],
            n_classes: 10,
            activation: ActivationType::ReLU,
            image_height: 28,
            image_width: 28,
        }
    }

    /// ResNet-34 style (adapted for small images).
    pub fn resnet34() -> Self {
        Self {
            blocks_per_stage: vec![3, 4, 6, 3],
            ..Self::resnet18()
        }
    }

    /// Small ResNet for MNIST (fewer channels, suitable for 28×28).
    pub fn mnist_small() -> Self {
        Self {
            input_channels: 1,
            initial_channels: 16,
            stage_channels: vec![16, 32],
            blocks_per_stage: vec![2, 2],
            n_classes: 10,
            activation: ActivationType::ReLU,
            image_height: 28,
            image_width: 28,
        }
    }
}

impl Default for ResNetStyleConfig {
    fn default() -> Self {
        Self::mnist_small()
    }
}

/// A basic residual block: two 3×3 convolutions with batch norm and a skip connection.
///
/// When in/out channel counts differ or stride > 1, a 1×1 projection conv
/// is used on the skip path.
pub(crate) struct ResidualBlock<B: Backend> {
    pub conv1: nn::conv::Conv2d<B>,
    pub bn1: nn::BatchNorm<B>,
    pub conv2: nn::conv::Conv2d<B>,
    pub bn2: nn::BatchNorm<B>,
    /// Optional 1×1 projection for dimension matching.
    pub projection: Option<(nn::conv::Conv2d<B>, nn::BatchNorm<B>)>,
    /// The stride used by this block's first convolution (1 = same size, 2 = downsample).
    pub stride: usize,
}

impl<B: Backend> ResidualBlock<B> {
    fn new(device: &B::Device, in_channels: usize, out_channels: usize, stride: usize) -> Self {
        let conv1 = nn::conv::Conv2dConfig::new([in_channels, out_channels], [3, 3])
            .with_stride([stride, stride])
            .with_padding(nn::PaddingConfig2d::Explicit(1, 1))
            .init(device);
        let bn1 = nn::BatchNormConfig::new(out_channels).init(device);

        let conv2 = nn::conv::Conv2dConfig::new([out_channels, out_channels], [3, 3])
            .with_padding(nn::PaddingConfig2d::Explicit(1, 1))
            .init(device);
        let bn2 = nn::BatchNormConfig::new(out_channels).init(device);

        let projection = if in_channels != out_channels || stride != 1 {
            let proj_conv = nn::conv::Conv2dConfig::new([in_channels, out_channels], [1, 1])
                .with_stride([stride, stride])
                .init(device);
            let proj_bn = nn::BatchNormConfig::new(out_channels).init(device);
            Some((proj_conv, proj_bn))
        } else {
            None
        };

        Self {
            conv1,
            bn1,
            conv2,
            bn2,
            projection,
            stride: stride,
        }
    }

    fn forward(&self, x: Tensor<B, 4>, activation: ActivationType) -> Tensor<B, 4> {
        // Main path
        let mut h = self.conv1.forward(x.clone());
        h = self.bn1.forward(h);
        h = apply_activation_4d(h, activation);

        h = self.conv2.forward(h);
        h = self.bn2.forward(h);

        // Skip connection (identity or projection)
        let skip = match &self.projection {
            Some((proj_conv, proj_bn)) => {
                let s = proj_conv.forward(x);
                proj_bn.forward(s)
            }
            None => x,
        };

        // Residual: y = F(x) + x
        let out = h + skip;
        apply_activation_4d(out, activation)
    }

    fn num_params(&self) -> usize {
        let mut total = 0;

        let w = self.conv1.weight.val().dims();
        total += w.iter().product::<usize>();
        if let Some(ref b) = self.conv1.bias {
            total += b.val().dims()[0];
        }
        total += self.bn1.gamma.val().dims()[0] * 2;

        let w = self.conv2.weight.val().dims();
        total += w.iter().product::<usize>();
        if let Some(ref b) = self.conv2.bias {
            total += b.val().dims()[0];
        }
        total += self.bn2.gamma.val().dims()[0] * 2;

        if let Some((ref conv, ref bn)) = self.projection {
            let w = conv.weight.val().dims();
            total += w.iter().product::<usize>();
            if let Some(ref b) = conv.bias {
                total += b.val().dims()[0];
            }
            total += bn.gamma.val().dims()[0] * 2;
        }

        total
    }
}

/// ResNet-style CNN with residual blocks and skip connections.
pub struct ResNetStyleCnn<B: Backend> {
    /// Initial convolution layer.
    pub initial_conv: nn::conv::Conv2d<B>,
    /// Initial batch norm.
    pub initial_bn: nn::BatchNorm<B>,
    /// Residual block stages.
    pub(crate) stages: Vec<Vec<ResidualBlock<B>>>,
    /// Final fully-connected output layer.
    pub output_layer: nn::Linear<B>,
    /// Activation function.
    pub activation: ActivationType,
    /// Last channel count (for global average pool -> FC).
    /// Use this to dynamically construct a new FC head for transfer learning.
    pub last_channels: usize,
}

impl<B: Backend> ResNetStyleCnn<B> {
    /// Create a new ResNet-style CNN on the given device.
    pub fn new(device: &B::Device, config: &ResNetStyleConfig) -> Self {
        // Initial conv: for small images, use 3×3 with stride 1
        let initial_conv =
            nn::conv::Conv2dConfig::new([config.input_channels, config.initial_channels], [3, 3])
                .with_padding(nn::PaddingConfig2d::Explicit(1, 1))
                .init(device);
        let initial_bn = nn::BatchNormConfig::new(config.initial_channels).init(device);

        let mut stages = Vec::new();
        let mut in_ch = config.initial_channels;

        for (stage_idx, (&out_ch, &n_blocks)) in config
            .stage_channels
            .iter()
            .zip(config.blocks_per_stage.iter())
            .enumerate()
        {
            let mut blocks = Vec::new();

            for block_idx in 0..n_blocks {
                // First block of stage 1+ uses stride 2 for downsampling
                let stride = if stage_idx > 0 && block_idx == 0 {
                    2
                } else {
                    1
                };
                blocks.push(ResidualBlock::new(device, in_ch, out_ch, stride));
                in_ch = out_ch;
            }

            stages.push(blocks);
        }

        let last_channels = in_ch;
        let output_layer = nn::LinearConfig::new(last_channels, config.n_classes).init(device);

        Self {
            initial_conv,
            initial_bn,
            stages,
            output_layer,
            activation: config.activation,
            last_channels,
        }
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
        // Initial conv + BN + activation
        let mut h = self.initial_conv.forward(x);
        h = self.initial_bn.forward(h);
        h = apply_activation_4d(h, self.activation);

        // Residual stages
        for stage in &self.stages {
            for block in stage {
                h = block.forward(h, self.activation);
            }
        }

        // Global average pooling: [B, C, H, W] -> [B, C]
        let dims = h.dims();
        let batch_size = dims[0];
        let channels = dims[1];
        let spatial = dims[2] * dims[3];

        // Reshape to [B, C, H*W] then mean over last dim
        let h_flat = h.reshape([batch_size, channels, spatial]);
        let h_mean = h_flat.mean_dim(2); // [B, C, 1]
        let h_squeezed = h_mean.reshape([batch_size, channels]); // [B, C]

        // Output layer
        self.output_layer.forward(h_squeezed)
    }

    /// Replace the output head for transfer learning to a new number of classes.
    ///
    /// Uses `last_channels` to construct a new linear layer mapping from the
    /// feature dimension after global average pooling to the new class count.
    pub fn replace_head(&mut self, device: &B::Device, new_n_classes: usize) {
        self.output_layer = nn::LinearConfig::new(self.last_channels, new_n_classes).init(device);
    }

    /// Count total trainable parameters.
    pub fn num_params(&self) -> usize {
        let mut total = 0;

        // Initial conv
        let w = self.initial_conv.weight.val().dims();
        total += w.iter().product::<usize>();
        if let Some(ref b) = self.initial_conv.bias {
            total += b.val().dims()[0];
        }
        total += self.initial_bn.gamma.val().dims()[0] * 2;

        // Residual blocks
        for stage in &self.stages {
            for block in stage {
                total += block.num_params();
            }
        }

        // Output FC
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
    fn test_resnet_config_resnet18() {
        let config = ResNetStyleConfig::resnet18();
        assert_eq!(config.stage_channels.len(), 4);
        assert_eq!(config.blocks_per_stage, vec![2, 2, 2, 2]);
        assert_eq!(config.n_classes, 10);
    }

    #[test]
    fn test_resnet_config_mnist_small() {
        let config = ResNetStyleConfig::mnist_small();
        assert_eq!(config.stage_channels, vec![16, 32]);
        assert_eq!(config.blocks_per_stage, vec![2, 2]);
    }

    #[test]
    fn test_resnet_forward_mnist_small() {
        type B = CpuBackend;
        let device = <<B as Backend>::Device>::default();

        let config = ResNetStyleConfig::mnist_small();
        let model = ResNetStyleCnn::<B>::new(&device, &config);

        // Batch of 2 MNIST images
        let input = Tensor::<B, 4>::zeros([2, 1, 28, 28], &device);
        let output = model.forward(input);

        assert_eq!(output.dims()[0], 2);
        assert_eq!(output.dims()[1], 10);
    }

    #[test]
    fn test_resnet_forward_single_sample() {
        type B = CpuBackend;
        let device = <<B as Backend>::Device>::default();

        let config = ResNetStyleConfig::mnist_small();
        let model = ResNetStyleCnn::<B>::new(&device, &config);

        let input = Tensor::<B, 4>::ones([1, 1, 28, 28], &device);
        let output = model.forward(input);

        assert_eq!(output.dims(), [1, 10]);
    }

    #[test]
    fn test_resnet_skip_connection() {
        type B = CpuBackend;
        let device = <<B as Backend>::Device>::default();

        // With skip connections, even a deep network should produce
        // non-zero output for non-zero input
        let config = ResNetStyleConfig::resnet18();
        let model = ResNetStyleCnn::<B>::new(&device, &config);

        let input = Tensor::<B, 4>::ones([1, 1, 28, 28], &device);
        let output = model.forward(input);

        let data = output.into_data().to_vec::<f32>().unwrap();
        let max_abs = data.iter().map(|x| x.abs()).fold(0.0f32, f32::max);
        assert!(
            max_abs > 0.0,
            "ResNet output should be non-zero for non-zero input"
        );
    }

    #[test]
    fn test_resnet_num_params() {
        type B = CpuBackend;
        let device = <<B as Backend>::Device>::default();

        let config = ResNetStyleConfig::mnist_small();
        let model = ResNetStyleCnn::<B>::new(&device, &config);
        let params = model.num_params();
        assert!(params > 0, "Model should have parameters");
    }

    #[test]
    fn test_resnet_config_serialization() {
        let config = ResNetStyleConfig::resnet18();
        let json = serde_json::to_string(&config).unwrap();
        let de: ResNetStyleConfig = serde_json::from_str(&json).unwrap();
        assert_eq!(de.stage_channels, config.stage_channels);
        assert_eq!(de.n_classes, 10);
    }
}
