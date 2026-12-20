//! Bayesian optimization strategy.
//!
//! [`BayesianOptimization`] uses a Gaussian process (GP) surrogate model to
//! approximate the objective function and an acquisition function to decide
//! which hyperparameters to evaluate next. This allows the search to
//! intelligently focus on promising regions of the search space.
//!
//! # Gaussian Process
//!
//! The GP uses a squared exponential (RBF) kernel with a noise term:
//!
//! ```text
//! k(x, x') = σ² · exp(-||x - x'||² / (2·l²)) + σ_n² · δ(x, x')
//! ```
//!
//! where `l` is the length scale, `σ²` is the signal variance, and `σ_n²`
//! is the noise variance. All parameters are currently set to fixed defaults.
//!
//! # Acquisition Functions
//!
//! Three acquisition functions are supported:
//!
//! - **Expected Improvement (EI)** -- the expected amount of improvement
//!   over the current best observation. Good default choice.
//! - **Upper Confidence Bound (UCB)** -- balances exploration and exploitation
//!   via a tunable `kappa` parameter. Higher `kappa` = more exploration.
//! - **Probability of Improvement (PI)** -- the probability of improving
//!   over the current best. Simple but can be too greedy.

use rand::rngs::StdRng;
use rand::SeedableRng;

use super::{
    super::search_space::{SearchSpace, TrialParams},
    SearchStrategy,
};
use crate::core::types::ModelError;

/// Acquisition function for Bayesian optimization.
/// Chooses the next trial point: EI, UCB, or PI.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub enum AcquisitionFunction {
    /// Expected Improvement: explores where expected gain is highest.
    ExpectedImprovement,
    /// Upper Confidence Bound: `μ + κ·σ` (higher κ = more exploration).
    UpperConfidenceBound {
        /// Exploration-exploitation trade-off parameter.
        kappa: f64,
    },
    /// Probability of Improvement: probability of beating current best.
    ProbabilityOfImprovement,
}

/// Bayesian optimization search strategy.
///
/// Starts with a configurable number of random exploration trials, then
/// fits a Gaussian process to the observed (encoded_params, metric) pairs
/// and uses the acquisition function to choose the next trial.
pub struct BayesianOptimization {
    /// The search space.
    space: SearchSpace,
    /// Maximum number of trials.
    max_trials: usize,
    /// Observed data points: `(encoded_params, metric_value)`.
    observations: Vec<(Vec<f64>, f64)>,
    /// The acquisition function to use.
    acquisition: AcquisitionFunction,
    /// Whether to minimise the metric.
    minimize: bool,
    /// Number of initial random trials before GP is fitted.
    n_initial_random: usize,
    /// RNG for random exploration and candidate sampling.
    rng: StdRng,
    /// Original (decoded) params for each observation.
    params_history: Vec<TrialParams>,
    /// Number of trials suggested so far.
    n_suggested: usize,
    /// GP kernel length scale.
    length_scale: f64,
    /// GP signal variance.
    signal_variance: f64,
    /// GP noise variance.
    noise_variance: f64,
}

impl BayesianOptimization {
    /// Create a new Bayesian optimization strategy.
    ///
    /// # Arguments
    ///
    /// * `space` -- the search space
    /// * `max_trials` -- total number of trials (including initial random ones)
    /// * `acquisition` -- the acquisition function to use
    /// * `minimize` -- `true` to minimise the objective metric
    /// * `n_initial_random` -- number of initial random exploration trials
    /// * `seed` -- optional RNG seed for reproducibility
    pub fn new(
        space: SearchSpace,
        max_trials: usize,
        acquisition: AcquisitionFunction,
        minimize: bool,
        n_initial_random: usize,
        seed: Option<u64>,
    ) -> Self {
        let rng = match seed {
            Some(s) => StdRng::seed_from_u64(s),
            None => StdRng::from_entropy(),
        };
        Self {
            space,
            max_trials,
            observations: Vec::new(),
            acquisition,
            minimize,
            n_initial_random,
            rng,
            params_history: Vec::new(),
            n_suggested: 0,
            length_scale: 1.0,
            signal_variance: 1.0,
            noise_variance: 0.01,
        }
    }

    /// Set the GP kernel length scale.
    pub fn set_length_scale(&mut self, length_scale: f64) {
        self.length_scale = length_scale;
    }

