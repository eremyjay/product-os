//! Search space definition for hyperparameter tuning.
//!
//! A [`SearchSpace`] describes the set of hyperparameters to explore during
//! tuning. Each dimension can be continuous (float), integer, or categorical,
//! and continuous/integer dimensions support optional log-scale sampling.
//!
//! # Examples
//!
//! ```rust
//! use product_os_models::tuning::search_space::{SearchSpace, SearchDimension, DimensionType};
//!
//! let space = SearchSpace {
//!     dimensions: vec![
//!         SearchDimension {
//!             name: "learning_rate".to_string(),
//!             dim_type: DimensionType::Continuous { min: 0.0001, max: 1.0, log_scale: true },
//!         },
//!         SearchDimension {
//!             name: "n_layers".to_string(),
//!             dim_type: DimensionType::Integer { min: 1, max: 5, log_scale: false },
//!         },
//!         SearchDimension {
//!             name: "optimizer".to_string(),
//!             dim_type: DimensionType::Categorical {
//!                 values: vec![
//!                     serde_json::json!("sgd"),
//!                     serde_json::json!("adam"),
//!                 ],
//!             },
//!         },
//!     ],
//! };
//! assert_eq!(space.dimensions.len(), 3);
//! ```

use std::collections::HashMap;

use rand::Rng;
use serde::{Deserialize, Serialize};

/// A single point in the search space mapping parameter names to JSON values.
pub type TrialParams = HashMap<String, serde_json::Value>;

/// A hyperparameter search space composed of one or more dimensions.
///
/// The search space defines the boundaries and types of hyperparameters
/// that a search strategy will explore.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SearchSpace {
    /// The dimensions (hyperparameters) that make up this search space.
    pub dimensions: Vec<SearchDimension>,
}

/// A single hyperparameter dimension within a search space.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SearchDimension {
    /// The name of the hyperparameter (e.g., `"learning_rate"`).
    pub name: String,
    /// The type and range of this dimension.
    pub dim_type: DimensionType,
}

/// The type and range of a hyperparameter dimension.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum DimensionType {
    /// Continuous floating-point range.
    ///
    /// When `log_scale` is `true`, values are sampled uniformly in log-space
    /// (i.e., the logarithm of the value is uniformly distributed).
    Continuous {
        /// Minimum value (inclusive).
        min: f64,
        /// Maximum value (inclusive).
        max: f64,
        /// Whether to sample in log-space.
        log_scale: bool,
    },
    /// Integer range.
    ///
    /// When `log_scale` is `true`, values are sampled uniformly in log-space
    /// and then rounded to the nearest integer.
    Integer {
        /// Minimum value (inclusive).
        min: i64,
        /// Maximum value (inclusive).
        max: i64,
        /// Whether to sample in log-space.
        log_scale: bool,
    },
    /// Categorical choices from a fixed set of JSON values.
    Categorical {
        /// The set of possible values.
        values: Vec<serde_json::Value>,
    },
}

impl SearchSpace {
    /// Generate all grid points for an exhaustive search.
    ///
    /// For each dimension the caller specifies the number of discrete steps.
    /// Continuous and integer dimensions are subdivided into `steps` evenly
    /// spaced values; categorical dimensions use all their values regardless
    /// of the step count.
    ///
    /// # Arguments
    ///
    /// * `steps_per_dim` -- mapping from dimension name to the number of
    ///   grid points along that dimension. Dimensions not present in the map
    ///   default to 3.
    ///
    /// # Returns
    ///
    /// A vector of [`TrialParams`], one for each combination of grid values.
    pub fn grid_points(&self, steps_per_dim: &HashMap<String, usize>) -> Vec<TrialParams> {
        let mut dim_values: Vec<(&str, Vec<serde_json::Value>)> = Vec::new();

        for dim in &self.dimensions {
            let steps = steps_per_dim.get(&dim.name).copied().unwrap_or(3);
            let values = dim.dim_type.grid_values(steps);
            dim_values.push((&dim.name, values));
        }

        // Cartesian product of all dimension values.
        let mut result: Vec<TrialParams> = vec![HashMap::new()];
        for (name, values) in &dim_values {
            let mut next = Vec::with_capacity(result.len() * values.len());
            for existing in &result {
                for val in values {
                    let mut params = existing.clone();
                    params.insert(name.to_string(), val.clone());
                    next.push(params);
                }
            }
            result = next;
        }

        result
    }

