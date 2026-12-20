//! Encoder-only Transformer for text classification.
//!
//! Architecture:
//! ```text
//! token_ids -> embedding -> + positional_encoding -> [encoder_block] x N
//!          -> mean_pool -> linear -> class_logits
//! ```
//!
//! Supports variable-length input via an attention mask. Uses mean pooling
//! over non-masked positions (rather than a CLS token) for simplicity.

use burn::tensor::{backend::Backend, Tensor};
use burn_nn as nn;

use crate::dl::transformer::encoder_block::{
    TransformerEncoderBlock, TransformerEncoderBlockConfig,
};
use crate::dl::transformer::positional_encoding::{PEType, PositionalEncoding};

// ---------------------------------------------------------------------------
// Configuration
// ---------------------------------------------------------------------------

/// Configuration for the Transformer text classifier.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct TextClassifierConfig {
    /// Vocabulary size (number of unique tokens).
    pub vocab_size: usize,
    /// Model dimension (embedding size).
    pub d_model: usize,
    /// Number of attention heads.
    pub n_heads: usize,
    /// Number of encoder layers.
    pub n_layers: usize,
    /// Feed-forward inner dimension (typically 4 * d_model).
    pub d_ff: usize,
    /// Maximum sequence length.
    pub max_seq_len: usize,
    /// Number of output classes.
    pub n_classes: usize,
    /// Dropout probability.
    pub dropout: f64,
    /// Type of positional encoding.
    pub positional_encoding: PEType,
}

impl Default for TextClassifierConfig {
    fn default() -> Self {
        Self {
            vocab_size: 1000,
            d_model: 64,
            n_heads: 4,
            n_layers: 2,
            d_ff: 256,
            max_seq_len: 128,
            n_classes: 3,
            dropout: 0.1,
            positional_encoding: PEType::Sinusoidal,
        }
    }
}

// ---------------------------------------------------------------------------
// Model
// ---------------------------------------------------------------------------

/// Transformer-based text classifier (encoder-only).
///
/// Embeds token IDs, adds positional encoding, passes through N encoder
/// blocks, then mean-pools over the sequence and classifies via a linear
/// head.
pub struct TextClassifierModel<B: Backend> {
    /// Token embedding table.
    pub embedding: nn::Embedding<B>,
    /// Positional encoding.
    pos_encoding: PositionalEncoding<B>,
    /// Stack of Transformer encoder blocks.
    pub encoder_blocks: Vec<TransformerEncoderBlock<B>>,
    /// Classification head: d_model -> n_classes.
    pub classifier_head: nn::Linear<B>,
    /// Dropout for embeddings.
    dropout: nn::Dropout,
    /// Model configuration.
    pub config: TextClassifierConfig,
}

impl<B: Backend> TextClassifierModel<B> {
    /// Create a new text classifier model.
    pub fn new(device: &B::Device, config: &TextClassifierConfig) -> Self {
        let embedding = nn::EmbeddingConfig::new(config.vocab_size, config.d_model).init(device);

        let pos_encoding = PositionalEncoding::new(
            device,
            config.positional_encoding,
            config.max_seq_len,
            config.d_model,
        );

        let encoder_blocks: Vec<_> = (0..config.n_layers)
            .map(|_| {
                let block_config = TransformerEncoderBlockConfig {
                    d_model: config.d_model,
                    n_heads: config.n_heads,
                    d_ff: config.d_ff,
                    dropout: config.dropout,
                };
                TransformerEncoderBlock::new(device, &block_config)
            })
            .collect();

        let classifier_head = nn::LinearConfig::new(config.d_model, config.n_classes).init(device);

        let dropout = nn::DropoutConfig::new(config.dropout).init();

        Self {
            embedding,
            pos_encoding,
            encoder_blocks,
            classifier_head,
            dropout,
            config: config.clone(),
        }
    }

