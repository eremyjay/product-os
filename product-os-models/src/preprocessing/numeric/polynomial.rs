//! PolynomialFeatures: generates polynomial and interaction features.
//!
//! Given numeric columns `[a, b]` and degree 2, the output includes:
//! `[a, b, a^2, a*b, b^2]` (plus optionally a bias column of 1s).

use crate::core::ModelError;
use crate::data::{ColumnData, DataBatch, DatasetSchema};
use crate::preprocessing::transform::{
    assert_fitted, extract_f64_column, numeric_column_indices, Transform,
};

/// Generates polynomial features up to a given degree.
///
/// This transform creates new columns by computing polynomial combinations
/// of the existing numeric columns.
pub struct PolynomialFeatures {
    /// Maximum polynomial degree (e.g., 2 for quadratic).
    pub degree: usize,
    /// Whether to include a bias column (all 1s).
    pub include_bias: bool,
    /// Indices of numeric columns in the original data.
    column_indices: Vec<usize>,
    /// Names generated for the new feature columns.
    feature_names: Vec<String>,
    fitted: bool,
}

impl PolynomialFeatures {
    /// Create a new PolynomialFeatures generator with the given degree.
    pub fn new(degree: usize) -> Self {
        Self {
            degree,
            include_bias: false,
            column_indices: Vec::new(),
            feature_names: Vec::new(),
            fitted: false,
        }
    }

    /// Create with bias column included.
    pub fn with_bias(mut self) -> Self {
        self.include_bias = true;
        self
    }
}

impl Transform for PolynomialFeatures {
    fn name(&self) -> &str {
        "PolynomialFeatures"
    }

    fn fit(&mut self, _data: &DataBatch, schema: &DatasetSchema) -> Result<(), ModelError> {
        self.column_indices = numeric_column_indices(schema);
        let col_names: Vec<String> = self
            .column_indices
            .iter()
            .map(|&i| schema.columns[i].name.clone())
            .collect();

        self.feature_names = Vec::new();

        if self.include_bias {
            self.feature_names.push("1".to_string());
        }

        // Degree 1: original features.
        for name in &col_names {
            self.feature_names.push(name.clone());
        }

        // Higher degrees: generate polynomial combinations.
        if self.degree >= 2 {
            for d in 2..=self.degree {
                // Simple approach: power terms for each column.
                for name in &col_names {
                    self.feature_names.push(format!("{}^{}", name, d));
                }
                // Interaction terms (only for degree 2 for simplicity).
                if d == 2 {
                    for i in 0..col_names.len() {
                        for j in (i + 1)..col_names.len() {
                            self.feature_names
                                .push(format!("{}*{}", col_names[i], col_names[j]));
                        }
                    }
                }
            }
        }

        self.fitted = true;
        Ok(())
    }

    fn transform(&self, data: &DataBatch) -> Result<DataBatch, ModelError> {
        assert_fitted(self)?;

        // Extract numeric column values.
        let mut col_values: Vec<Vec<Option<f64>>> = Vec::new();
        for &col_idx in &self.column_indices {
            col_values.push(extract_f64_column(data, col_idx)?);
        }

        let n = data.row_count;
        let mut new_columns: Vec<ColumnData> = Vec::new();

        if self.include_bias {
            new_columns.push(ColumnData::Float64(vec![Some(1.0); n]));
        }

        // Degree 1: original numeric features.
        for vals in &col_values {
            new_columns.push(ColumnData::Float64(vals.clone()));
        }

        // Higher degrees.
        if self.degree >= 2 {
            for d in 2..=self.degree {
                // Power terms.
                for vals in &col_values {
                    let powered: Vec<Option<f64>> =
                        vals.iter().map(|v| v.map(|x| x.powi(d as i32))).collect();
                    new_columns.push(ColumnData::Float64(powered));
                }
                // Interaction terms (degree 2 only for simplicity).
                if d == 2 {
                    for i in 0..col_values.len() {
                        for j in (i + 1)..col_values.len() {
                            let interaction: Vec<Option<f64>> = (0..n)
                                .map(|row| match (col_values[i][row], col_values[j][row]) {
                                    (Some(a), Some(b)) => Some(a * b),
                                    _ => None,
                                })
                                .collect();
                            new_columns.push(ColumnData::Float64(interaction));
                        }
                    }
                }
            }
        }

        // Include non-numeric columns from the original data.
        let mut result_columns: Vec<ColumnData> = Vec::new();
        let numeric_set: std::collections::HashSet<usize> =
            self.column_indices.iter().cloned().collect();

        for (idx, col) in data.columns.iter().enumerate() {
            if !numeric_set.contains(&idx) {
                result_columns.push(col.clone());
            }
        }
        // Append the polynomial features.
        result_columns.extend(new_columns);

        Ok(DataBatch {
            columns: result_columns,
            row_count: n,
        })
    }

    fn is_fitted(&self) -> bool {
        self.fitted
    }

    fn to_json(&self) -> Result<serde_json::Value, ModelError> {
        Ok(serde_json::json!({
            "type": "PolynomialFeatures",
            "degree": self.degree,
            "include_bias": self.include_bias,
            "column_indices": self.column_indices,
            "feature_names": self.feature_names,
            "fitted": self.fitted,
        }))
    }

    fn from_json(json: &serde_json::Value) -> Result<Box<dyn Transform>, ModelError> {
        let degree = json.get("degree").and_then(|v| v.as_u64()).unwrap_or(2) as usize;
        let include_bias = json
            .get("include_bias")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let column_indices: Vec<usize> = serde_json::from_value(
            json.get("column_indices")
                .cloned()
                .unwrap_or(serde_json::Value::Array(vec![])),
        )?;
        let feature_names: Vec<String> = serde_json::from_value(
            json.get("feature_names")
                .cloned()
                .unwrap_or(serde_json::Value::Array(vec![])),
        )?;
        let fitted = json
            .get("fitted")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);

        Ok(Box::new(PolynomialFeatures {
            degree,
            include_bias,
            column_indices,
            feature_names,
            fitted,
        }))
    }
}
