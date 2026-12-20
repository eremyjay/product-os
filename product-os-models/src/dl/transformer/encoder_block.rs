//! Transformer encoder block.
//!
//! Implements a single Transformer encoder layer with pre-norm architecture:
//!
//! ```text
//! x = x + dropout(attention(layer_norm_1(x), mask))
//! x = x + dropout(feedforward(layer_norm_2(x)))
//! ```
//!
//! The pre-norm variant applies layer normalisation *before* the sub-layer
//! (attention or feedforward), which tends to train more stably than the
//! original post-norm variant.

use burn::module::Param;
use burn::tensor::activation as act;
use burn::tensor::{backend::Backend, Tensor};
use burn_nn as nn;

use super::attention::{MultiHeadAttention, MultiHeadAttentionConfig};

// ---------------------------------------------------------------------------
// Layer Norm (manual implementation for compatibility)
// ---------------------------------------------------------------------------

/// Simple layer normalisation: LN(x) = (x - μ) / (σ + ε) * γ + β
///
/// Normalises across the last dimension (features).
pub struct LayerNorm<B: Backend> {
    /// Scale parameter γ.
    pub gamma: Param<Tensor<B, 1>>,
    /// Shift parameter β.
    pub beta: Param<Tensor<B, 1>>,
    /// Small epsilon for numerical stability.
    eps: f32,
    /// Feature dimension.
    d_model: usize,
}

impl<B: Backend> LayerNorm<B> {
    /// Create a new LayerNorm module.
    pub fn new(device: &B::Device, d_model: usize) -> Self {
        let gamma = Param::from_tensor(Tensor::<B, 1>::ones([d_model], device));
        let beta = Param::from_tensor(Tensor::<B, 1>::zeros([d_model], device));
        Self {
            gamma,
            beta,
            eps: 1e-5,
            d_model,
        }
    }

    /// Apply layer normalisation to a 3D tensor.
    ///
    /// # Arguments
    ///
    /// * `x` - Input: `[batch, seq_len, d_model]`
    ///
    /// # Returns
    ///
    /// Normalised tensor: `[batch, seq_len, d_model]`
    pub fn forward(&self, x: Tensor<B, 3>) -> Tensor<B, 3> {
        let [_batch, _seq_len, _d] = x.dims();

        // Mean across last dimension
        let mean = x.clone().mean_dim(2); // [B, T, 1]
                                          // Variance across last dimension
        let diff = x.clone() - mean.clone();
        let var = (diff.clone() * diff.clone()).mean_dim(2); // [B, T, 1]

        // Normalise
        let normed = diff / (var + self.eps).sqrt();

        // Scale and shift: broadcast γ and β
        let gamma = self.gamma.val().clone().reshape([1, 1, self.d_model]);
        let beta = self.beta.val().clone().reshape([1, 1, self.d_model]);
        normed * gamma + beta
    }

    /// Number of parameters (2 * d_model for γ and β).
    pub fn num_params(&self) -> usize {
        2 * self.d_model
    }
}

// ---------------------------------------------------------------------------
// Feed-Forward Network
// ---------------------------------------------------------------------------

/// Position-wise feed-forward network.
///
/// ```text
/// FFN(x) = GELU(x W₁ + b₁) W₂ + b₂
/// ```
///
/// Typically `d_ff = 4 * d_model`.
pub struct FeedForward<B: Backend> {
    /// First linear layer: d_model -> d_ff.
    pub linear1: nn::Linear<B>,
    /// Second linear layer: d_ff -> d_model.
    pub linear2: nn::Linear<B>,
    /// Dropout.
    dropout: nn::Dropout,
}

/// Configuration for the feed-forward network.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct FeedForwardConfig {
    /// Model dimension.
    pub d_model: usize,
    /// Inner feed-forward dimension (typically 4 * d_model).
    pub d_ff: usize,
    /// Dropout probability.
    pub dropout: f64,
}

impl<B: Backend> FeedForward<B> {
    /// Create a new feed-forward network.
    pub fn new(device: &B::Device, config: &FeedForwardConfig) -> Self {
        let linear1 = nn::LinearConfig::new(config.d_model, config.d_ff).init(device);
        let linear2 = nn::LinearConfig::new(config.d_ff, config.d_model).init(device);
        let dropout = nn::DropoutConfig::new(config.dropout).init();

        Self {
            linear1,
            linear2,
            dropout,
        }
    }

    /// Forward pass: Linear -> GELU -> Dropout -> Linear.
    /// When `training` is false, dropout is skipped.
    pub fn forward(&self, x: Tensor<B, 3>, training: bool) -> Tensor<B, 3> {
        let x = self.linear1.forward(x);
        let x = act::gelu(x);
        let [b, s, f] = x.dims();
        let x = if training {
            self.dropout
                .forward(x.reshape([b * s, f]))
                .reshape([b, s, f])
        } else {
            x
        };
        self.linear2.forward(x)
    }

