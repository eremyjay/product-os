//! Sequence data handling and batching for RNN models.
//!
//! Converts variable-length sequence data into padded 3D Burn tensors
//! suitable for RNN consumption: `[batch_size, seq_len, feature_dim]`.
//!
//! # Variable-Length Sequences
//!
//! Real-world sequence data rarely has uniform length. This module handles:
//! - **Padding** shorter sequences with a configurable value (default 0.0)
//! - **Truncating** longer sequences with configurable strategy (left, right, center)
//! - **Tracking** actual lengths for optional masking during training

use burn::tensor::{backend::Backend, Tensor};

// ---------------------------------------------------------------------------
// Configuration
// ---------------------------------------------------------------------------

/// Configuration for sequence data processing.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct SequenceConfig {
    /// Maximum sequence length (pad/truncate to this).
    pub max_sequence_length: usize,
    /// Number of features per time step.
    pub feature_dim: usize,
    /// Value used for padding shorter sequences.
    pub padding_value: f32,
    /// Strategy for truncating sequences that exceed `max_sequence_length`.
    pub truncation: TruncationStrategy,
}

impl Default for SequenceConfig {
    fn default() -> Self {
        Self {
            max_sequence_length: 50,
            feature_dim: 1,
            padding_value: 0.0,
            truncation: TruncationStrategy::Right,
        }
    }
}

/// Strategy for truncating sequences longer than `max_sequence_length`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum TruncationStrategy {
    /// Keep the first `max_sequence_length` steps (truncate from end).
    Left,
    /// Keep the last `max_sequence_length` steps (truncate from start).
    Right,
    /// Keep the middle `max_sequence_length` steps.
    Center,
}

// ---------------------------------------------------------------------------
// Sequence batcher
// ---------------------------------------------------------------------------

/// Bridges variable-length sequence data to Burn 3D tensors.
///
/// Takes raw sequence data (each sequence is a `Vec<Vec<f32>>` where the outer
/// vec is time steps and inner vec is features) and produces padded tensors
/// of shape `[batch_size, max_seq_len, feature_dim]`.
pub struct SequenceBatcher {
    config: SequenceConfig,
}

/// A batched sequence dataset ready for RNN consumption.
pub struct SequenceBatch<B: Backend> {
    /// Padded input sequences: `[batch_size, seq_len, feature_dim]`.
    pub sequences: Tensor<B, 3>,
    /// Actual (pre-padding) length of each sequence.
    pub lengths: Vec<usize>,
    /// Target labels as one-hot encoded: `[batch_size, n_classes]`.
    pub targets_onehot: Tensor<B, 2>,
}

impl SequenceBatcher {
    /// Create a new sequence batcher with the given configuration.
    pub fn new(config: SequenceConfig) -> Self {
        Self { config }
    }

    /// Get a reference to the batcher's configuration.
    pub fn config(&self) -> &SequenceConfig {
        &self.config
    }

    /// Pad or truncate a single sequence to `max_sequence_length`.
    ///
    /// Returns `(padded_sequence, actual_length)`.
    pub fn pad_truncate(&self, sequence: &[Vec<f32>]) -> (Vec<Vec<f32>>, usize) {
        let max_len = self.config.max_sequence_length;
        let feat_dim = self.config.feature_dim;
        let actual_len = sequence.len().min(max_len);

        let truncated: Vec<Vec<f32>> = if sequence.len() <= max_len {
            // No truncation needed
            sequence.to_vec()
        } else {
            // Truncation required
            match self.config.truncation {
                TruncationStrategy::Left => sequence[..max_len].to_vec(),
                TruncationStrategy::Right => sequence[sequence.len() - max_len..].to_vec(),
                TruncationStrategy::Center => {
                    let start = (sequence.len() - max_len) / 2;
                    sequence[start..start + max_len].to_vec()
                }
            }
        };

        // Pad to max_len if needed
        let mut padded = truncated;
        while padded.len() < max_len {
            padded.push(vec![self.config.padding_value; feat_dim]);
        }

        // Ensure each step has the right feature dim
        for step in &mut padded {
            step.resize(feat_dim, self.config.padding_value);
        }

        (padded, actual_len)
    }