    /// Forward pass for text classification.
    ///
    /// # Arguments
    ///
    /// * `token_ids` - Integer token IDs: `[batch, seq_len]`
    /// * `mask` - Optional attention mask: `[batch, seq_len]` (1 = real token, 0 = padding)
    /// * `training` - If false, dropout is skipped (for inference).
    ///
    /// # Returns
    ///
    /// Class logits: `[batch, n_classes]`
    pub fn forward(
        &self,
        token_ids: Tensor<B, 2, burn::tensor::Int>,
        mask: Option<Tensor<B, 2>>,
        training: bool,
    ) -> Tensor<B, 2> {
        let [batch_size, seq_len] = token_ids.dims();

        // 1. Token embedding: [B, T] -> [B, T, D]
        let x = self.embedding.forward(token_ids);

        // Scale embeddings by sqrt(d_model) (standard practice)
        let scale = (self.config.d_model as f32).sqrt();
        let x = x * scale;

        // 2. Add positional encoding
        let x = self.pos_encoding.forward(x);

        // 3. Dropout on embeddings
        let [b, s, f] = x.dims();
        let x = if training {
            self.dropout
                .forward(x.reshape([b * s, f]))
                .reshape([b, s, f])
        } else {
            x
        };

        // 4. Pass through encoder blocks
        let mut x = x;
        for block in &self.encoder_blocks {
            x = block.forward(x, mask.clone(), training);
        }

        // 5. Mean pooling over sequence positions
        let pooled = if let Some(ref m) = mask {
            // Masked mean pooling: average over non-padding positions
            let m_expanded = m.clone().reshape([batch_size, seq_len, 1]); // [B, T, 1]
            let masked = x * m_expanded.clone();
            let summed = masked.sum_dim(1); // [B, 1, D]
            let count = m_expanded.sum_dim(1).clamp_min(1.0); // [B, 1, 1]
            let pooled = summed / count;
            pooled.reshape([batch_size, self.config.d_model])
        } else {
            // Simple mean over all positions
            x.mean_dim(1).reshape([batch_size, self.config.d_model])
        };

        // 6. Classification head
        self.classifier_head.forward(pooled)
    }