    /// Count parameters.
    pub fn num_params(&self, d_model: usize, d_ff: usize) -> usize {
        // linear1: d_model * d_ff + d_ff
        // linear2: d_ff * d_model + d_model
        (d_model + 1) * d_ff + (d_ff + 1) * d_model
    }
}

// ---------------------------------------------------------------------------
// Transformer Encoder Block
// ---------------------------------------------------------------------------

/// A single Transformer encoder block.
///
/// Uses pre-norm architecture:
/// ```text
/// x = x + dropout(attention(norm1(x), mask))
/// x = x + dropout(ffn(norm2(x)))
/// ```
pub struct TransformerEncoderBlock<B: Backend> {
    /// Multi-head self-attention.
    pub attention: MultiHeadAttention<B>,
    /// First layer normalisation (before attention).
    pub norm1: LayerNorm<B>,
    /// Feed-forward network.
    pub feedforward: FeedForward<B>,
    /// Second layer normalisation (before feed-forward).
    pub norm2: LayerNorm<B>,
    /// Residual dropout.
    dropout: nn::Dropout,
    /// Model dimension (for parameter counting).
    d_model: usize,
    /// Feed-forward dimension (for parameter counting).
    d_ff: usize,
}

/// Configuration for a Transformer encoder block.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct TransformerEncoderBlockConfig {
    /// Model dimension.
    pub d_model: usize,
    /// Number of attention heads.
    pub n_heads: usize,
    /// Feed-forward inner dimension.
    pub d_ff: usize,
    /// Dropout probability.
    pub dropout: f64,
}

impl Default for TransformerEncoderBlockConfig {
    fn default() -> Self {
        Self {
            d_model: 64,
            n_heads: 4,
            d_ff: 256,
            dropout: 0.1,
        }
    }
}

impl<B: Backend> TransformerEncoderBlock<B> {
    /// Create a new Transformer encoder block.
    pub fn new(device: &B::Device, config: &TransformerEncoderBlockConfig) -> Self {
        let attention = MultiHeadAttention::new(
            device,
            &MultiHeadAttentionConfig {
                d_model: config.d_model,
                n_heads: config.n_heads,
                dropout: config.dropout,
            },
        );
        let norm1 = LayerNorm::new(device, config.d_model);
        let feedforward = FeedForward::new(
            device,
            &FeedForwardConfig {
                d_model: config.d_model,
                d_ff: config.d_ff,
                dropout: config.dropout,
            },
        );
        let norm2 = LayerNorm::new(device, config.d_model);
        let dropout = nn::DropoutConfig::new(config.dropout).init();

        Self {
            attention,
            norm1,
            feedforward,
            norm2,
            dropout,
            d_model: config.d_model,
            d_ff: config.d_ff,
        }
    }

    /// Forward pass through the encoder block.
    ///
    /// # Arguments
    ///
    /// * `x` - Input tensor: `[batch, seq_len, d_model]`
    /// * `mask` - Optional attention mask: `[batch, seq_len]`
    /// * `training` - If false, dropout is skipped (for inference).
    ///
    /// # Returns
    ///
    /// Output tensor: `[batch, seq_len, d_model]`
    pub fn forward(
        &self,
        x: Tensor<B, 3>,
        mask: Option<Tensor<B, 2>>,
        training: bool,
    ) -> Tensor<B, 3> {
        let [b, s, f] = x.dims();

        // Pre-norm + self-attention + residual
        let normed = self.norm1.forward(x.clone());
        let attended =
            self.attention
                .forward(normed.clone(), normed.clone(), normed, mask, training);
        let attended_2d = attended.reshape([b * s, f]);
        let attended = if training {
            self.dropout.forward(attended_2d).reshape([b, s, f])
        } else {
            attended_2d.reshape([b, s, f])
        };
        let x = x + attended;

        // Pre-norm + feed-forward + residual
        let normed = self.norm2.forward(x.clone());
        let ff_out = self.feedforward.forward(normed, training);
        let ff_2d = ff_out.reshape([b * s, f]);
        let ff_out = if training {
            self.dropout.forward(ff_2d).reshape([b, s, f])
        } else {
            ff_2d.reshape([b, s, f])
        };
        x + ff_out
    }

