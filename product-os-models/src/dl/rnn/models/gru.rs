//! Gated Recurrent Unit (GRU) model.
//!
//! Implements the GRU, a simplified gating mechanism compared to LSTM:
//!
//! ```text
//! z_t = σ(W_z · [h_{t-1}, x_t])       -- update gate
//! r_t = σ(W_r · [h_{t-1}, x_t])       -- reset gate
//! h̃_t = tanh(W · [r_t * h_{t-1}, x_t]) -- candidate hidden state
//! h_t = (1 - z_t) * h_{t-1} + z_t * h̃_t -- output hidden state
//! ```
//!
//! The GRU uses only 2 gates (vs LSTM's 3) and has no separate cell state,
//! making it computationally cheaper while maintaining comparable performance
//! on many tasks.

use burn::tensor::activation as act;
use burn::tensor::{backend::Backend, Tensor};
use burn_nn as nn;

use super::SequenceTask;

// ---------------------------------------------------------------------------
// Configuration
// ---------------------------------------------------------------------------

/// Configuration for a GRU model.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct GruConfig {
    /// Number of input features per time step.
    pub input_dim: usize,
    /// Hidden state dimension.
    pub hidden_dim: usize,
    /// Number of stacked GRU layers.
    pub n_layers: usize,
    /// Whether to process the sequence in both directions.
    pub bidirectional: bool,
    /// Dropout probability between layers.
    pub dropout: f64,
    /// Number of output dimensions.
    pub output_dim: usize,
    /// Task type.
    pub task: SequenceTask,
}

impl Default for GruConfig {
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
// GRU Cell
// ---------------------------------------------------------------------------

/// A single GRU cell implementing the update and reset gate mechanism.
///
/// Gates are computed efficiently with combined linear transforms.
pub struct GruCell<B: Backend> {
    /// Combined input-to-hidden for update and reset gates: \[input_dim\] -> \[2 * hidden_dim\]
    pub w_gates_ih: nn::Linear<B>,
    /// Combined hidden-to-hidden for update and reset gates: \[hidden_dim\] -> \[2 * hidden_dim\]
    pub w_gates_hh: nn::Linear<B>,
    /// Input-to-hidden for candidate: \[input_dim\] -> \[hidden_dim\]
    pub w_candidate_ih: nn::Linear<B>,
    /// Hidden-to-hidden for candidate: \[hidden_dim\] -> \[hidden_dim\]
    pub w_candidate_hh: nn::Linear<B>,
    /// Hidden dimension.
    hidden_dim: usize,
}

impl<B: Backend> GruCell<B> {
    /// Create a new GRU cell.
    pub fn new(device: &B::Device, input_dim: usize, hidden_dim: usize) -> Self {
        // Combined gates (update + reset): [input_dim] -> [2*hidden_dim]
        let w_gates_ih = nn::LinearConfig::new(input_dim, 2 * hidden_dim).init(device);
        let w_gates_hh = nn::LinearConfig::new(hidden_dim, 2 * hidden_dim)
            .with_bias(false)
            .init(device);

        // Candidate hidden state
        let w_candidate_ih = nn::LinearConfig::new(input_dim, hidden_dim).init(device);
        let w_candidate_hh = nn::LinearConfig::new(hidden_dim, hidden_dim)
            .with_bias(false)
            .init(device);

        Self {
            w_gates_ih,
            w_gates_hh,
            w_candidate_ih,
            w_candidate_hh,
            hidden_dim,
        }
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
        let batch_size = x.dims()[0];
        let hd = self.hidden_dim;

        // Compute update and reset gates
        let gates = self.w_gates_ih.forward(x.clone()) + self.w_gates_hh.forward(h.clone());
        let z_gate = act::sigmoid(gates.clone().slice([0..batch_size, 0..hd])); // update gate
        let r_gate = act::sigmoid(gates.slice([0..batch_size, hd..2 * hd])); // reset gate

        // Candidate hidden state: h̃_t = tanh(W · [r_t * h_{t-1}, x_t])
        let h_candidate = act::tanh(
            self.w_candidate_ih.forward(x) + self.w_candidate_hh.forward(r_gate * h.clone()),
        );

        // Output: h_t = (1 - z_t) * h_{t-1} + z_t * h̃_t
        let ones = Tensor::<B, 2>::ones([batch_size, hd], &z_gate.device());
        (ones - z_gate.clone()) * h + z_gate * h_candidate
    }

