//! Encoder-Decoder Transformer Burn model definition.
//!
//! Defines [`Seq2SeqModel`] for sequence-to-sequence tasks (translation,
//! summarization, etc.). Uses the encoder blocks and attention primitives
//! from the existing `transformer` module.

use burn::tensor::backend::Backend;
use burn::tensor::Tensor;
use burn_nn as nn;

use crate::dl::transformer::attention::{MultiHeadAttention, MultiHeadAttentionConfig};
use crate::dl::transformer::encoder_block::{
    FeedForward, FeedForwardConfig, LayerNorm, TransformerEncoderBlock,
    TransformerEncoderBlockConfig,
};
use crate::dl::transformer::positional_encoding::{PEType, PositionalEncoding};

/// Seq2Seq Transformer configuration.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct Seq2SeqConfig {
    /// Source vocabulary size.
    pub src_vocab_size: usize,
    /// Target vocabulary size.
    pub tgt_vocab_size: usize,
    /// Model dimension.
    pub d_model: usize,
    /// Number of attention heads.
    pub n_heads: usize,
    /// Number of encoder layers.
    pub n_encoder_layers: usize,
    /// Number of decoder layers.
    pub n_decoder_layers: usize,
    /// Feed-forward inner dimension.
    pub d_ff: usize,
    /// Maximum sequence length.
    pub max_seq_len: usize,
    /// Dropout probability.
    pub dropout: f64,
}

impl Default for Seq2SeqConfig {
    fn default() -> Self {
        Self {
            src_vocab_size: 1000,
            tgt_vocab_size: 1000,
            d_model: 64,
            n_heads: 4,
            n_encoder_layers: 2,
            n_decoder_layers: 2,
            d_ff: 256,
            max_seq_len: 128,
            dropout: 0.1,
        }
    }
}

/// A single Transformer decoder block.
///
/// Pre-norm architecture with:
/// 1. Masked self-attention on target sequence
/// 2. Cross-attention attending to encoder output
/// 3. Feed-forward network
pub struct TransformerDecoderBlock<B: Backend> {
    self_attn: MultiHeadAttention<B>,
    norm1: LayerNorm<B>,
    cross_attn: MultiHeadAttention<B>,
    norm2: LayerNorm<B>,
    feedforward: FeedForward<B>,
    norm3: LayerNorm<B>,
    dropout: nn::Dropout,
}

impl<B: Backend> TransformerDecoderBlock<B> {
    /// Create a new decoder block.
    pub fn new(device: &B::Device, config: &TransformerEncoderBlockConfig) -> Self {
        let attn_config = MultiHeadAttentionConfig {
            d_model: config.d_model,
            n_heads: config.n_heads,
            dropout: config.dropout,
        };
        let ff_config = FeedForwardConfig {
            d_model: config.d_model,
            d_ff: config.d_ff,
            dropout: config.dropout,
        };

        Self {
            self_attn: MultiHeadAttention::new(device, &attn_config),
            norm1: LayerNorm::new(device, config.d_model),
            cross_attn: MultiHeadAttention::new(device, &attn_config),
            norm2: LayerNorm::new(device, config.d_model),
            feedforward: FeedForward::new(device, &ff_config),
            norm3: LayerNorm::new(device, config.d_model),
            dropout: nn::DropoutConfig::new(config.dropout).init(),
        }
    }

