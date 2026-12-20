//! CorrelationFilter: removes one of each pair of features with high correlation.
//!
//! When two numeric features have a Pearson correlation coefficient above the
//! threshold, the second one (by column order) is dropped.

use std::collections::HashSet;

use crate::core::ModelError;
use crate::data::{ColumnData, DataBatch, DatasetSchema};
use crate::preprocessing::transform::{
    assert_fitted, extract_f64_column, numeric_column_indices, Transform,
};

/// Removes redundant features by filtering out one of each highly correlated pair.
pub struct CorrelationFilter {
    /// Maximum allowed absolute correlation between any two features.
    pub threshold: f64,
    /// Indices of columns to keep after fitting.
    keep_indices: Vec<usize>,
    /// Indices of columns that were dropped (for inspection).
    dropped_indices: Vec<usize>,
    fitted: bool,
}

impl CorrelationFilter {
    /// Create a new CorrelationFilter with the given threshold.
    ///
    /// A threshold of 0.95 means features correlated above |r| > 0.95 will
    /// be filtered (one of the pair is dropped).
    pub fn new(threshold: f64) -> Self {
        Self {
            threshold,
            keep_indices: Vec::new(),
            dropped_indices: Vec::new(),
            fitted: false,
        }
    }
}

impl Default for CorrelationFilter {
    fn default() -> Self {
        Self::new(0.95)
    }
}

/// Compute Pearson correlation coefficient between two f64 vecs (ignoring Nones).
fn pearson_correlation(a: &[Option<f64>], b: &[Option<f64>]) -> f64 {
    let pairs: Vec<(f64, f64)> = a
        .iter()
        .zip(b.iter())
        .filter_map(|(av, bv)| match (av, bv) {
            (Some(x), Some(y)) => Some((*x, *y)),
            _ => None,
        })
        .collect();

    if pairs.len() < 2 {
        return 0.0;
    }

    let n = pairs.len() as f64;
    let mean_a = pairs.iter().map(|(x, _)| x).sum::<f64>() / n;
    let mean_b = pairs.iter().map(|(_, y)| y).sum::<f64>() / n;

    let mut cov = 0.0;
    let mut var_a = 0.0;
    let mut var_b = 0.0;

    for (x, y) in &pairs {
        let da = x - mean_a;
        let db = y - mean_b;
        cov += da * db;
        var_a += da * da;
        var_b += db * db;
    }

    let denom = (var_a * var_b).sqrt();
    if denom < f64::EPSILON {
        return 0.0;
    }

    cov / denom
}

impl Transform for CorrelationFilter {
    fn name(&self) -> &str {
        "CorrelationFilter"
    }

    fn fit(&mut self, data: &DataBatch, schema: &DatasetSchema) -> Result<(), ModelError> {
        let numeric_indices = numeric_column_indices(schema);

        // Extract all numeric column data.
        let mut col_data: Vec<(usize, Vec<Option<f64>>)> = Vec::new();
        for &col_idx in &numeric_indices {
            col_data.push((col_idx, extract_f64_column(data, col_idx)?));
        }

        // Find pairs with high correlation and mark the second for removal.
        let mut dropped: HashSet<usize> = HashSet::new();
        for i in 0..col_data.len() {
            if dropped.contains(&col_data[i].0) {
                continue;
            }
            for j in (i + 1)..col_data.len() {
                if dropped.contains(&col_data[j].0) {
                    continue;
                }
                let corr = pearson_correlation(&col_data[i].1, &col_data[j].1).abs();
                if corr > self.threshold {
                    dropped.insert(col_data[j].0);
                }
            }
        }

        self.dropped_indices = dropped.iter().cloned().collect();
        self.dropped_indices.sort();

        self.keep_indices = (0..data.columns.len())
            .filter(|i| !dropped.contains(i))
            .collect();

        self.fitted = true;
        Ok(())
    }

    fn transform(&self, data: &DataBatch) -> Result<DataBatch, ModelError> {
        assert_fitted(self)?;

        let columns: Vec<ColumnData> = self
            .keep_indices
            .iter()
            .filter_map(|&i| data.columns.get(i).cloned())
            .collect();

        Ok(DataBatch {
            columns,
            row_count: data.row_count,
        })
    }

    fn is_fitted(&self) -> bool {
        self.fitted
    }

    fn to_json(&self) -> Result<serde_json::Value, ModelError> {
        Ok(serde_json::json!({
            "type": "CorrelationFilter",
            "threshold": self.threshold,
            "keep_indices": self.keep_indices,
            "dropped_indices": self.dropped_indices,
            "fitted": self.fitted,
        }))
    }

    fn from_json(json: &serde_json::Value) -> Result<Box<dyn Transform>, ModelError> {
        let threshold = json
            .get("threshold")
            .and_then(|v| v.as_f64())
            .unwrap_or(0.95);
        let keep_indices: Vec<usize> = serde_json::from_value(
            json.get("keep_indices")
                .cloned()
                .unwrap_or(serde_json::Value::Array(vec![])),
        )?;
        let dropped_indices: Vec<usize> = serde_json::from_value(
            json.get("dropped_indices")
                .cloned()
                .unwrap_or(serde_json::Value::Array(vec![])),
        )?;
        let fitted = json
            .get("fitted")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);

        Ok(Box::new(CorrelationFilter {
            threshold,
            keep_indices,
            dropped_indices,
            fitted,
        }))
    }
}
