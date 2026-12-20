//! Positional encoding for Transformer models.
//!
//! Transformers have no inherent notion of position within sequences, so
//! positional information must be injected explicitly. Two schemes are
//! provided:
//!
//! - **Sinusoidal**: fixed frequency-based encoding (Vaswani et al. 2017).
//!   Generalises to unseen sequence lengths.
//! - **Learnable**: trainable embedding table. More flexible but does not
//!   generalise beyond the maximum training length.

use burn::tensor::{backend::Backend, Tensor, TensorData};
use burn_nn as nn;

// ---------------------------------------------------------------------------
// Positional Encoding type enum
// ---------------------------------------------------------------------------

/// Which positional encoding scheme to use.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum PEType {
    /// Fixed sinusoidal encoding (Vaswani et al. 2017).
    Sinusoidal,
    /// Learnable embedding table.
    Learnable,
}

impl Default for PEType {
    fn default() -> Self {
        PEType::Sinusoidal
    }
}

// ---------------------------------------------------------------------------
// Sinusoidal Positional Encoding
// ---------------------------------------------------------------------------

/// Sinusoidal positional encoding (Vaswani et al. 2017).
///
/// ```text
/// PE(pos, 2i)   = sin(pos / 10000^(2i / d_model))
/// PE(pos, 2i+1) = cos(pos / 10000^(2i / d_model))
/// ```
///
/// The encoding matrix is pre-computed at construction time for a fixed
/// maximum sequence length and stored as a non-trainable tensor.
pub struct SinusoidalPE<B: Backend> {
    /// Pre-computed encodings: `[max_len, d_model]`.
    encodings: Tensor<B, 2>,
    /// Maximum sequence length.
    max_len: usize,
    /// Model dimension.
    d_model: usize,
}

impl<B: Backend> SinusoidalPE<B> {
    /// Create sinusoidal positional encodings.
    ///
    /// # Arguments
    ///
    /// * `device` - Compute device.
    /// * `max_len` - Maximum sequence length to pre-compute.
    /// * `d_model` - Model dimension (embedding size).
    pub fn new(device: &B::Device, max_len: usize, d_model: usize) -> Self {
        let mut pe_data = vec![0.0f32; max_len * d_model];

        for pos in 0..max_len {
            for i in 0..(d_model / 2) {
                let angle = (pos as f64) / (10000.0f64).powf(2.0 * i as f64 / d_model as f64);
                pe_data[pos * d_model + 2 * i] = angle.sin() as f32;
                pe_data[pos * d_model + 2 * i + 1] = angle.cos() as f32;
            }
            // Handle odd d_model: last element gets sin
            if d_model % 2 == 1 {
                let i = d_model / 2;
                let angle = (pos as f64) / (10000.0f64).powf(2.0 * i as f64 / d_model as f64);
                pe_data[pos * d_model + d_model - 1] = angle.sin() as f32;
            }
        }

        let encodings =
            Tensor::<B, 2>::from_data(TensorData::new(pe_data, [max_len, d_model]), device);

        Self {
            encodings,
            max_len,
            d_model,
        }
    }

    /// Add sinusoidal positional encoding to the input.
    ///
    /// # Arguments
    ///
    /// * `x` - Input tensor: `[batch, seq_len, d_model]`
    ///
    /// # Returns
    ///
    /// Tensor with positional encoding added: `[batch, seq_len, d_model]`
    pub fn forward(&self, x: Tensor<B, 3>) -> Tensor<B, 3> {
        let [_batch, seq_len, _dim] = x.dims();
        assert!(
            seq_len <= self.max_len,
            "Sequence length {} exceeds max_len {}",
            seq_len,
            self.max_len,
        );

        // Slice encodings to match seq_len: [seq_len, d_model]
        let pe = self.encodings.clone().slice([0..seq_len, 0..self.d_model]);
        // Broadcast add: [B, T, D] + [T, D] -> [B, T, D]
        let pe = pe.unsqueeze::<3>(); // [1, T, D]
        x + pe
    }

    /// Get the maximum sequence length.
    pub fn max_len(&self) -> usize {
        self.max_len
    }

    /// Get the model dimension.
    pub fn d_model(&self) -> usize {
        self.d_model
    }
}

// ---------------------------------------------------------------------------
// Learnable Positional Encoding
// ---------------------------------------------------------------------------

/// Learnable positional encoding.
///
/// Uses a trainable embedding table where each position has its own
/// learned vector. More flexible than sinusoidal but cannot generalise
/// to positions beyond `max_len`.
pub struct LearnablePE<B: Backend> {
    /// Positional embedding table.
    pub embedding: nn::Embedding<B>,
    /// Maximum sequence length.
    max_len: usize,
    /// Model dimension.
    d_model: usize,
}

impl<B: Backend> LearnablePE<B> {
    /// Create learnable positional encodings.
    ///
    /// # Arguments
    ///
    /// * `device` - Compute device.
    /// * `max_len` - Maximum number of positions.
    /// * `d_model` - Embedding dimension per position.
    pub fn new(device: &B::Device, max_len: usize, d_model: usize) -> Self {
        let embedding = nn::EmbeddingConfig::new(max_len, d_model).init(device);
        Self {
            embedding,
            max_len,
            d_model,
        }
    }

