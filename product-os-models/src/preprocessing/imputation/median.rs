//! MedianImputer: fills missing numeric values with the column median.

use crate::core::ModelError;
use crate::data::{ColumnData, DataBatch, DatasetSchema};
use crate::preprocessing::transform::{
    assert_fitted, extract_f64_column, numeric_column_indices, Transform,
};

/// Fills missing (`None`) values in numeric columns with the column median.
pub struct MedianImputer {
    /// Per-column median value.
    medians: Vec<f64>,
    /// Indices of numeric columns.
    column_indices: Vec<usize>,
    fitted: bool,
}

impl MedianImputer {
    /// Create a new (unfitted) MedianImputer.
    pub fn new() -> Self {
        Self {
            medians: Vec::new(),
            column_indices: Vec::new(),
            fitted: false,
        }
    }
}

impl Default for MedianImputer {
    fn default() -> Self {
        Self::new()
    }
}

/// Compute the median of a sorted slice.
fn compute_median(sorted: &[f64]) -> f64 {
    let n = sorted.len();
    if n == 0 {
        return 0.0;
    }
    if n % 2 == 0 {
        (sorted[n / 2 - 1] + sorted[n / 2]) / 2.0
    } else {
        sorted[n / 2]
    }
}

impl Transform for MedianImputer {
    fn name(&self) -> &str {
        "MedianImputer"
    }

    fn fit(&mut self, data: &DataBatch, schema: &DatasetSchema) -> Result<(), ModelError> {
        self.column_indices = numeric_column_indices(schema);
        self.medians = Vec::with_capacity(self.column_indices.len());

        for &col_idx in &self.column_indices {
            let values = extract_f64_column(data, col_idx)?;
            let mut non_null: Vec<f64> = values.iter().filter_map(|v| *v).collect();
            non_null.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
            self.medians.push(compute_median(&non_null));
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
            let imputed: Vec<Option<f64>> =
                values.iter().map(|v| Some(v.unwrap_or(median))).collect();
            columns[col_idx] = ColumnData::Float64(imputed);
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
            "type": "MedianImputer",
            "medians": self.medians,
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
        let column_indices: Vec<usize> = serde_json::from_value(
            json.get("column_indices")
                .cloned()
                .unwrap_or(serde_json::Value::Array(vec![])),
        )?;
        let fitted = json
            .get("fitted")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);

        Ok(Box::new(MedianImputer {
            medians,
            column_indices,
            fitted,
        }))
    }
}