    /// Sample a single random point from the search space.
    ///
    /// Each dimension is sampled independently according to its type:
    /// - Continuous: uniform (or log-uniform) in `[min, max]`
    /// - Integer: uniform (or log-uniform, rounded) in `[min, max]`
    /// - Categorical: uniform random choice
    pub fn sample_random(&self, rng: &mut impl Rng) -> TrialParams {
        let mut params = HashMap::new();
        for dim in &self.dimensions {
            let value = dim.dim_type.sample(rng);
            params.insert(dim.name.clone(), value);
        }
        params
    }

    /// Return the number of dimensions in this search space.
    pub fn n_dims(&self) -> usize {
        self.dimensions.len()
    }

    /// Encode a [`TrialParams`] as a vector of floats for numerical methods.
    ///
    /// Continuous and integer values are mapped to their float representations;
    /// log-scale dimensions are encoded in log-space. Categorical values are
    /// encoded as their index in the `values` list.
    pub fn encode(&self, params: &TrialParams) -> Vec<f64> {
        let mut encoded = Vec::with_capacity(self.dimensions.len());
        for dim in &self.dimensions {
            let value = params.get(&dim.name);
            encoded.push(dim.dim_type.encode(value));
        }
        encoded
    }

    /// Decode a float vector back into [`TrialParams`].
    ///
    /// This is the inverse of [`encode`](Self::encode). Values are clamped to
    /// their respective ranges.
    pub fn decode(&self, encoded: &[f64]) -> TrialParams {
        let mut params = HashMap::new();
        for (i, dim) in self.dimensions.iter().enumerate() {
            let value = dim.dim_type.decode(encoded.get(i).copied().unwrap_or(0.0));
            params.insert(dim.name.clone(), value);
        }
        params
    }
}

impl DimensionType {
    /// Generate evenly spaced grid values for this dimension.
    fn grid_values(&self, steps: usize) -> Vec<serde_json::Value> {
        match self {
            DimensionType::Continuous {
                min,
                max,
                log_scale,
            } => {
                let steps = steps.max(2);
                let mut values = Vec::with_capacity(steps);
                if *log_scale {
                    let log_min = min.ln();
                    let log_max = max.ln();
                    for i in 0..steps {
                        let t = i as f64 / (steps - 1) as f64;
                        let v = (log_min + t * (log_max - log_min)).exp();
                        values.push(serde_json::json!(v));
                    }
                } else {
                    for i in 0..steps {
                        let t = i as f64 / (steps - 1) as f64;
                        let v = min + t * (max - min);
                        values.push(serde_json::json!(v));
                    }
                }
                values
            }
            DimensionType::Integer {
                min,
                max,
                log_scale,
            } => {
                let (lo, hi) = if *max < *min {
                    (*max, *min)
                } else {
                    (*min, *max)
                };
                let range = (hi - lo + 1).max(0) as usize;
                let steps = steps.min(range).max(2);
                let mut values = Vec::with_capacity(steps);
                if *log_scale {
                    let log_min = (lo as f64).ln();
                    let log_max = (hi as f64).ln();
                    for i in 0..steps {
                        let t = i as f64 / (steps - 1) as f64;
                        let v = (log_min + t * (log_max - log_min)).exp().round() as i64;
                        let v = v.clamp(lo, hi);
                        values.push(serde_json::json!(v));
                    }
                } else {
                    for i in 0..steps {
                        let t = i as f64 / (steps - 1) as f64;
                        let v = (lo as f64 + t * (hi - lo) as f64).round() as i64;
                        let v = v.clamp(lo, hi);
                        values.push(serde_json::json!(v));
                    }
                }
                // Deduplicate (integer rounding can produce duplicates)
                values.dedup_by(|a, b| a == b);
                values
            }
            DimensionType::Categorical { values } => values.clone(),
        }
    }

