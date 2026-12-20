//! Learning rate schedulers for deep learning training.
//!
//! Provides three common schedulers:
//!
//! - **StepLR**: Decay by a factor every N epochs
//! - **CosineAnnealing**: Smooth cosine decay with minimum learning rate
//! - **ReduceOnPlateau**: Reduce when a monitored metric stops improving

/// Configuration for a learning rate scheduler.
/// Supports StepLR, CosineAnnealing, and ReduceOnPlateau strategies.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub enum SchedulerConfig {
    /// Step decay: multiply LR by `gamma` every `step_size` epochs.
    StepLR {
        /// Number of epochs between each LR decay.
        step_size: usize,
        /// Multiplicative factor of learning rate decay.
        gamma: f64,
    },
    /// Cosine annealing: smoothly decay LR following a cosine curve.
    CosineAnnealing {
        /// Maximum number of iterations.
        t_max: usize,
        /// Minimum learning rate.
        eta_min: f64,
    },
    /// Reduce on plateau: reduce LR when a metric has stopped improving.
    ReduceOnPlateau {
        /// Factor by which the learning rate will be reduced.
        factor: f64,
        /// Number of epochs with no improvement after which LR will be reduced.
        patience: usize,
        /// A lower bound on the learning rate.
        min_lr: f64,
    },
}

impl SchedulerConfig {
    /// Build a scheduler from this configuration.
    pub fn build(&self, initial_lr: f64) -> Box<dyn LrScheduler> {
        match self {
            SchedulerConfig::StepLR { step_size, gamma } => {
                Box::new(StepLrScheduler::new(initial_lr, *step_size, *gamma))
            }
            SchedulerConfig::CosineAnnealing { t_max, eta_min } => {
                Box::new(CosineAnnealingScheduler::new(initial_lr, *t_max, *eta_min))
            }
            SchedulerConfig::ReduceOnPlateau {
                factor,
                patience,
                min_lr,
            } => Box::new(ReduceOnPlateauScheduler::new(
                initial_lr, *factor, *patience, *min_lr,
            )),
        }
    }
}

/// Trait for learning rate schedulers.
///
/// Each scheduler updates the learning rate based on the current epoch
/// and optionally a validation metric (used by ReduceOnPlateau).
pub trait LrScheduler: Send {
    /// Advance the scheduler by one epoch and return the new learning rate.
    ///
    /// `metric` is only used by `ReduceOnPlateau`; other schedulers ignore it.
    fn step(&mut self, epoch: usize, metric: Option<f64>) -> f64;

    /// Get the current learning rate.
    fn get_lr(&self) -> f64;
}

// ---------------------------------------------------------------------------
// StepLR
// ---------------------------------------------------------------------------

/// StepLR scheduler: decays the learning rate by `gamma` every `step_size` epochs.
///
/// `lr = initial_lr * gamma^(epoch / step_size)`
pub struct StepLrScheduler {
    initial_lr: f64,
    step_size: usize,
    gamma: f64,
    current_lr: f64,
}

impl StepLrScheduler {
    /// Create a new step LR scheduler.
    pub fn new(initial_lr: f64, step_size: usize, gamma: f64) -> Self {
        Self {
            initial_lr,
            step_size,
            gamma,
            current_lr: initial_lr,
        }
    }
}

impl LrScheduler for StepLrScheduler {
    fn step(&mut self, epoch: usize, _metric: Option<f64>) -> f64 {
        let n_decays = epoch / self.step_size;
        self.current_lr = self.initial_lr * self.gamma.powi(n_decays as i32);
        self.current_lr
    }

    fn get_lr(&self) -> f64 {
        self.current_lr
    }
}

// ---------------------------------------------------------------------------
// CosineAnnealing
// ---------------------------------------------------------------------------

/// Cosine annealing scheduler: smoothly decays LR following a cosine curve.
///
/// `lr = eta_min + 0.5 * (initial_lr - eta_min) * (1 + cos(pi * epoch / t_max))`
pub struct CosineAnnealingScheduler {
    initial_lr: f64,
    t_max: usize,
    eta_min: f64,
    current_lr: f64,
}

impl CosineAnnealingScheduler {
    /// Create a new cosine annealing scheduler.
    pub fn new(initial_lr: f64, t_max: usize, eta_min: f64) -> Self {
        Self {
            initial_lr,
            t_max,
            eta_min,
            current_lr: initial_lr,
        }
    }
}

impl LrScheduler for CosineAnnealingScheduler {
    fn step(&mut self, epoch: usize, _metric: Option<f64>) -> f64 {
        let t = epoch.min(self.t_max) as f64;
        let t_max = self.t_max as f64;
        self.current_lr = self.eta_min
            + 0.5
                * (self.initial_lr - self.eta_min)
                * (1.0 + (std::f64::consts::PI * t / t_max).cos());
        self.current_lr
    }

    fn get_lr(&self) -> f64 {
        self.current_lr
    }
}

// ---------------------------------------------------------------------------
// ReduceOnPlateau
// ---------------------------------------------------------------------------

