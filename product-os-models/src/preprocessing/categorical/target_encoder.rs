//! TargetEncoder: replaces categories with the mean of the target variable.
//!
//! For each category value, the encoder computes the mean of the target variable
//! for rows with that category. A smoothing parameter blends the category mean
//! with the global mean to reduce overfitting on rare categories.
//!
//! ```text
//! encoded = (count * category_mean + smoothing * global_mean) / (count + smoothing)
//! ```

use std::collections::HashMap;

use crate::core::ModelError;
use crate::data::{ColumnData, ColumnType, DataBatch, DatasetSchema};
use crate::preprocessing::transform::{
    assert_fitted, extract_f64_column, extract_str_column, Transform,
};

/// Replaces categorical values with smoothed target means.
pub struct TargetEncoder {
    /// Smoothing factor (higher = more regularization toward global mean).
    pub smoothing: f64,
    /// Name of the target column to use for encoding.
    pub target_column: String,
    /// Per-column: mapping from category to encoded value.
    encodings: HashMap<usize, HashMap<String, f64>>,
    /// Global mean of the target variable.
    global_mean: f64,
    /// Indices of categorical columns.
    column_indices: Vec<usize>,
    fitted: bool,
}

impl TargetEncoder {
    /// Create a new TargetEncoder targeting the specified column.
    ///
    /// `smoothing` controls how much the category-level mean is blended
    /// with the global mean (default: 1.0).
    pub fn new(target_column: &str, smoothing: f64) -> Self {
        Self {
            smoothing,
            target_column: target_column.to_string(),
            encodings: HashMap::new(),
            global_mean: 0.0,
            column_indices: Vec::new(),
            fitted: false,
        }
    }
}

impl Transform for TargetEncoder {
    fn name(&self) -> &str {
        "TargetEncoder"
    }

    fn fit(&mut self, data: &DataBatch, schema: &DatasetSchema) -> Result<(), ModelError> {
        // Find the target column.
        let target_idx = schema.column_index(&self.target_column).ok_or_else(|| {
            ModelError::InvalidInput(format!(
                "Target column '{}' not found in schema",
                self.target_column
            ))
        })?;

        let target_values = extract_f64_column(data, target_idx)?;
        let non_null_targets: Vec<f64> = target_values.iter().filter_map(|v| *v).collect();
        if non_null_targets.is_empty() {
            return Err(ModelError::InvalidInput(
                "Target column has no non-null values".into(),
            ));
        }
        self.global_mean = non_null_targets.iter().sum::<f64>() / non_null_targets.len() as f64;

        self.column_indices = schema
            .columns
            .iter()
            .enumerate()
            .filter(|(i, c)| {
                *i != target_idx
                    && matches!(c.column_type, ColumnType::Categorical | ColumnType::Text)
            })
            .map(|(i, _)| i)
            .collect();

        self.encodings.clear();

        for &col_idx in &self.column_indices {
            let values = extract_str_column(data, col_idx)?;
            let mut sums: HashMap<String, f64> = HashMap::new();
            let mut counts: HashMap<String, usize> = HashMap::new();

            for (row, v) in values.iter().enumerate() {
                if let (Some(cat), Some(target)) = (v, target_values[row]) {
                    *sums.entry(cat.clone()).or_default() += target;
                    *counts.entry(cat.clone()).or_default() += 1;
                }
            }

            let mut encoding = HashMap::new();
            for (cat, sum) in &sums {
                let count = *counts.get(cat).unwrap() as f64;
                let cat_mean = sum / count;
                let smoothed = (count * cat_mean + self.smoothing * self.global_mean)
                    / (count + self.smoothing);
                encoding.insert(cat.clone(), smoothed);
            }

            self.encodings.insert(col_idx, encoding);
        }

        self.fitted = true;
        Ok(())
    }

    fn transform(&self, data: &DataBatch) -> Result<DataBatch, ModelError> {
        assert_fitted(self)?;
        let mut columns = data.columns.clone();

        for &col_idx in &self.column_indices {
            let values = extract_str_column(data, col_idx)?;
            let encoding = self.encodings.get(&col_idx).ok_or_else(|| {
                ModelError::InvalidInput(format!("No encoding for column {}", col_idx))
            })?;

            let encoded: Vec<Option<f64>> = values
                .iter()
                .map(|v| match v {
                    Some(s) => Some(*encoding.get(s).unwrap_or(&self.global_mean)),
                    None => None,
                })
                .collect();
            columns[col_idx] = ColumnData::Float64(encoded);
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
        let encodings: HashMap<String, HashMap<String, f64>> = self
            .encodings
            .iter()
            .map(|(k, v)| (k.to_string(), v.clone()))
            .collect();
        Ok(serde_json::json!({
            "type": "TargetEncoder",
            "target_column": self.target_column,
            "smoothing": self.smoothing,
            "global_mean": self.global_mean,
            "encodings": encodings,
            "column_indices": self.column_indices,
            "fitted": self.fitted,
        }))
    }

    fn from_json(json: &serde_json::Value) -> Result<Box<dyn Transform>, ModelError> {
        let target_column = json
            .get("target_column")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let smoothing = json
            .get("smoothing")
            .and_then(|v| v.as_f64())
            .unwrap_or(1.0);
        let global_mean = json
            .get("global_mean")
            .and_then(|v| v.as_f64())
            .unwrap_or(0.0);
        let encodings_raw: HashMap<String, HashMap<String, f64>> = serde_json::from_value(
            json.get("encodings")
                .cloned()
                .unwrap_or(serde_json::json!({})),
        )?;
        let encodings: HashMap<usize, HashMap<String, f64>> = encodings_raw
            .into_iter()
            .map(|(k, v)| {
                k.parse::<usize>()
                    .map(|idx| (idx, v))
                    .map_err(|_| ModelError::Serialization("invalid column index".into()))
            })
            .collect::<Result<_, _>>()?;
        let column_indices: Vec<usize> = serde_json::from_value(
            json.get("column_indices")
                .cloned()
                .unwrap_or(serde_json::Value::Array(vec![])),
        )?;
        let fitted = json
            .get("fitted")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);

        Ok(Box::new(TargetEncoder {
            target_column,
            smoothing,
            global_mean,
            encodings,
            column_indices,
            fitted,
        }))
    }
}