    /// Set the GP signal variance.
    pub fn set_signal_variance(&mut self, signal_variance: f64) {
        self.signal_variance = signal_variance;
    }

    /// Set the GP noise variance.
    pub fn set_noise_variance(&mut self, noise_variance: f64) {
        self.noise_variance = noise_variance;
    }

    /// Compute the RBF kernel between two points.
    fn kernel(&self, x1: &[f64], x2: &[f64]) -> f64 {
        let sq_dist: f64 = x1.iter().zip(x2.iter()).map(|(a, b)| (a - b).powi(2)).sum();
        self.signal_variance * (-sq_dist / (2.0 * self.length_scale.powi(2))).exp()
    }

    /// Build the kernel matrix K for the current observations.
    fn build_kernel_matrix(&self) -> Vec<Vec<f64>> {
        let n = self.observations.len();
        let mut k = vec![vec![0.0; n]; n];
        for i in 0..n {
            for j in 0..n {
                k[i][j] = self.kernel(&self.observations[i].0, &self.observations[j].0);
                if i == j {
                    k[i][j] += self.noise_variance;
                }
            }
        }
        k
    }

    /// Compute GP posterior mean and variance at a candidate point.
    ///
    /// Returns `(mean, variance)`.
    fn gp_predict(&self, x: &[f64], k_matrix_inv: &[Vec<f64>]) -> (f64, f64) {
        let n = self.observations.len();
        if n == 0 {
            return (0.0, self.signal_variance);
        }

        // k_star: kernel between candidate and each observation
        let k_star: Vec<f64> = self
            .observations
            .iter()
            .map(|(xi, _)| self.kernel(x, xi))
            .collect();

        // y vector
        let y: Vec<f64> = self.observations.iter().map(|(_, yi)| *yi).collect();

        // mean = k_star^T · K^{-1} · y
        let mut mean = 0.0;
        for i in 0..n {
            let mut alpha_i = 0.0;
            for j in 0..n {
                alpha_i += k_matrix_inv[i][j] * y[j];
            }
            mean += k_star[i] * alpha_i;
        }

        // variance = k(x, x) - k_star^T · K^{-1} · k_star
        let k_xx = self.signal_variance + self.noise_variance;
        let mut var_reduction = 0.0;
        for i in 0..n {
            let mut v_i = 0.0;
            for j in 0..n {
                v_i += k_matrix_inv[i][j] * k_star[j];
            }
            var_reduction += k_star[i] * v_i;
        }
        let variance = (k_xx - var_reduction).max(1e-10);

        (mean, variance)
    }

    /// Evaluate the acquisition function at a point.
    fn acquisition_value(&self, mean: f64, variance: f64) -> f64 {
        let sigma = variance.sqrt();
        if sigma < 1e-10 {
            return 0.0;
        }

        let best_y = if self.minimize {
            self.observations
                .iter()
                .map(|(_, y)| *y)
                .fold(f64::INFINITY, f64::min)
        } else {
            self.observations
                .iter()
                .map(|(_, y)| *y)
                .fold(f64::NEG_INFINITY, f64::max)
        };

        match &self.acquisition {
            AcquisitionFunction::ExpectedImprovement => {
                let z = if self.minimize {
                    (best_y - mean) / sigma
                } else {
                    (mean - best_y) / sigma
                };
                // EI = σ · (z · Φ(z) + φ(z))
                sigma * (z * std_normal_cdf(z) + std_normal_pdf(z))
            }
            AcquisitionFunction::UpperConfidenceBound { kappa } => {
                if self.minimize {
                    // For minimisation, we want low mean and high uncertainty.
                    -(mean - kappa * sigma)
                } else {
                    mean + kappa * sigma
                }
            }
            AcquisitionFunction::ProbabilityOfImprovement => {
                let z = if self.minimize {
                    (best_y - mean) / sigma
                } else {
                    (mean - best_y) / sigma
                };
                std_normal_cdf(z)
            }
        }
    }