    /// Forward pass.
    ///
    /// * `x` - Target sequence: `[batch, tgt_len, d_model]`
    /// * `encoder_output` - Encoder output: `[batch, src_len, d_model]`
    /// * `tgt_mask` - Optional target mask (for causal masking)
    /// * `src_mask` - Optional source mask (for padding)
    /// * `training` - Whether dropout is active
    pub fn forward(
        &self,
        x: Tensor<B, 3>,
        encoder_output: Tensor<B, 3>,
        tgt_mask: Option<Tensor<B, 2>>,
        src_mask: Option<Tensor<B, 2>>,
        training: bool,
    ) -> Tensor<B, 3> {
        let [b, s, f] = x.dims();

        // 1. Masked self-attention
        let normed = self.norm1.forward(x.clone());
        let self_attn_out =
            self.self_attn
                .forward(normed.clone(), normed.clone(), normed, tgt_mask, training);
        let self_attn_2d = self_attn_out.reshape([b * s, f]);
        let self_attn_out = if training {
            self.dropout.forward(self_attn_2d).reshape([b, s, f])
        } else {
            self_attn_2d.reshape([b, s, f])
        };
        let x = x + self_attn_out;

        // 2. Cross-attention to encoder output
        let normed = self.norm2.forward(x.clone());
        let cross_attn_out = self.cross_attn.forward(
            normed,
            encoder_output.clone(),
            encoder_output,
            src_mask,
            training,
        );
        let cross_attn_2d = cross_attn_out.reshape([b * s, f]);
        let cross_attn_out = if training {
            self.dropout.forward(cross_attn_2d).reshape([b, s, f])
        } else {
            cross_attn_2d.reshape([b, s, f])
        };
        let x = x + cross_attn_out;

        // 3. Feed-forward
        let normed = self.norm3.forward(x.clone());
        let ff_out = self.feedforward.forward(normed, training);
        let ff_2d = ff_out.reshape([b * s, f]);
        let ff_out = if training {
            self.dropout.forward(ff_2d).reshape([b, s, f])
        } else {
            ff_2d.reshape([b, s, f])
        };
        x + ff_out
    }
}

/// Encoder-Decoder Transformer for sequence-to-sequence tasks.
///
/// Architecture:
/// - Source tokens -> embedding + positional encoding -> N encoder blocks
/// - Target tokens -> embedding + positional encoding -> N decoder blocks (with cross-attn)
/// - Output head -> target vocabulary logits
pub struct Seq2SeqModel<B: Backend> {
    src_embedding: nn::Embedding<B>,
    tgt_embedding: nn::Embedding<B>,
    pos_encoding: PositionalEncoding<B>,
    encoder_blocks: Vec<TransformerEncoderBlock<B>>,
    decoder_blocks: Vec<TransformerDecoderBlock<B>>,
    pub(crate) output_head: nn::Linear<B>,
    d_model: usize,
}

impl<B: Backend> Seq2SeqModel<B> {
    /// Create a new Seq2Seq model.
    pub fn new(device: &B::Device, config: &Seq2SeqConfig) -> Self {
        let src_embedding =
            nn::EmbeddingConfig::new(config.src_vocab_size, config.d_model).init(device);
        let tgt_embedding =
            nn::EmbeddingConfig::new(config.tgt_vocab_size, config.d_model).init(device);

        let pos_encoding = PositionalEncoding::new(
            device,
            PEType::Sinusoidal,
            config.max_seq_len,
            config.d_model,
        );

        let block_config = TransformerEncoderBlockConfig {
            d_model: config.d_model,
            n_heads: config.n_heads,
            d_ff: config.d_ff,
            dropout: config.dropout,
        };

        let encoder_blocks: Vec<_> = (0..config.n_encoder_layers)
            .map(|_| TransformerEncoderBlock::new(device, &block_config))
            .collect();
        let decoder_blocks: Vec<_> = (0..config.n_decoder_layers)
            .map(|_| TransformerDecoderBlock::new(device, &block_config))
            .collect();

        let output_head = nn::LinearConfig::new(config.d_model, config.tgt_vocab_size).init(device);

        Self {
            src_embedding,
            tgt_embedding,
            pos_encoding,
            encoder_blocks,
            decoder_blocks,
            output_head,
            d_model: config.d_model,
        }
    }

    /// Encode source tokens.
    ///
    /// Input: `[batch, src_len]` (integer token IDs)
    /// Output: `[batch, src_len, d_model]`
    pub fn encode(&self, src: Tensor<B, 2>, src_mask: Option<Tensor<B, 2>>) -> Tensor<B, 3> {
        let scale = (self.d_model as f64).sqrt();
        let src_int: Tensor<B, 2, burn::prelude::Int> = src.int();
        let mut h = self.src_embedding.forward(src_int) * scale;
        h = self.pos_encoding.forward(h);

        for block in &self.encoder_blocks {
            h = block.forward(h, src_mask.clone(), false);
        }

        h
    }