    /// Count parameters in this cell.
    pub fn num_params(&self, input_dim: usize, hidden_dim: usize) -> usize {
        // w_gates_ih: (input_dim + 1) * 2 * hidden_dim (with bias)
        // w_gates_hh: hidden_dim * 2 * hidden_dim (no bias)
        // w_candidate_ih: (input_dim + 1) * hidden_dim (with bias)
        // w_candidate_hh: hidden_dim * hidden_dim (no bias)
        (input_dim + 1) * 2 * hidden_dim
            + hidden_dim * 2 * hidden_dim
            + (input_dim + 1) * hidden_dim
            + hidden_dim * hidden_dim
    }
}

// ---------------------------------------------------------------------------
// GRU Model
// ---------------------------------------------------------------------------

/// GRU model with multi-layer support and optional bidirectional processing.
///
/// Architecture: `[GruCell] x n_layers -> Linear(fc)`
pub struct GruModel<B: Backend> {
    /// Forward GRU cells, one per layer.
    pub forward_cells: Vec<GruCell<B>>,
    /// Backward GRU cells (only used if bidirectional).
    pub backward_cells: Vec<GruCell<B>>,
    /// Output fully connected layer.
    pub fc: nn::Linear<B>,
    /// Dropout layer.
    pub dropout: Option<nn::Dropout>,
    /// Model configuration.
    pub config: GruConfig,
    /// Whether the model is in training mode (dropout applied when true).
    pub training: bool,
}

impl<B: Backend> GruModel<B> {
    /// Create a new GRU model.
    pub fn new(device: &B::Device, config: &GruConfig) -> Self {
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

            forward_cells.push(GruCell::new(device, cell_input_dim, config.hidden_dim));

            if config.bidirectional {
                backward_cells.push(GruCell::new(device, cell_input_dim, config.hidden_dim));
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

    /// Forward pass through the GRU.
    ///
    /// # Arguments
    /// * `x` - Input tensor: `[batch_size, seq_len, input_dim]`
    ///
    /// # Returns
    /// Output tensor: `[batch_size, output_dim]`
    pub fn forward(&self, x: Tensor<B, 3>) -> Tensor<B, 2> {
        let [batch_size, seq_len, _] = x.dims();
        let device = x.device();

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

                let mut combined = Vec::with_capacity(seq_len);
                for t in 0..seq_len {
                    let cat = Tensor::cat(vec![fwd_outputs[t].clone(), bwd_outputs[t].clone()], 1);
                    combined.push(cat.reshape([batch_size, 1, self.config.hidden_dim * 2]));
                }
                layer_input = Tensor::cat(combined, 1);
            } else {
                let stacked: Vec<Tensor<B, 3>> = fwd_outputs
                    .into_iter()
                    .map(|h| h.reshape([batch_size, 1, self.config.hidden_dim]))
                    .collect();
                layer_input = Tensor::cat(stacked, 1);
            }

            // Dropout between layers
            if self.training && layer_idx < self.config.n_layers - 1 {
                if let Some(ref dropout) = self.dropout {
                    let [b, s, f] = layer_input.dims();
                    layer_input = dropout
                        .forward(layer_input.reshape([b * s, f]))
                        .reshape([b, s, f]);
                }
            }
        }

        // Use last hidden state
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
    fn test_gru_config_default() {
        let config = GruConfig::default();
        assert_eq!(config.input_dim, 4);
        assert_eq!(config.hidden_dim, 32);
        assert_eq!(config.n_layers, 1);
        assert!(!config.bidirectional);
    }

    #[test]
    fn test_gru_config_serialization() {
        let config = GruConfig {
            input_dim: 10,
            hidden_dim: 64,
            n_layers: 2,
            bidirectional: true,
            dropout: 0.5,
            output_dim: 5,
            task: SequenceTask::Classification { n_classes: 5 },
        };
        let json = serde_json::to_string(&config).unwrap();
        let de: GruConfig = serde_json::from_str(&json).unwrap();
        assert_eq!(de.hidden_dim, 64);
        assert_eq!(de.n_layers, 2);
        assert!(de.bidirectional);
    }

    #[test]
    fn test_gru_forward_shape() {
        let device = <<B as Backend>::Device>::default();
        let config = GruConfig {
            input_dim: 4,
            hidden_dim: 16,
            n_layers: 1,
            bidirectional: false,
            dropout: 0.0,
            output_dim: 3,
            task: SequenceTask::Classification { n_classes: 3 },
        };

        let model = GruModel::<B>::new(&device, &config);
        let input = Tensor::<B, 3>::zeros([1, 10, 4], &device);
        let output = model.forward(input);

        assert_eq!(output.dims()[0], 1);
        assert_eq!(output.dims()[1], 3);
    }

    #[test]
    fn test_gru_multi_layer() {
        let device = <<B as Backend>::Device>::default();
        let config = GruConfig {
            input_dim: 4,
            hidden_dim: 8,
            n_layers: 3,
            bidirectional: false,
            dropout: 0.0,
            output_dim: 2,
            task: SequenceTask::Classification { n_classes: 2 },
        };

        let model = GruModel::<B>::new(&device, &config);
        let input = Tensor::<B, 3>::zeros([2, 5, 4], &device);
        let output = model.forward(input);

        assert_eq!(output.dims(), [2, 2]);
    }

    #[test]
    fn test_gru_bidirectional() {
        let device = <<B as Backend>::Device>::default();
        let config = GruConfig {
            input_dim: 4,
            hidden_dim: 8,
            n_layers: 1,
            bidirectional: true,
            dropout: 0.0,
            output_dim: 3,
            task: SequenceTask::Classification { n_classes: 3 },
        };

        let model = GruModel::<B>::new(&device, &config);
        let input = Tensor::<B, 3>::zeros([1, 10, 4], &device);
        let output = model.forward(input);

        assert_eq!(output.dims(), [1, 3]);
    }

    #[test]
    fn test_gru_num_params() {
        let device = <<B as Backend>::Device>::default();
        let config = GruConfig {
            input_dim: 4,
            hidden_dim: 8,
            n_layers: 1,
            bidirectional: false,
            dropout: 0.0,
            output_dim: 3,
            task: SequenceTask::Classification { n_classes: 3 },
        };

        let model = GruModel::<B>::new(&device, &config);
        let params = model.num_params();
        // w_gates_ih: (4+1)*2*8 = 80, w_gates_hh: 8*2*8 = 128
        // w_candidate_ih: (4+1)*8 = 40, w_candidate_hh: 8*8 = 64
        // fc: (8+1)*3 = 27
        // total = 80 + 128 + 40 + 64 + 27 = 339
        assert_eq!(params, 339);
    }

    #[test]
    fn test_gru_batch_processing() {
        let device = <<B as Backend>::Device>::default();
        let config = GruConfig {
            input_dim: 4,
            hidden_dim: 16,
            n_layers: 1,
            bidirectional: false,
            dropout: 0.0,
            output_dim: 3,
            task: SequenceTask::Classification { n_classes: 3 },
        };

        let model = GruModel::<B>::new(&device, &config);
        let input = Tensor::<B, 3>::zeros([8, 10, 4], &device);
        let output = model.forward(input);

        assert_eq!(output.dims(), [8, 3]);
    }
}
