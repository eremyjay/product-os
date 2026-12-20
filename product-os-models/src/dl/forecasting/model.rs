//! Temporal Fusion Transformer (TFT) Burn model definition.
//!
//! Defines [`TftModel`] for multi-horizon time-series forecasting.
//! Uses variable selection, encoder layers, and output projection.

use burn::tensor::activation as act;
use burn::tensor::backend::Backend;
use burn::tensor::Tensor;
use burn_nn as nn;

/// Temporal Fusion Transformer configuration.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct TftConfig {
    /// Input feature dimension per time step.
    pub input_dim: usize,
    /// Hidden dimension for encoder and attention.
    pub hidden_dim: usize,
    /// Number of forecast horizon steps.
    pub output_horizon: usize,
    /// Number of attention heads.
    pub num_heads: usize,
    /// Number of encoder layers.
    pub num_encoder_layers: usize,
    /// Dropout probability.
    pub dropout: f64,
    /// Dimension of known future covariates (0 if none).
    pub known_future_dim: usize,
}

impl Default for TftConfig {
    fn default() -> Self {
        Self {
            input_dim: 16,
            hidden_dim: 64,
            output_horizon: 12,
            num_heads: 4,
            num_encoder_layers: 2,
            dropout: 0.1,
            known_future_dim: 0,
        }
    }
}

/// Temporal Fusion Transformer model for time-series forecasting.
///
/// Simplified architecture: input projection → encoder layers (mean over time) → output projection.
///
/// Input shape: `[batch, seq_len, input_dim]`
/// Output shape: `[batch, output_horizon]`
pub struct TftModel<B: Backend> {
    /// Input projection.
    pub(crate) input_proj: nn::Linear<B>,
    /// Encoder layers.
    pub(crate) encoder_layers: Vec<nn::Linear<B>>,
    /// Output projection to forecast horizon.
    pub(crate) output_proj: nn::Linear<B>,
    /// Dropout.
    dropout: nn::Dropout,
    /// Config (retained for serialization/reload).
    pub(crate) config: TftConfig,
}

impl<B: Backend> TftModel<B> {
    /// Create a new TFT model.
    pub fn new(device: &B::Device, config: &TftConfig) -> Self {
        let input_proj = nn::LinearConfig::new(config.input_dim, config.hidden_dim).init(device);

        let mut encoder_layers = Vec::new();
        let n_layers = config.num_encoder_layers.max(1);
        for _ in 0..n_layers {
            encoder_layers
                .push(nn::LinearConfig::new(config.hidden_dim, config.hidden_dim).init(device));
        }

        let output_proj =
            nn::LinearConfig::new(config.hidden_dim, config.output_horizon).init(device);

        let dropout = nn::DropoutConfig::new(config.dropout).init();

        Self {
            input_proj,
            encoder_layers,
            output_proj,
            dropout,
            config: config.clone(),
        }
    }

    /// Return the configuration this model was built with.
    pub fn config(&self) -> &TftConfig {
        &self.config
    }

    /// Forward pass: input `[batch, seq_len, input_dim]` -> output `[batch, output_horizon]`.
    pub fn forward(&self, x: Tensor<B, 3>) -> Tensor<B, 2> {
        let [_batch, _seq_len, _] = x.dims();

        // Project input: [batch, seq_len, input_dim] -> [batch, seq_len, hidden_dim]
        let mut h = self.input_proj.forward(x);
        h = act::relu(h);

        // Mean pool over time: [batch, seq_len, hidden_dim] -> [batch, hidden_dim]
        let mut h = h.mean_dim(1).squeeze::<2>();

        for layer in &self.encoder_layers {
            h = act::relu(layer.forward(h));
        }

        let out = self.dropout.forward(h);
        self.output_proj.forward(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dl::core::backend::CpuBackend;
    use burn::tensor::backend::Backend;

    #[test]
    fn test_tft_config_default() {
        let config = TftConfig::default();
        assert_eq!(config.input_dim, 16);
        assert_eq!(config.hidden_dim, 64);
        assert_eq!(config.output_horizon, 12);
        assert_eq!(config.num_heads, 4);
    }

    #[test]
    fn test_tft_forward_shape() {
        type B = CpuBackend;
        let device = <<B as Backend>::Device>::default();

        let config = TftConfig {
            input_dim: 8,
            hidden_dim: 32,
            output_horizon: 6,
            num_heads: 2,
            num_encoder_layers: 1,
            dropout: 0.1,
            known_future_dim: 0,
        };

        let model = TftModel::<B>::new(&device, &config);
        let input = Tensor::<B, 3>::zeros([4, 24, 8], &device);
        let output = model.forward(input);

        assert_eq!(output.dims()[0], 4);
        assert_eq!(output.dims()[1], 6);
    }
}