    /// Find the candidate with the highest acquisition value by sampling.
    fn optimise_acquisition(&mut self, k_matrix_inv: &[Vec<f64>]) -> TrialParams {
        let n_candidates = 200.max(20 * self.space.n_dims());
        let mut best_value = f64::NEG_INFINITY;
        let mut best_params = self.space.sample_random(&mut self.rng);

        for _ in 0..n_candidates {
            let candidate = self.space.sample_random(&mut self.rng);
            let encoded = self.space.encode(&candidate);
            let (mean, variance) = self.gp_predict(&encoded, k_matrix_inv);
            let acq = self.acquisition_value(mean, variance);
            if acq > best_value {
                best_value = acq;
                best_params = candidate;
            }
        }

        best_params
    }
}

impl SearchStrategy for BayesianOptimization {
    fn suggest(&mut self) -> Result<Option<TrialParams>, ModelError> {
        if self.n_suggested >= self.max_trials {
            return Ok(None);
        }
        self.n_suggested += 1;

        // Initial random exploration phase.
        if self.observations.len() < self.n_initial_random {
            let params = self.space.sample_random(&mut self.rng);
            return Ok(Some(params));
        }

        // Build GP and optimise acquisition.
        let k_matrix = self.build_kernel_matrix();
        let k_inv = match invert_matrix(&k_matrix) {
            Some(inv) => inv,
            None => {
                // Fallback to random if matrix is singular.
                let params = self.space.sample_random(&mut self.rng);
                return Ok(Some(params));
            }
        };

        let params = self.optimise_acquisition(&k_inv);
        Ok(Some(params))
    }

    fn report(&mut self, params: &TrialParams, metric_value: f64) -> Result<(), ModelError> {
        let encoded = self.space.encode(params);
        self.observations.push((encoded, metric_value));
        self.params_history.push(params.clone());
        Ok(())
    }

    fn best(&self) -> Option<(TrialParams, f64)> {
        if self.observations.is_empty() {
            return None;
        }
        let best_idx = if self.minimize {
            self.observations
                .iter()
                .enumerate()
                .min_by(|a, b| {
                    a.1 .1
                        .partial_cmp(&b.1 .1)
                        .unwrap_or(std::cmp::Ordering::Equal)
                })
                .map(|(i, _)| i)
        } else {
            self.observations
                .iter()
                .enumerate()
                .max_by(|a, b| {
                    a.1 .1
                        .partial_cmp(&b.1 .1)
                        .unwrap_or(std::cmp::Ordering::Equal)
                })
                .map(|(i, _)| i)
        };
        best_idx.map(|i| (self.params_history[i].clone(), self.observations[i].1))
    }

    fn n_trials(&self) -> usize {
        self.observations.len()
    }
}

// ---------------------------------------------------------------------------
// Math utilities
// ---------------------------------------------------------------------------

/// Standard normal probability density function.
fn std_normal_pdf(x: f64) -> f64 {
    (-0.5 * x * x).exp() / (2.0 * std::f64::consts::PI).sqrt()
}

/// Standard normal cumulative distribution function (approximation).
///
/// Uses the Abramowitz and Stegun approximation (equation 7.1.26),
/// which is accurate to ~1.5e-7.
fn std_normal_cdf(x: f64) -> f64 {
    // Handle extreme values
    if x < -8.0 {
        return 0.0;
    }
    if x > 8.0 {
        return 1.0;
    }

    let t = 1.0 / (1.0 + 0.2316419 * x.abs());
    let d = 0.3989422804014327; // 1/sqrt(2*pi)
    let p = d * (-x * x / 2.0).exp();
    let coeffs = [
        0.319381530,
        -0.356563782,
        1.781477937,
        -1.821255978,
        1.330274429,
    ];
    let poly =
        t * (coeffs[0] + t * (coeffs[1] + t * (coeffs[2] + t * (coeffs[3] + t * coeffs[4]))));
    if x >= 0.0 {
        1.0 - p * poly
    } else {
        p * poly
    }
}

