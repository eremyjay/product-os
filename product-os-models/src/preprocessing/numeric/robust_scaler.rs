//! RobustScaler: scales data using median and interquartile range (IQR).
//!
//! This scaler is robust to outliers because it uses the median and IQR
//! rather than the mean and standard deviation:
//!
//! ```text
//! x_scaled = (x - median) / IQR
//! ```
//!
//! where `IQR = Q3 - Q1` (75th percentile minus 25th percentile).

use crate::core::ModelError;
use crate::data::{ColumnData, DataBatch, DatasetSchema};
use crate::preprocessing::transform::{
    assert_fitted, extract_f64_column, numeric_column_indices, Transform,
};

/// Scales numeric columns using median and IQR, robust to outliers.
pub struct RobustScaler {
    /// Per-column median.
    medians: Vec<f64>,
    /// Per-column interquartile range (Q3 - Q1).
    iqrs: Vec<f64>,
    /// Indices of numeric columns.
    column_indices: Vec<usize>,
    fitted: bool,
}

impl RobustScaler {
    /// Create a new (unfitted) RobustScaler.
    pub fn new() -> Self {
        Self {
            medians: Vec::new(),
            iqrs: Vec::new(),
            column_indices: Vec::new(),
            fitted: false,
        }
    }
}

impl Default for RobustScaler {
    fn default() -> Self {
        Self::new()
    }
}

/// Compute the `p`-th percentile (0.0..1.0) of a sorted slice using linear interpolation.
fn percentile(sorted: &[f64], p: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    if sorted.len() == 1 {
        return sorted[0];
    }
    let idx = p * (sorted.len() - 1) as f64;
    let lo = idx.floor() as usize;
    let hi = idx.ceil() as usize;
    let frac = idx - lo as f64;
    sorted[lo] * (1.0 - frac) + sorted[hi] * frac
}

impl Transform for RobustScaler {
    fn name(&self) -> &str {
        "RobustScaler"
    }

    fn fit(&mut self, data: &DataBatch, schema: &DatasetSchema) -> Result<(), ModelError> {
        self.column_indices = numeric_column_indices(schema);
        self.medians = Vec::with_capacity(self.column_indices.len());
        self.iqrs = Vec::with_capacity(self.column_indices.len());

        for &col_idx in &self.column_indices {
            let values = extract_f64_column(data, col_idx)?;
            let mut non_null: Vec<f64> = values.iter().filter_map(|v| *v).collect();
            if non_null.is_empty() {
                self.medians.push(0.0);
                self.iqrs.push(1.0);
                continue;
            }
            non_null.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
            let median = percentile(&non_null, 0.5);
            let q1 = percentile(&non_null, 0.25);
            let q3 = percentile(&non_null, 0.75);
            let iqr = (q3 - q1).max(f64::EPSILON);
            self.medians.push(median);
            self.iqrs.push(iqr);
        }
        self.fitted = true;
        Ok(())
    }

    fn transform(&self, data: &DataBatch) -> Result<DataBatch, ModelError> {
        assert_fitted(self)?;
        let mut columns = data.columns.clone();

        for (i, &col_idx) in self.column_indices.iter().enumerate() {
            let values = extract_f64_column(data, col_idx)?;
            let median = self.medians[i];
            let iqr = self.iqrs[i];
            let scaled: Vec<Option<f64>> = values
                .iter()
                .map(|v| v.map(|x| (x - median) / iqr))
                .collect();
            columns[col_idx] = ColumnData::Float64(scaled);
        }

        Ok(DataBatch {
            columns,
            row_count: data.row_count,
        })
    }

    fn inverse_transform(&self, data: &DataBatch) -> Result<DataBatch, ModelError> {
        assert_fitted(self)?;
        let mut columns = data.columns.clone();

        for (i, &col_idx) in self.column_indices.iter().enumerate() {
            let values = extract_f64_column(data, col_idx)?;
            let median = self.medians[i];
            let iqr = self.iqrs[i];
            let unscaled: Vec<Option<f64>> =
                values.iter().map(|v| v.map(|x| x * iqr + median)).collect();
            columns[col_idx] = ColumnData::Float64(unscaled);
        }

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
            "type": "RobustScaler",
            "medians": self.medians,
            "iqrs": self.iqrs,
            "column_indices": self.column_indices,
            "fitted": self.fitted,
        }))
    }

    fn from_json(json: &serde_json::Value) -> Result<Box<dyn Transform>, ModelError> {
        let medians: Vec<f64> = serde_json::from_value(
            json.get("medians")
                .cloned()
                .unwrap_or(serde_json::Value::Array(vec![])),
        )?;
        let iqrs: Vec<f64> = serde_json::from_value(
            json.get("iqrs")
                .cloned()
                .unwrap_or(serde_json::Value::Array(vec![])),
        )?;
        let column_indices: Vec<usize> = serde_json::from_value(
            json.get("column_indices")
                .cloned()
                .unwrap_or(serde_json::Value::Array(vec![])),
        )?;
        let fitted = json
            .get("fitted")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);

        Ok(Box::new(RobustScaler {
            medians,
            iqrs,
            column_indices,
            fitted,
        }))
    }
}