    /// Batch a collection of sequences and labels into a [`SequenceBatch`].
    ///
    /// # Arguments
    ///
    /// * `sequences` - Each element is `(sequence_data, label)` where
    ///   `sequence_data` is `Vec<Vec<f32>>` (time_steps x features).
    /// * `n_classes` - Number of output classes (for one-hot encoding).
    /// * `device` - The Burn device to create tensors on.
    pub fn batch<B: Backend>(
        &self,
        sequences: &[(Vec<Vec<f32>>, usize)],
        n_classes: usize,
        device: &B::Device,
    ) -> SequenceBatch<B> {
        let batch_size = sequences.len();
        let max_len = self.config.max_sequence_length;
        let feat_dim = self.config.feature_dim;

        let mut flat_data: Vec<f32> = Vec::with_capacity(batch_size * max_len * feat_dim);
        let mut lengths = Vec::with_capacity(batch_size);
        let mut target_data: Vec<f32> = Vec::with_capacity(batch_size * n_classes);

        for (seq, label) in sequences {
            let (padded, actual_len) = self.pad_truncate(seq);
            lengths.push(actual_len);

            for step in &padded {
                flat_data.extend_from_slice(step);
            }

            // One-hot encode the target
            let mut onehot = vec![0.0f32; n_classes];
            if *label < n_classes {
                onehot[*label] = 1.0;
            }
            target_data.extend_from_slice(&onehot);
        }

        let seq_tensor = Tensor::<B, 1>::from_floats(&flat_data[..], device)
            .reshape([batch_size, max_len, feat_dim]);

        let tgt_tensor =
            Tensor::<B, 1>::from_floats(&target_data[..], device).reshape([batch_size, n_classes]);

        SequenceBatch {
            sequences: seq_tensor,
            lengths,
            targets_onehot: tgt_tensor,
        }
    }

