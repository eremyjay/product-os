//! Early termination policies for hyperparameter tuning.
//!
//! Early termination allows the tuning job to stop underperforming trials
//! before they complete, saving compute resources. Two policies are provided:
//!
//! - **Median stopping** -- terminates a trial if its best metric so far is
//!   worse than the median of all completed trials at the same step.
//! - **Successive halving** -- an ASHA-inspired policy that promotes only
//!   the top fraction of trials at each resource rung.
//!
//! # Example
//!
//! ```rust
//! use product_os_models::tuning::early_termination::{
//!     EarlyTerminationConfig, MedianStopping, EarlyTerminator,
//! };
//!
//! let policy = MedianStopping::new(3);
//!
//! // Trial metrics: step 0 = 1.0, step 1 = 0.9
//! let trial_metrics = vec![(0, 1.0), (1, 0.9)];
//! // Other trials at step 1 had metrics: [0.5, 0.6, 0.7, 0.8]
//! let all_trials = vec![
//!     vec![(0, 0.8), (1, 0.5)],
//!     vec![(0, 0.9), (1, 0.6)],
//!     vec![(0, 0.7), (1, 0.7)],
//!     vec![(0, 0.6), (1, 0.8)],
//! ];
//!
//! // Median at step 1 is 0.65; trial metric is 0.9 > 0.65, so terminate (for minimisation).
//! assert!(policy.should_terminate(&trial_metrics, &all_trials, true));
//! ```

use serde::{Deserialize, Serialize};

/// Configuration for early termination of tuning trials.
/// Supports median stopping and successive halving policies.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum EarlyTerminationConfig {
    /// Stop trials whose metric is worse than the median of completed
    /// trials at the same step.
    MedianStopping {
        /// Minimum number of completed trials before the policy activates.
        min_trials: usize,
    },
    /// Successive halving (ASHA-like): at each rung only the top fraction
    /// of trials survive.
    SuccessiveHalving {
        /// Fraction of trials to keep at each rung (e.g., 0.5 keeps top half).
        reduction_factor: f64,
        /// Minimum resource level (step) at which the first rung occurs.
        min_resource: usize,
    },
}

/// Trait for early termination policies.
///
/// Implementations decide whether a given trial should be stopped based
/// on its metrics so far and the metrics of all other trials.
pub trait EarlyTerminator: Send + Sync {
    /// Decide whether to terminate a trial.
    ///
    /// # Arguments
    ///
    /// * `trial_metrics` -- `(step, value)` pairs for the trial under evaluation
    /// * `all_trial_metrics` -- metrics for all other completed/running trials
    /// * `minimize` -- `true` if lower metric values are better
    ///
    /// # Returns
    ///
    /// `true` if the trial should be terminated early.
    fn should_terminate(
        &self,
        trial_metrics: &[(usize, f64)],
        all_trial_metrics: &[Vec<(usize, f64)>],
        minimize: bool,
    ) -> bool;
}

/// Median stopping policy.
///
/// Terminates a trial if its latest metric value is worse than the median
/// of all completed trials' metrics at the same step.
pub struct MedianStopping {
    /// Minimum number of completed trials before the policy activates.
    min_trials: usize,
}

impl MedianStopping {
    /// Create a new median stopping policy.
    ///
    /// # Arguments
    ///
    /// * `min_trials` -- do not terminate any trial until at least this many
    ///   trials have completed
    pub fn new(min_trials: usize) -> Self {
        Self { min_trials }
    }
}

impl EarlyTerminator for MedianStopping {
    fn should_terminate(
        &self,
        trial_metrics: &[(usize, f64)],
        all_trial_metrics: &[Vec<(usize, f64)>],
        minimize: bool,
    ) -> bool {
        if all_trial_metrics.len() < self.min_trials {
            return false;
        }

        // Get the latest metric of the trial under evaluation.
        let (latest_step, latest_value) = match trial_metrics.last() {
            Some(m) => *m,
            None => return false,
        };

        // Collect all other trials' metric values at the same step.
        let mut values_at_step: Vec<f64> = all_trial_metrics
            .iter()
            .filter_map(|metrics| {
                metrics
                    .iter()
                    .filter(|(s, _)| *s == latest_step)
                    .last()
                    .map(|(_, v)| *v)
            })
            .collect();

        if values_at_step.is_empty() {
            return false;
        }

        values_at_step.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        let median = if values_at_step.len() % 2 == 0 {
            let mid = values_at_step.len() / 2;
            (values_at_step[mid - 1] + values_at_step[mid]) / 2.0
        } else {
            values_at_step[values_at_step.len() / 2]
        };

        if minimize {
            latest_value > median
        } else {
            latest_value < median
        }
    }
}

