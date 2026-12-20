//! Hyperparameter tuning: grid search, random search, and Bayesian optimization.
//!
//! This module provides automated hyperparameter optimization for any model
//! that implements the [`Trainable`](crate::Trainable) trait. It supports three
//! search strategies:
//!
//! - **Grid search** -- exhaustive exploration of a discrete parameter grid
//! - **Random search** -- random sampling from parameter distributions
//! - **Bayesian optimization** -- intelligent search using a Gaussian process
//!   surrogate and acquisition functions (EI, UCB, PI)
//!
//! Tuning jobs integrate with the experiment tracking system: each tuning
//! session creates an experiment, and each trial is logged as a separate run
//! with its hyperparameters and metrics.
//!
//! # Module Structure
//!
//! | Module | Description |
//! |--------|-------------|
//! | `search_space` | Search space definition (`SearchSpace`, `SearchDimension`, `DimensionType`) |
//! | `strategies` | Search strategy trait and implementations (grid, random, Bayesian) |
//! | `early_termination` | Early stopping policies (median stopping, successive halving) |
//! | `tuning_job` | Top-level orchestrator (`TuningJob`, `TuningConfig`, `TuningResult`) |
//!
//! # Quick Start
//!
//! ```rust
//! use product_os_models::tuning::search_space::{SearchSpace, SearchDimension, DimensionType};
//! use product_os_models::tuning::strategies::{RandomSearch, SearchStrategy};
//!
//! let space = SearchSpace {
//!     dimensions: vec![
//!         SearchDimension {
//!             name: "learning_rate".to_string(),
//!             dim_type: DimensionType::Continuous {
//!                 min: 0.0001,
//!                 max: 0.1,
//!                 log_scale: true,
//!             },
//!         },
//!         SearchDimension {
//!             name: "n_estimators".to_string(),
//!             dim_type: DimensionType::Integer {
//!                 min: 10,
//!                 max: 200,
//!                 log_scale: false,
//!             },
//!         },
//!     ],
//! };
//!
//! let mut search = RandomSearch::new(space, 20, true, Some(42));
//!
//! // Simulate tuning loop
//! while let Some(params) = search.suggest().unwrap() {
//!     let lr = params["learning_rate"].as_f64().unwrap();
//!     let n = params["n_estimators"].as_i64().unwrap();
//!     let fake_loss = (lr - 0.01).powi(2) + (n as f64 - 100.0).powi(2) / 10000.0;
//!     search.report(&params, fake_loss).unwrap();
//! }
//!
//! let (best_params, best_loss) = search.best().unwrap();
//! assert!(best_loss < 1.0);
//! ```

pub mod early_termination;
pub mod search_space;
pub mod strategies;
pub mod tuning_job;

// Convenience re-exports for the most commonly used types.
pub use early_termination::{EarlyTerminationConfig, EarlyTerminator};
pub use search_space::{DimensionType, SearchDimension, SearchSpace, TrialParams};
pub use strategies::{
    AcquisitionFunction, BayesianOptimization, GridSearch, RandomSearch, SearchStrategy,
};
pub use tuning_job::{StrategyType, TrialResult, TuningConfig, TuningJob, TuningResult};
