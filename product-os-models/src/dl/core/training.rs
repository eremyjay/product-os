//! Generic deep learning training loop.
//!
//! Provides [`DlTrainConfig`] for configuring training runs and [`train_loop`]
//! for executing them. The loop is generic over the Burn backend, model, and
//! optimizer, so it works with any architecture (MLP, CNN, RNN, Transformer).
//!
//! # Features
//!
//! - Per-epoch metric logging via [`MetricLogger`]
//! - Early stopping with configurable patience and minimum delta
//! - Learning rate scheduling (see [`schedulers`](super::schedulers))
//! - Gradient clipping
//! - Periodic checkpointing

use std::collections::HashMap;

use burn::tensor::backend::{AutodiffBackend, Backend};
use burn::tensor::Tensor;

use crate::core::traits::MetricLogger;
use crate::core::types::ModelError;

use super::checkpoint::CheckpointManager;
use super::schedulers::{LrScheduler, SchedulerConfig};

// ---------------------------------------------------------------------------
// Configuration types
// ---------------------------------------------------------------------------

/// Configuration for a deep learning training run.
/// Controls epochs, batch size, optimizer, scheduler, early stopping, and checkpointing.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct DlTrainConfig {
    /// Number of training epochs.
    pub epochs: usize,
    /// Batch size for training.
    pub batch_size: usize,
    /// Initial learning rate.
    pub learning_rate: f64,
    /// Optimizer type and parameters.
    pub optimizer: OptimizerType,
    /// Optional learning rate scheduler.
    pub lr_scheduler: Option<SchedulerConfig>,
    /// Optional early stopping configuration.
    pub early_stopping: Option<EarlyStoppingConfig>,
    /// Optional gradient clipping max norm.
    pub gradient_clipping: Option<f64>,
    /// Save a checkpoint every N epochs (None = no checkpointing).
    pub checkpoint_every_n_epochs: Option<usize>,
}

impl Default for DlTrainConfig {
    fn default() -> Self {
        Self {
            epochs: 10,
            batch_size: 32,
            learning_rate: 0.001,
            optimizer: OptimizerType::Adam {
                beta1: 0.9,
                beta2: 0.999,
                epsilon: 1e-8,
            },
            lr_scheduler: None,
            early_stopping: None,
            gradient_clipping: None,
            checkpoint_every_n_epochs: None,
        }
    }
}

/// Optimizer type and its parameters.
///
/// **Implementation note:** Only SGD is currently implemented in the training loops.
/// Adam and AdamW are accepted in config for compatibility, but training falls back
/// to SGD with a warning. Full Adam/AdamW support would require per-parameter
/// momentum state tracking.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub enum OptimizerType {
    /// Stochastic Gradient Descent with optional momentum.
    Sgd {
        /// Momentum factor (0.0 = no momentum).
        momentum: f64,
    },
    /// Adam optimizer.
    Adam {
        /// Exponential decay rate for first moment estimates.
        beta1: f64,
        /// Exponential decay rate for second moment estimates.
        beta2: f64,
        /// Small constant for numerical stability.
        epsilon: f64,
    },
    /// Adam with decoupled weight decay.
    AdamW {
        /// Exponential decay rate for first moment estimates.
        beta1: f64,
        /// Exponential decay rate for second moment estimates.
        beta2: f64,
        /// Small constant for numerical stability.
        epsilon: f64,
        /// Weight decay coefficient.
        weight_decay: f64,
    },
}

/// Per-parameter Adam/AdamW optimiser state for flat `Vec<f32>` parameter updates.
///
/// Tracks the first moment (m) and second moment (v) estimates for each
/// parameter, implementing the Adam algorithm from Kingma & Ba (2014).
/// AdamW adds decoupled weight decay.
#[derive(Debug, Clone)]
pub struct AdamState {
    beta1: f64,
    beta2: f64,
    epsilon: f64,
    weight_decay: f64,
    /// First moment estimates (one per parameter element).
    m: Vec<f32>,
    /// Second moment estimates.
    v: Vec<f32>,
    /// Training step counter (for bias correction).
    t: usize,
}

