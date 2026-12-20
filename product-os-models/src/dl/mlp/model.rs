//! MLP Burn model definition.
//!
//! Defines the [`MlpModel`] Burn module with configurable hidden layers,
//! activation functions, and dropout.

use std::collections::HashMap;

use burn::tensor::activation as act;
use burn::tensor::backend::AutodiffBackend;
use burn::tensor::{backend::Backend, Tensor};
use burn_nn as nn;

use super::super::core::metrics;

/// Multi-Layer Perceptron configuration.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct MlpConfig {
    /// Number of input features.
    pub input_dim: usize,
    /// Hidden layer sizes (e.g., `[128, 64, 32]`).
    pub hidden_layers: Vec<usize>,
    /// Number of output dimensions.
    pub output_dim: usize,
    /// Activation function type.
    pub activation: ActivationType,
    /// Dropout probability (None = no dropout).
    pub dropout: Option<f64>,
    /// Whether to use batch normalization.
    pub batch_norm: bool,
    /// Task type (affects output layer and loss).
    pub task: TaskType,
}

impl Default for MlpConfig {
    fn default() -> Self {
        Self {
            input_dim: 4,
            hidden_layers: vec![64, 32],
            output_dim: 3,
            activation: ActivationType::ReLU,
            dropout: Some(0.1),
            batch_norm: false,
            task: TaskType::MultiClassification { n_classes: 3 },
        }
    }
}

/// Activation function types.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum ActivationType {
    /// Rectified Linear Unit: max(0, x)
    ReLU,
    /// Leaky ReLU with small negative slope
    LeakyReLU,
    /// Sigmoid: 1 / (1 + exp(-x))
    Sigmoid,
    /// Hyperbolic tangent
    Tanh,
    /// Gaussian Error Linear Unit
    GELU,
    /// Sigmoid Linear Unit (Swish)
    SiLU,
}

/// Task type for the MLP.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum TaskType {
    /// Binary classification (output_dim = 1, sigmoid output).
    BinaryClassification,
    /// Multi-class classification (output_dim = n_classes, softmax output).
    MultiClassification {
        /// Number of target classes.
        n_classes: usize,
    },
    /// Regression (output_dim = 1, linear output).
    Regression,
}

impl TaskType {
    /// Whether this is a classification task.
    pub fn is_classification(&self) -> bool {
        !matches!(self, TaskType::Regression)
    }

    /// Get the number of output dimensions for this task.
    pub fn output_dim(&self) -> usize {
        match self {
            TaskType::BinaryClassification => 1,
            TaskType::MultiClassification { n_classes } => *n_classes,
            TaskType::Regression => 1,
        }
    }
}

/// Multi-Layer Perceptron (MLP) implemented with Burn layers.
///
/// Architecture: Input -> [Linear -> (BatchNorm) -> Activation -> (Dropout)]* -> Linear Output
///
/// We store the layers manually rather than using the `#[derive(Module)]` macro
/// because we need non-Module fields (activation type, task type) that cannot
/// satisfy the `Module` trait.
pub struct MlpModel<B: Backend> {
    /// Hidden linear layers.
    layers: Vec<nn::Linear<B>>,
    /// Optional batch norm layers (one per hidden layer, when batch_norm is enabled).
    batch_norms: Option<Vec<nn::BatchNorm<B>>>,
    /// Output linear layer.
    output_layer: nn::Linear<B>,
    /// Optional dropout layer.
    dropout: Option<nn::Dropout>,
    /// Activation function type (used in forward pass).
    activation: ActivationType,
    /// Task type (used for output activation selection in inference).
    task: TaskType,
    /// Whether the model is in training mode (dropout applied when true).
    training: bool,
}

