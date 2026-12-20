//! LogTransform: applies a logarithmic transformation to numeric columns.
//!
//! Supports two modes:
//! - `Log1p`: computes `ln(1 + x)`, safe for non-negative values including zero.
//! - `Log`: computes `ln(x)`, requires strictly positive values.

use crate::core::ModelError;
use crate::data::{ColumnData, DataBatch, DatasetSchema};
use crate::preprocessing::transform::{
    assert_fitted, extract_f64_column, numeric_column_indices, Transform,
};

/// Mode of the log transformation.
/// Log1p: ln(1+x) for non-negative values; Log: ln(x) for positive values.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LogMode {
    /// `ln(1 + x)` -- safe for zero values.
    Log1p,
    /// `ln(x)` -- requires strictly positive values.
    Log,
}

/// Applies a log transformation to numeric columns.
///
/// Useful for reducing the impact of outliers and normalizing skewed distributions.
pub struct LogTransform {
    /// Which log function to apply.
    pub mode: LogMode,
    /// Indices of numeric columns.
    column_indices: Vec<usize>,
    fitted: bool,
}

impl LogTransform {
    /// Create a new LogTransform with `log1p` mode (default).
    pub fn new() -> Self {
        Self {
            mode: LogMode::Log1p,
            column_indices: Vec::new(),
            fitted: false,
        }
    }

    /// Create a new LogTransform with a specific mode.
    pub fn with_mode(mode: LogMode) -> Self {
        Self {
            mode,
            column_indices: Vec::new(),
            fitted: false,
        }
    }
}

impl Default for LogTransform {
    fn default() -> Self {
        Self::new()
    }
}

impl Transform for LogTransform {
    fn name(&self) -> &str {
        "LogTransform"
    }

    fn fit(&mut self, _data: &DataBatch, schema: &DatasetSchema) -> Result<(), ModelError> {
        self.column_indices = numeric_column_indices(schema);
        self.fitted = true;
        Ok(())
    }

    fn transform(&self, data: &DataBatch) -> Result<DataBatch, ModelError> {
        assert_fitted(self)?;
        let mut columns = data.columns.clone();

        for &col_idx in &self.column_indices {
            let values = extract_f64_column(data, col_idx)?;
            let transformed: Vec<Option<f64>> = values
                .iter()
                .map(|v| {
                    v.map(|x| match self.mode {
                        LogMode::Log1p => (1.0 + x).ln(),
                        LogMode::Log => {
                            if x > 0.0 {
                                x.ln()
                            } else {
                                f64::NEG_INFINITY
                            }
                        }
                    })
                })
                .collect();
            columns[col_idx] = ColumnData::Float64(transformed);
        }

        Ok(DataBatch {
            columns,
            row_count: data.row_count,
        })
    }

    fn inverse_transform(&self, data: &DataBatch) -> Result<DataBatch, ModelError> {
        assert_fitted(self)?;
        let mut columns = data.columns.clone();

        for &col_idx in &self.column_indices {
            let values = extract_f64_column(data, col_idx)?;
            let original: Vec<Option<f64>> = values
                .iter()
                .map(|v| {
                    v.map(|x| match self.mode {
                        LogMode::Log1p => x.exp() - 1.0,
                        LogMode::Log => x.exp(),
                    })
                })
                .collect();
            columns[col_idx] = ColumnData::Float64(original);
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
        let mode_str = match self.mode {
            LogMode::Log1p => "log1p",
            LogMode::Log => "log",
        };
        Ok(serde_json::json!({
            "type": "LogTransform",
            "mode": mode_str,
            "column_indices": self.column_indices,
            "fitted": self.fitted,
        }))
    }

    fn from_json(json: &serde_json::Value) -> Result<Box<dyn Transform>, ModelError> {
        let mode = match json.get("mode").and_then(|v| v.as_str()).unwrap_or("log1p") {
            "log" => LogMode::Log,
            _ => LogMode::Log1p,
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

        Ok(Box::new(LogTransform {
            mode,
            column_indices,
            fitted,
        }))
    }
}