impl AdamState {
    /// Create a new Adam state from the optimizer config for a parameter of the given size.
    pub fn new(config: &OptimizerType, n_params: usize) -> Self {
        let (beta1, beta2, epsilon, weight_decay) = match config {
            OptimizerType::Adam {
                beta1,
                beta2,
                epsilon,
            } => (*beta1, *beta2, *epsilon, 0.0),
            OptimizerType::AdamW {
                beta1,
                beta2,
                epsilon,
                weight_decay,
            } => (*beta1, *beta2, *epsilon, *weight_decay),
            OptimizerType::Sgd { .. } => (0.9, 0.999, 1e-8, 0.0),
        };
        Self {
            beta1,
            beta2,
            epsilon,
            weight_decay,
            m: vec![0.0_f32; n_params],
            v: vec![0.0_f32; n_params],
            t: 0,
        }
    }

    /// Perform one Adam update step on a flat parameter vector.
    ///
    /// `params` is updated in place. `grads` contains the gradient for each parameter.
    /// `lr` is the current learning rate.
    pub fn step(&mut self, params: &mut [f32], grads: &[f32], lr: f64) {
        self.t += 1;
        let lr_f32 = lr as f32;
        let beta1_f32 = self.beta1 as f32;
        let beta2_f32 = self.beta2 as f32;
        let eps_f32 = self.epsilon as f32;
        let wd_f32 = self.weight_decay as f32;

        let bias_correction1 = 1.0 - (self.beta1 as f32).powi(self.t as i32);
        let bias_correction2 = 1.0 - (self.beta2 as f32).powi(self.t as i32);

        for i in 0..params.len().min(grads.len()) {
            let g = grads[i];
            self.m[i] = beta1_f32 * self.m[i] + (1.0 - beta1_f32) * g;
            self.v[i] = beta2_f32 * self.v[i] + (1.0 - beta2_f32) * g * g;

            let m_hat = self.m[i] / bias_correction1;
            let v_hat = self.v[i] / bias_correction2;

            if wd_f32 > 0.0 {
                params[i] -= lr_f32 * wd_f32 * params[i];
            }

            params[i] -= lr_f32 * m_hat / (v_hat.sqrt() + eps_f32);
        }
    }
}

/// Check if the configured optimizer is SGD.
pub fn is_sgd(config: &DlTrainConfig) -> bool {
    matches!(config.optimizer, OptimizerType::Sgd { .. })
}

/// Get optimizer parameters suitable for logging.
pub fn optimizer_name(config: &DlTrainConfig) -> &'static str {
    match &config.optimizer {
        OptimizerType::Sgd { .. } => "SGD",
        OptimizerType::Adam { .. } => "Adam",
        OptimizerType::AdamW { .. } => "AdamW",
    }
}

/// Early stopping configuration.
/// Stops training when the monitored metric stops improving for `patience` epochs.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct EarlyStoppingConfig {
    /// Number of epochs without improvement before stopping.
    pub patience: usize,
    /// Minimum improvement to count as progress.
    pub min_delta: f64,
    /// Name of the metric to monitor (e.g., `"val_loss"`).
    pub monitor_metric: String,
}

// ---------------------------------------------------------------------------
// Early stopping tracker
// ---------------------------------------------------------------------------

/// Tracks whether early stopping criteria have been met.
struct EarlyStoppingTracker {
    patience: usize,
    min_delta: f64,
    best_metric: f64,
    epochs_without_improvement: usize,
}

impl EarlyStoppingTracker {
    fn new(config: &EarlyStoppingConfig) -> Self {
        Self {
            patience: config.patience,
            min_delta: config.min_delta,
            best_metric: f64::MAX,
            epochs_without_improvement: 0,
        }
    }

    /// Update with the latest metric value. Returns `true` if training should stop.
    fn update(&mut self, metric: f64) -> bool {
        if metric < self.best_metric - self.min_delta {
            self.best_metric = metric;
            self.epochs_without_improvement = 0;
            false
        } else {
            self.epochs_without_improvement += 1;
            self.epochs_without_improvement >= self.patience
        }
    }
}

// ---------------------------------------------------------------------------
// Training batch result (returned by model-specific forward pass)
// ---------------------------------------------------------------------------

/// Result of a single training step (forward + loss computation).
pub struct TrainStepResult<B: AutodiffBackend> {
    /// The computed loss (scalar tensor with gradients).
    pub loss: Tensor<B, 1>,
    /// Any per-step metrics to log (e.g., accuracy).
    pub metrics: HashMap<String, f64>,
}

