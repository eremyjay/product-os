//! Multi-head self-attention mechanism.
//!
//! Implements the scaled dot-product attention from
//! ["Attention Is All You Need"](https://arxiv.org/abs/1706.03762):
//!
//! ```text
//! Attention(Q, K, V) = softmax(QK^T / sqrt(d_k)) V
//! ```
//!
//! Multiple attention heads allow the model to jointly attend to
//! information from different representation subspaces at different
//! positions.

use burn::tensor::activation as act;
use burn::tensor::{backend::Backend, Tensor};
use burn_nn as nn;

// ---------------------------------------------------------------------------
// Multi-Head Attention
// ---------------------------------------------------------------------------

/// Multi-head self-attention module.
///
/// Projects input into query, key, and value representations across
/// multiple heads, computes scaled dot-product attention, and produces
/// a single output through a final linear projection.
pub struct MultiHeadAttention<B: Backend> {
    /// Number of attention heads.
    n_heads: usize,
    /// Model dimension (total).
    d_model: usize,
    /// Per-head key/query dimension (d_model / n_heads).
    d_k: usize,
    /// Query projection: \[d_model\] -> \[d_model\].
    pub w_q: nn::Linear<B>,
    /// Key projection: \[d_model\] -> \[d_model\].
    pub w_k: nn::Linear<B>,
    /// Value projection: \[d_model\] -> \[d_model\].
    pub w_v: nn::Linear<B>,
    /// Output projection: \[d_model\] -> \[d_model\].
    pub w_o: nn::Linear<B>,
    /// Dropout applied to attention weights.
    dropout: nn::Dropout,
}

/// Configuration for creating a [`MultiHeadAttention`] module.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct MultiHeadAttentionConfig {
    /// Total model dimension.
    pub d_model: usize,
    /// Number of attention heads (must evenly divide `d_model`).
    pub n_heads: usize,
    /// Dropout probability for attention weights.
    pub dropout: f64,
}

impl Default for MultiHeadAttentionConfig {
    fn default() -> Self {
        Self {
            d_model: 64,
            n_heads: 4,
            dropout: 0.0,
        }
    }
}

impl<B: Backend> MultiHeadAttention<B> {
    /// Create a new multi-head attention module.
    ///
    /// # Panics
    ///
    /// Panics if `d_model` is not divisible by `n_heads`.
    pub fn new(device: &B::Device, config: &MultiHeadAttentionConfig) -> Self {
        assert!(
            config.d_model % config.n_heads == 0,
            "d_model ({}) must be divisible by n_heads ({})",
            config.d_model,
            config.n_heads,
        );

        let d_k = config.d_model / config.n_heads;

        let w_q = nn::LinearConfig::new(config.d_model, config.d_model).init(device);
        let w_k = nn::LinearConfig::new(config.d_model, config.d_model).init(device);
        let w_v = nn::LinearConfig::new(config.d_model, config.d_model).init(device);
        let w_o = nn::LinearConfig::new(config.d_model, config.d_model).init(device);
        let dropout = nn::DropoutConfig::new(config.dropout).init();

        Self {
            n_heads: config.n_heads,
            d_model: config.d_model,
            d_k,
            w_q,
            w_k,
            w_v,
            w_o,
            dropout,
        }
    }

    /// Forward pass for multi-head attention.
    ///
    /// # Arguments
    ///
    /// * `query` - Query tensor: `[batch, seq_q, d_model]`
    /// * `key` - Key tensor: `[batch, seq_k, d_model]`
    /// * `value` - Value tensor: `[batch, seq_k, d_model]`
    /// * `mask` - Optional attention mask: `[batch, seq_k]` (1 = attend, 0 = mask)
    /// * `training` - If false, dropout is skipped (for inference).
    ///
    /// # Returns
    ///
    /// Output tensor: `[batch, seq_q, d_model]`
    pub fn forward(
        &self,
        query: Tensor<B, 3>,
        key: Tensor<B, 3>,
        value: Tensor<B, 3>,
        mask: Option<Tensor<B, 2>>,
        training: bool,
    ) -> Tensor<B, 3> {
        let [batch_size, seq_q, _] = query.dims();
        let [_, seq_k, _] = key.dims();

        // 1. Linear projections
        let q = self.w_q.forward(query); // [B, T_q, D]
        let k = self.w_k.forward(key); // [B, T_k, D]
        let v = self.w_v.forward(value); // [B, T_k, D]

        // 2. Split into heads: [B, T, D] -> [B, T, H, D/H] -> [B, H, T, D/H]
        let q = q
            .reshape([batch_size, seq_q, self.n_heads, self.d_k])
            .swap_dims(1, 2); // [B, H, T_q, d_k]
        let k = k
            .reshape([batch_size, seq_k, self.n_heads, self.d_k])
            .swap_dims(1, 2); // [B, H, T_k, d_k]
        let v = v
            .reshape([batch_size, seq_k, self.n_heads, self.d_k])
            .swap_dims(1, 2); // [B, H, T_k, d_k]

        // 3. Scaled dot-product attention
        // scores = Q @ K^T / sqrt(d_k)  =>  [B, H, T_q, T_k]
        let scale = (self.d_k as f32).sqrt();
        let scores = q.matmul(k.swap_dims(2, 3)) / scale;

        // Apply mask: set masked positions to large negative value
        let scores = if let Some(m) = mask {
            // m: [B, T_k] -> [B, 1, 1, T_k]
            let m = m.reshape([batch_size, 1, 1, seq_k]);
            // Where mask == 0, set score to -1e9
            let neg_inf = Tensor::<B, 4>::ones(scores.dims(), &scores.device()) * (-1e9f32);
            let ones = Tensor::<B, 4>::ones(scores.dims(), &scores.device());
            // mask > 0.5 means "attend": keep score; else use -1e9
            scores.clone() * m.clone() + neg_inf * (ones - m)
        } else {
            scores
        };

        let weights = act::softmax(scores, 3); // [B, H, T_q, T_k]
        let weights = if training {
            self.dropout.forward(weights)
        } else {
            weights
        };

        // context = weights @ V => [B, H, T_q, d_k]
        let context = weights.matmul(v);

        // 4. Concatenate heads: [B, H, T_q, d_k] -> [B, T_q, D]
        let context = context
            .swap_dims(1, 2) // [B, T_q, H, d_k]
            .reshape([batch_size, seq_q, self.d_model]);

        // 5. Output projection
        self.w_o.forward(context)
    }

