//! Autoencoder and VAE Burn model definitions.
//!
//! Defines [`AutoencoderModel`] with encoder/decoder stacks.
//! For VAE, the encoder outputs (mu, log_var) and uses the reparameterization trick.

use burn::tensor::activation as act;
use burn::tensor::backend::Backend;
use burn::tensor::Tensor;
use burn_nn as nn;

/// Autoencoder configuration.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct AutoencoderConfig {
    /// Input dimension.
    pub input_dim: usize,
    /// Hidden layer sizes in the encoder (e.g., `[128, 64]`).
    pub hidden_dims: Vec<usize>,
    /// Latent space dimension.
    pub latent_dim: usize,
    /// If true, use VAE (encoder outputs mu, log_var; reparameterization trick).
    pub is_variational: bool,
}

impl Default for AutoencoderConfig {
    fn default() -> Self {
        Self {
            input_dim: 64,
            hidden_dims: vec![128, 64],
            latent_dim: 16,
            is_variational: false,
        }
    }
}

/// Autoencoder model: encoder reduces to latent, decoder reconstructs.
///
/// Architecture:
/// - Encoder: Input -> [Linear -> ReLU]* -> latent_dim (or mu, log_var for VAE)
/// - Decoder: latent -> [Linear -> ReLU]* -> input_dim
pub struct AutoencoderModel<B: Backend> {
    /// Encoder layers (Linear + ReLU).
    pub(crate) encoder_layers: Vec<nn::Linear<B>>,
    /// Encoder output to latent (for AE) or to mu (for VAE).
    pub(crate) encoder_to_latent: nn::Linear<B>,
    /// For VAE: encoder output to log_var.
    pub(crate) encoder_to_log_var: Option<nn::Linear<B>>,
    /// Decoder layers.
    pub(crate) decoder_layers: Vec<nn::Linear<B>>,
    /// Decoder output to reconstruction.
    pub(crate) decoder_to_output: nn::Linear<B>,
    /// Whether this is a VAE (used by future reparameterization logic).
    pub(crate) is_variational: bool,
}

impl<B: Backend> AutoencoderModel<B> {
    /// Create a new autoencoder model.
    pub fn new(device: &B::Device, config: &AutoencoderConfig) -> Self {
        let mut encoder_layers = Vec::new();
        let mut prev_dim = config.input_dim;

        for &dim in &config.hidden_dims {
            encoder_layers.push(nn::LinearConfig::new(prev_dim, dim).init(device));
            prev_dim = dim;
        }

        let encoder_to_latent = nn::LinearConfig::new(prev_dim, config.latent_dim).init(device);

        let encoder_to_log_var = if config.is_variational {
            Some(nn::LinearConfig::new(prev_dim, config.latent_dim).init(device))
        } else {
            None
        };

        // Decoder: mirror of encoder
        let mut decoder_layers = Vec::new();
        let mut prev_dim = config.latent_dim;

        for &dim in config.hidden_dims.iter().rev() {
            decoder_layers.push(nn::LinearConfig::new(prev_dim, dim).init(device));
            prev_dim = dim;
        }

        let decoder_to_output = nn::LinearConfig::new(prev_dim, config.input_dim).init(device);

        Self {
            encoder_layers,
            encoder_to_latent,
            encoder_to_log_var,
            decoder_layers,
            decoder_to_output,
            is_variational: config.is_variational,
        }
    }

    /// Encode input to latent representation.
    ///
    /// For AE: returns latent directly.
    /// For VAE: returns (mu, log_var) - caller should sample via reparameterization.
    pub fn encode(&self, x: Tensor<B, 2>) -> AutoencoderLatent<B> {
        let mut h = x;

        for layer in &self.encoder_layers {
            h = act::relu(layer.forward(h));
        }

        let mu = self.encoder_to_latent.forward(h.clone());

        if self.is_variational {
            let log_var = self
                .encoder_to_log_var
                .as_ref()
                .expect("VAE requires encoder_to_log_var")
                .forward(h);
            AutoencoderLatent::Variational { mu, log_var }
        } else {
            AutoencoderLatent::Deterministic(mu)
        }
    }

    /// Decode latent to reconstruction.
    pub fn decode(&self, z: Tensor<B, 2>) -> Tensor<B, 2> {
        let mut h = z;

        for layer in &self.decoder_layers {
            h = act::relu(layer.forward(h));
        }

        self.decoder_to_output.forward(h)
    }