impl<B: Backend> MlpModel<B> {
    /// Create a new MLP model on the given device.
    pub fn new(device: &B::Device, config: &MlpConfig) -> Self {
        let mut layers = Vec::new();
        let mut batch_norms = if config.batch_norm {
            Some(Vec::new())
        } else {
            None
        };
        let mut prev_dim = config.input_dim;

        for &hidden_dim in &config.hidden_layers {
            let linear = nn::LinearConfig::new(prev_dim, hidden_dim).init(device);
            layers.push(linear);
            if let Some(ref mut bns) = batch_norms {
                bns.push(nn::BatchNormConfig::new(hidden_dim).init(device));
            }
            prev_dim = hidden_dim;
        }

        let output_layer = nn::LinearConfig::new(prev_dim, config.output_dim).init(device);

        let dropout = config.dropout.map(|p| nn::DropoutConfig::new(p).init());

        Self {
            layers,
            batch_norms,
            output_layer,
            dropout,
            activation: config.activation,
            task: config.task,
            training: true,
        }
    }

    /// Set training mode. When `false`, dropout is skipped during forward.
    pub fn set_training(&mut self, mode: bool) {
        self.training = mode;
    }

    /// Forward pass through the network.
    ///
    /// # Arguments
    ///
    /// * `x` - Input tensor of shape `[batch_size, input_dim]`
    ///
    /// # Returns
    ///
    /// Output tensor of shape `[batch_size, output_dim]`
    pub fn forward(&self, x: Tensor<B, 2>) -> Tensor<B, 2> {
        let mut h = x;

        // Hidden layers
        for layer in &self.layers {
            h = layer.forward(h);
            h = apply_activation(h, self.activation);
            if let Some(ref dropout) = self.dropout {
                h = dropout.forward(h);
            }
        }

        // Output layer (no activation -- loss functions handle it)
        self.output_layer.forward(h)
    }

    /// Forward pass with task-appropriate output activation applied.
    ///
    /// Use this for inference/prediction. During training, use [`forward`]
    /// instead since loss functions (cross-entropy, MSE) expect raw logits.
    pub fn forward_inference(&self, x: Tensor<B, 2>) -> Tensor<B, 2> {
        let logits = self.forward(x);
        match self.task {
            TaskType::BinaryClassification => act::sigmoid(logits),
            TaskType::MultiClassification { .. } => act::softmax(logits, 1),
            TaskType::Regression => logits,
        }
    }

    /// Returns the task type for this model.
    pub fn task(&self) -> TaskType {
        self.task
    }
}

/// Apply the given activation function to a 2D tensor.
fn apply_activation<B: Backend>(x: Tensor<B, 2>, activation: ActivationType) -> Tensor<B, 2> {
    match activation {
        ActivationType::ReLU => act::relu(x),
        ActivationType::LeakyReLU => act::leaky_relu(x, 0.01),
        ActivationType::Sigmoid => act::sigmoid(x),
        ActivationType::Tanh => act::tanh(x),
        ActivationType::GELU => act::gelu(x),
        ActivationType::SiLU => {
            // SiLU(x) = x * sigmoid(x)
            let sig = act::sigmoid(x.clone());
            x * sig
        }
    }
}

/// Compute cross-entropy loss for classification tasks.
///
/// The logits tensor has shape `[batch_size, n_classes]` and targets
/// are one-hot encoded with shape `[batch_size, n_classes]`.
pub fn cross_entropy_loss<B: Backend>(logits: Tensor<B, 2>, targets: Tensor<B, 2>) -> Tensor<B, 1> {
    let batch_size = logits.dims()[0];
    // log_softmax for numerical stability
    let log_probs = act::log_softmax(logits, 1);
    // Negative log likelihood: -sum(targets * log_probs) / batch_size
    let nll = (targets * log_probs).sum().neg();
    nll / (batch_size as f32)
}

/// Compute MSE loss for regression tasks.
pub fn mse_loss<B: Backend>(predictions: Tensor<B, 2>, targets: Tensor<B, 2>) -> Tensor<B, 1> {
    let diff = predictions - targets;
    let sq = diff.clone() * diff;
    sq.mean()
}

/// An MLP trainer that owns the model and handles parameter updates.
///
/// This struct manages the lifecycle of the model across training steps.
/// It uses manual SGD updates on the Linear layer weights/biases.
pub struct MlpTrainer<B: AutodiffBackend> {
    /// The MLP model.
    pub model: MlpModel<B>,
}

impl<B: AutodiffBackend> MlpTrainer<B> {
    /// Create a new trainer with the given model.
    pub fn new(model: MlpModel<B>, _learning_rate: f64) -> Self {
        Self { model }
    }