// ---------------------------------------------------------------------------
// Training loop
// ---------------------------------------------------------------------------

/// Trait that DL models must implement to participate in the generic training loop.
///
/// The model handles its own forward pass and loss computation; the training
/// loop handles epochs, optimiser steps, metric logging, early stopping, and
/// checkpointing.
pub trait DlTrainable<B: AutodiffBackend>: Send {
    /// Perform a single training step on one batch.
    ///
    /// Returns the loss tensor (for backprop) and any metrics for logging.
    fn train_step(&self, features: Tensor<B, 2>, targets: Tensor<B, 2>) -> TrainStepResult<B>;

    /// Perform a validation step on one batch (no gradients needed).
    ///
    /// Returns metrics for logging.
    fn val_step(&self, features: Tensor<B, 2>, targets: Tensor<B, 2>) -> HashMap<String, f64>;

    /// Get the number of parameters in the model.
    fn num_params(&self) -> usize;
}

/// Execute the generic deep learning training loop.
///
/// This function orchestrates:
/// 1. Iterating over training batches for each epoch
/// 2. Forward pass & loss computation (delegated to `model.train_step`)
/// 3. Backward pass (autodiff)
/// 4. Optimizer step
/// 5. Validation (if provided)
/// 6. Metric logging
/// 7. Early stopping
/// 8. Learning rate scheduling
/// 9. Checkpointing
///
/// # Arguments
///
/// * `train_features` - Training feature tensor `[n_train, n_features]`
/// * `train_targets` - Training target tensor `[n_train, n_outputs]`
/// * `val_features` - Optional validation features `[n_val, n_features]`
/// * `val_targets` - Optional validation targets `[n_val, n_outputs]`
/// * `config` - Training configuration
/// * `logger` - Metric logger for progress reporting
/// * `checkpoint_mgr` - Optional checkpoint manager
///
/// Returns the training metrics from the final epoch.
pub fn train_loop<B: AutodiffBackend>(
    train_features: &[Vec<f64>],
    train_targets: &[Vec<f64>],
    val_features: Option<&[Vec<f64>]>,
    val_targets: Option<&[Vec<f64>]>,
    config: &DlTrainConfig,
    logger: &dyn MetricLogger,
    mut checkpoint_mgr: Option<&mut CheckpointManager>,
    // Callbacks for model-specific operations
    mut forward_and_step: impl FnMut(
        Tensor<B, 2>, // features
        Tensor<B, 2>, // targets
        f64,          // learning_rate
    ) -> (f64, HashMap<String, f64>), // (loss, metrics)
    mut validate: impl FnMut(
        Tensor<B, 2>, // features
        Tensor<B, 2>, // targets
    ) -> HashMap<String, f64>,
    device: &B::Device,
) -> Result<(usize, HashMap<String, f64>), ModelError> {
    let n_train = train_features.len();
    if n_train == 0 {
        return Err(ModelError::InvalidInput("Empty training set".into()));
    }

    let n_features = train_features[0].len();
    let n_outputs = train_targets[0].len();

    // Set up early stopping
    let mut early_stopper = config
        .early_stopping
        .as_ref()
        .map(EarlyStoppingTracker::new);

    // Set up learning rate scheduler
    let mut scheduler: Option<Box<dyn LrScheduler>> = config
        .lr_scheduler
        .as_ref()
        .map(|sc| sc.build(config.learning_rate));

    let mut current_lr = config.learning_rate;
    let mut final_metrics = HashMap::new();
    let mut epochs_completed = 0;
    let mut best_val_loss = f64::MAX;

    for epoch in 0..config.epochs {
        let mut epoch_loss = 0.0;
        let mut epoch_metrics: HashMap<String, f64> = HashMap::new();
        let mut n_batches = 0;

        // Mini-batch training
        let mut offset = 0;
        while offset < n_train {
            let end = (offset + config.batch_size).min(n_train);
            let batch_features = &train_features[offset..end];
            let batch_targets = &train_targets[offset..end];

            // Convert to tensors
            let feat_tensor = vecs_to_tensor::<B>(batch_features, n_features, device);
            let tgt_tensor = vecs_to_tensor::<B>(batch_targets, n_outputs, device);

            let (loss, step_metrics) = forward_and_step(feat_tensor, tgt_tensor, current_lr);

            epoch_loss += loss;
            for (k, v) in &step_metrics {
                *epoch_metrics.entry(k.clone()).or_insert(0.0) += v;
            }
            n_batches += 1;
            offset = end;
        }

        // Average epoch metrics
        if n_batches > 0 {
            epoch_loss /= n_batches as f64;
            for v in epoch_metrics.values_mut() {
                *v /= n_batches as f64;
            }
        }
        epoch_metrics.insert("train_loss".into(), epoch_loss);

        // Validation
        if let (Some(vf), Some(vt)) = (val_features, val_targets) {
            if !vf.is_empty() {
                let val_feat = vecs_to_tensor::<B>(vf, n_features, device);
                let val_tgt = vecs_to_tensor::<B>(vt, n_outputs, device);
                let val_metrics = validate(val_feat, val_tgt);
                for (k, v) in &val_metrics {
                    epoch_metrics.insert(format!("val_{}", k), *v);
                }

                // Track best validation loss
                if let Some(&vl) = val_metrics.get("loss") {
                    if vl < best_val_loss {
                        best_val_loss = vl;
                    }
                }
            }
        }

        // Log epoch
        logger.log_epoch(epoch, &epoch_metrics);
        logger.log_metric("learning_rate", current_lr, epoch);

        // Update learning rate
        let val_loss = epoch_metrics.get("val_loss").copied();
        if let Some(ref mut sched) = scheduler {
            current_lr = sched.step(epoch, val_loss);
        }

        // Early stopping
        if let (Some(ref mut stopper), Some(ref es_config)) =
            (&mut early_stopper, &config.early_stopping)
        {
            let monitor_val = epoch_metrics
                .get(&es_config.monitor_metric)
                .copied()
                .unwrap_or(epoch_loss);
            if stopper.update(monitor_val) {
                logger.log_message(&format!(
                    "Early stopping at epoch {} (no improvement for {} epochs)",
                    epoch, stopper.patience,
                ));
                epochs_completed = epoch + 1;
                final_metrics = epoch_metrics;
                break;
            }
        }

        // Checkpointing
        if let Some(ref mut mgr) = checkpoint_mgr {
            if let Some(interval) = config.checkpoint_every_n_epochs {
                if (epoch + 1) % interval == 0 {
                    let metric = epoch_metrics.get("val_loss").copied().unwrap_or(epoch_loss);
                    mgr.record_epoch(epoch, metric);
                    logger.log_message(&format!("Checkpoint saved at epoch {}", epoch));
                }
            }
        }

        epochs_completed = epoch + 1;
        final_metrics = epoch_metrics;
    }

    Ok((epochs_completed, final_metrics))
}