/// Successive halving policy (ASHA-inspired).
///
/// At each rung (a multiple of `min_resource`), only the top fraction
/// of trials should survive. A trial is terminated if it is not in the
/// top fraction at its current rung.
pub struct SuccessiveHalving {
    /// Fraction of trials to keep (e.g., 0.5 = keep top half).
    reduction_factor: f64,
    /// Step at which the first rung occurs.
    min_resource: usize,
}

impl SuccessiveHalving {
    /// Create a new successive halving policy.
    pub fn new(reduction_factor: f64, min_resource: usize) -> Self {
        Self {
            reduction_factor: reduction_factor.clamp(0.1, 0.9),
            min_resource: min_resource.max(1),
        }
    }
}

impl EarlyTerminator for SuccessiveHalving {
    fn should_terminate(
        &self,
        trial_metrics: &[(usize, f64)],
        all_trial_metrics: &[Vec<(usize, f64)>],
        minimize: bool,
    ) -> bool {
        let (latest_step, latest_value) = match trial_metrics.last() {
            Some(m) => *m,
            None => return false,
        };

        // Only check at rung boundaries.
        if latest_step < self.min_resource || latest_step % self.min_resource != 0 {
            return false;
        }

        // Collect all trials' values at this step (including the one being evaluated).
        let mut values_at_step: Vec<f64> = all_trial_metrics
            .iter()
            .filter_map(|metrics| {
                metrics
                    .iter()
                    .filter(|(s, _)| *s == latest_step)
                    .last()
                    .map(|(_, v)| *v)
            })
            .collect();

        // Include the current trial's value.
        values_at_step.push(latest_value);

        if values_at_step.len() <= 1 {
            return false;
        }

        values_at_step.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));

        // Number of trials to keep.
        let n_keep = ((values_at_step.len() as f64) * self.reduction_factor).ceil() as usize;
        let n_keep = n_keep.max(1);

        // Check if the trial is in the top fraction.
        if minimize {
            // Lower is better: keep the first n_keep values.
            let threshold = values_at_step[n_keep.min(values_at_step.len()) - 1];
            latest_value > threshold
        } else {
            // Higher is better: keep the last n_keep values.
            let threshold = values_at_step[values_at_step.len().saturating_sub(n_keep)];
            latest_value < threshold
        }
    }
}

