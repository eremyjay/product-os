//! Vanilla (Elman) RNN model.
//!
//! Implements the basic recurrent neural network with the update rule:
//!
//! ```text
//! h_t = tanh(W_ih * x_t + W_hh * h_{t-1} + b)
//! ```
//!
//! Supports multi-layer stacking, bidirectional processing, and dropout
//! between layers.

use burn::tensor::activation as act;
use burn::tensor::{backend::Backend, Tensor};
use burn_nn as nn;

use super::SequenceTask;

// ---------------------------------------------------------------------------
// Configuration
// ---------------------------------------------------------------------------

/// Configuration for a Vanilla RNN model.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct VanillaRnnConfig {
    /// Number of input features per time step.
    pub input_dim: usize,
    /// Hidden state dimension.
    pub hidden_dim: usize,
    /// Number of stacked RNN layers.
    pub n_layers: usize,
    /// Whether to process the sequence in both directions.
    pub bidirectional: bool,
    /// Dropout probability between layers (0.0 = no dropout).
    pub dropout: f64,
    /// Number of output dimensions (set by task).
    pub output_dim: usize,
    /// Task type.
    pub task: SequenceTask,
}

impl Default for VanillaRnnConfig {
    fn default() -> Self {
        Self {
            input_dim: 4,
            hidden_dim: 32,
            n_layers: 1,
            bidirectional: false,
            dropout: 0.0,
            output_dim: 3,
            task: SequenceTask::Classification { n_classes: 3 },
        }
    }
}

// ---------------------------------------------------------------------------
// RNN Cell
// ---------------------------------------------------------------------------

/// A single RNN cell: h_t = tanh(W_ih * x_t + W_hh * h_{t-1} + b).
pub struct RnnCell<B: Backend> {
    /// Input-to-hidden weights.
    pub w_ih: nn::Linear<B>,
    /// Hidden-to-hidden weights.
    pub w_hh: nn::Linear<B>,
}

impl<B: Backend> RnnCell<B> {
    /// Create a new RNN cell.
    pub fn new(device: &B::Device, input_dim: usize, hidden_dim: usize) -> Self {
        // w_ih: [input_dim] -> [hidden_dim]
        let w_ih = nn::LinearConfig::new(input_dim, hidden_dim).init(device);
        // w_hh: [hidden_dim] -> [hidden_dim], no bias (bias is in w_ih)
        let w_hh = nn::LinearConfig::new(hidden_dim, hidden_dim)
            .with_bias(false)
            .init(device);
        Self { w_ih, w_hh }
    }

    /// Forward one time step.
    ///
    /// # Arguments
    /// * `x` - Input at time t: `[batch_size, input_dim]`
    /// * `h` - Hidden state from t-1: `[batch_size, hidden_dim]`
    ///
    /// # Returns
    /// New hidden state: `[batch_size, hidden_dim]`
    pub fn forward(&self, x: Tensor<B, 2>, h: Tensor<B, 2>) -> Tensor<B, 2> {
        let combined = self.w_ih.forward(x) + self.w_hh.forward(h);
        act::tanh(combined)
    }

    /// Count parameters in this cell.
    pub fn num_params(&self, input_dim: usize, hidden_dim: usize) -> usize {
        // w_ih: input_dim * hidden_dim + hidden_dim (bias)
        // w_hh: hidden_dim * hidden_dim (no bias)
        (input_dim + 1) * hidden_dim + hidden_dim * hidden_dim
    }
}

// ---------------------------------------------------------------------------
// Vanilla RNN Model
// ---------------------------------------------------------------------------

/// Vanilla RNN model with multi-layer support and optional bidirectional processing.
///
/// Architecture: `[RnnCell] x n_layers -> Linear(fc)`
pub struct VanillaRnnModel<B: Backend> {
    /// Forward RNN cells, one per layer.
    pub forward_cells: Vec<RnnCell<B>>,
    /// Backward RNN cells (only used if bidirectional).
    pub backward_cells: Vec<RnnCell<B>>,
    /// Output fully connected layer.
    pub fc: nn::Linear<B>,
    /// Dropout layer.
    pub dropout: Option<nn::Dropout>,
    /// Model configuration.
    pub config: VanillaRnnConfig,
    /// Whether the model is in training mode (dropout applied when true).
    pub training: bool,
}