    /// Count the total number of trainable parameters.
    pub fn num_params(&self) -> usize {
        // 4 linear layers: d_model * d_model + d_model (bias) each
        4 * ((self.d_model + 1) * self.d_model)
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
    fn test_mha_config_default() {
        let config = MultiHeadAttentionConfig::default();
        assert_eq!(config.d_model, 64);
        assert_eq!(config.n_heads, 4);
        assert!((config.dropout - 0.0).abs() < 1e-9);
    }

    #[test]
    fn test_mha_output_shape() {
        let device = <<B as Backend>::Device>::default();
        let config = MultiHeadAttentionConfig {
            d_model: 64,
            n_heads: 4,
            dropout: 0.0,
        };
        let mha = MultiHeadAttention::<B>::new(&device, &config);

        let input = Tensor::<B, 3>::zeros([1, 10, 64], &device);
        let output = mha.forward(input.clone(), input.clone(), input, None, true);

        assert_eq!(output.dims(), [1, 10, 64]);
    }

    #[test]
    fn test_mha_batch_processing() {
        let device = <<B as Backend>::Device>::default();
        let config = MultiHeadAttentionConfig {
            d_model: 32,
            n_heads: 4,
            dropout: 0.0,
        };
        let mha = MultiHeadAttention::<B>::new(&device, &config);

        let input = Tensor::<B, 3>::zeros([4, 8, 32], &device);
        let output = mha.forward(input.clone(), input.clone(), input, None, true);

        assert_eq!(output.dims(), [4, 8, 32]);
    }

    #[test]
    fn test_mha_with_mask() {
        let device = <<B as Backend>::Device>::default();
        let config = MultiHeadAttentionConfig {
            d_model: 64,
            n_heads: 4,
            dropout: 0.0,
        };
        let mha = MultiHeadAttention::<B>::new(&device, &config);

        let input = Tensor::<B, 3>::zeros([2, 10, 64], &device);
        // Mask: attend to first 5 positions only
        let mask_data: Vec<f32> = (0..20)
            .map(|i| if i % 10 < 5 { 1.0 } else { 0.0 })
            .collect();
        let mask =
            Tensor::<B, 2>::from_data(burn::tensor::TensorData::new(mask_data, [2, 10]), &device);

        let output = mha.forward(input.clone(), input.clone(), input, Some(mask), true);
        assert_eq!(output.dims(), [2, 10, 64]);
    }

    #[test]
    fn test_mha_num_params() {
        let device = <<B as Backend>::Device>::default();
        let config = MultiHeadAttentionConfig {
            d_model: 64,
            n_heads: 4,
            dropout: 0.0,
        };
        let mha = MultiHeadAttention::<B>::new(&device, &config);
        // 4 * (64*64 + 64) = 4 * 4160 = 16640
        assert_eq!(mha.num_params(), 4 * (64 * 64 + 64));
    }

    #[test]
    #[should_panic(expected = "d_model")]
    fn test_mha_invalid_config() {
        let device = <<B as Backend>::Device>::default();
        let config = MultiHeadAttentionConfig {
            d_model: 65, // not divisible by n_heads
            n_heads: 4,
            dropout: 0.0,
        };
        MultiHeadAttention::<B>::new(&device, &config);
    }

    #[test]
    fn test_mha_cross_attention_shape() {
        // Query and key/value can have different sequence lengths
        let device = <<B as Backend>::Device>::default();
        let config = MultiHeadAttentionConfig {
            d_model: 32,
            n_heads: 4,
            dropout: 0.0,
        };
        let mha = MultiHeadAttention::<B>::new(&device, &config);

        let query = Tensor::<B, 3>::zeros([2, 5, 32], &device);
        let key = Tensor::<B, 3>::zeros([2, 10, 32], &device);
        let value = Tensor::<B, 3>::zeros([2, 10, 32], &device);

        let output = mha.forward(query, key, value, None, true);
        assert_eq!(output.dims(), [2, 5, 32]);
    }
}