/// Create an [`EarlyTerminator`] from an [`EarlyTerminationConfig`].
pub fn create_terminator(config: &EarlyTerminationConfig) -> Box<dyn EarlyTerminator> {
    match config {
        EarlyTerminationConfig::MedianStopping { min_trials } => {
            Box::new(MedianStopping::new(*min_trials))
        }
        EarlyTerminationConfig::SuccessiveHalving {
            reduction_factor,
            min_resource,
        } => Box::new(SuccessiveHalving::new(*reduction_factor, *min_resource)),
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_median_stopping_terminates_underperformer() {
        let policy = MedianStopping::new(2);

        let trial = vec![(0, 1.0), (1, 0.9)];
        let others = vec![
            vec![(0, 0.5), (1, 0.3)],
            vec![(0, 0.6), (1, 0.4)],
            vec![(0, 0.7), (1, 0.5)],
        ];

        // Trial has 0.9 at step 1; median of others at step 1 is 0.4.
        // For minimisation, 0.9 > 0.4, so terminate.
        assert!(policy.should_terminate(&trial, &others, true));
    }

    #[test]
    fn test_median_stopping_keeps_good_trial() {
        let policy = MedianStopping::new(2);

        let trial = vec![(0, 0.5), (1, 0.2)];
        let others = vec![
            vec![(0, 0.8), (1, 0.5)],
            vec![(0, 0.9), (1, 0.7)],
            vec![(0, 0.7), (1, 0.6)],
        ];

        // Trial has 0.2 at step 1; median of others is 0.6.
        // 0.2 < 0.6, so do not terminate.
        assert!(!policy.should_terminate(&trial, &others, true));
    }

    #[test]
    fn test_median_stopping_respects_min_trials() {
        let policy = MedianStopping::new(5);

        let trial = vec![(0, 10.0)];
        let others = vec![vec![(0, 0.1)], vec![(0, 0.2)]];

        // Only 2 other trials, but min_trials = 5, so don't terminate.
        assert!(!policy.should_terminate(&trial, &others, true));
    }

    #[test]
    fn test_median_stopping_maximize() {
        let policy = MedianStopping::new(2);

        let trial = vec![(0, 0.1)];
        let others = vec![vec![(0, 0.5)], vec![(0, 0.6)], vec![(0, 0.7)]];

        // For maximisation: trial has 0.1, median of others is 0.6.
        // 0.1 < 0.6, so terminate.
        assert!(policy.should_terminate(&trial, &others, false));
    }

    #[test]
    fn test_successive_halving_terminates_bottom_half() {
        let policy = SuccessiveHalving::new(0.5, 1);

        let trial = vec![(0, 0.5), (1, 0.9)];
        let others = vec![
            vec![(0, 0.3), (1, 0.2)],
            vec![(0, 0.4), (1, 0.3)],
            vec![(0, 0.6), (1, 0.4)],
        ];

        // At step 1 (rung boundary): values are [0.2, 0.3, 0.4, 0.9].
        // Keep top 50% = 2 trials. 0.9 is not in top 2. Terminate.
        assert!(policy.should_terminate(&trial, &others, true));
    }

    #[test]
    fn test_successive_halving_keeps_top() {
        let policy = SuccessiveHalving::new(0.5, 1);

        let trial = vec![(0, 0.3), (1, 0.15)];
        let others = vec![
            vec![(0, 0.5), (1, 0.4)],
            vec![(0, 0.6), (1, 0.5)],
            vec![(0, 0.7), (1, 0.6)],
        ];

        // At step 1: values are [0.15, 0.4, 0.5, 0.6]. Keep top 2.
        // 0.15 is in top 2. Don't terminate.
        assert!(!policy.should_terminate(&trial, &others, true));
    }

    #[test]
    fn test_successive_halving_non_rung_step() {
        let policy = SuccessiveHalving::new(0.5, 5);

        let trial = vec![(0, 10.0), (3, 9.0)];
        let others = vec![vec![(0, 0.1), (3, 0.1)]];

        // Step 3 is not a rung boundary (min_resource=5), so don't terminate.
        assert!(!policy.should_terminate(&trial, &others, true));
    }

    #[test]
    fn test_config_serialization() {
        let config = EarlyTerminationConfig::MedianStopping { min_trials: 5 };
        let json = serde_json::to_string(&config).unwrap();
        let de: EarlyTerminationConfig = serde_json::from_str(&json).unwrap();
        if let EarlyTerminationConfig::MedianStopping { min_trials } = de {
            assert_eq!(min_trials, 5);
        } else {
            unreachable!("Expected MedianStopping");
        }
    }

    #[test]
    fn test_config_successive_halving_serialization() {
        let config = EarlyTerminationConfig::SuccessiveHalving {
            reduction_factor: 0.5,
            min_resource: 10,
        };
        let json = serde_json::to_string(&config).unwrap();
        let de: EarlyTerminationConfig = serde_json::from_str(&json).unwrap();
        if let EarlyTerminationConfig::SuccessiveHalving {
            reduction_factor,
            min_resource,
        } = de
        {
            assert!((reduction_factor - 0.5).abs() < 1e-10);
            assert_eq!(min_resource, 10);
        } else {
            unreachable!("Expected SuccessiveHalving");
        }
    }

    #[test]
    fn test_create_terminator_median() {
        let config = EarlyTerminationConfig::MedianStopping { min_trials: 3 };
        let _terminator = create_terminator(&config);
    }

    #[test]
    fn test_create_terminator_successive_halving() {
        let config = EarlyTerminationConfig::SuccessiveHalving {
            reduction_factor: 0.5,
            min_resource: 5,
        };
        let _terminator = create_terminator(&config);
    }
}