    /// Count the total number of parameters.
    pub fn num_params(&self) -> usize {
        let embed_params = self.config.vocab_size * self.config.d_model;
        let encoder_params: usize = self.encoder_blocks.iter().map(|b| b.num_params()).sum();
        let head_params = (self.config.d_model + 1) * self.config.n_classes;
        // Learnable PE adds max_seq_len * d_model params
        let pe_params = match self.config.positional_encoding {
            PEType::Learnable => self.config.max_seq_len * self.config.d_model,
            PEType::Sinusoidal => 0,
        };
        embed_params + pe_params + encoder_params + head_params
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dl::core::backend::CpuBackend;
    use burn::tensor::TensorData;

    type B = CpuBackend;

    #[test]
    fn test_text_classifier_config_default() {
        let config = TextClassifierConfig::default();
        assert_eq!(config.vocab_size, 1000);
        assert_eq!(config.d_model, 64);
        assert_eq!(config.n_classes, 3);
    }

    #[test]
    fn test_text_classifier_forward_shape() {
        let device = <<B as Backend>::Device>::default();
        let config = TextClassifierConfig {
            vocab_size: 100,
            d_model: 32,
            n_heads: 4,
            n_layers: 2,
            d_ff: 128,
            max_seq_len: 50,
            n_classes: 5,
            dropout: 0.0,
            positional_encoding: PEType::Sinusoidal,
        };

        let model = TextClassifierModel::<B>::new(&device, &config);

        // Token IDs: [1, 20] -> [1, 5] class logits
        let token_data: Vec<i32> = (0..20).collect();
        let token_ids = Tensor::<B, 2, burn::tensor::Int>::from_data(
            TensorData::new(token_data, [1, 20]),
            &device,
        );

        let output = model.forward(token_ids, None, true);
        assert_eq!(output.dims(), [1, 5]);
    }

    #[test]
    fn test_text_classifier_with_mask() {
        let device = <<B as Backend>::Device>::default();
        let config = TextClassifierConfig {
            vocab_size: 100,
            d_model: 32,
            n_heads: 4,
            n_layers: 1,
            d_ff: 128,
            max_seq_len: 50,
            n_classes: 3,
            dropout: 0.0,
            positional_encoding: PEType::Sinusoidal,
        };

        let model = TextClassifierModel::<B>::new(&device, &config);

        let token_data: Vec<i32> = vec![1, 2, 3, 0, 0, 4, 5, 6, 7, 0];
        let token_ids = Tensor::<B, 2, burn::tensor::Int>::from_data(
            TensorData::new(token_data, [2, 5]),
            &device,
        );

        // First sample has 3 real tokens, second has 4
        let mask_data: Vec<f32> = vec![1.0, 1.0, 1.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0, 0.0];
        let mask = Tensor::<B, 2>::from_data(TensorData::new(mask_data, [2, 5]), &device);

        let output = model.forward(token_ids, Some(mask), true);
        assert_eq!(output.dims(), [2, 3]);
    }

    #[test]
    fn test_text_classifier_batch() {
        let device = <<B as Backend>::Device>::default();
        let config = TextClassifierConfig {
            vocab_size: 50,
            d_model: 32,
            n_heads: 4,
            n_layers: 1,
            d_ff: 128,
            max_seq_len: 20,
            n_classes: 4,
            dropout: 0.0,
            positional_encoding: PEType::Sinusoidal,
        };

        let model = TextClassifierModel::<B>::new(&device, &config);

        let token_data: Vec<i32> = (0..32).map(|i| i % 50).collect();
        let token_ids = Tensor::<B, 2, burn::tensor::Int>::from_data(
            TensorData::new(token_data, [4, 8]),
            &device,
        );

        let output = model.forward(token_ids, None, true);
        assert_eq!(output.dims(), [4, 4]);
    }

    #[test]
    fn test_text_classifier_learnable_pe() {
        let device = <<B as Backend>::Device>::default();
        let config = TextClassifierConfig {
            vocab_size: 50,
            d_model: 32,
            n_heads: 4,
            n_layers: 1,
            d_ff: 128,
            max_seq_len: 20,
            n_classes: 3,
            dropout: 0.0,
            positional_encoding: PEType::Learnable,
        };

        let model = TextClassifierModel::<B>::new(&device, &config);

        let token_data: Vec<i32> = (0..10).collect();
        let token_ids = Tensor::<B, 2, burn::tensor::Int>::from_data(
            TensorData::new(token_data, [1, 10]),
            &device,
        );

        let output = model.forward(token_ids, None, true);
        assert_eq!(output.dims(), [1, 3]);
    }

    #[test]
    fn test_text_classifier_num_params() {
        let device = <<B as Backend>::Device>::default();
        let config = TextClassifierConfig {
            vocab_size: 100,
            d_model: 32,
            n_heads: 4,
            n_layers: 2,
            d_ff: 128,
            max_seq_len: 50,
            n_classes: 5,
            dropout: 0.0,
            positional_encoding: PEType::Sinusoidal,
        };

        let model = TextClassifierModel::<B>::new(&device, &config);
        let params = model.num_params();
        assert!(params > 0);
        // Embedding: 100 * 32 = 3200
        // 2 encoder blocks
        // Head: 33 * 5 = 165
        assert!(params > 3200 + 165);
    }

    #[test]
    fn test_text_classifier_config_serialization() {
        let config = TextClassifierConfig::default();
        let json = serde_json::to_string(&config).unwrap();
        let de: TextClassifierConfig = serde_json::from_str(&json).unwrap();
        assert_eq!(de.d_model, config.d_model);
        assert_eq!(de.n_classes, config.n_classes);
    }
}
