//! Multi-Task Learning Burn model definition.
//!
//! Shared encoder with task-specific heads.

use burn::tensor::activation as act;
use burn::tensor::backend::Backend;
use burn::tensor::Tensor;
use burn_nn as nn;

/// Task type for a task head.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub enum TaskType {
    /// Regression output.
    Regression,
    /// Classification with n classes.
    Classification {
        /// Number of output classes.
        n_classes: usize,
    },
}

/// Configuration for a single task head.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct TaskHeadConfig {
    /// Task name (e.g., "sales", "churn").
    pub name: String,
    /// Output dimension (1 for regression, n for classification).
    pub output_dim: usize,
    /// Task type.
    pub task_type: TaskType,
}

/// Multi-Task Learning configuration.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct MultiTaskConfig {
    /// Shared representation dimension.
    pub shared_dim: usize,
    /// Task-specific head configurations.
    pub task_heads: Vec<TaskHeadConfig>,
}

impl Default for MultiTaskConfig {
    fn default() -> Self {
        Self {
            shared_dim: 256,
            task_heads: vec![
                TaskHeadConfig {
                    name: "task1".into(),
                    output_dim: 1,
                    task_type: TaskType::Regression,
                },
                TaskHeadConfig {
                    name: "task2".into(),
                    output_dim: 2,
                    task_type: TaskType::Classification { n_classes: 2 },
                },
            ],
        }
    }
}

/// Multi-Task Learning model: shared encoder + task heads.
pub struct MultiTaskModel<B: Backend> {
    pub(crate) shared_layers: Vec<nn::Linear<B>>,
    pub(crate) task_heads: Vec<(String, nn::Linear<B>)>,
}

impl<B: Backend> MultiTaskModel<B> {
    /// Create a new multi-task model.
    pub fn new(device: &B::Device, config: &MultiTaskConfig, input_dim: usize) -> Self {
        let mut shared_layers = Vec::new();
        let mut prev_dim = input_dim;
        for _ in 0..2 {
            shared_layers.push(nn::LinearConfig::new(prev_dim, config.shared_dim).init(device));
            prev_dim = config.shared_dim;
        }

        let mut task_heads = Vec::new();
        for th in &config.task_heads {
            let head = nn::LinearConfig::new(config.shared_dim, th.output_dim).init(device);
            task_heads.push((th.name.clone(), head));
        }

        Self {
            shared_layers,
            task_heads,
        }
    }

    /// Forward pass: input [batch, input_dim] -> HashMap of task outputs.
    pub fn forward(&self, x: Tensor<B, 2>) -> Vec<(String, Tensor<B, 2>)> {
        let mut h = x;
        for layer in &self.shared_layers {
            h = act::relu(layer.forward(h));
        }

        self.task_heads
            .iter()
            .map(|(name, head)| (name.clone(), head.forward(h.clone())))
            .collect()
    }
}