    /// Count the total number of parameters.
    pub fn num_params(&self) -> usize {
        let attn_params = self.attention.num_params();
        let ff_params = self.feedforward.num_params(self.d_model, self.d_ff);
        let ln_params = self.norm1.num_params() + self.norm2.num_params();
        attn_params + ff_params + ln_params
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dl::core::backend::CpuBackend;

    type B = CpuBackend;

    #[test]
    fn test_layer_norm_shape() {
        let device = <<B as Backend>::Device>::default();
        let ln = LayerNorm::<B>::new(&device, 64);
        let input = Tensor::<B, 3>::zeros([2, 10, 64], &device);
        let output = ln.forward(input);
        assert_eq!(output.dims(), [2, 10, 64]);
    }

    #[test]
    fn test_layer_norm_normalises() {
        let device = <<B as Backend>::Device>::default();
        let ln = LayerNorm::<B>::new(&device, 4);
        // Input with known values
        let data = vec![1.0f32, 2.0, 3.0, 4.0];
        let input =
            Tensor::<B, 3>::from_data(burn::tensor::TensorData::new(data, [1, 1, 4]), &device);
        let output = ln.forward(input);
        let vals = output.into_data().to_vec::<f32>().unwrap();
        // After normalisation, mean should be ~0 and std ~1
        let mean: f32 = vals.iter().sum::<f32>() / 4.0;
        assert!(mean.abs() < 0.1, "Mean should be close to 0, got {}", mean);
    }

    #[test]
    fn test_feedforward_shape() {
        let device = <<B as Backend>::Device>::default();
        let config = FeedForwardConfig {
            d_model: 64,
            d_ff: 256,
            dropout: 0.0,
        };
        let ff = FeedForward::<B>::new(&device, &config);
        let input = Tensor::<B, 3>::zeros([2, 10, 64], &device);
        let output = ff.forward(input, true);
        assert_eq!(output.dims(), [2, 10, 64]);
    }

    #[test]
    fn test_encoder_block_output_shape() {
        let device = <<B as Backend>::Device>::default();
        let config = TransformerEncoderBlockConfig {
            d_model: 64,
            n_heads: 4,
            d_ff: 256,
            dropout: 0.0,
        };
        let block = TransformerEncoderBlock::<B>::new(&device, &config);
        let input = Tensor::<B, 3>::zeros([1, 10, 64], &device);
        let output = block.forward(input, None, true);
        assert_eq!(output.dims(), [1, 10, 64]);
    }

    #[test]
    fn test_encoder_block_with_mask() {
        let device = <<B as Backend>::Device>::default();
        let config = TransformerEncoderBlockConfig {
            d_model: 32,
            n_heads: 4,
            d_ff: 128,
            dropout: 0.0,
        };
        let block = TransformerEncoderBlock::<B>::new(&device, &config);

        let input = Tensor::<B, 3>::zeros([2, 8, 32], &device);
        let mask_data: Vec<f32> = (0..16).map(|i| if i % 8 < 5 { 1.0 } else { 0.0 }).collect();
        let mask =
            Tensor::<B, 2>::from_data(burn::tensor::TensorData::new(mask_data, [2, 8]), &device);

        let output = block.forward(input, Some(mask), true);
        assert_eq!(output.dims(), [2, 8, 32]);
    }

    #[test]
    fn test_encoder_block_residual_connection() {
        // The output should differ from the input (residual + sub-layer)
        let device = <<B as Backend>::Device>::default();
        let config = TransformerEncoderBlockConfig {
            d_model: 32,
            n_heads: 4,
            d_ff: 128,
            dropout: 0.0,
        };
        let block = TransformerEncoderBlock::<B>::new(&device, &config);

        let input = Tensor::<B, 3>::ones([1, 4, 32], &device);
        let output = block.forward(input.clone(), None, true);

        let in_data = input.into_data().to_vec::<f32>().unwrap();
        let out_data = output.into_data().to_vec::<f32>().unwrap();

        // Not all values should be the same (sub-layers modify the input)
        let diff: f32 = in_data
            .iter()
            .zip(out_data.iter())
            .map(|(a, b)| (a - b).abs())
            .sum();
        assert!(
            diff > 0.001,
            "Encoder block should modify input via sub-layers"
        );
    }

    #[test]
    fn test_encoder_block_num_params() {
        let device = <<B as Backend>::Device>::default();
        let config = TransformerEncoderBlockConfig {
            d_model: 64,
            n_heads: 4,
            d_ff: 256,
            dropout: 0.0,
        };
        let block = TransformerEncoderBlock::<B>::new(&device, &config);
        let params = block.num_params();
        // Attention: 4 * (65 * 64) = 16640
        // FF: 65 * 256 + 257 * 64 = 16640 + 16448 = 33088
        // LN: 2 * (2 * 64) = 256
        // Total: 16640 + 33088 + 256 = 49984
        assert!(params > 0);
        assert_eq!(params, 16640 + 33088 + 256);
    }

    #[test]
    fn test_encoder_block_config_default() {
        let config = TransformerEncoderBlockConfig::default();
        assert_eq!(config.d_model, 64);
        assert_eq!(config.n_heads, 4);
        assert_eq!(config.d_ff, 256);
    }
}