/// Convert a slice of row vectors into a 2D Burn tensor.
pub fn vecs_to_tensor<B: AutodiffBackend>(
    rows: &[Vec<f64>],
    n_cols: usize,
    device: &B::Device,
) -> Tensor<B, 2> {
    assert!(
        rows.iter().all(|r| r.len() == n_cols),
        "vecs_to_tensor: all rows must have length {}, found row with length {}",
        n_cols,
        rows.iter()
            .find(|r| r.len() != n_cols)
            .map(|r| r.len())
            .unwrap_or(0)
    );
    let n_rows = rows.len();
    let flat: Vec<f32> = rows
        .iter()
        .flat_map(|r| r.iter().map(|&x| x as f32))
        .collect();
    Tensor::<B, 1>::from_floats(&flat[..], device).reshape([n_rows, n_cols])
}

/// Clip a gradient tensor by max L2 norm.
///
/// If the gradient's L2 norm exceeds `max_norm`, the gradient is scaled down
/// proportionally. Returns the gradient unchanged if no clipping is needed or
/// `max_norm` is `None`.
pub fn clip_grad_tensor<B: Backend, const D: usize>(
    grad: Tensor<B, D>,
    max_norm: Option<f64>,
) -> Tensor<B, D> {
    match max_norm {
        Some(max_n) => {
            let flat = grad.clone().flatten::<1>(0, D - 1);
            let norm = flat.clone().powf_scalar(2.0).sum().sqrt();
            let norm_val: f32 = norm
                .clone()
                .into_data()
                .to_vec::<f32>()
                .unwrap_or_else(|_| vec![0.0])[0];
            if norm_val > max_n as f32 {
                grad * (max_n as f32 / norm_val.max(1e-8))
            } else {
                grad
            }
        }
        None => grad,
    }
}