    /// Add learnable positional encoding to the input.
    ///
    /// # Arguments
    ///
    /// * `x` - Input tensor: `[batch, seq_len, d_model]`
    ///
    /// # Returns
    ///
    /// Tensor with positional encoding added: `[batch, seq_len, d_model]`
    pub fn forward(&self, x: Tensor<B, 3>) -> Tensor<B, 3> {
        let [_batch, seq_len, _dim] = x.dims();
        assert!(
            seq_len <= self.max_len,
            "Sequence length {} exceeds max_len {}",
            seq_len,
            self.max_len,
        );

        let device = x.device();

        // Position indices: [0, 1, ..., seq_len-1] as 2D tensor [1, seq_len]
        let positions_data: Vec<i32> = (0..seq_len as i32).collect();
        let positions = Tensor::<B, 2, burn::tensor::Int>::from_data(
            TensorData::new(positions_data, [1, seq_len]),
            &device,
        );
        // Embed: [1, seq_len] -> [1, seq_len, d_model]
        let pe = self.embedding.forward(positions);
        // Broadcast add: [B, T, D] + [1, T, D] -> [B, T, D]
        x + pe
    }

    /// Get the maximum sequence length.
    pub fn max_len(&self) -> usize {
        self.max_len
    }

    /// Get the model dimension.
    pub fn d_model(&self) -> usize {
        self.d_model
    }
}

// ---------------------------------------------------------------------------
// Unified Positional Encoding Enum
// ---------------------------------------------------------------------------

/// Positional encoding module that delegates to sinusoidal or learnable.
pub enum PositionalEncoding<B: Backend> {
    /// Fixed sinusoidal encoding.
    Sinusoidal(SinusoidalPE<B>),
    /// Learnable embedding-based encoding.
    Learnable(LearnablePE<B>),
}

impl<B: Backend> PositionalEncoding<B> {
    /// Create a positional encoding of the specified type.
    pub fn new(device: &B::Device, pe_type: PEType, max_len: usize, d_model: usize) -> Self {
        match pe_type {
            PEType::Sinusoidal => {
                PositionalEncoding::Sinusoidal(SinusoidalPE::new(device, max_len, d_model))
            }
            PEType::Learnable => {
                PositionalEncoding::Learnable(LearnablePE::new(device, max_len, d_model))
            }
        }
    }

    /// Add positional encoding to the input tensor.
    pub fn forward(&self, x: Tensor<B, 3>) -> Tensor<B, 3> {
        match self {
            PositionalEncoding::Sinusoidal(pe) => pe.forward(x),
            PositionalEncoding::Learnable(pe) => pe.forward(x),
        }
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
    fn test_sinusoidal_pe_shape() {
        let device = <<B as Backend>::Device>::default();
        let pe = SinusoidalPE::<B>::new(&device, 100, 64);
        let input = Tensor::<B, 3>::zeros([2, 20, 64], &device);
        let output = pe.forward(input);
        assert_eq!(output.dims(), [2, 20, 64]);
    }

    #[test]
    fn test_sinusoidal_pe_value_range() {
        let device = <<B as Backend>::Device>::default();
        let pe = SinusoidalPE::<B>::new(&device, 50, 32);
        // Encodings should be in [-1, 1]
        let data = pe.encodings.clone().into_data().to_vec::<f32>().unwrap();
        for &v in &data {
            assert!(
                v >= -1.0 - 1e-6 && v <= 1.0 + 1e-6,
                "PE value {} out of range",
                v,
            );
        }
    }

    #[test]
    fn test_sinusoidal_pe_different_positions() {
        let device = <<B as Backend>::Device>::default();
        let pe = SinusoidalPE::<B>::new(&device, 50, 32);
        let data = pe.encodings.clone().into_data().to_vec::<f32>().unwrap();
        // Position 0 and position 1 should be different
        let pos0 = &data[0..32];
        let pos1 = &data[32..64];
        let diff: f32 = pos0
            .iter()
            .zip(pos1.iter())
            .map(|(a, b)| (a - b).abs())
            .sum();
        assert!(
            diff > 0.01,
            "Different positions should have different encodings"
        );
    }

    #[test]
    fn test_learnable_pe_shape() {
        let device = <<B as Backend>::Device>::default();
        let pe = LearnablePE::<B>::new(&device, 100, 64);
        let input = Tensor::<B, 3>::zeros([2, 20, 64], &device);
        let output = pe.forward(input);
        assert_eq!(output.dims(), [2, 20, 64]);
    }

    #[test]
    fn test_positional_encoding_enum_sinusoidal() {
        let device = <<B as Backend>::Device>::default();
        let pe = PositionalEncoding::<B>::new(&device, PEType::Sinusoidal, 100, 64);
        let input = Tensor::<B, 3>::zeros([1, 10, 64], &device);
        let output = pe.forward(input);
        assert_eq!(output.dims(), [1, 10, 64]);
    }

    #[test]
    fn test_positional_encoding_enum_learnable() {
        let device = <<B as Backend>::Device>::default();
        let pe = PositionalEncoding::<B>::new(&device, PEType::Learnable, 100, 64);
        let input = Tensor::<B, 3>::zeros([1, 10, 64], &device);
        let output = pe.forward(input);
        assert_eq!(output.dims(), [1, 10, 64]);
    }

    #[test]
    fn test_pe_type_default() {
        assert_eq!(PEType::default(), PEType::Sinusoidal);
    }

    #[test]
    fn test_pe_type_serialization() {
        let types = vec![PEType::Sinusoidal, PEType::Learnable];
        for t in types {
            let json = serde_json::to_string(&t).unwrap();
            let de: PEType = serde_json::from_str(&json).unwrap();
            assert_eq!(t, de);
        }
    }

    #[test]
    #[should_panic(expected = "exceeds max_len")]
    fn test_sinusoidal_pe_exceeds_max_len() {
        let device = <<B as Backend>::Device>::default();
        let pe = SinusoidalPE::<B>::new(&device, 10, 32);
        let input = Tensor::<B, 3>::zeros([1, 20, 32], &device); // seq_len > max_len
        pe.forward(input);
    }
}