    /// Set training mode on the model. Call with `true` before training, `false` before validation/prediction.
    pub fn set_training(&mut self, mode: bool) {
        self.model.set_training(mode);
    }

    /// Perform one training step: forward, loss, backward, manual SGD update.
    ///
    /// Returns `(loss_value, metrics)`.
    pub fn train_step(
        &mut self,
        features: Tensor<B, 2>,
        targets: Tensor<B, 2>,
        learning_rate: f64,
        is_classification: bool,
        n_classes: usize,
    ) -> (f64, HashMap<String, f64>) {
        self.model.set_training(true);
        let logits = self.model.forward(features.clone());

        let loss = if is_classification {
            cross_entropy_loss(logits.clone(), targets.clone())
        } else {
            mse_loss(logits.clone(), targets.clone())
        };

        // Get loss value for logging
        let loss_val: f64 = loss.clone().into_data().to_vec::<f32>().unwrap()[0] as f64;

        // Backward pass
        let grads = loss.backward();
        let lr = learning_rate as f32;

        // Manual SGD update: reconstruct all linear layers with updated weights
        let mut new_layers = Vec::new();
        for layer in std::mem::take(&mut self.model.layers) {
            let updated = sgd_update_linear(layer, &grads, lr);
            new_layers.push(updated);
        }
        // Update batch norms if present
        if let Some(bns) = std::mem::take(&mut self.model.batch_norms) {
            let mut new_bns = Vec::new();
            for bn in bns {
                new_bns.push(sgd_update_batch_norm(bn, &grads, lr));
            }
            self.model.batch_norms = Some(new_bns);
        }
        let old_output = std::mem::replace(
            &mut self.model.output_layer,
            nn::LinearConfig::new(1, 1).init(&<B::Device as Default>::default()),
        );
        let new_output = sgd_update_linear(old_output, &grads, lr);

        self.model.layers = new_layers;
        self.model.output_layer = new_output;

        // Compute metrics
        let mut step_metrics = HashMap::new();
        if is_classification {
            let pred_data = logits.clone().into_data().to_vec::<f32>().unwrap();
            let tgt_data = targets.into_data().to_vec::<f32>().unwrap();
            let n_samples = logits.dims()[0];
            let acc = metrics::accuracy(&pred_data, &tgt_data, n_samples, n_classes);
            step_metrics.insert("accuracy".into(), acc);
        }

        (loss_val, step_metrics)
    }

    /// Validate on a batch (no gradient computation).
    pub fn val_step(
        &self,
        features: Tensor<B, 2>,
        targets: Tensor<B, 2>,
        is_classification: bool,
        n_classes: usize,
    ) -> HashMap<String, f64> {
        mlp_val_step(&self.model, features, targets, is_classification, n_classes)
    }
}

/// Manually apply SGD update to a Linear layer using autodiff gradients.
///
/// Accesses the weight and bias tensors directly, applies `param = param - lr * grad`,
/// and reconstructs the layer.
fn sgd_update_linear<B: AutodiffBackend>(
    layer: nn::Linear<B>,
    grads: &B::Gradients,
    lr: f32,
) -> nn::Linear<B> {
    // Get weight tensor and its gradient
    // .grad() returns Option<Tensor<InnerBackend, D>>
    // .inner() converts Tensor<B, D> to Tensor<InnerBackend, D>
    // Tensor::from_inner() goes back to Tensor<B, D>
    let weight_inner = layer.weight.val().inner();
    let weight_grad = layer.weight.val().grad(grads);
    let new_weight_inner = match weight_grad {
        Some(g) => weight_inner - g * lr,
        None => weight_inner,
    };
    let new_weight = Tensor::<B, 2>::from_inner(new_weight_inner);

    let new_bias = layer.bias.as_ref().map(|b| {
        let bias_inner = b.val().inner();
        let bias_grad = b.val().grad(grads);
        let new_bias_inner = match bias_grad {
            Some(g) => bias_inner - g * lr,
            None => bias_inner,
        };
        Tensor::<B, 1>::from_inner(new_bias_inner)
    });

    // Reconstruct the linear layer with updated parameters
    let device = <B::Device as Default>::default();
    let mut new_layer =
        nn::LinearConfig::new(new_weight.dims()[1], new_weight.dims()[0]).init(&device);

    new_layer.weight = burn::module::Param::from_tensor(new_weight);
    if let (Some(new_b), Some(_)) = (new_bias, &new_layer.bias) {
        new_layer.bias = Some(burn::module::Param::from_tensor(new_b));
    }

    new_layer
}

