//! Transformer architectures for text classification and vision tasks.
//!
//! Provides:
//! - [`attention`] -- Multi-head self-attention mechanism
//! - [`positional_encoding`] -- Sinusoidal and learnable positional encodings
//! - [`encoder_block`] -- Transformer encoder block (attention + FFN + LayerNorm)
//! - [`models`] -- Transformer architectures (TextClassifier, ViT)
//! - [`tokenizer`] -- Basic text tokenisation for custom text classifiers
//! - [`kind`] -- Unified trait implementation ([`TransformerKind`](kind::TransformerKind))
//! - [`education`] -- Educational content about attention and transformers

pub mod attention;
pub mod education;
pub mod encoder_block;
pub mod kind;
pub mod models;
pub mod positional_encoding;
pub mod tokenizer;