    /// Batch sequences with regression targets (single float per sequence).
    pub fn batch_regression<B: Backend>(
        &self,
        sequences: &[(Vec<Vec<f32>>, f32)],
        device: &B::Device,
    ) -> (Tensor<B, 3>, Vec<usize>, Tensor<B, 2>) {
        let batch_size = sequences.len();
        let max_len = self.config.max_sequence_length;
        let feat_dim = self.config.feature_dim;

        let mut flat_data: Vec<f32> = Vec::with_capacity(batch_size * max_len * feat_dim);
        let mut lengths = Vec::with_capacity(batch_size);
        let mut target_data: Vec<f32> = Vec::with_capacity(batch_size);

        for (seq, target) in sequences {
            let (padded, actual_len) = self.pad_truncate(seq);
            lengths.push(actual_len);
            for step in &padded {
                flat_data.extend_from_slice(step);
            }
            target_data.push(*target);
        }

        let seq_tensor = Tensor::<B, 1>::from_floats(&flat_data[..], device)
            .reshape([batch_size, max_len, feat_dim]);
        let tgt_tensor =
            Tensor::<B, 1>::from_floats(&target_data[..], device).reshape([batch_size, 1]);

        (seq_tensor, lengths, tgt_tensor)
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dl::core::backend::CpuBackend;
    use burn::tensor::backend::Backend;

    #[test]
    fn test_sequence_config_default() {
        let config = SequenceConfig::default();
        assert_eq!(config.max_sequence_length, 50);
        assert_eq!(config.feature_dim, 1);
        assert_eq!(config.padding_value, 0.0);
        assert_eq!(config.truncation, TruncationStrategy::Right);
    }

    #[test]
    fn test_sequence_config_serialization() {
        let config = SequenceConfig {
            max_sequence_length: 20,
            feature_dim: 4,
            padding_value: -1.0,
            truncation: TruncationStrategy::Center,
        };
        let json = serde_json::to_string(&config).unwrap();
        let de: SequenceConfig = serde_json::from_str(&json).unwrap();
        assert_eq!(de.max_sequence_length, 20);
        assert_eq!(de.feature_dim, 4);
    }

    #[test]
    fn test_pad_short_sequence() {
        let batcher = SequenceBatcher::new(SequenceConfig {
            max_sequence_length: 5,
            feature_dim: 2,
            padding_value: 0.0,
            truncation: TruncationStrategy::Left,
        });

        let seq = vec![vec![1.0, 2.0], vec![3.0, 4.0]]; // length 2
        let (padded, actual_len) = batcher.pad_truncate(&seq);
        assert_eq!(actual_len, 2);
        assert_eq!(padded.len(), 5);
        assert_eq!(padded[0], vec![1.0, 2.0]);
        assert_eq!(padded[1], vec![3.0, 4.0]);
        assert_eq!(padded[2], vec![0.0, 0.0]); // padding
        assert_eq!(padded[3], vec![0.0, 0.0]);
        assert_eq!(padded[4], vec![0.0, 0.0]);
    }

    #[test]
    fn test_truncate_left() {
        let batcher = SequenceBatcher::new(SequenceConfig {
            max_sequence_length: 3,
            feature_dim: 1,
            padding_value: 0.0,
            truncation: TruncationStrategy::Left,
        });

        let seq: Vec<Vec<f32>> = (0..5).map(|i| vec![i as f32]).collect();
        let (padded, actual_len) = batcher.pad_truncate(&seq);
        assert_eq!(actual_len, 3);
        assert_eq!(padded.len(), 3);
        assert_eq!(padded[0], vec![0.0]); // keeps first 3
        assert_eq!(padded[1], vec![1.0]);
        assert_eq!(padded[2], vec![2.0]);
    }

    #[test]
    fn test_truncate_right() {
        let batcher = SequenceBatcher::new(SequenceConfig {
            max_sequence_length: 3,
            feature_dim: 1,
            padding_value: 0.0,
            truncation: TruncationStrategy::Right,
        });

        let seq: Vec<Vec<f32>> = (0..5).map(|i| vec![i as f32]).collect();
        let (padded, actual_len) = batcher.pad_truncate(&seq);
        assert_eq!(actual_len, 3);
        assert_eq!(padded.len(), 3);
        assert_eq!(padded[0], vec![2.0]); // keeps last 3
        assert_eq!(padded[1], vec![3.0]);
        assert_eq!(padded[2], vec![4.0]);
    }

    #[test]
    fn test_truncate_center() {
        let batcher = SequenceBatcher::new(SequenceConfig {
            max_sequence_length: 3,
            feature_dim: 1,
            padding_value: 0.0,
            truncation: TruncationStrategy::Center,
        });

        let seq: Vec<Vec<f32>> = (0..5).map(|i| vec![i as f32]).collect();
        let (padded, actual_len) = batcher.pad_truncate(&seq);
        assert_eq!(actual_len, 3);
        assert_eq!(padded.len(), 3);
        assert_eq!(padded[0], vec![1.0]); // keeps center 3
        assert_eq!(padded[1], vec![2.0]);
        assert_eq!(padded[2], vec![3.0]);
    }

    #[test]
    fn test_batch_tensor_shapes() {
        type B = CpuBackend;
        let device = <<B as Backend>::Device>::default();

        let batcher = SequenceBatcher::new(SequenceConfig {
            max_sequence_length: 10,
            feature_dim: 4,
            padding_value: 0.0,
            truncation: TruncationStrategy::Left,
        });

        // 3 sequences of varying lengths
        let sequences: Vec<(Vec<Vec<f32>>, usize)> = vec![
            (vec![vec![1.0; 4]; 5], 0),  // length 5, class 0
            (vec![vec![2.0; 4]; 10], 1), // length 10, class 1
            (vec![vec![3.0; 4]; 3], 2),  // length 3, class 2
        ];

        let batch = batcher.batch::<B>(&sequences, 3, &device);

        assert_eq!(batch.sequences.dims(), [3, 10, 4]);
        assert_eq!(batch.lengths, vec![5, 10, 3]);
        assert_eq!(batch.targets_onehot.dims(), [3, 3]); // [batch_size, n_classes]
                                                         // Verify shapes
        let seq_dims = batch.sequences.dims();
        assert_eq!(seq_dims[0], 3); // batch_size
        assert_eq!(seq_dims[1], 10); // max_seq_len
        assert_eq!(seq_dims[2], 4); // feature_dim
    }

    #[test]
    fn test_batch_regression_shapes() {
        type B = CpuBackend;
        let device = <<B as Backend>::Device>::default();

        let batcher = SequenceBatcher::new(SequenceConfig {
            max_sequence_length: 8,
            feature_dim: 2,
            padding_value: 0.0,
            truncation: TruncationStrategy::Left,
        });

        let sequences: Vec<(Vec<Vec<f32>>, f32)> = vec![
            (vec![vec![1.0, 2.0]; 4], 0.5),
            (vec![vec![3.0, 4.0]; 6], 1.5),
        ];

        let (seq_tensor, lengths, tgt_tensor) = batcher.batch_regression::<B>(&sequences, &device);

        assert_eq!(seq_tensor.dims(), [2, 8, 2]);
        assert_eq!(lengths, vec![4, 6]);
        assert_eq!(tgt_tensor.dims(), [2, 1]);
    }

    #[test]
    fn test_exact_length_no_pad_no_truncate() {
        let batcher = SequenceBatcher::new(SequenceConfig {
            max_sequence_length: 4,
            feature_dim: 2,
            padding_value: 0.0,
            truncation: TruncationStrategy::Left,
        });

        let seq = vec![vec![1.0, 2.0]; 4]; // exact length
        let (padded, actual_len) = batcher.pad_truncate(&seq);
        assert_eq!(actual_len, 4);
        assert_eq!(padded.len(), 4);
        // No padding or truncation
        for step in &padded {
            assert_eq!(*step, vec![1.0, 2.0]);
        }
    }
}
