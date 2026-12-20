//! MinMaxScaler: scales numeric columns to a configurable `[min, max]` range.
//!
//! Default range is `[0, 1]`. During fitting, the per-column data minimum and
//! maximum are recorded. Each value is then scaled as:
//!
//! ```text
//! x_scaled = (x - data_min) / (data_max - data_min) * (range_max - range_min) + range_min
//! ```

use crate::core::ModelError;
use crate::data::{ColumnData, DataBatch, DatasetSchema};
use crate::preprocessing::transform::{
    assert_fitted, extract_f64_column, numeric_column_indices, Transform,
};

/// Scales numeric columns to `[feature_min, feature_max]` (default `[0, 1]`).
pub struct MinMaxScaler {
    /// Target minimum for the output range.
    pub feature_min: f64,
    /// Target maximum for the output range.
    pub feature_max: f64,
    /// Per-column observed minimum during fitting.
    data_min: Vec<f64>,
    /// Per-column observed maximum during fitting.
    data_max: Vec<f64>,
    /// Indices of numeric columns.
    column_indices: Vec<usize>,
    fitted: bool,
}

impl MinMaxScaler {
    /// Create a new MinMaxScaler with the default range `[0, 1]`.
    pub fn new() -> Self {
        Self::with_range(0.0, 1.0)
    }

    /// Create a new MinMaxScaler with a custom output range.
    pub fn with_range(feature_min: f64, feature_max: f64) -> Self {
        Self {
            feature_min,
            feature_max,
            data_min: Vec::new(),
            data_max: Vec::new(),
            column_indices: Vec::new(),
            fitted: false,
        }
    }
}

impl Default for MinMaxScaler {
    fn default() -> Self {
        Self::new()
    }
}

impl Transform for MinMaxScaler {
    fn name(&self) -> &str {
        "MinMaxScaler"
    }

    fn fit(&mut self, data: &DataBatch, schema: &DatasetSchema) -> Result<(), ModelError> {
        self.column_indices = numeric_column_indices(schema);
        self.data_min = Vec::with_capacity(self.column_indices.len());
        self.data_max = Vec::with_capacity(self.column_indices.len());

        for &col_idx in &self.column_indices {
            let values = extract_f64_column(data, col_idx)?;
            let non_null: Vec<f64> = values.iter().filter_map(|v| *v).collect();
            if non_null.is_empty() {
                self.data_min.push(0.0);
                self.data_max.push(1.0);
                continue;
            }
            let min = non_null.iter().cloned().fold(f64::INFINITY, f64::min);
            let max = non_null.iter().cloned().fold(f64::NEG_INFINITY, f64::max);
            self.data_min.push(min);
            self.data_max.push(max);
        }
        self.fitted = true;
        Ok(())
    }

    fn transform(&self, data: &DataBatch) -> Result<DataBatch, ModelError> {
        assert_fitted(self)?;
        let mut columns = data.columns.clone();
        let range = self.feature_max - self.feature_min;

        for (i, &col_idx) in self.column_indices.iter().enumerate() {
            let values = extract_f64_column(data, col_idx)?;
            let dmin = self.data_min[i];
            let dmax = self.data_max[i];
            let data_range = (dmax - dmin).max(f64::EPSILON);

            let scaled: Vec<Option<f64>> = values
                .iter()
                .map(|v| v.map(|x| (x - dmin) / data_range * range + self.feature_min))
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
        let range = self.feature_max - self.feature_min;

        for (i, &col_idx) in self.column_indices.iter().enumerate() {
            let values = extract_f64_column(data, col_idx)?;
            let dmin = self.data_min[i];
            let dmax = self.data_max[i];
            let data_range = dmax - dmin;

            let unscaled: Vec<Option<f64>> = values
                .iter()
                .map(|v| {
                    v.map(|x| {
                        if range.abs() < f64::EPSILON {
                            dmin
                        } else {
                            (x - self.feature_min) / range * data_range + dmin
                        }
                    })
                })
                .collect();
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
            "type": "MinMaxScaler",
            "feature_min": self.feature_min,
            "feature_max": self.feature_max,
            "data_min": self.data_min,
            "data_max": self.data_max,
            "column_indices": self.column_indices,
            "fitted": self.fitted,
        }))
    }

    fn from_json(json: &serde_json::Value) -> Result<Box<dyn Transform>, ModelError> {
        let feature_min = json
            .get("feature_min")
            .and_then(|v| v.as_f64())
            .unwrap_or(0.0);
        let feature_max = json
            .get("feature_max")
            .and_then(|v| v.as_f64())
            .unwrap_or(1.0);
        let data_min: Vec<f64> = serde_json::from_value(
            json.get("data_min")
                .cloned()
                .unwrap_or(serde_json::Value::Array(vec![])),
        )?;
        let data_max: Vec<f64> = serde_json::from_value(
            json.get("data_max")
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

        Ok(Box::new(MinMaxScaler {
            feature_min,
            feature_max,
            data_min,
            data_max,
            column_indices,
            fitted,
        }))
    }
}
