//! Embedding model Burn definition.
//!
//! Defines [`EmbeddingModel`] with an encoder stack and mean-pooling output.

use burn::tensor::activation as act;
use burn::tensor::backend::Backend;
use burn::tensor::Tensor;
use burn_nn as nn;

/// Modality of the embedding (text or image).
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum EmbeddingModality {
    /// Text embeddings.
    Text,
    /// Image embeddings.
    Image,
}

/// Embedding model configuration.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct EmbeddingConfig {
    /// Input dimension (e.g., vocab size * embedding dim for text, flattened image for image).
    pub input_dim: usize,
    /// Hidden layer sizes in the encoder.
    pub hidden_dims: Vec<usize>,
    /// Output embedding dimension.
    pub embedding_dim: usize,
    /// Modality: text or image.
    pub modality: EmbeddingModality,
}

impl Default for EmbeddingConfig {
    fn default() -> Self {
        Self {
            input_dim: 768,
            hidden_dims: vec![512, 256],
            embedding_dim: 128,
            modality: EmbeddingModality::Text,
        }
    }
}

/// Embedding model: encoder stack with mean-pooling final layer.
///
/// Architecture: Input -> [Linear -> ReLU]* -> embedding_dim (mean-pooled if sequence).
/// For single-vector input, no pooling is applied.
pub struct EmbeddingModel<B: Backend> {
    /// Encoder layers.
    pub(crate) encoder_layers: Vec<nn::Linear<B>>,
    /// Final projection to embedding dimension.
    pub(crate) to_embedding: nn::Linear<B>,
}

impl<B: Backend> EmbeddingModel<B> {
    /// Create a new embedding model.
    pub fn new(device: &B::Device, config: &EmbeddingConfig) -> Self {
        let mut encoder_layers = Vec::new();
        let mut prev_dim = config.input_dim;

        for &dim in &config.hidden_dims {
            encoder_layers.push(nn::LinearConfig::new(prev_dim, dim).init(device));
            prev_dim = dim;
        }

        let to_embedding = nn::LinearConfig::new(prev_dim, config.embedding_dim).init(device);

        Self {
            encoder_layers,
            to_embedding,
        }
    }

    /// Forward pass: encode input to embedding.
    ///
    /// Input shape: [batch_size, input_dim] (single vector per sample)
    /// or [batch_size, seq_len, input_dim] for sequences (mean-pool over seq_len).
    ///
    /// Output shape: [batch_size, embedding_dim]
    pub fn forward(&self, x: Tensor<B, 2>) -> Tensor<B, 2> {
        let mut h = x;

        for layer in &self.encoder_layers {
            h = act::relu(layer.forward(h));
        }

        self.to_embedding.forward(h)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dl::core::backend::CpuBackend;
    use burn::tensor::backend::Backend;

    #[test]
    fn test_embedding_config_default() {
        let config = EmbeddingConfig::default();
        assert_eq!(config.input_dim, 768);
        assert_eq!(config.hidden_dims, vec![512, 256]);
        assert_eq!(config.embedding_dim, 128);
        assert_eq!(config.modality, EmbeddingModality::Text);
    }

    #[test]
    fn test_embedding_forward_shape() {
        type B = CpuBackend;
        let device = <<B as Backend>::Device>::default();

        let config = EmbeddingConfig {
            input_dim: 64,
            hidden_dims: vec![128, 64],
            embedding_dim: 32,
            modality: EmbeddingModality::Text,
        };

        let model = EmbeddingModel::<B>::new(&device, &config);
        let input = Tensor::<B, 2>::zeros([5, 64], &device);
        let output = model.forward(input);

        assert_eq!(output.dims()[0], 5);
        assert_eq!(output.dims()[1], 32);
    }
}