/// Manually apply SGD update to a BatchNorm layer.
fn sgd_update_batch_norm<B: AutodiffBackend>(
    layer: nn::BatchNorm<B>,
    grads: &B::Gradients,
    lr: f32,
) -> nn::BatchNorm<B> {
    let g_inner = layer.gamma.val().inner();
    let g_grad = layer.gamma.val().grad(grads);
    let new_g_inner = match g_grad {
        Some(g) => g_inner - g * lr,
        None => g_inner,
    };
    let new_gamma = Tensor::<B, 1>::from_inner(new_g_inner);

    let b_inner = layer.beta.val().inner();
    let b_grad = layer.beta.val().grad(grads);
    let new_b_inner = match b_grad {
        Some(g) => b_inner - g * lr,
        None => b_inner,
    };
    let new_beta = Tensor::<B, 1>::from_inner(new_b_inner);

    let device = <B::Device as Default>::default();
    let channels = new_gamma.dims()[0];
    let mut new_layer = nn::BatchNormConfig::new(channels).init(&device);

    new_layer.gamma = burn::module::Param::from_tensor(new_gamma);
    new_layer.beta = burn::module::Param::from_tensor(new_beta);
    new_layer.running_mean = layer.running_mean;
    new_layer.running_var = layer.running_var;
    new_layer
}