impl<B: Backend> VanillaRnnModel<B> {
    /// Create a new Vanilla RNN model.
    pub fn new(device: &B::Device, config: &VanillaRnnConfig) -> Self {
        let mut forward_cells = Vec::with_capacity(config.n_layers);
        let mut backward_cells = Vec::new();

        for layer in 0..config.n_layers {
            let cell_input_dim = if layer == 0 {
                config.input_dim
            } else if config.bidirectional {
                config.hidden_dim * 2
            } else {
                config.hidden_dim
            };

            forward_cells.push(RnnCell::new(device, cell_input_dim, config.hidden_dim));

            if config.bidirectional {
                backward_cells.push(RnnCell::new(device, cell_input_dim, config.hidden_dim));
            }
        }

        let fc_input_dim = if config.bidirectional {
            config.hidden_dim * 2
        } else {
            config.hidden_dim
        };
        let fc = nn::LinearConfig::new(fc_input_dim, config.output_dim).init(device);

        let dropout = if config.dropout > 0.0 {
            Some(nn::DropoutConfig::new(config.dropout).init())
        } else {
            None
        };

        Self {
            forward_cells,
            backward_cells,
            fc,
            dropout,
            config: config.clone(),
            training: true,
        }
    }

    /// Set training mode. When `false`, dropout is skipped during forward.
    pub fn set_training(&mut self, mode: bool) {
        self.training = mode;
    }

    /// Forward pass through the RNN.
    ///
    /// # Arguments
    /// * `x` - Input tensor: `[batch_size, seq_len, input_dim]`
    ///
    /// # Returns
    /// Output tensor: `[batch_size, output_dim]` (uses last hidden state)
    pub fn forward(&self, x: Tensor<B, 3>) -> Tensor<B, 2> {
        let [batch_size, seq_len, _] = x.dims();
        let device = x.device();

        // Process through layers
        let mut layer_input = x;

        for layer_idx in 0..self.config.n_layers {
            // Forward direction
            let mut h_fwd = Tensor::<B, 2>::zeros([batch_size, self.config.hidden_dim], &device);
            let mut fwd_outputs = Vec::with_capacity(seq_len);

            for t in 0..seq_len {
                let x_t =
                    layer_input
                        .clone()
                        .slice([0..batch_size, t..t + 1, 0..layer_input.dims()[2]]);
                let x_t = x_t.reshape([batch_size, layer_input.dims()[2]]);
                h_fwd = self.forward_cells[layer_idx].forward(x_t, h_fwd);
                fwd_outputs.push(h_fwd.clone());
            }

            if self.config.bidirectional {
                // Backward direction
                let mut h_bwd =
                    Tensor::<B, 2>::zeros([batch_size, self.config.hidden_dim], &device);
                let mut bwd_outputs =
                    vec![
                        Tensor::<B, 2>::zeros([batch_size, self.config.hidden_dim], &device);
                        seq_len
                    ];

                for t in (0..seq_len).rev() {
                    let x_t = layer_input.clone().slice([
                        0..batch_size,
                        t..t + 1,
                        0..layer_input.dims()[2],
                    ]);
                    let x_t = x_t.reshape([batch_size, layer_input.dims()[2]]);
                    h_bwd = self.backward_cells[layer_idx].forward(x_t, h_bwd);
                    bwd_outputs[t] = h_bwd.clone();
                }

                // Concatenate forward and backward outputs: [batch, hidden*2]
                let mut combined = Vec::with_capacity(seq_len);
                for t in 0..seq_len {
                    let cat = Tensor::cat(vec![fwd_outputs[t].clone(), bwd_outputs[t].clone()], 1);
                    combined.push(cat.reshape([batch_size, 1, self.config.hidden_dim * 2]));
                }
                layer_input = Tensor::cat(combined, 1);
            } else {
                // Stack forward outputs: [batch, seq_len, hidden_dim]
                let stacked: Vec<Tensor<B, 3>> = fwd_outputs
                    .into_iter()
                    .map(|h| h.reshape([batch_size, 1, self.config.hidden_dim]))
                    .collect();
                layer_input = Tensor::cat(stacked, 1);
            }

            // Apply dropout between layers (not after last layer)
            if self.training && layer_idx < self.config.n_layers - 1 {
                if let Some(ref dropout) = self.dropout {
                    // Reshape to 2D for dropout, then back to 3D
                    let [b, s, f] = layer_input.dims();
                    layer_input = dropout
                        .forward(layer_input.reshape([b * s, f]))
                        .reshape([b, s, f]);
                }
            }
        }

        // Use last time step's hidden state for classification/regression
        let feat_dim = layer_input.dims()[2];
        let last_hidden = layer_input.slice([0..batch_size, seq_len - 1..seq_len, 0..feat_dim]);
        let last_hidden = last_hidden.reshape([batch_size, feat_dim]);

        self.fc.forward(last_hidden)
    }