/// Manual SGD update for a `burn::nn::Linear` layer.
///
/// Extracts gradients from the autodiff tape, optionally clips them, applies
/// `new_param = old_param - lr * grad`, then reconstructs the layer with the
/// updated parameters.
pub fn sgd_update_linear<B: AutodiffBackend>(
    layer: burn::nn::Linear<B>,
    grads: &B::Gradients,
    lr: f32,
    max_grad_norm: Option<f64>,
) -> burn::nn::Linear<B> {
    let w_inner = layer.weight.val().inner();
    let w_grad = layer.weight.val().grad(grads);
    let new_w_inner = match w_grad {
        Some(g) => {
            let g = clip_grad_tensor(g, max_grad_norm);
            w_inner - g * lr
        }
        None => w_inner,
    };
    let new_w = Tensor::<B, 2>::from_inner(new_w_inner);

    let new_b = layer.bias.as_ref().map(|b| {
        let b_inner = b.val().inner();
        let b_grad = b.val().grad(grads);
        let new_b_inner = match b_grad {
            Some(g) => {
                let g = clip_grad_tensor(g, max_grad_norm);
                b_inner - g * lr
            }
            None => b_inner,
        };
        Tensor::<B, 1>::from_inner(new_b_inner)
    });

    let device = <B::Device as Default>::default();
    let dims = new_w.dims();
    let has_bias = layer.bias.is_some();
    let mut new_layer = burn::nn::LinearConfig::new(dims[1], dims[0])
        .with_bias(has_bias)
        .init(&device);

    new_layer.weight = burn::module::Param::from_tensor(new_w);
    if let (Some(nb), Some(_)) = (new_b, &new_layer.bias) {
        new_layer.bias = Some(burn::module::Param::from_tensor(nb));
    }
    new_layer
}

/// Manual SGD update for a `burn::nn::conv::Conv2d` layer.
///
/// Same approach as [`sgd_update_linear`] but operates on 4-D convolution weights
/// `[C_out, C_in, K_h, K_w]`. Reconstructs the layer with a dummy config, then
/// overwrites the parameters in-place.
pub fn sgd_update_conv2d<B: AutodiffBackend>(
    layer: burn::nn::conv::Conv2d<B>,
    grads: &B::Gradients,
    lr: f32,
    max_grad_norm: Option<f64>,
) -> burn::nn::conv::Conv2d<B> {
    let w_inner = layer.weight.val().inner();
    let w_grad = layer.weight.val().grad(grads);
    let new_w_inner = match w_grad {
        Some(g) => {
            let g = clip_grad_tensor(g, max_grad_norm);
            w_inner - g * lr
        }
        None => w_inner,
    };
    let new_w = Tensor::<B, 4>::from_inner(new_w_inner);

    let new_b = layer.bias.as_ref().map(|b| {
        let b_inner = b.val().inner();
        let b_grad = b.val().grad(grads);
        let new_b_inner = match b_grad {
            Some(g) => {
                let g = clip_grad_tensor(g, max_grad_norm);
                b_inner - g * lr
            }
            None => b_inner,
        };
        Tensor::<B, 1>::from_inner(new_b_inner)
    });

    let device = <B::Device as Default>::default();
    let [c_out, c_in, k_h, k_w] = new_w.dims();
    let has_bias = layer.bias.is_some();
    let mut new_layer = burn::nn::conv::Conv2dConfig::new([c_out, c_in], [k_h, k_w])
        .with_bias(has_bias)
        .init(&device);

    new_layer.weight = burn::module::Param::from_tensor(new_w);
    if let (Some(nb), Some(_)) = (new_b, &new_layer.bias) {
        new_layer.bias = Some(burn::module::Param::from_tensor(nb));
    }
    new_layer
}

