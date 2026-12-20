//! DQN and PPO model definitions using simple matrix operations.
//!
//! Uses Vec<Vec<f64>> weight matrices (no Burn dependency).

/// DQN configuration.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct DqnConfig {
    /// State dimension.
    pub state_dim: usize,
    /// Action dimension (number of discrete actions).
    pub action_dim: usize,
    /// Hidden layer size.
    pub hidden_dim: usize,
    /// Learning rate.
    pub learning_rate: f64,
    /// Discount factor.
    pub gamma: f64,
    /// Initial epsilon for epsilon-greedy.
    pub epsilon_start: f64,
    /// Final epsilon.
    pub epsilon_end: f64,
    /// Epsilon decay per step.
    pub epsilon_decay: f64,
    /// Replay buffer size.
    pub replay_buffer_size: usize,
    /// Batch size for training.
    pub batch_size: usize,
}

impl Default for DqnConfig {
    fn default() -> Self {
        Self {
            state_dim: 4,
            action_dim: 2,
            hidden_dim: 128,
            learning_rate: 0.001,
            gamma: 0.99,
            epsilon_start: 1.0,
            epsilon_end: 0.01,
            epsilon_decay: 0.995,
            replay_buffer_size: 10000,
            batch_size: 64,
        }
    }
}

/// PPO configuration.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct PpoConfig {
    /// State dimension.
    pub state_dim: usize,
    /// Action dimension.
    pub action_dim: usize,
    /// Hidden layer size.
    pub hidden_dim: usize,
    /// Learning rate.
    pub learning_rate: f64,
    /// Discount factor.
    pub gamma: f64,
    /// PPO clip parameter.
    pub clip_epsilon: f64,
    /// Number of epochs per update.
    pub n_epochs: usize,
    /// Batch size.
    pub batch_size: usize,
}

impl Default for PpoConfig {
    fn default() -> Self {
        Self {
            state_dim: 4,
            action_dim: 2,
            hidden_dim: 128,
            learning_rate: 0.001,
            gamma: 0.99,
            clip_epsilon: 0.2,
            n_epochs: 4,
            batch_size: 64,
        }
    }
}

/// Simple feedforward network with Vec<Vec<f64>> weights.
#[derive(Clone)]
pub struct SimpleFeedforward {
    /// Input to hidden: [hidden_dim][input_dim+1] (bias in last col)
    pub(crate) w1: Vec<Vec<f64>>,
    /// Hidden to output: [output_dim][hidden_dim+1]
    pub(crate) w2: Vec<Vec<f64>>,
}

impl SimpleFeedforward {
    /// Create a new network with random weights.
    pub fn new(input_dim: usize, hidden_dim: usize, output_dim: usize) -> Self {
        let mut w1 = Vec::with_capacity(hidden_dim);
        for _ in 0..hidden_dim {
            let mut row = Vec::with_capacity(input_dim + 1);
            for _ in 0..=input_dim {
                row.push(0.01 * (rand::random::<f64>() - 0.5));
            }
            w1.push(row);
        }
        let mut w2 = Vec::with_capacity(output_dim);
        for _ in 0..output_dim {
            let mut row = Vec::with_capacity(hidden_dim + 1);
            for _ in 0..=hidden_dim {
                row.push(0.01 * (rand::random::<f64>() - 0.5));
            }
            w2.push(row);
        }
        Self { w1, w2 }
    }

    /// Forward pass: returns output vector.
    pub fn forward(&self, x: &[f64]) -> Vec<f64> {
        let mut h = Vec::with_capacity(self.w1.len());
        for row in &self.w1 {
            let mut sum = row[row.len() - 1];
            for (i, &xi) in x.iter().enumerate() {
                sum += row[i] * xi;
            }
            h.push(sum.max(0.0));
        }
        let mut out = Vec::with_capacity(self.w2.len());
        for row in &self.w2 {
            let mut sum = row[row.len() - 1];
            for (i, &hi) in h.iter().enumerate() {
                sum += row[i] * hi;
            }
            out.push(sum);
        }
        out
    }
}