/// Reduce-on-plateau scheduler: reduces LR when a monitored metric stops improving.
/// Uses patience and factor to decide when and how much to reduce.
pub struct ReduceOnPlateauScheduler {
    current_lr: f64,
    factor: f64,
    patience: usize,
    min_lr: f64,
    best_metric: f64,
    epochs_without_improvement: usize,
}

impl ReduceOnPlateauScheduler {
    /// Create a new reduce-on-plateau scheduler.
    pub fn new(initial_lr: f64, factor: f64, patience: usize, min_lr: f64) -> Self {
        Self {
            current_lr: initial_lr,
            factor,
            patience,
            min_lr,
            best_metric: f64::MAX,
            epochs_without_improvement: 0,
        }
    }
}

impl LrScheduler for ReduceOnPlateauScheduler {
    fn step(&mut self, _epoch: usize, metric: Option<f64>) -> f64 {
        if let Some(m) = metric {
            if m < self.best_metric {
                self.best_metric = m;
                self.epochs_without_improvement = 0;
            } else {
                self.epochs_without_improvement += 1;
                if self.epochs_without_improvement >= self.patience {
                    self.current_lr = (self.current_lr * self.factor).max(self.min_lr);
                    self.epochs_without_improvement = 0;
                }
            }
        }
        self.current_lr
    }

    fn get_lr(&self) -> f64 {
        self.current_lr
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_step_lr() {
        let mut sched = StepLrScheduler::new(0.1, 3, 0.1);

        assert!((sched.step(0, None) - 0.1).abs() < 1e-9);
        assert!((sched.step(1, None) - 0.1).abs() < 1e-9);
        assert!((sched.step(2, None) - 0.1).abs() < 1e-9);
        assert!((sched.step(3, None) - 0.01).abs() < 1e-9);
        assert!((sched.step(6, None) - 0.001).abs() < 1e-9);
    }

    #[test]
    fn test_cosine_annealing() {
        let mut sched = CosineAnnealingScheduler::new(0.1, 10, 0.0);

        // At epoch 0: lr = 0.1
        let lr0 = sched.step(0, None);
        assert!((lr0 - 0.1).abs() < 1e-9);

        // At epoch 5 (mid-point): lr ≈ 0.05
        let lr5 = sched.step(5, None);
        assert!((lr5 - 0.05).abs() < 1e-6);

        // At epoch 10 (end): lr ≈ 0.0
        let lr10 = sched.step(10, None);
        assert!(lr10 < 1e-9);
    }

    #[test]
    fn test_reduce_on_plateau() {
        let mut sched = ReduceOnPlateauScheduler::new(0.1, 0.5, 2, 0.001);

        // Improving
        sched.step(0, Some(1.0));
        assert!((sched.get_lr() - 0.1).abs() < 1e-9);

        sched.step(1, Some(0.9));
        assert!((sched.get_lr() - 0.1).abs() < 1e-9);

        // Not improving for 2 epochs (patience=2)
        sched.step(2, Some(0.95));
        assert!((sched.get_lr() - 0.1).abs() < 1e-9); // Not yet

        sched.step(3, Some(0.95));
        assert!((sched.get_lr() - 0.05).abs() < 1e-9); // Reduced!
    }

    #[test]
    fn test_reduce_on_plateau_min_lr() {
        let mut sched = ReduceOnPlateauScheduler::new(0.01, 0.1, 1, 0.005);

        sched.step(0, Some(1.0));
        sched.step(1, Some(1.0)); // No improvement, reduce
        assert!((sched.get_lr() - 0.005).abs() < 1e-9); // Clamped to min_lr
    }

    #[test]
    fn test_scheduler_config_build() {
        let config = SchedulerConfig::StepLR {
            step_size: 5,
            gamma: 0.5,
        };
        let sched = config.build(0.1);
        assert!((sched.get_lr() - 0.1).abs() < 1e-9);

        let config = SchedulerConfig::CosineAnnealing {
            t_max: 10,
            eta_min: 0.0,
        };
        let sched = config.build(0.1);
        assert!((sched.get_lr() - 0.1).abs() < 1e-9);

        let config = SchedulerConfig::ReduceOnPlateau {
            factor: 0.5,
            patience: 3,
            min_lr: 0.001,
        };
        let sched = config.build(0.1);
        assert!((sched.get_lr() - 0.1).abs() < 1e-9);
    }

    #[test]
    fn test_scheduler_config_serialization() {
        let configs = vec![
            SchedulerConfig::StepLR {
                step_size: 5,
                gamma: 0.5,
            },
            SchedulerConfig::CosineAnnealing {
                t_max: 10,
                eta_min: 0.0,
            },
            SchedulerConfig::ReduceOnPlateau {
                factor: 0.5,
                patience: 3,
                min_lr: 0.001,
            },
        ];

        for config in configs {
            let json = serde_json::to_string(&config).unwrap();
            let de: SchedulerConfig = serde_json::from_str(&json).unwrap();
            let json2 = serde_json::to_string(&de).unwrap();
            assert_eq!(json, json2);
        }
    }
}