    /// Count the total number of parameters.
    pub fn num_params(&self) -> usize {
        let mut total = 0;
        for layer_idx in 0..self.config.n_layers {
            let cell_input_dim = if layer_idx == 0 {
                self.config.input_dim
            } else if self.config.bidirectional {
                self.config.hidden_dim * 2
            } else {
                self.config.hidden_dim
            };
            total +=
                self.forward_cells[layer_idx].num_params(cell_input_dim, self.config.hidden_dim);
            if self.config.bidirectional {
                total += self.backward_cells[layer_idx]
                    .num_params(cell_input_dim, self.config.hidden_dim);
            }
        }
        // FC layer
        let fc_input = if self.config.bidirectional {
            self.config.hidden_dim * 2
        } else {
            self.config.hidden_dim
        };
        total += (fc_input + 1) * self.config.output_dim;
        total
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
    fn test_vanilla_rnn_config_default() {
        let config = VanillaRnnConfig::default();
        assert_eq!(config.input_dim, 4);
        assert_eq!(config.hidden_dim, 32);
        assert_eq!(config.n_layers, 1);
        assert!(!config.bidirectional);
    }

    #[test]
    fn test_vanilla_rnn_config_serialization() {
        let config = VanillaRnnConfig {
            input_dim: 8,
            hidden_dim: 64,
            n_layers: 2,
            bidirectional: true,
            dropout: 0.3,
            output_dim: 5,
            task: SequenceTask::Classification { n_classes: 5 },
        };
        let json = serde_json::to_string(&config).unwrap();
        let de: VanillaRnnConfig = serde_json::from_str(&json).unwrap();
        assert_eq!(de.hidden_dim, 64);
        assert!(de.bidirectional);
    }

    #[test]
    fn test_vanilla_rnn_forward_shape() {
        let device = <<B as Backend>::Device>::default();
        let config = VanillaRnnConfig {
            input_dim: 4,
            hidden_dim: 16,
            n_layers: 1,
            bidirectional: false,
            dropout: 0.0,
            output_dim: 3,
            task: SequenceTask::Classification { n_classes: 3 },
        };

        let model = VanillaRnnModel::<B>::new(&device, &config);
        let input = Tensor::<B, 3>::zeros([1, 10, 4], &device);
        let output = model.forward(input);

        assert_eq!(output.dims()[0], 1); // batch
        assert_eq!(output.dims()[1], 3); // output_dim
    }

    #[test]
    fn test_vanilla_rnn_multi_layer() {
        let device = <<B as Backend>::Device>::default();
        let config = VanillaRnnConfig {
            input_dim: 4,
            hidden_dim: 8,
            n_layers: 3,
            bidirectional: false,
            dropout: 0.0,
            output_dim: 2,
            task: SequenceTask::Classification { n_classes: 2 },
        };

        let model = VanillaRnnModel::<B>::new(&device, &config);
        let input = Tensor::<B, 3>::zeros([2, 5, 4], &device);
        let output = model.forward(input);

        assert_eq!(output.dims(), [2, 2]);
    }

    #[test]
    fn test_vanilla_rnn_bidirectional() {
        let device = <<B as Backend>::Device>::default();
        let config = VanillaRnnConfig {
            input_dim: 4,
            hidden_dim: 8,
            n_layers: 1,
            bidirectional: true,
            dropout: 0.0,
            output_dim: 3,
            task: SequenceTask::Classification { n_classes: 3 },
        };

        let model = VanillaRnnModel::<B>::new(&device, &config);
        let input = Tensor::<B, 3>::zeros([1, 10, 4], &device);
        let output = model.forward(input);

        assert_eq!(output.dims(), [1, 3]);
    }

    #[test]
    fn test_vanilla_rnn_num_params() {
        let device = <<B as Backend>::Device>::default();
        let config = VanillaRnnConfig {
            input_dim: 4,
            hidden_dim: 8,
            n_layers: 1,
            bidirectional: false,
            dropout: 0.0,
            output_dim: 3,
            task: SequenceTask::Classification { n_classes: 3 },
        };

        let model = VanillaRnnModel::<B>::new(&device, &config);
        let params = model.num_params();
        // w_ih: (4+1)*8 = 40, w_hh: 8*8 = 64, fc: (8+1)*3 = 27 => 131
        assert_eq!(params, 131);
    }

    #[test]
    fn test_vanilla_rnn_batch_processing() {
        let device = <<B as Backend>::Device>::default();
        let config = VanillaRnnConfig {
            input_dim: 4,
            hidden_dim: 16,
            n_layers: 1,
            bidirectional: false,
            dropout: 0.0,
            output_dim: 3,
            task: SequenceTask::Classification { n_classes: 3 },
        };

        let model = VanillaRnnModel::<B>::new(&device, &config);
        let input = Tensor::<B, 3>::zeros([8, 10, 4], &device); // batch of 8
        let output = model.forward(input);

        assert_eq!(output.dims(), [8, 3]);
    }
}