/// Generate synthetic tabular data for training.
///
/// Generates `n_samples` rows of `n_features` features plus `n_outputs` target
/// values. Features are random in `[-1, 1]` and targets are simple linear
/// combinations of features, giving a learnable signal.
pub fn generate_synthetic_tabular(
    n_samples: usize,
    n_features: usize,
    n_outputs: usize,
) -> (Vec<Vec<f64>>, Vec<Vec<f64>>) {
    let mut features = Vec::with_capacity(n_samples);
    let mut targets = Vec::with_capacity(n_samples);
    let mut seed: u64 = 42;

    for _ in 0..n_samples {
        let mut row = Vec::with_capacity(n_features);
        for _ in 0..n_features {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
            let val = ((seed >> 33) as f64) / (u32::MAX as f64) * 2.0 - 1.0;
            row.push(val);
        }
        let mut target = Vec::with_capacity(n_outputs);
        for o in 0..n_outputs {
            let t: f64 = row
                .iter()
                .enumerate()
                .map(|(i, &x)| x * ((i + o + 1) as f64 * 0.3))
                .sum();
            target.push(t);
        }
        features.push(row);
        targets.push(target);
    }
    (features, targets)
}

/// Generate synthetic classification data.
///
/// Returns `(features, labels)` where labels are class indices `0..n_classes`.
/// Each class occupies a distinct region of feature space.
pub fn generate_synthetic_classification(
    n_samples: usize,
    n_features: usize,
    n_classes: usize,
) -> (Vec<Vec<f64>>, Vec<usize>) {
    let mut features = Vec::with_capacity(n_samples);
    let mut labels = Vec::with_capacity(n_samples);
    let mut seed: u64 = 12345;

    for i in 0..n_samples {
        let class = i % n_classes;
        let mut row = Vec::with_capacity(n_features);
        for f in 0..n_features {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
            let noise = ((seed >> 33) as f64) / (u32::MAX as f64) * 0.5 - 0.25;
            let center = (class as f64 - n_classes as f64 / 2.0) * 2.0 + (f as f64 * 0.1);
            row.push(center + noise);
        }
        features.push(row);
        labels.push(class);
    }
    (features, labels)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_dl_train_config_default() {
        let config = DlTrainConfig::default();
        assert_eq!(config.epochs, 10);
        assert_eq!(config.batch_size, 32);
        assert!((config.learning_rate - 0.001).abs() < 1e-9);
    }

    #[test]
    fn test_dl_train_config_serialization() {
        let config = DlTrainConfig {
            epochs: 5,
            batch_size: 16,
            learning_rate: 0.01,
            optimizer: OptimizerType::Sgd { momentum: 0.9 },
            lr_scheduler: Some(SchedulerConfig::StepLR {
                step_size: 10,
                gamma: 0.1,
            }),
            early_stopping: Some(EarlyStoppingConfig {
                patience: 5,
                min_delta: 0.001,
                monitor_metric: "val_loss".into(),
            }),
            gradient_clipping: Some(1.0),
            checkpoint_every_n_epochs: Some(5),
        };
        let json = serde_json::to_string(&config).unwrap();
        let de: DlTrainConfig = serde_json::from_str(&json).unwrap();
        assert_eq!(de.epochs, 5);
        assert_eq!(de.batch_size, 16);
    }

    #[test]
    fn test_early_stopping_tracker() {
        let config = EarlyStoppingConfig {
            patience: 3,
            min_delta: 0.01,
            monitor_metric: "val_loss".into(),
        };
        let mut tracker = EarlyStoppingTracker::new(&config);

        // Improvements
        assert!(!tracker.update(1.0));
        assert!(!tracker.update(0.9));
        assert!(!tracker.update(0.8));

        // No improvement
        assert!(!tracker.update(0.8));
        assert!(!tracker.update(0.81));
        assert!(tracker.update(0.82)); // patience=3 reached
    }

    #[test]
    fn test_optimizer_type_serialization() {
        let opt = OptimizerType::Adam {
            beta1: 0.9,
            beta2: 0.999,
            epsilon: 1e-8,
        };
        let json = serde_json::to_string(&opt).unwrap();
        let de: OptimizerType = serde_json::from_str(&json).unwrap();
        match de {
            OptimizerType::Adam { beta1, .. } => assert!((beta1 - 0.9).abs() < 1e-9),
            _ => unreachable!("Expected Adam"),
        }
    }

    #[test]
    fn test_vecs_to_tensor() {
        use super::super::backend::CpuBackend;

        let rows = vec![vec![1.0, 2.0, 3.0], vec![4.0, 5.0, 6.0]];
        let device = Default::default();
        let tensor = vecs_to_tensor::<CpuBackend>(&rows, 3, &device);
        let shape = tensor.shape();
        assert_eq!(shape.dims[0], 2);
        assert_eq!(shape.dims[1], 3);
    }
}
