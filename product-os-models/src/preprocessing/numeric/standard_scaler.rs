//! StandardScaler: centres data to mean=0 and scales to unit variance.
//!
//! For each numeric column, the scaler computes `mean` and `std` during fitting,
//! then transforms values as `(x - mean) / std`.

use crate::core::ModelError;
use crate::data::{ColumnData, DataBatch, DatasetSchema};
use crate::preprocessing::transform::{
    assert_fitted, extract_f64_column, numeric_column_indices, Transform,
};

/// Scales numeric columns to zero mean and unit variance.
///
/// # Example
///
/// ```rust,ignore
/// let mut scaler = StandardScaler::new();
/// scaler.fit(&data, &schema)?;
/// let scaled = scaler.transform(&data)?;
/// // Each numeric column now has mean ~0 and std ~1.
/// ```
pub struct StandardScaler {
    /// Per-column mean (indexed by position in `columns` list).
    means: Vec<f64>,
    /// Per-column standard deviation.
    stds: Vec<f64>,
    /// Indices of numeric columns to scale.
    column_indices: Vec<usize>,
    /// Whether the scaler has been fitted.
    fitted: bool,
}

impl StandardScaler {
    /// Create a new (unfitted) StandardScaler.
    pub fn new() -> Self {
        Self {
            means: Vec::new(),
            stds: Vec::new(),
            column_indices: Vec::new(),
            fitted: false,
        }
    }
}

impl Default for StandardScaler {
    fn default() -> Self {
        Self::new()
    }
}

impl Transform for StandardScaler {
    fn name(&self) -> &str {
        "StandardScaler"
    }

    fn fit(&mut self, data: &DataBatch, schema: &DatasetSchema) -> Result<(), ModelError> {
        self.column_indices = numeric_column_indices(schema);
        self.means = Vec::with_capacity(self.column_indices.len());
        self.stds = Vec::with_capacity(self.column_indices.len());

        for &col_idx in &self.column_indices {
            let values = extract_f64_column(data, col_idx)?;
            let non_null: Vec<f64> = values.iter().filter_map(|v| *v).collect();
            if non_null.is_empty() {
                self.means.push(0.0);
                self.stds.push(1.0);
                continue;
            }
            let n = non_null.len() as f64;
            let mean = non_null.iter().sum::<f64>() / n;
            let variance = non_null.iter().map(|x| (x - mean).powi(2)).sum::<f64>() / n;
            let std = variance.sqrt().max(f64::EPSILON);
            self.means.push(mean);
            self.stds.push(std);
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
            let std = self.stds[i];
            let scaled: Vec<Option<f64>> =
                values.iter().map(|v| v.map(|x| (x - mean) / std)).collect();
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
            let mean = self.means[i];
            let std = self.stds[i];
            let unscaled: Vec<Option<f64>> =
                values.iter().map(|v| v.map(|x| x * std + mean)).collect();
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
            "type": "StandardScaler",
            "means": self.means,
            "stds": self.stds,
            "column_indices": self.column_indices,
            "fitted": self.fitted,
        }))
    }

    fn from_json(json: &serde_json::Value) -> Result<Box<dyn Transform>, ModelError> {
        let means: Vec<f64> = serde_json::from_value(
            json.get("means")
                .ok_or_else(|| ModelError::Serialization("missing 'means'".into()))?
                .clone(),
        )?;
        let stds: Vec<f64> = serde_json::from_value(
            json.get("stds")
                .ok_or_else(|| ModelError::Serialization("missing 'stds'".into()))?
                .clone(),
        )?;
        let column_indices: Vec<usize> = serde_json::from_value(
            json.get("column_indices")
                .ok_or_else(|| ModelError::Serialization("missing 'column_indices'".into()))?
                .clone(),
        )?;
        let fitted = json
            .get("fitted")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);

        Ok(Box::new(StandardScaler {
            means,
            stds,
            column_indices,
            fitted,
        }))
    }
}
