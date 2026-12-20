//! Normalizer: scales each row to unit norm (L1 or L2).
//!
//! Unlike scalers that operate column-wise, the normalizer operates row-wise,
//! ensuring each sample (row) has a unit norm under the chosen norm type.

use crate::core::ModelError;
use crate::data::{ColumnData, DataBatch, DatasetSchema};
use crate::preprocessing::transform::{
    assert_fitted, extract_f64_column, numeric_column_indices, Transform,
};

/// Norm type for the normalizer.
/// L1: sum of absolute values; L2: Euclidean norm.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NormType {
    /// L1 norm (sum of absolute values).
    L1,
    /// L2 norm (Euclidean norm).
    L2,
}

/// Normalizes each row of numeric columns to unit norm.
///
/// This transform does not learn parameters during fitting (it is stateless),
/// but still requires a fit call to record which columns are numeric.
pub struct Normalizer {
    /// Which norm to apply.
    pub norm: NormType,
    /// Indices of numeric columns.
    column_indices: Vec<usize>,
    fitted: bool,
}

impl Normalizer {
    /// Create a new Normalizer with L2 norm (default).
    pub fn new() -> Self {
        Self {
            norm: NormType::L2,
            column_indices: Vec::new(),
            fitted: false,
        }
    }

    /// Create a new Normalizer with the specified norm type.
    pub fn with_norm(norm: NormType) -> Self {
        Self {
            norm,
            column_indices: Vec::new(),
            fitted: false,
        }
    }
}

impl Default for Normalizer {
    fn default() -> Self {
        Self::new()
    }
}

impl Transform for Normalizer {
    fn name(&self) -> &str {
        "Normalizer"
    }

    fn fit(&mut self, _data: &DataBatch, schema: &DatasetSchema) -> Result<(), ModelError> {
        self.column_indices = numeric_column_indices(schema);
        self.fitted = true;
        Ok(())
    }

    fn transform(&self, data: &DataBatch) -> Result<DataBatch, ModelError> {
        assert_fitted(self)?;
        if self.column_indices.is_empty() {
            return Ok(DataBatch {
                columns: data.columns.clone(),
                row_count: data.row_count,
            });
        }

        // Extract all numeric columns as f64 vecs.
        let mut col_values: Vec<Vec<Option<f64>>> = Vec::new();
        for &col_idx in &self.column_indices {
            col_values.push(extract_f64_column(data, col_idx)?);
        }

        // Compute per-row norms across numeric columns.
        let mut norms: Vec<f64> = vec![0.0; data.row_count];
        for row in 0..data.row_count {
            let mut norm_val = 0.0f64;
            for col_vals in &col_values {
                if let Some(v) = col_vals[row] {
                    match self.norm {
                        NormType::L1 => norm_val += v.abs(),
                        NormType::L2 => norm_val += v * v,
                    }
                }
            }
            norms[row] = match self.norm {
                NormType::L1 => norm_val.max(f64::EPSILON),
                NormType::L2 => norm_val.sqrt().max(f64::EPSILON),
            };
        }

        // Scale each value by 1/norm.
        let mut columns = data.columns.clone();
        for (i, &col_idx) in self.column_indices.iter().enumerate() {
            let scaled: Vec<Option<f64>> = col_values[i]
                .iter()
                .enumerate()
                .map(|(row, v)| v.map(|x| x / norms[row]))
                .collect();
            columns[col_idx] = ColumnData::Float64(scaled);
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
        let norm_str = match self.norm {
            NormType::L1 => "l1",
            NormType::L2 => "l2",
        };
        Ok(serde_json::json!({
            "type": "Normalizer",
            "norm": norm_str,
            "column_indices": self.column_indices,
            "fitted": self.fitted,
        }))
    }

    fn from_json(json: &serde_json::Value) -> Result<Box<dyn Transform>, ModelError> {
        let norm = match json.get("norm").and_then(|v| v.as_str()).unwrap_or("l2") {
            "l1" => NormType::L1,
            _ => NormType::L2,
        };
        let column_indices: Vec<usize> = serde_json::from_value(
            json.get("column_indices")
                .cloned()
                .unwrap_or(serde_json::Value::Array(vec![])),
        )?;
        let fitted = json
            .get("fitted")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);

        Ok(Box::new(Normalizer {
            norm,
            column_indices,
            fitted,
        }))
    }
}