    /// Full forward pass: encode then decode.
    ///
    /// For VAE, samples z ~ N(mu, sigma^2) using reparameterization: z = mu + sigma * epsilon.
    pub fn forward(&self, x: Tensor<B, 2>) -> AutoencoderOutput<B> {
        let latent = self.encode(x.clone());

        let z = match &latent {
            AutoencoderLatent::Deterministic(z) => z.clone(),
            AutoencoderLatent::Variational { mu, log_var } => {
                reparameterize(mu.clone(), log_var.clone())
            }
        };

        let reconstruction = self.decode(z);

        let kl_loss = match &latent {
            AutoencoderLatent::Deterministic(_) => None,
            AutoencoderLatent::Variational { mu, log_var } => {
                Some(kl_divergence(mu.clone(), log_var.clone()))
            }
        };

        AutoencoderOutput {
            reconstruction,
            latent,
            kl_loss,
        }
    }
}

/// Latent representation from the encoder.
#[derive(Debug)]
pub enum AutoencoderLatent<B: Backend> {
    /// Deterministic latent (standard AE).
    Deterministic(Tensor<B, 2>),
    /// VAE: mean and log-variance of the posterior.
    Variational {
        /// Mean of the approximate posterior q(z|x).
        mu: Tensor<B, 2>,
        /// Log-variance of the approximate posterior q(z|x).
        log_var: Tensor<B, 2>,
    },
}

/// Output of the autoencoder forward pass.
#[derive(Debug)]
pub struct AutoencoderOutput<B: Backend> {
    /// Reconstructed input.
    pub reconstruction: Tensor<B, 2>,
    /// Latent representation.
    pub latent: AutoencoderLatent<B>,
    /// KL divergence term (VAE only).
    pub kl_loss: Option<Tensor<B, 1>>,
}

/// Reparameterization trick: z = mu + sigma * epsilon, epsilon ~ N(0,1).
fn reparameterize<B: Backend>(mu: Tensor<B, 2>, log_var: Tensor<B, 2>) -> Tensor<B, 2> {
    let device = mu.device();
    let shape = mu.shape();
    let eps = Tensor::<B, 2>::random(shape, burn::tensor::Distribution::Normal(0.0, 1.0), &device);
    let std = (log_var.exp() + 1e-8).sqrt();
    mu + std * eps
}

/// KL divergence for VAE: -0.5 * sum(1 + log(sigma^2) - mu^2 - sigma^2).
fn kl_divergence<B: Backend>(mu: Tensor<B, 2>, log_var: Tensor<B, 2>) -> Tensor<B, 1> {
    let kl: Tensor<B, 2> = -0.5 * (1.0 + log_var.clone() - mu.clone() * mu - log_var.exp());
    kl.sum().reshape([1])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dl::core::backend::CpuBackend;
    use burn::tensor::backend::Backend;

    #[test]
    fn test_autoencoder_config_default() {
        let config = AutoencoderConfig::default();
        assert_eq!(config.input_dim, 64);
        assert_eq!(config.hidden_dims, vec![128, 64]);
        assert_eq!(config.latent_dim, 16);
        assert!(!config.is_variational);
    }

    #[test]
    fn test_autoencoder_forward_shape() {
        type B = CpuBackend;
        let device = <<B as Backend>::Device>::default();

        let config = AutoencoderConfig {
            input_dim: 32,
            hidden_dims: vec![64, 32],
            latent_dim: 8,
            is_variational: false,
        };

        let model = AutoencoderModel::<B>::new(&device, &config);
        let input = Tensor::<B, 2>::zeros([5, 32], &device);
        let output = model.forward(input);

        assert_eq!(output.reconstruction.dims()[0], 5);
        assert_eq!(output.reconstruction.dims()[1], 32);
        assert!(output.kl_loss.is_none());
    }

    #[test]
    fn test_vae_forward_shape() {
        type B = CpuBackend;
        let device = <<B as Backend>::Device>::default();

        let config = AutoencoderConfig {
            input_dim: 32,
            hidden_dims: vec![64],
            latent_dim: 8,
            is_variational: true,
        };

        let model = AutoencoderModel::<B>::new(&device, &config);
        let input = Tensor::<B, 2>::zeros([3, 32], &device);
        let output = model.forward(input);

        assert_eq!(output.reconstruction.dims()[0], 3);
        assert_eq!(output.reconstruction.dims()[1], 32);
        assert!(output.kl_loss.is_some());
    }
}