/// Invert a symmetric positive-definite matrix using Cholesky decomposition.
///
/// Returns `None` if the matrix is not positive-definite (singular).
fn invert_matrix(matrix: &[Vec<f64>]) -> Option<Vec<Vec<f64>>> {
    let n = matrix.len();
    if n == 0 {
        return Some(vec![]);
    }

    // Cholesky decomposition: A = L * L^T
    let mut l = vec![vec![0.0; n]; n];
    for i in 0..n {
        for j in 0..=i {
            let mut sum = 0.0;
            for k in 0..j {
                sum += l[i][k] * l[j][k];
            }
            if i == j {
                let diag = matrix[i][i] - sum;
                if diag <= 0.0 {
                    return None; // Not positive definite
                }
                l[i][j] = diag.sqrt();
            } else {
                l[i][j] = (matrix[i][j] - sum) / l[j][j];
            }
        }
    }

    // Invert L (lower triangular): solve L * L_inv = I column by column.
    // For i > j: L_inv[i][j] = -(1/L[i][i]) * sum_{k=j}^{i-1} L[i][k] * L_inv[k][j]
    let mut l_inv = vec![vec![0.0; n]; n];
    for j in 0..n {
        l_inv[j][j] = 1.0 / l[j][j];
        for i in (j + 1)..n {
            let mut sum = 0.0;
            for k in j..i {
                sum += l[i][k] * l_inv[k][j];
            }
            l_inv[i][j] = -sum / l[i][i];
        }
    }

    // A^{-1} = (L^T)^{-1} * L^{-1} = L_inv^T * L_inv
    let mut result = vec![vec![0.0; n]; n];
    for i in 0..n {
        for j in 0..n {
            let mut sum = 0.0;
            for k in 0..n {
                sum += l_inv[k][i] * l_inv[k][j];
            }
            result[i][j] = sum;
        }
    }

    Some(result)
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tuning::search_space::{DimensionType, SearchDimension};

    fn simple_space() -> SearchSpace {
        SearchSpace {
            dimensions: vec![SearchDimension {
                name: "x".to_string(),
                dim_type: DimensionType::Continuous {
                    min: -5.0,
                    max: 5.0,
                    log_scale: false,
                },
            }],
        }
    }

    fn two_dim_space() -> SearchSpace {
        SearchSpace {
            dimensions: vec![
                SearchDimension {
                    name: "x".to_string(),
                    dim_type: DimensionType::Continuous {
                        min: -3.0,
                        max: 3.0,
                        log_scale: false,
                    },
                },
                SearchDimension {
                    name: "y".to_string(),
                    dim_type: DimensionType::Continuous {
                        min: -3.0,
                        max: 3.0,
                        log_scale: false,
                    },
                },
            ],
        }
    }

    #[test]
    fn test_bayesian_respects_max_trials() {
        let mut bo = BayesianOptimization::new(
            simple_space(),
            10,
            AcquisitionFunction::ExpectedImprovement,
            true,
            3,
            Some(42),
        );

        let mut count = 0;
        while let Some(params) = bo.suggest().unwrap() {
            let x = params["x"].as_f64().unwrap();
            bo.report(&params, x * x).unwrap();
            count += 1;
        }
        assert_eq!(count, 10);
        assert_eq!(bo.n_trials(), 10);
    }

    #[test]
    fn test_bayesian_converges_to_minimum() {
        // Optimise f(x) = (x - 1)^2 which has minimum at x = 1.
        let mut bo = BayesianOptimization::new(
            simple_space(),
            30,
            AcquisitionFunction::ExpectedImprovement,
            true,
            5,
            Some(42),
        );

        while let Some(params) = bo.suggest().unwrap() {
            let x = params["x"].as_f64().unwrap();
            let metric = (x - 1.0).powi(2);
            bo.report(&params, metric).unwrap();
        }

        let (best_params, best_metric) = bo.best().unwrap();
        let best_x = best_params["x"].as_f64().unwrap();
        // Should be close to x=1 (metric close to 0).
        assert!(
            best_metric < 1.0,
            "Expected metric < 1.0, got {}. best_x={}",
            best_metric,
            best_x,
        );
    }

    #[test]
    fn test_bayesian_ucb() {
        let mut bo = BayesianOptimization::new(
            simple_space(),
            15,
            AcquisitionFunction::UpperConfidenceBound { kappa: 2.0 },
            true,
            3,
            Some(42),
        );

        while let Some(params) = bo.suggest().unwrap() {
            let x = params["x"].as_f64().unwrap();
            bo.report(&params, x * x).unwrap();
        }

        assert_eq!(bo.n_trials(), 15);
        let (_, best_metric) = bo.best().unwrap();
        assert!(best_metric < 5.0);
    }

    #[test]
    fn test_bayesian_pi() {
        let mut bo = BayesianOptimization::new(
            simple_space(),
            15,
            AcquisitionFunction::ProbabilityOfImprovement,
            true,
            3,
            Some(42),
        );

        while let Some(params) = bo.suggest().unwrap() {
            let x = params["x"].as_f64().unwrap();
            bo.report(&params, x * x).unwrap();
        }

        assert_eq!(bo.n_trials(), 15);
        assert!(bo.best().is_some());
    }

    #[test]
    fn test_bayesian_maximize() {
        // Maximise f(x) = -(x^2) which has maximum at x=0 with value 0.
        let mut bo = BayesianOptimization::new(
            simple_space(),
            20,
            AcquisitionFunction::ExpectedImprovement,
            false,
            5,
            Some(42),
        );

        while let Some(params) = bo.suggest().unwrap() {
            let x = params["x"].as_f64().unwrap();
            bo.report(&params, -(x * x)).unwrap();
        }

        let (_, best_metric) = bo.best().unwrap();
        // Best should be close to 0 (the maximum of -x^2).
        assert!(
            best_metric > -5.0,
            "Expected metric > -5.0, got {}",
            best_metric
        );
    }

    #[test]
    fn test_bayesian_2d() {
        // Optimise f(x, y) = (x-1)^2 + (y+1)^2; minimum at (1, -1).
        let mut bo = BayesianOptimization::new(
            two_dim_space(),
            30,
            AcquisitionFunction::ExpectedImprovement,
            true,
            8,
            Some(42),
        );

        while let Some(params) = bo.suggest().unwrap() {
            let x = params["x"].as_f64().unwrap();
            let y = params["y"].as_f64().unwrap();
            let metric = (x - 1.0).powi(2) + (y + 1.0).powi(2);
            bo.report(&params, metric).unwrap();
        }

        let (_, best_metric) = bo.best().unwrap();
        assert!(
            best_metric < 3.0,
            "Expected metric < 3.0, got {}",
            best_metric
        );
    }

    #[test]
    fn test_no_trials_best_none() {
        let bo = BayesianOptimization::new(
            simple_space(),
            10,
            AcquisitionFunction::ExpectedImprovement,
            true,
            3,
            Some(42),
        );
        assert!(bo.best().is_none());
    }

    #[test]
    fn test_std_normal_pdf() {
        assert!((std_normal_pdf(0.0) - 0.3989422804014327).abs() < 1e-10);
    }

    #[test]
    fn test_std_normal_cdf() {
        assert!((std_normal_cdf(0.0) - 0.5).abs() < 1e-5);
        assert!(std_normal_cdf(-10.0) < 1e-6);
        assert!(std_normal_cdf(10.0) > 1.0 - 1e-6);
    }

    #[test]
    fn test_invert_matrix_identity() {
        let m = vec![vec![1.0, 0.0], vec![0.0, 1.0]];
        let inv = invert_matrix(&m).unwrap();
        assert!((inv[0][0] - 1.0).abs() < 1e-10);
        assert!((inv[1][1] - 1.0).abs() < 1e-10);
        assert!(inv[0][1].abs() < 1e-10);
        assert!(inv[1][0].abs() < 1e-10);
    }

    #[test]
    fn test_invert_matrix_2x2() {
        let m = vec![vec![2.0, 1.0], vec![1.0, 3.0]];
        let inv = invert_matrix(&m).unwrap();
        // Verify M * M^{-1} ≈ I
        for i in 0..2 {
            for j in 0..2 {
                let mut sum = 0.0;
                for k in 0..2 {
                    sum += m[i][k] * inv[k][j];
                }
                let expected = if i == j { 1.0 } else { 0.0 };
                assert!(
                    (sum - expected).abs() < 1e-10,
                    "M*M^-1 [{},{}] = {} (expected {})",
                    i,
                    j,
                    sum,
                    expected
                );
            }
        }
    }

    #[test]
    fn test_acquisition_serialization() {
        let acq = AcquisitionFunction::UpperConfidenceBound { kappa: 2.5 };
        let json = serde_json::to_string(&acq).unwrap();
        let de: AcquisitionFunction = serde_json::from_str(&json).unwrap();
        if let AcquisitionFunction::UpperConfidenceBound { kappa } = de {
            assert!((kappa - 2.5).abs() < 1e-10);
        } else {
            unreachable!("Expected UCB");
        }
    }
}
