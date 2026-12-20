//! Long Short-Term Memory (LSTM) model.
//!
//! Implements the LSTM with gating mechanism:
//!
//! ```text
//! f_t = σ(W_f · [h_{t-1}, x_t] + b_f)     -- forget gate
//! i_t = σ(W_i · [h_{t-1}, x_t] + b_i)     -- input gate
//! C̃_t = tanh(W_C · [h_{t-1}, x_t] + b_C)  -- candidate cell
//! C_t = f_t * C_{t-1} + i_t * C̃_t          -- cell state update
//! o_t = σ(W_o · [h_{t-1}, x_t] + b_o)     -- output gate
//! h_t = o_t * tanh(C_t)                     -- hidden state
//! ```
//!
//! The cell state provides a "highway" for gradient flow, mitigating the
//! vanishing gradient problem that affects vanilla RNNs.

use burn::tensor::activation as act;
use burn::tensor::{backend::Backend, Tensor};
use burn_nn as nn;

use super::SequenceTask;

// ---------------------------------------------------------------------------
// Configuration
// ---------------------------------------------------------------------------

/// Configuration for an LSTM model.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct LstmConfig {
    /// Number of input features per time step.
    pub input_dim: usize,
    /// Hidden state dimension.
    pub hidden_dim: usize,
    /// Number of stacked LSTM layers.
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

impl Default for LstmConfig {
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
// LSTM Cell
// ---------------------------------------------------------------------------

/// A single LSTM cell implementing the four-gate mechanism.
///
/// All four gates (forget, input, cell candidate, output) are computed
/// from a single linear transform on `[x_t, h_{t-1}]` and then split,
/// which is more efficient than four separate linear layers.
pub struct LstmCell<B: Backend> {
    /// Combined input-to-hidden: \[input_dim\] -> \[4 * hidden_dim\]
    pub w_ih: nn::Linear<B>,
    /// Combined hidden-to-hidden: \[hidden_dim\] -> \[4 * hidden_dim\]
    pub w_hh: nn::Linear<B>,
    /// Hidden dimension (for splitting the combined output).
    hidden_dim: usize,
}

impl<B: Backend> LstmCell<B> {
    /// Create a new LSTM cell.
    pub fn new(device: &B::Device, input_dim: usize, hidden_dim: usize) -> Self {
        // Combined gates: forget, input, cell candidate, output
        let w_ih = nn::LinearConfig::new(input_dim, 4 * hidden_dim).init(device);
        let w_hh = nn::LinearConfig::new(hidden_dim, 4 * hidden_dim)
            .with_bias(false)
            .init(device);
        Self {
            w_ih,
            w_hh,
            hidden_dim,
        }
    }

    /// Forward one time step.
    ///
    /// # Arguments
    /// * `x` - Input at time t: `[batch_size, input_dim]`
    /// * `h` - Hidden state from t-1: `[batch_size, hidden_dim]`
    /// * `c` - Cell state from t-1: `[batch_size, hidden_dim]`
    ///
    /// # Returns
    /// `(new_h, new_c)` -- updated hidden and cell states.
    pub fn forward(
        &self,
        x: Tensor<B, 2>,
        h: Tensor<B, 2>,
        c: Tensor<B, 2>,
    ) -> (Tensor<B, 2>, Tensor<B, 2>) {
        let batch_size = x.dims()[0];

        // Combined linear: [batch, 4*hidden_dim]
        let gates = self.w_ih.forward(x) + self.w_hh.forward(h);

        // Split into 4 gates
        let hd = self.hidden_dim;
        let f_gate = act::sigmoid(gates.clone().slice([0..batch_size, 0..hd]));
        let i_gate = act::sigmoid(gates.clone().slice([0..batch_size, hd..2 * hd]));
        let c_candidate = act::tanh(gates.clone().slice([0..batch_size, 2 * hd..3 * hd]));
        let o_gate = act::sigmoid(gates.slice([0..batch_size, 3 * hd..4 * hd]));

        // Cell state update: C_t = f_t * C_{t-1} + i_t * C̃_t
        let new_c = f_gate * c + i_gate * c_candidate;

        // Hidden state: h_t = o_t * tanh(C_t)
        let new_h = o_gate * act::tanh(new_c.clone());

        (new_h, new_c)
    }

