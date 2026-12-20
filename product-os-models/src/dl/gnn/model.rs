//! Graph Neural Network Burn model definitions.
//!
//! Defines [`GnnModel`] for GCN and GAT architectures.
//! GCN: message passing with normalised adjacency.
//! GAT: attention-weighted message passing.

use burn::tensor::activation as act;
use burn::tensor::backend::Backend;
use burn::tensor::Tensor;
use burn_nn as nn;

/// GNN configuration.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct GnnConfig {
    /// Input feature dimension per node.
    pub input_dim: usize,
    /// Hidden layer dimension.
    pub hidden_dim: usize,
    /// Output embedding dimension.
    pub output_dim: usize,
    /// Number of GNN layers.
    pub num_layers: usize,
    /// Dropout probability.
    pub dropout: f64,
    /// Number of attention heads (GAT only; 1 for GCN).
    pub num_heads: usize,
}

impl Default for GnnConfig {
    fn default() -> Self {
        Self {
            input_dim: 64,
            hidden_dim: 128,
            output_dim: 32,
            num_layers: 3,
            dropout: 0.5,
            num_heads: 1,
        }
    }
}

/// GNN model: message-passing layers.
///
/// Architecture:
/// - GCN: `H' = ReLU(A_norm * H * W)` with degree-normalised adjacency
/// - GAT: multi-head attention over neighbours then linear projection
pub struct GnnModel<B: Backend> {
    pub(crate) layers: Vec<nn::Linear<B>>,
    pub(crate) output_layer: nn::Linear<B>,
    /// Attention projection vectors for GAT (one per layer per head).
    pub(crate) attn_left: Vec<nn::Linear<B>>,
    pub(crate) attn_right: Vec<nn::Linear<B>>,
    #[allow(dead_code)]
    dropout: f64,
    num_heads: usize,
}

impl<B: Backend> GnnModel<B> {
    /// Create a new GNN model.
    pub fn new(device: &B::Device, config: &GnnConfig) -> Self {
        let mut layers = Vec::new();
        let mut attn_left = Vec::new();
        let mut attn_right = Vec::new();
        let mut prev_dim = config.input_dim;
        let heads = config.num_heads.max(1);

        for _ in 0..config.num_layers {
            let out_dim = config.hidden_dim * heads;
            layers.push(nn::LinearConfig::new(prev_dim, out_dim).init(device));
            // Attention projections for GAT: score = LeakyReLU(a_l^T Wh_i + a_r^T Wh_j)
            attn_left.push(nn::LinearConfig::new(config.hidden_dim, 1).init(device));
            attn_right.push(nn::LinearConfig::new(config.hidden_dim, 1).init(device));
            prev_dim = out_dim;
        }

        let output_layer = nn::LinearConfig::new(prev_dim, config.output_dim).init(device);

        Self {
            layers,
            output_layer,
            attn_left,
            attn_right,
            dropout: config.dropout,
            num_heads: heads,
        }
    }

    /// Forward pass with adjacency matrix: node features [N, D] -> [N, output_dim].
    ///
    /// `adj` is the adjacency matrix [N, N] (binary or weighted).
    /// For GCN (num_heads == 1) the adjacency is degree-normalised.
    /// For GAT (num_heads > 1) attention coefficients are computed per head.
    pub fn forward(&self, x: Tensor<B, 2>, adj: Tensor<B, 2>) -> Tensor<B, 2> {
        let mut h = x;

        if self.num_heads <= 1 {
            // ---------- GCN path ----------
            // Degree-normalise the adjacency: D^{-1/2} A D^{-1/2}
            let deg = adj.clone().sum_dim(1); // [N, 1]
            let deg_inv_sqrt = (deg.clone() + 1e-8).sqrt().recip(); // avoid /0
                                                                    // Broadcast: A_norm = diag(d^-½) · A · diag(d^-½)
            let a_norm = adj * deg_inv_sqrt.clone() * deg_inv_sqrt.transpose();

            for layer in &self.layers {
                let wh = layer.forward(h); // [N, hidden]
                h = a_norm.clone().matmul(wh); // message passing
                h = act::relu(h);
            }
        } else {
            // ---------- GAT path ----------
            for (i, layer) in self.layers.iter().enumerate() {
                let wh = layer.forward(h.clone()); // [N, heads*hidden]
                let [n, total_dim] = wh.dims();
                let head_dim = total_dim / self.num_heads;

                let mut head_outputs = Vec::new();
                for head in 0..self.num_heads {
                    let start = head * head_dim;
                    let wh_head = wh.clone().narrow(1, start, head_dim); // [N, head_dim]

                    // Attention scores
                    let e_l = self.attn_left[i].forward(wh_head.clone()); // [N, 1]
                    let e_r = self.attn_right[i].forward(wh_head.clone()); // [N, 1]

                    // Broadcast pairwise: e_ij = LeakyReLU(e_l_i + e_r_j)
                    let e = e_l.clone() + e_r.transpose(); // [N, N]
                    let e = act::relu(e.clone()) * 1.01 - act::relu(e.neg()) * 0.01; // LeakyReLU approx

                    // Mask with adjacency and softmax
                    let big_neg = Tensor::<B, 2>::full([n, n], -1e9, &wh.device());
                    let mask = adj.clone();
                    let e_masked = e * mask.clone()
                        + big_neg * (Tensor::<B, 2>::ones([n, n], &wh.device()) - mask);
                    let alpha = burn::tensor::activation::softmax(e_masked, 1); // [N, N]

                    let out_head = alpha.matmul(wh_head); // [N, head_dim]
                    head_outputs.push(out_head);
                }

                h = Tensor::cat(head_outputs, 1); // [N, heads*head_dim]
                h = act::relu(h);
            }
        }

        self.output_layer.forward(h)
    }

    /// Forward pass without adjacency (legacy API, uses identity).
    pub fn forward_no_adj(&self, x: Tensor<B, 2>) -> Tensor<B, 2> {
        let [n, _] = x.dims();
        let device = x.device();
        let identity = Tensor::<B, 2>::ones([n, n], &device);
        self.forward(x, identity)
    }
}