    /// Sample a single random value from this dimension.
    fn sample(&self, rng: &mut impl Rng) -> serde_json::Value {
        match self {
            DimensionType::Continuous {
                min,
                max,
                log_scale,
            } => {
                if *log_scale {
                    let log_min = min.ln();
                    let log_max = max.ln();
                    let v = rng.gen_range(log_min..=log_max).exp();
                    serde_json::json!(v)
                } else {
                    let v: f64 = rng.gen_range(*min..=*max);
                    serde_json::json!(v)
                }
            }
            DimensionType::Integer {
                min,
                max,
                log_scale,
            } => {
                if *log_scale {
                    let log_min = (*min as f64).ln();
                    let log_max = (*max as f64).ln();
                    let v = rng.gen_range(log_min..=log_max).exp().round() as i64;
                    let v = v.clamp(*min, *max);
                    serde_json::json!(v)
                } else {
                    let v: i64 = rng.gen_range(*min..=*max);
                    serde_json::json!(v)
                }
            }
            DimensionType::Categorical { values } => {
                if values.is_empty() {
                    return serde_json::Value::Null;
                }
                let idx = rng.gen_range(0..values.len());
                values[idx].clone()
            }
        }
    }

    /// Encode a JSON value to a float for numerical methods.
    fn encode(&self, value: Option<&serde_json::Value>) -> f64 {
        match self {
            DimensionType::Continuous { min, log_scale, .. } => {
                let v = value.and_then(|v| v.as_f64()).unwrap_or(*min);
                if *log_scale {
                    v.ln()
                } else {
                    v
                }
            }
            DimensionType::Integer { min, log_scale, .. } => {
                let v = value.and_then(|v| v.as_i64()).unwrap_or(*min) as f64;
                if *log_scale {
                    v.ln()
                } else {
                    v
                }
            }
            DimensionType::Categorical { values } => {
                // Return the index of the value in the list.
                value
                    .and_then(|v| values.iter().position(|cv| cv == v))
                    .map(|idx| idx as f64)
                    .unwrap_or(0.0)
            }
        }
    }