    /// Count parameters in this cell.
    pub fn num_params(&self, input_dim: usize, hidden_dim: usize) -> usize {
        // w_ih: input_dim * 4*hidden_dim + 4*hidden_dim (bias)
        // w_hh: hidden_dim * 4*hidden_dim (no bias)
        (input_dim + 1) * 4 * hidden_dim + hidden_dim * 4 * hidden_dim
    }
}

// ---------------------------------------------------------------------------
// LSTM Model
// ---------------------------------------------------------------------------

/// LSTM model with multi-layer support and optional bidirectional processing.
///
/// Architecture: `[LstmCell] x n_layers -> Linear(fc)`
pub struct LstmModel<B: Backend> {
    /// Forward LSTM cells, one per layer.
    pub forward_cells: Vec<LstmCell<B>>,
    /// Backward LSTM cells (only used if bidirectional).
    pub backward_cells: Vec<LstmCell<B>>,
    /// Output fully connected layer.
    pub fc: nn::Linear<B>,
    /// Dropout layer.
    pub dropout: Option<nn::Dropout>,
    /// Model configuration.
    pub config: LstmConfig,
    /// Whether the model is in training mode (dropout applied when true).
    pub training: bool,
}

impl<B: Backend> LstmModel<B> {
    /// Create a new LSTM model.
    pub fn new(device: &B::Device, config: &LstmConfig) -> Self {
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

            forward_cells.push(LstmCell::new(device, cell_input_dim, config.hidden_dim));

            if config.bidirectional {
                backward_cells.push(LstmCell::new(device, cell_input_dim, config.hidden_dim));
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

    /// Forward pass through the LSTM.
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
            let mut c_fwd = Tensor::<B, 2>::zeros([batch_size, self.config.hidden_dim], &device);
            let mut fwd_outputs = Vec::with_capacity(seq_len);

            for t in 0..seq_len {
                let x_t =
                    layer_input
                        .clone()
                        .slice([0..batch_size, t..t + 1, 0..layer_input.dims()[2]]);
                let x_t = x_t.reshape([batch_size, layer_input.dims()[2]]);
                let (new_h, new_c) = self.forward_cells[layer_idx].forward(x_t, h_fwd, c_fwd);
                h_fwd = new_h;
                c_fwd = new_c;
                fwd_outputs.push(h_fwd.clone());
            }

            if self.config.bidirectional {
                // Backward direction
                let mut h_bwd =
                    Tensor::<B, 2>::zeros([batch_size, self.config.hidden_dim], &device);
                let mut c_bwd =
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
                    let (new_h, new_c) = self.backward_cells[layer_idx].forward(x_t, h_bwd, c_bwd);
                    h_bwd = new_h;
                    c_bwd = new_c;
                    bwd_outputs[t] = h_bwd.clone();
                }

                // Concatenate forward and backward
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
    fn test_lstm_config_default() {
        let config = LstmConfig::default();
        assert_eq!(config.input_dim, 4);
        assert_eq!(config.hidden_dim, 32);
        assert_eq!(config.n_layers, 1);
        assert!(!config.bidirectional);
    }

    #[test]
    fn test_lstm_config_serialization() {
        let config = LstmConfig {
            input_dim: 10,
            hidden_dim: 64,
            n_layers: 2,
            bidirectional: true,
            dropout: 0.5,
            output_dim: 5,
            task: SequenceTask::Classification { n_classes: 5 },
        };
        let json = serde_json::to_string(&config).unwrap();
        let de: LstmConfig = serde_json::from_str(&json).unwrap();
        assert_eq!(de.hidden_dim, 64);
        assert_eq!(de.n_layers, 2);
        assert!(de.bidirectional);
    }

    #[test]
    fn test_lstm_forward_shape() {
        let device = <<B as Backend>::Device>::default();
        let config = LstmConfig {
            input_dim: 4,
            hidden_dim: 16,
            n_layers: 1,
            bidirectional: false,
            dropout: 0.0,
            output_dim: 3,
            task: SequenceTask::Classification { n_classes: 3 },
        };

        let model = LstmModel::<B>::new(&device, &config);
        let input = Tensor::<B, 3>::zeros([1, 10, 4], &device);
        let output = model.forward(input);

        assert_eq!(output.dims()[0], 1); // batch
        assert_eq!(output.dims()[1], 3); // output_dim
    }

    #[test]
    fn test_lstm_hidden_and_cell_state_shapes() {
        let device = <<B as Backend>::Device>::default();
        let _config = LstmConfig {
            input_dim: 4,
            hidden_dim: 8,
            n_layers: 1,
            bidirectional: false,
            dropout: 0.0,
            output_dim: 2,
            task: SequenceTask::Classification { n_classes: 2 },
        };

        // Test cell directly
        let cell = LstmCell::<B>::new(&device, 4, 8);
        let x = Tensor::<B, 2>::zeros([2, 4], &device);
        let h = Tensor::<B, 2>::zeros([2, 8], &device);
        let c = Tensor::<B, 2>::zeros([2, 8], &device);
        let (new_h, new_c) = cell.forward(x, h, c);

        assert_eq!(new_h.dims(), [2, 8]);
        assert_eq!(new_c.dims(), [2, 8]);
    }

    #[test]
    fn test_lstm_multi_layer() {
        let device = <<B as Backend>::Device>::default();
        let config = LstmConfig {
            input_dim: 4,
            hidden_dim: 8,
            n_layers: 3,
            bidirectional: false,
            dropout: 0.0,
            output_dim: 2,
            task: SequenceTask::Classification { n_classes: 2 },
        };

        let model = LstmModel::<B>::new(&device, &config);
        let input = Tensor::<B, 3>::zeros([2, 5, 4], &device);
        let output = model.forward(input);

        assert_eq!(output.dims(), [2, 2]);
    }

    #[test]
    fn test_lstm_bidirectional() {
        let device = <<B as Backend>::Device>::default();
        let config = LstmConfig {
            input_dim: 4,
            hidden_dim: 8,
            n_layers: 1,
            bidirectional: true,
            dropout: 0.0,
            output_dim: 3,
            task: SequenceTask::Classification { n_classes: 3 },
        };

        let model = LstmModel::<B>::new(&device, &config);
        let input = Tensor::<B, 3>::zeros([1, 10, 4], &device);
        let output = model.forward(input);

        assert_eq!(output.dims(), [1, 3]);
    }

    #[test]
    fn test_lstm_num_params() {
        let device = <<B as Backend>::Device>::default();
        let config = LstmConfig {
            input_dim: 4,
            hidden_dim: 8,
            n_layers: 1,
            bidirectional: false,
            dropout: 0.0,
            output_dim: 3,
            task: SequenceTask::Classification { n_classes: 3 },
        };

        let model = LstmModel::<B>::new(&device, &config);
        let params = model.num_params();
        // w_ih: (4+1)*4*8 = 160, w_hh: 8*4*8 = 256, fc: (8+1)*3 = 27 => 443
        assert_eq!(params, 443);
    }

    #[test]
    fn test_lstm_batch_processing() {
        let device = <<B as Backend>::Device>::default();
        let config = LstmConfig {
            input_dim: 4,
            hidden_dim: 16,
            n_layers: 1,
            bidirectional: false,
            dropout: 0.0,
            output_dim: 3,
            task: SequenceTask::Classification { n_classes: 3 },
        };

        let model = LstmModel::<B>::new(&device, &config);
        let input = Tensor::<B, 3>::zeros([8, 10, 4], &device);
        let output = model.forward(input);

        assert_eq!(output.dims(), [8, 3]);
    }
}
