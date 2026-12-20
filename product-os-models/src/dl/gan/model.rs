//! DCGAN Burn model definitions.
//!
//! Defines [`GeneratorModel`] and [`DiscriminatorModel`] for Deep Convolutional GANs.
//! Generator maps latent noise to images; Discriminator classifies real vs fake.

use burn::tensor::activation as act;
use burn::tensor::backend::Backend;
use burn::tensor::Tensor;
use burn_nn as nn;

/// DCGAN configuration.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct GanConfig {
    /// Latent vector dimension.
    pub latent_dim: usize,
    /// Number of image channels (e.g., 1 for greyscale, 3 for RGB).
    pub image_channels: usize,
    /// Image height and width (square images).
    pub image_size: usize,
    /// Base number of features in generator layers.
    pub generator_features: usize,
    /// Base number of features in discriminator layers.
    pub discriminator_features: usize,
}

impl Default for GanConfig {
    fn default() -> Self {
        Self {
            latent_dim: 100,
            image_channels: 3,
            image_size: 64,
            generator_features: 64,
            discriminator_features: 64,
        }
    }
}

/// Generator: maps latent noise to fake images.
///
/// Architecture: latent -> Linear -> ReLU -> Linear -> ... -> Tanh -> image.
/// Uses fully-connected layers for a simplified DCGAN (full conv version can extend this).
pub struct GeneratorModel<B: Backend> {
    /// Project latent to first hidden.
    pub(crate) latent_to_hidden: nn::Linear<B>,
    /// Hidden layers.
    pub(crate) hidden_layers: Vec<nn::Linear<B>>,
    /// Output projection to image.
    pub(crate) to_image: nn::Linear<B>,
    /// Flattened image size.
    image_size: usize,
    image_channels: usize,
}

impl<B: Backend> GeneratorModel<B> {
    /// Create a new generator model.
    pub fn new(device: &B::Device, config: &GanConfig) -> Self {
        let flat_size = config.image_channels * config.image_size * config.image_size;
        let hidden_dim = config.generator_features * 64;

        let latent_to_hidden = nn::LinearConfig::new(config.latent_dim, hidden_dim).init(device);

        let mut hidden_layers = Vec::new();
        hidden_layers.push(nn::LinearConfig::new(hidden_dim, hidden_dim / 2).init(device));
        hidden_layers.push(nn::LinearConfig::new(hidden_dim / 2, hidden_dim / 4).init(device));

        let to_image = nn::LinearConfig::new(hidden_dim / 4, flat_size).init(device);

        Self {
            latent_to_hidden,
            hidden_layers,
            to_image,
            image_size: config.image_size,
            image_channels: config.image_channels,
        }
    }

    /// Forward pass: latent noise -> generated image.
    ///
    /// Input: [batch_size, latent_dim]
    /// Output: [batch_size, channels, height, width]
    pub fn forward(&self, z: Tensor<B, 2>) -> Tensor<B, 4> {
        let mut h = act::relu(self.latent_to_hidden.forward(z));

        for layer in &self.hidden_layers {
            h = act::relu(layer.forward(h));
        }

        let flat = act::tanh(self.to_image.forward(h));
        let [batch, _] = flat.dims();
        flat.reshape([batch, self.image_channels, self.image_size, self.image_size])
    }
}

/// Discriminator: classifies real vs fake images.
///
/// Architecture: image -> flatten -> Linear -> LeakyReLU -> ... -> Linear -> sigmoid.
pub struct DiscriminatorModel<B: Backend> {
    /// Input to first hidden.
    pub(crate) to_hidden: nn::Linear<B>,
    /// Hidden layers.
    pub(crate) hidden_layers: Vec<nn::Linear<B>>,
    /// Output to scalar (real/fake probability).
    pub(crate) to_output: nn::Linear<B>,
}

impl<B: Backend> DiscriminatorModel<B> {
    /// Create a new discriminator model.
    pub fn new(device: &B::Device, config: &GanConfig) -> Self {
        let flat_size = config.image_channels * config.image_size * config.image_size;
        let hidden_dim = config.discriminator_features * 64;

        let to_hidden = nn::LinearConfig::new(flat_size, hidden_dim).init(device);

        let mut hidden_layers = Vec::new();
        hidden_layers.push(nn::LinearConfig::new(hidden_dim, hidden_dim / 2).init(device));
        hidden_layers.push(nn::LinearConfig::new(hidden_dim / 2, hidden_dim / 4).init(device));

        let to_output = nn::LinearConfig::new(hidden_dim / 4, 1).init(device);

        Self {
            to_hidden,
            hidden_layers,
            to_output,
        }
    }

    /// Forward pass: image -> real/fake probability.
    ///
    /// Input: [batch_size, channels, height, width]
    /// Output: [batch_size, 1]
    pub fn forward(&self, x: Tensor<B, 4>) -> Tensor<B, 2> {
        let [batch, c, h, w] = x.dims();
        let flat = x.reshape([batch, c * h * w]);

        let mut h = act::leaky_relu(self.to_hidden.forward(flat), 0.2);

        for layer in &self.hidden_layers {
            h = act::leaky_relu(layer.forward(h), 0.2);
        }

        act::sigmoid(self.to_output.forward(h))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dl::core::backend::CpuBackend;
    use burn::tensor::backend::Backend;

    #[test]
    fn test_gan_config_default() {
        let config = GanConfig::default();
        assert_eq!(config.latent_dim, 100);
        assert_eq!(config.image_channels, 3);
        assert_eq!(config.image_size, 64);
    }

    #[test]
    fn test_generator_forward_shape() {
        type B = CpuBackend;
        let device = <<B as Backend>::Device>::default();

        let config = GanConfig {
            latent_dim: 100,
            image_channels: 3,
            image_size: 32,
            generator_features: 64,
            discriminator_features: 64,
        };

        let model = GeneratorModel::<B>::new(&device, &config);
        let z = Tensor::<B, 2>::zeros([4, 100], &device);
        let out = model.forward(z);

        assert_eq!(out.dims()[0], 4);
        assert_eq!(out.dims()[1], 3);
        assert_eq!(out.dims()[2], 32);
        assert_eq!(out.dims()[3], 32);
    }

    #[test]
    fn test_discriminator_forward_shape() {
        type B = CpuBackend;
        let device = <<B as Backend>::Device>::default();

        let config = GanConfig {
            latent_dim: 100,
            image_channels: 3,
            image_size: 32,
            generator_features: 64,
            discriminator_features: 64,
        };

        let model = DiscriminatorModel::<B>::new(&device, &config);
        let x = Tensor::<B, 4>::zeros([4, 3, 32, 32], &device);
        let out = model.forward(x);

        assert_eq!(out.dims()[0], 4);
        assert_eq!(out.dims()[1], 1);
    }
}
