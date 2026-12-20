//! VarianceThreshold: removes numeric columns with variance below a threshold.
//!
//! This is one of the simplest feature selection methods. Features with
//! near-zero variance carry almost no information and can safely be removed.

use crate::core::ModelError;
use crate::data::{ColumnData, DataBatch, DatasetSchema};
use crate::preprocessing::transform::{
    assert_fitted, extract_f64_column, numeric_column_indices, Transform,
};

/// Removes numeric columns whose variance is below a configurable threshold.
///
/// Non-numeric columns are always kept.
pub struct VarianceThreshold {
    /// Minimum variance required to keep a column.
    pub threshold: f64,
    /// Indices of columns to keep after fitting.
    keep_indices: Vec<usize>,
    /// Computed variances per numeric column (for inspection).
    variances: Vec<(usize, f64)>,
    /// Total number of columns in the original data.
    original_col_count: usize,
    fitted: bool,
}

impl VarianceThreshold {
    /// Create a new VarianceThreshold with the given minimum variance.
    ///
    /// A threshold of 0.0 removes only constant features.
    pub fn new(threshold: f64) -> Self {
        Self {
            threshold,
            keep_indices: Vec::new(),
            variances: Vec::new(),
            original_col_count: 0,
            fitted: false,
        }
    }
}

impl Default for VarianceThreshold {
    fn default() -> Self {
        Self::new(0.0)
    }
}

impl Transform for VarianceThreshold {
    fn name(&self) -> &str {
        "VarianceThreshold"
    }

    fn fit(&mut self, data: &DataBatch, schema: &DatasetSchema) -> Result<(), ModelError> {
        let numeric_indices = numeric_column_indices(schema);
        self.original_col_count = data.columns.len();
        self.variances.clear();

        // Compute variances for numeric columns.
        let mut low_variance_set = std::collections::HashSet::new();
        for &col_idx in &numeric_indices {
            let values = extract_f64_column(data, col_idx)?;
            let non_null: Vec<f64> = values.iter().filter_map(|v| *v).collect();
            let variance = if non_null.is_empty() {
                0.0
            } else {
                let n = non_null.len() as f64;
                let mean = non_null.iter().sum::<f64>() / n;
                non_null.iter().map(|x| (x - mean).powi(2)).sum::<f64>() / n
            };
            self.variances.push((col_idx, variance));
            if variance < self.threshold {
                low_variance_set.insert(col_idx);
            }
        }

        // Keep all non-numeric columns and numeric columns above threshold.
        self.keep_indices = (0..data.columns.len())
            .filter(|i| !low_variance_set.contains(i))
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
            "type": "VarianceThreshold",
            "threshold": self.threshold,
            "keep_indices": self.keep_indices,
            "variances": self.variances,
            "original_col_count": self.original_col_count,
            "fitted": self.fitted,
        }))
    }

    fn from_json(json: &serde_json::Value) -> Result<Box<dyn Transform>, ModelError> {
        let threshold = json
            .get("threshold")
            .and_then(|v| v.as_f64())
            .unwrap_or(0.0);
        let keep_indices: Vec<usize> = serde_json::from_value(
            json.get("keep_indices")
                .cloned()
                .unwrap_or(serde_json::Value::Array(vec![])),
        )?;
        let variances: Vec<(usize, f64)> = serde_json::from_value(
            json.get("variances")
                .cloned()
                .unwrap_or(serde_json::Value::Array(vec![])),
        )?;
        let original_col_count = json
            .get("original_col_count")
            .and_then(|v| v.as_u64())
            .unwrap_or(0) as usize;
        let fitted = json
            .get("fitted")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);

        Ok(Box::new(VarianceThreshold {
            threshold,
            keep_indices,
            variances,
            original_col_count,
            fitted,
        }))
    }
}
