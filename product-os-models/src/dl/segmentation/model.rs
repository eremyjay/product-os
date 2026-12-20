//! U-Net Burn model definition.
//!
//! Defines [`UNetModel`] for semantic segmentation.
//! The encoder-decoder architecture uses skip connections that concatenate
//! encoder features with decoder features at each resolution level.

use burn::tensor::activation as act;
use burn::tensor::backend::Backend;
use burn::tensor::Tensor;
use burn_nn as nn;

/// U-Net configuration.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct UNetConfig {
    /// Number of input channels (e.g., 1 for greyscale, 3 for RGB).
    pub in_channels: usize,
    /// Number of output classes (per-pixel class count).
    pub n_classes: usize,
    /// Base number of features in the first encoder layer.
    pub base_features: usize,
    /// Number of encoder/decoder levels.
    pub depth: usize,
    /// Input image height.
    pub image_height: usize,
    /// Input image width.
    pub image_width: usize,
}

impl Default for UNetConfig {
    fn default() -> Self {
        Self {
            in_channels: 3,
            n_classes: 2,
            base_features: 64,
            depth: 4,
            image_height: 128,
            image_width: 128,
        }
    }
}

/// Simplified U-Net model using fully-connected layers.
///
/// This is a linear approximation of U-Net's encoder-decoder with skip
/// connections, suitable for the educational platform. Each "level"
/// projects to a smaller hidden dimension (encoder) then back up (decoder),
/// with skip connections that concatenate encoder and decoder activations.
///
/// Architecture:
/// - Encoder: Input -> [Linear -> ReLU]* (halving features per level)
/// - Bottleneck: smallest representation
/// - Decoder: [Concat(skip, h) -> Linear -> ReLU]* (doubling back up)
/// - Output: Linear -> n_classes per pixel
pub struct UNetModel<B: Backend> {
    /// Encoder layers: project from current dim to smaller dim.
    pub(crate) encoder_layers: Vec<nn::Linear<B>>,
    /// Bottleneck layer.
    pub(crate) bottleneck: nn::Linear<B>,
    /// Decoder layers: project from (skip + decoder) dim to larger dim.
    pub(crate) decoder_layers: Vec<nn::Linear<B>>,
    /// Final projection to n_classes.
    pub(crate) output_layer: nn::Linear<B>,
    /// Stored encoder output dims for skip connection sizing.
    encoder_dims: Vec<usize>,
    /// Number of output classes.
    n_classes: usize,
    /// Flattened spatial size.
    spatial_size: usize,
}

impl<B: Backend> UNetModel<B> {
    /// Create a new U-Net model.
    pub fn new(device: &B::Device, config: &UNetConfig) -> Self {
        let spatial_size = config.image_height * config.image_width;
        let flat_input = config.in_channels * spatial_size;

        let mut encoder_layers = Vec::new();
        let mut encoder_dims = Vec::new();
        let mut prev_dim = flat_input;

        for level in 0..config.depth {
            let out_dim = config.base_features * (1 << level);
            encoder_layers.push(nn::LinearConfig::new(prev_dim, out_dim).init(device));
            encoder_dims.push(out_dim);
            prev_dim = out_dim;
        }

        let bottleneck_dim = config.base_features * (1 << config.depth);
        let bottleneck = nn::LinearConfig::new(prev_dim, bottleneck_dim).init(device);
        prev_dim = bottleneck_dim;

        let mut decoder_layers = Vec::new();
        for level in (0..config.depth).rev() {
            let skip_dim = encoder_dims[level];
            let in_dim = prev_dim + skip_dim;
            let out_dim = skip_dim;
            decoder_layers.push(nn::LinearConfig::new(in_dim, out_dim).init(device));
            prev_dim = out_dim;
        }

        let output_layer =
            nn::LinearConfig::new(prev_dim, config.n_classes * spatial_size).init(device);

        Self {
            encoder_layers,
            bottleneck,
            decoder_layers,
            output_layer,
            encoder_dims,
            n_classes: config.n_classes,
            spatial_size,
        }
    }

    /// Forward pass: image -> per-pixel class logits.
    ///
    /// Input shape: [batch_size, in_channels * H * W] (flattened)
    /// Output shape: [batch_size, n_classes, H * W]
    pub fn forward(&self, x: Tensor<B, 2>) -> Tensor<B, 3> {
        let [batch, _] = x.dims();

        let mut skip_outputs: Vec<Tensor<B, 2>> = Vec::new();
        let mut h = x;

        for layer in &self.encoder_layers {
            h = act::relu(layer.forward(h.clone()));
            skip_outputs.push(h.clone());
        }

        h = act::relu(self.bottleneck.forward(h));

        for (i, layer) in self.decoder_layers.iter().enumerate() {
            let skip_idx = self.encoder_dims.len() - 1 - i;
            let skip = skip_outputs[skip_idx].clone();
            h = Tensor::cat(vec![h, skip], 1);
            h = act::relu(layer.forward(h));
        }

        let logits = self.output_layer.forward(h);
        logits.reshape([batch, self.n_classes, self.spatial_size])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dl::core::backend::CpuBackend;
    use burn::tensor::backend::Backend;

    #[test]
    fn test_unet_config_default() {
        let config = UNetConfig::default();
        assert_eq!(config.in_channels, 3);
        assert_eq!(config.n_classes, 2);
        assert_eq!(config.depth, 4);
    }

    #[test]
    fn test_unet_forward_shape() {
        type B = CpuBackend;
        let device = <<B as Backend>::Device>::default();

        let config = UNetConfig {
            in_channels: 1,
            n_classes: 3,
            base_features: 16,
            depth: 2,
            image_height: 8,
            image_width: 8,
        };

        let model = UNetModel::<B>::new(&device, &config);
        let flat_input = config.in_channels * config.image_height * config.image_width;
        let input = Tensor::<B, 2>::zeros([2, flat_input], &device);
        let output = model.forward(input);

        assert_eq!(output.dims()[0], 2);
        assert_eq!(output.dims()[1], 3); // n_classes
        assert_eq!(output.dims()[2], 64); // 8 * 8
    }
}
