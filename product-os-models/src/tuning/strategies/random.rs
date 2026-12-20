//! Random search strategy.
//!
//! [`RandomSearch`] samples hyperparameters randomly from the search space
//! for a fixed number of trials. This is often more efficient than grid
//! search for high-dimensional spaces because it does not suffer from the
//! curse of dimensionality.
//!
//! # Reference
//!
//! Bergstra & Bengio (2012). *Random Search for Hyper-Parameter Optimization*.
//! JMLR 13: 281-305.
//!
//! # Example
//!
//! ```rust
//! use product_os_models::tuning::search_space::{SearchSpace, SearchDimension, DimensionType};
//! use product_os_models::tuning::strategies::{RandomSearch, SearchStrategy};
//!
//! let space = SearchSpace {
//!     dimensions: vec![
//!         SearchDimension {
//!             name: "x".to_string(),
//!             dim_type: DimensionType::Continuous { min: 0.0, max: 1.0, log_scale: false },
//!         },
//!     ],
//! };
//! let mut search = RandomSearch::new(space, 5, true, Some(42));
//!
//! while let Some(params) = search.suggest().unwrap() {
//!     let metric = params["x"].as_f64().unwrap().powi(2); // f(x) = x^2
//!     search.report(&params, metric).unwrap();
//! }
//!
//! assert_eq!(search.n_trials(), 5);
//! assert!(search.best().is_some());
//! ```

use rand::rngs::StdRng;
use rand::SeedableRng;

use super::{
    super::search_space::{SearchSpace, TrialParams},
    SearchStrategy,
};
use crate::core::types::ModelError;

/// Random search strategy.
///
/// Randomly samples from the search space for a configurable number
/// of trials. Uses a seedable RNG for reproducibility.
pub struct RandomSearch {
    /// The search space to sample from.
    space: SearchSpace,
    /// Maximum number of trials to run.
    max_trials: usize,
    /// The random number generator.
    rng: StdRng,
    /// Completed trial results.
    results: Vec<(TrialParams, f64)>,
    /// Whether to minimise the metric.
    minimize: bool,
    /// Number of trials suggested so far (may be > results.len() if
    /// the most recent trial has not been reported yet).
    n_suggested: usize,
}

impl RandomSearch {
    /// Create a new random search.
    ///
    /// # Arguments
    ///
    /// * `space` -- the search space to sample from
    /// * `max_trials` -- maximum number of trials
    /// * `minimize` -- `true` to select the trial with the lowest metric
    /// * `seed` -- optional RNG seed for reproducibility
    pub fn new(space: SearchSpace, max_trials: usize, minimize: bool, seed: Option<u64>) -> Self {
        let rng = match seed {
            Some(s) => StdRng::seed_from_u64(s),
            None => StdRng::from_entropy(),
        };
        Self {
            space,
            max_trials,
            rng,
            results: Vec::new(),
            minimize,
            n_suggested: 0,
        }
    }

    /// Returns the maximum number of trials this search will run.
    pub fn max_trials(&self) -> usize {
        self.max_trials
    }
}

impl SearchStrategy for RandomSearch {
    fn suggest(&mut self) -> Result<Option<TrialParams>, ModelError> {
        if self.n_suggested >= self.max_trials {
            return Ok(None);
        }
        let params = self.space.sample_random(&mut self.rng);
        self.n_suggested += 1;
        Ok(Some(params))
    }

    fn report(&mut self, params: &TrialParams, metric_value: f64) -> Result<(), ModelError> {
        self.results.push((params.clone(), metric_value));
        Ok(())
    }

    fn best(&self) -> Option<(TrialParams, f64)> {
        if self.results.is_empty() {
            return None;
        }
        let best = if self.minimize {
            self.results
                .iter()
                .min_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal))
        } else {
            self.results
                .iter()
                .max_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal))
        };
        best.map(|(p, v)| (p.clone(), *v))
    }

    fn n_trials(&self) -> usize {
        self.results.len()
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tuning::search_space::{DimensionType, SearchDimension};

    fn make_space() -> SearchSpace {
        SearchSpace {
            dimensions: vec![
                SearchDimension {
                    name: "x".to_string(),
                    dim_type: DimensionType::Continuous {
                        min: -5.0,
                        max: 5.0,
                        log_scale: false,
                    },
                },
                SearchDimension {
                    name: "y".to_string(),
                    dim_type: DimensionType::Integer {
                        min: 1,
                        max: 10,
                        log_scale: false,
                    },
                },
            ],
        }
    }

    #[test]
    fn test_random_search_respects_max_trials() {
        let mut search = RandomSearch::new(make_space(), 20, true, Some(42));
        let mut count = 0;
        while let Some(params) = search.suggest().unwrap() {
            search.report(&params, count as f64).unwrap();
            count += 1;
        }
        assert_eq!(count, 20);
        assert_eq!(search.n_trials(), 20);
    }

    #[test]
    fn test_random_search_params_in_bounds() {
        let mut search = RandomSearch::new(make_space(), 100, true, Some(123));
        while let Some(params) = search.suggest().unwrap() {
            let x = params["x"].as_f64().unwrap();
            assert!(x >= -5.0 && x <= 5.0, "x={} out of range", x);

            let y = params["y"].as_i64().unwrap();
            assert!(y >= 1 && y <= 10, "y={} out of range", y);

            search.report(&params, x * x + y as f64).unwrap();
        }
    }

    #[test]
    fn test_random_search_deterministic_with_seed() {
        let space = make_space();
        let mut s1 = RandomSearch::new(space.clone(), 5, true, Some(42));
        let mut s2 = RandomSearch::new(space, 5, true, Some(42));

        for _ in 0..5 {
            let p1 = s1.suggest().unwrap().unwrap();
            let p2 = s2.suggest().unwrap().unwrap();
            assert_eq!(p1, p2);
            s1.report(&p1, 0.0).unwrap();
            s2.report(&p2, 0.0).unwrap();
        }
    }

    #[test]
    fn test_random_search_best() {
        let mut search = RandomSearch::new(make_space(), 10, true, Some(99));
        let mut trial = 0;
        while let Some(params) = search.suggest().unwrap() {
            let metric = if trial == 5 { -100.0 } else { 10.0 };
            search.report(&params, metric).unwrap();
            trial += 1;
        }
        let (_, best_metric) = search.best().unwrap();
        assert!((best_metric - (-100.0)).abs() < 1e-9);
    }

    #[test]
    fn test_random_search_no_results_best_none() {
        let search = RandomSearch::new(make_space(), 10, true, Some(42));
        assert!(search.best().is_none());
    }
}