    /// Decode target tokens given encoder output.
    ///
    /// * `tgt` - Target token IDs: `[batch, tgt_len]`
    /// * `encoder_output` - From `encode()`: `[batch, src_len, d_model]`
    ///
    /// Output: `[batch, tgt_len, tgt_vocab_size]` (logits)
    pub fn decode(
        &self,
        tgt: Tensor<B, 2>,
        encoder_output: Tensor<B, 3>,
        tgt_mask: Option<Tensor<B, 2>>,
        src_mask: Option<Tensor<B, 2>>,
    ) -> Tensor<B, 3> {
        let scale = (self.d_model as f64).sqrt();
        let tgt_int: Tensor<B, 2, burn::prelude::Int> = tgt.int();
        let mut h = self.tgt_embedding.forward(tgt_int) * scale;
        h = self.pos_encoding.forward(h);

        for block in &self.decoder_blocks {
            h = block.forward(
                h,
                encoder_output.clone(),
                tgt_mask.clone(),
                src_mask.clone(),
                false,
            );
        }

        self.output_head.forward(h)
    }

    /// Full forward pass for training: encode source, decode target, return logits.
    pub fn forward(
        &self,
        src: Tensor<B, 2>,
        tgt: Tensor<B, 2>,
        src_mask: Option<Tensor<B, 2>>,
        tgt_mask: Option<Tensor<B, 2>>,
    ) -> Tensor<B, 3> {
        let enc = self.encode(src, src_mask.clone());
        self.decode(tgt, enc, tgt_mask, src_mask)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dl::core::backend::CpuBackend;
    use burn::tensor::backend::Backend;

    #[test]
    fn test_seq2seq_config_default() {
        let config = Seq2SeqConfig::default();
        assert_eq!(config.d_model, 64);
        assert_eq!(config.n_encoder_layers, 2);
        assert_eq!(config.n_decoder_layers, 2);
    }

    #[test]
    fn test_seq2seq_forward_shape() {
        type B = CpuBackend;
        let device = <<B as Backend>::Device>::default();

        let config = Seq2SeqConfig {
            src_vocab_size: 100,
            tgt_vocab_size: 100,
            d_model: 32,
            n_heads: 4,
            n_encoder_layers: 1,
            n_decoder_layers: 1,
            d_ff: 64,
            max_seq_len: 16,
            dropout: 0.0,
        };

        let model = Seq2SeqModel::<B>::new(&device, &config);

        let src_data: Vec<i32> = vec![1, 2, 3, 4, 5, 0, 0, 0]; // batch=1, len=8
        let tgt_data: Vec<i32> = vec![1, 2, 3, 4, 0, 0]; // batch=1, len=6

        let src =
            Tensor::<B, 2>::from_data(burn::tensor::TensorData::new(src_data, [1, 8]), &device);
        let tgt =
            Tensor::<B, 2>::from_data(burn::tensor::TensorData::new(tgt_data, [1, 6]), &device);

        let logits = model.forward(src, tgt, None, None);

        assert_eq!(logits.dims()[0], 1); // batch
        assert_eq!(logits.dims()[1], 6); // tgt_len
        assert_eq!(logits.dims()[2], 100); // tgt_vocab_size
    }

    #[test]
    fn test_decoder_block_shape() {
        type B = CpuBackend;
        let device = <<B as Backend>::Device>::default();

        let config = TransformerEncoderBlockConfig {
            d_model: 32,
            n_heads: 4,
            d_ff: 64,
            dropout: 0.0,
        };

        let block = TransformerDecoderBlock::<B>::new(&device, &config);

        let x = Tensor::<B, 3>::zeros([2, 5, 32], &device);
        let enc = Tensor::<B, 3>::zeros([2, 8, 32], &device);

        let out = block.forward(x, enc, None, None, false);
        assert_eq!(out.dims(), [2, 5, 32]);
    }
}
