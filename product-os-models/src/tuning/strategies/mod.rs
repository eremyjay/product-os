//! Hyperparameter search strategies.
//!
//! This module defines the [`SearchStrategy`] trait and provides three
//! built-in implementations:
//!
//! - [`GridSearch`] -- exhaustive search over a discrete grid
//! - [`RandomSearch`] -- random sampling from the search space
//! - [`BayesianOptimization`] -- Gaussian process-based Bayesian optimization
//!
//! # Implementing a Custom Strategy
//!
//! ```rust,ignore
//! use product_os_models::tuning::strategies::SearchStrategy;
//! use product_os_models::tuning::search_space::TrialParams;
//! use product_os_models::ModelError;
//! use async_trait::async_trait;
//!
//! struct MyStrategy { /* ... */ }
//!
//! #[async_trait]
//! impl SearchStrategy for MyStrategy {
//!     async fn suggest(&mut self) -> Result<Option<TrialParams>, ModelError> { todo!() }
//!     async fn report(&mut self, params: &TrialParams, metric_value: f64) -> Result<(), ModelError> { todo!() }
//!     fn best(&self) -> Option<(TrialParams, f64)> { todo!() }
//!     fn n_trials(&self) -> usize { todo!() }
//! }
//! ```

pub mod bayesian;
pub mod grid;
pub mod random;

pub use bayesian::{AcquisitionFunction, BayesianOptimization};
pub use grid::GridSearch;
pub use random::RandomSearch;

use super::search_space::TrialParams;
use crate::core::types::ModelError;

/// Trait for hyperparameter search strategies.
///
/// A search strategy iteratively suggests hyperparameter configurations
/// (trials), receives their evaluation results, and tracks the best
/// configuration found so far.
///
/// # Lifecycle
///
/// 1. Call [`suggest`](SearchStrategy::suggest) to get the next trial params.
///    Returns `None` when the strategy has exhausted its budget.
/// 2. Evaluate the model with those params (external to the strategy).
/// 3. Call [`report`](SearchStrategy::report) with the metric value.
/// 4. Repeat until `suggest` returns `None` or early termination fires.
pub trait SearchStrategy: Send + Sync {
    /// Suggest the next set of hyperparameters to evaluate.
    ///
    /// Returns `Ok(None)` when the strategy has no more trials to suggest
    /// (e.g., all grid points exhausted or max trials reached).
    fn suggest(&mut self) -> Result<Option<TrialParams>, ModelError>;

    /// Report the result of evaluating a trial.
    ///
    /// The strategy uses this information to guide future suggestions
    /// (particularly relevant for Bayesian optimization).
    fn report(&mut self, params: &TrialParams, metric_value: f64) -> Result<(), ModelError>;

    /// Get the best parameters and metric value found so far.
    ///
    /// Returns `None` if no trials have been reported yet.
    fn best(&self) -> Option<(TrialParams, f64)>;

    /// Total number of trials completed (i.e., reported).
    fn n_trials(&self) -> usize;
}
