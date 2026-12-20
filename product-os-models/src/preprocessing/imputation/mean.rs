//! MeanImputer: fills missing numeric values with the column mean.

use crate::core::ModelError;
use crate::data::{ColumnData, DataBatch, DatasetSchema};
use crate::preprocessing::transform::{
    assert_fitted, extract_f64_column, numeric_column_indices, Transform,
};

/// Fills missing (`None`) values in numeric columns with the column mean.
///
/// The mean is computed from non-null values during fitting and stored
/// for consistent imputation during transform.
pub struct MeanImputer {
    /// Per-column mean value.
    means: Vec<f64>,
    /// Indices of numeric columns.
    column_indices: Vec<usize>,
    fitted: bool,
}

impl MeanImputer {
    /// Create a new (unfitted) MeanImputer.
    pub fn new() -> Self {
        Self {
            means: Vec::new(),
            column_indices: Vec::new(),
            fitted: false,
        }
    }
}

impl Default for MeanImputer {
    fn default() -> Self {
        Self::new()
    }
}

impl Transform for MeanImputer {
    fn name(&self) -> &str {
        "MeanImputer"
    }

    fn fit(&mut self, data: &DataBatch, schema: &DatasetSchema) -> Result<(), ModelError> {
        self.column_indices = numeric_column_indices(schema);
        self.means = Vec::with_capacity(self.column_indices.len());

        for &col_idx in &self.column_indices {
            let values = extract_f64_column(data, col_idx)?;
            let non_null: Vec<f64> = values.iter().filter_map(|v| *v).collect();
            let mean = if non_null.is_empty() {
                0.0
            } else {
                non_null.iter().sum::<f64>() / non_null.len() as f64
            };
            self.means.push(mean);
        }

        self.fitted = true;
        Ok(())
    }

    fn transform(&self, data: &DataBatch) -> Result<DataBatch, ModelError> {
        assert_fitted(self)?;
        let mut columns = data.columns.clone();

        for (i, &col_idx) in self.column_indices.iter().enumerate() {
            let values = extract_f64_column(data, col_idx)?;
            let mean = self.means[i];
            let imputed: Vec<Option<f64>> =
                values.iter().map(|v| Some(v.unwrap_or(mean))).collect();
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
            "type": "MeanImputer",
            "means": self.means,
            "column_indices": self.column_indices,
            "fitted": self.fitted,
        }))
    }

    fn from_json(json: &serde_json::Value) -> Result<Box<dyn Transform>, ModelError> {
        let means: Vec<f64> = serde_json::from_value(
            json.get("means")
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

        Ok(Box::new(MeanImputer {
            means,
            column_indices,
            fitted,
        }))
    }
}