    /// Decode a float value back to a JSON value.
    fn decode(&self, encoded: f64) -> serde_json::Value {
        match self {
            DimensionType::Continuous {
                min,
                max,
                log_scale,
            } => {
                let v = if *log_scale {
                    encoded.exp().clamp(*min, *max)
                } else {
                    encoded.clamp(*min, *max)
                };
                serde_json::json!(v)
            }
            DimensionType::Integer {
                min,
                max,
                log_scale,
            } => {
                let v = if *log_scale {
                    encoded.exp().round() as i64
                } else {
                    encoded.round() as i64
                };
                let v = v.clamp(*min, *max);
                serde_json::json!(v)
            }
            DimensionType::Categorical { values } => {
                let idx = (encoded.round() as usize).min(values.len().saturating_sub(1));
                if values.is_empty() {
                    serde_json::Value::Null
                } else {
                    values[idx].clone()
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_space() -> SearchSpace {
        SearchSpace {
            dimensions: vec![
                SearchDimension {
                    name: "lr".to_string(),
                    dim_type: DimensionType::Continuous {
                        min: 0.001,
                        max: 1.0,
                        log_scale: true,
                    },
                },
                SearchDimension {
                    name: "n_layers".to_string(),
                    dim_type: DimensionType::Integer {
                        min: 1,
                        max: 5,
                        log_scale: false,
                    },
                },
                SearchDimension {
                    name: "optimizer".to_string(),
                    dim_type: DimensionType::Categorical {
                        values: vec![
                            serde_json::json!("sgd"),
                            serde_json::json!("adam"),
                            serde_json::json!("rmsprop"),
                        ],
                    },
                },
            ],
        }
    }

    #[test]
    fn test_grid_points_count() {
        let space = sample_space();
        let mut steps = HashMap::new();
        steps.insert("lr".to_string(), 3);
        steps.insert("n_layers".to_string(), 3);
        // Categorical has 3 values, so we expect 3 * 3 * 3 = 27 combinations.
        let points = space.grid_points(&steps);
        assert_eq!(points.len(), 27);
    }

    #[test]
    fn test_grid_points_values_in_range() {
        let space = sample_space();
        let mut steps = HashMap::new();
        steps.insert("lr".to_string(), 5);
        steps.insert("n_layers".to_string(), 5);
        let points = space.grid_points(&steps);

        for params in &points {
            let lr = params["lr"].as_f64().unwrap();
            assert!(lr >= 0.001 && lr <= 1.0, "lr={} out of range", lr);

            let n = params["n_layers"].as_i64().unwrap();
            assert!(n >= 1 && n <= 5, "n_layers={} out of range", n);

            let opt = params["optimizer"].as_str().unwrap();
            assert!(
                ["sgd", "adam", "rmsprop"].contains(&opt),
                "optimizer={} invalid",
                opt
            );
        }
    }

    #[test]
    fn test_sample_random_in_range() {
        let space = sample_space();
        let mut rng = rand::thread_rng();

        for _ in 0..100 {
            let params = space.sample_random(&mut rng);
            let lr = params["lr"].as_f64().unwrap();
            assert!(lr >= 0.001 && lr <= 1.0);

            let n = params["n_layers"].as_i64().unwrap();
            assert!(n >= 1 && n <= 5);

            let opt = params["optimizer"].as_str().unwrap();
            assert!(["sgd", "adam", "rmsprop"].contains(&opt));
        }
    }

    #[test]
    fn test_encode_decode_roundtrip() {
        let space = sample_space();
        let mut rng = rand::thread_rng();

        for _ in 0..50 {
            let params = space.sample_random(&mut rng);
            let encoded = space.encode(&params);
            let decoded = space.decode(&encoded);

            // Continuous values may have small floating-point differences.
            let lr_orig = params["lr"].as_f64().unwrap();
            let lr_decoded = decoded["lr"].as_f64().unwrap();
            assert!(
                (lr_orig - lr_decoded).abs() < 1e-6,
                "lr roundtrip: {} vs {}",
                lr_orig,
                lr_decoded
            );

            // Integer values should be exact.
            assert_eq!(params["n_layers"].as_i64(), decoded["n_layers"].as_i64());

            // Categorical values should be exact.
            assert_eq!(params["optimizer"], decoded["optimizer"]);
        }
    }

    #[test]
    fn test_search_space_serialization() {
        let space = sample_space();
        let json = serde_json::to_string(&space).unwrap();
        let deserialized: SearchSpace = serde_json::from_str(&json).unwrap();
        assert_eq!(deserialized.dimensions.len(), 3);
        assert_eq!(deserialized.dimensions[0].name, "lr");
    }

    #[test]
    fn test_n_dims() {
        let space = sample_space();
        assert_eq!(space.n_dims(), 3);
    }

    #[test]
    fn test_empty_categorical_sample() {
        let dim = DimensionType::Categorical { values: vec![] };
        let mut rng = rand::thread_rng();
        let val = dim.sample(&mut rng);
        assert!(val.is_null());
    }

    #[test]
    fn test_integer_log_scale_grid() {
        let dim = DimensionType::Integer {
            min: 1,
            max: 100,
            log_scale: true,
        };
        let values = dim.grid_values(5);
        assert!(!values.is_empty());
        // All values should be in [1, 100]
        for v in &values {
            let n = v.as_i64().unwrap();
            assert!(n >= 1 && n <= 100, "n={} out of range", n);
        }
    }
}