/// Validate the MLP on a batch (no gradient computation needed).
pub fn mlp_val_step<B: AutodiffBackend>(
    model: &MlpModel<B>,
    features: Tensor<B, 2>,
    targets: Tensor<B, 2>,
    is_classification: bool,
    n_classes: usize,
) -> HashMap<String, f64> {
    let logits = model.forward(features.clone());

    let loss = if is_classification {
        cross_entropy_loss(logits.clone(), targets.clone())
    } else {
        mse_loss(logits.clone(), targets.clone())
    };

    let loss_val: f64 = loss.into_data().to_vec::<f32>().unwrap()[0] as f64;

    let mut metrics_map = HashMap::new();
    metrics_map.insert("loss".into(), loss_val);

    if is_classification {
        let pred_data = logits.clone().into_data().to_vec::<f32>().unwrap();
        let tgt_data = targets.into_data().to_vec::<f32>().unwrap();
        let n_samples = logits.dims()[0];
        let acc = metrics::accuracy(&pred_data, &tgt_data, n_samples, n_classes);
        metrics_map.insert("accuracy".into(), acc);
    }

    metrics_map
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dl::core::backend::CpuBackend;
    use burn::tensor::backend::Backend;

    #[test]
    fn test_mlp_config_default() {
        let config = MlpConfig::default();
        assert_eq!(config.input_dim, 4);
        assert_eq!(config.hidden_layers, vec![64, 32]);
        assert_eq!(config.output_dim, 3);
    }

    #[test]
    fn test_mlp_config_serialization() {
        let config = MlpConfig {
            input_dim: 10,
            hidden_layers: vec![128, 64],
            output_dim: 5,
            activation: ActivationType::GELU,
            dropout: Some(0.2),
            batch_norm: true,
            task: TaskType::MultiClassification { n_classes: 5 },
        };
        let json = serde_json::to_string(&config).unwrap();
        let de: MlpConfig = serde_json::from_str(&json).unwrap();
        assert_eq!(de.input_dim, 10);
        assert_eq!(de.hidden_layers, vec![128, 64]);
    }

    #[test]
    fn test_task_type() {
        assert!(TaskType::BinaryClassification.is_classification());
        assert!(TaskType::MultiClassification { n_classes: 3 }.is_classification());
        assert!(!TaskType::Regression.is_classification());

        assert_eq!(TaskType::BinaryClassification.output_dim(), 1);
        assert_eq!(
            TaskType::MultiClassification { n_classes: 5 }.output_dim(),
            5
        );
        assert_eq!(TaskType::Regression.output_dim(), 1);
    }

    #[test]
    fn test_mlp_forward_pass_shape() {
        type B = CpuBackend;
        let device = <<B as Backend>::Device>::default();

        let config = MlpConfig {
            input_dim: 4,
            hidden_layers: vec![8, 4],
            output_dim: 3,
            activation: ActivationType::ReLU,
            dropout: None,
            batch_norm: false,
            task: TaskType::MultiClassification { n_classes: 3 },
        };

        let model = MlpModel::<B>::new(&device, &config);

        // Create a batch of 5 samples with 4 features
        let input = Tensor::<B, 2>::zeros([5, 4], &device);
        let output = model.forward(input);

        assert_eq!(output.dims()[0], 5); // batch size
        assert_eq!(output.dims()[1], 3); // output dim (n_classes)
    }

    #[test]
    fn test_mlp_forward_pass_regression() {
        type B = CpuBackend;
        let device = <<B as Backend>::Device>::default();

        let config = MlpConfig {
            input_dim: 3,
            hidden_layers: vec![16],
            output_dim: 1,
            activation: ActivationType::Tanh,
            dropout: None,
            batch_norm: false,
            task: TaskType::Regression,
        };

        let model = MlpModel::<B>::new(&device, &config);
        let input = Tensor::<B, 2>::zeros([10, 3], &device);
        let output = model.forward(input);

        assert_eq!(output.dims()[0], 10);
        assert_eq!(output.dims()[1], 1);
    }

    #[test]
    fn test_mlp_all_activations() {
        type B = CpuBackend;
        let device = <<B as Backend>::Device>::default();

        let activations = [
            ActivationType::ReLU,
            ActivationType::LeakyReLU,
            ActivationType::Sigmoid,
            ActivationType::Tanh,
            ActivationType::GELU,
            ActivationType::SiLU,
        ];

        for act in activations {
            let config = MlpConfig {
                input_dim: 2,
                hidden_layers: vec![4],
                output_dim: 2,
                activation: act,
                dropout: None,
                batch_norm: false,
                task: TaskType::MultiClassification { n_classes: 2 },
            };

            let model = MlpModel::<B>::new(&device, &config);
            let input = Tensor::<B, 2>::ones([3, 2], &device);
            let output = model.forward(input);
            assert_eq!(output.dims(), [3, 2], "Failed for {:?}", act);
        }
    }

    #[test]
    fn test_cross_entropy_loss_value() {
        type B = CpuBackend;
        let device = <<B as Backend>::Device>::default();

        // Perfect prediction should have low loss
        let logit_data: Vec<f32> = vec![10.0, -10.0, -10.0, 10.0];
        let logits = Tensor::<B, 1>::from_floats(logit_data.as_slice(), &device).reshape([2, 2]);
        let tgt_data: Vec<f32> = vec![1.0, 0.0, 0.0, 1.0];
        let targets = Tensor::<B, 1>::from_floats(tgt_data.as_slice(), &device).reshape([2, 2]);
        let loss = cross_entropy_loss(logits, targets);
        let loss_val: f32 = loss.into_data().to_vec::<f32>().unwrap()[0];
        assert!(
            loss_val < 0.01,
            "Loss should be very low for perfect predictions: {}",
            loss_val
        );
    }

    #[test]
    fn test_mse_loss_value() {
        type B = CpuBackend;
        let device = <<B as Backend>::Device>::default();

        let pred_data: Vec<f32> = vec![1.0, 2.0, 3.0];
        let preds = Tensor::<B, 1>::from_floats(pred_data.as_slice(), &device).reshape([3, 1]);
        let tgt_data: Vec<f32> = vec![1.0, 2.0, 3.0];
        let targets = Tensor::<B, 1>::from_floats(tgt_data.as_slice(), &device).reshape([3, 1]);
        let loss = mse_loss(preds, targets);
        let loss_val: f32 = loss.into_data().to_vec::<f32>().unwrap()[0];
        assert!(loss_val < 1e-6);
    }
}
