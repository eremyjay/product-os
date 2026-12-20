//! Grid search strategy.
//!
//! [`GridSearch`] exhaustively tries every combination of hyperparameter
//! values from a pre-generated grid. This is the simplest strategy and
//! guarantees that no combination is missed, but scales poorly with the
//! number of dimensions (exponential growth).
//!
//! # Example
//!
//! ```rust
//! use std::collections::HashMap;
//! use product_os_models::tuning::search_space::{SearchSpace, SearchDimension, DimensionType};
//! use product_os_models::tuning::strategies::{GridSearch, SearchStrategy};
//!
//! let space = SearchSpace {
//!     dimensions: vec![
//!         SearchDimension {
//!             name: "x".to_string(),
//!             dim_type: DimensionType::Continuous { min: 0.0, max: 1.0, log_scale: false },
//!         },
//!     ],
//! };
//! let mut steps = HashMap::new();
//! steps.insert("x".to_string(), 3);
//! let mut grid = GridSearch::new(space, steps, true);
//!
//! // Suggest returns each grid point in order.
//! let p1 = grid.suggest().unwrap().unwrap();
//! grid.report(&p1, 0.5).unwrap();
//!
//! let p2 = grid.suggest().unwrap().unwrap();
//! grid.report(&p2, 0.3).unwrap();
//!
//! let p3 = grid.suggest().unwrap().unwrap();
//! grid.report(&p3, 0.8).unwrap();
//!
//! // All 3 grid points exhausted.
//! assert!(grid.suggest().unwrap().is_none());
//!
//! // Best is the one with lowest metric (minimize=true).
//! let (best_params, best_metric) = grid.best().unwrap();
//! assert!((best_metric - 0.3).abs() < 1e-9);
//! ```

use std::collections::HashMap;

use super::{
    super::search_space::{SearchSpace, TrialParams},
    SearchStrategy,
};
use crate::core::types::ModelError;

/// Exhaustive grid search strategy.
///
/// Pre-generates all combinations of discrete parameter values from the
/// search space and returns them one at a time via [`suggest`](SearchStrategy::suggest).
pub struct GridSearch {
    /// The search space definition (retained for introspection and serialization).
    #[allow(dead_code)]
    space: SearchSpace,
    /// Pre-generated grid points.
    grid_points: Vec<TrialParams>,
    /// Index of the next grid point to suggest.
    current_index: usize,
    /// Completed trial results: `(params, metric_value)`.
    results: Vec<(TrialParams, f64)>,
    /// Whether to minimise (`true`) or maximise (`false`) the metric.
    minimize: bool,
}

impl GridSearch {
    /// Create a new grid search over the given space.
    ///
    /// # Arguments
    ///
    /// * `space` -- the search space to explore
    /// * `steps_per_dim` -- number of grid points per dimension
    /// * `minimize` -- `true` to select the trial with the lowest metric
    pub fn new(space: SearchSpace, steps_per_dim: HashMap<String, usize>, minimize: bool) -> Self {
        let grid_points = space.grid_points(&steps_per_dim);
        Self {
            space,
            grid_points,
            current_index: 0,
            results: Vec::new(),
            minimize,
        }
    }

    /// Returns the total number of grid points that will be explored.
    pub fn total_points(&self) -> usize {
        self.grid_points.len()
    }
}

impl SearchStrategy for GridSearch {
    fn suggest(&mut self) -> Result<Option<TrialParams>, ModelError> {
        if self.current_index >= self.grid_points.len() {
            return Ok(None);
        }
        let params = self.grid_points[self.current_index].clone();
        self.current_index += 1;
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

    fn two_dim_space() -> SearchSpace {
        SearchSpace {
            dimensions: vec![
                SearchDimension {
                    name: "a".to_string(),
                    dim_type: DimensionType::Integer {
                        min: 1,
                        max: 3,
                        log_scale: false,
                    },
                },
                SearchDimension {
                    name: "b".to_string(),
                    dim_type: DimensionType::Categorical {
                        values: vec![
                            serde_json::json!("x"),
                            serde_json::json!("y"),
                            serde_json::json!("z"),
                        ],
                    },
                },
            ],
        }
    }

    #[test]
    fn test_grid_search_exhaustive() {
        let space = two_dim_space();
        let mut steps = HashMap::new();
        steps.insert("a".to_string(), 3);
        let mut grid = GridSearch::new(space, steps, true);

        // 3 values for `a` x 3 categories for `b` = 9 total
        assert_eq!(grid.total_points(), 9);

        let mut count = 0;
        while let Some(params) = grid.suggest().unwrap() {
            grid.report(&params, count as f64).unwrap();
            count += 1;
        }
        assert_eq!(count, 9);
        assert_eq!(grid.n_trials(), 9);
    }

    #[test]
    fn test_grid_search_best_minimize() {
        let space = two_dim_space();
        let mut steps = HashMap::new();
        steps.insert("a".to_string(), 3);
        let mut grid = GridSearch::new(space, steps, true);

        let mut trial = 0;
        while let Some(params) = grid.suggest().unwrap() {
            let metric = if trial == 4 { 0.1 } else { 1.0 };
            grid.report(&params, metric).unwrap();
            trial += 1;
        }

        let (_, best_metric) = grid.best().unwrap();
        assert!((best_metric - 0.1).abs() < 1e-9);
    }

    #[test]
    fn test_grid_search_best_maximize() {
        let space = two_dim_space();
        let mut steps = HashMap::new();
        steps.insert("a".to_string(), 3);
        let mut grid = GridSearch::new(space, steps, false);

        let mut trial = 0;
        while let Some(params) = grid.suggest().unwrap() {
            let metric = if trial == 4 { 99.0 } else { 1.0 };
            grid.report(&params, metric).unwrap();
            trial += 1;
        }

        let (_, best_metric) = grid.best().unwrap();
        assert!((best_metric - 99.0).abs() < 1e-9);
    }

    #[test]
    fn test_grid_search_no_trials_best_is_none() {
        let space = two_dim_space();
        let steps = HashMap::new();
        let grid = GridSearch::new(space, steps, true);
        assert!(grid.best().is_none());
    }
}
