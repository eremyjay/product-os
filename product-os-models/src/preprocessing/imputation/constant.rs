//! ConstantImputer: fills missing values with a user-specified constant.

use crate::core::ModelError;
use crate::data::{ColumnData, DataBatch, DatasetSchema};
use crate::preprocessing::transform::{assert_fitted, Transform};

/// Fills missing values with a configurable constant value.
///
/// Works with numeric columns (fills with a `f64` constant) and
/// string columns (fills with a string constant).
pub struct ConstantImputer {
    /// Numeric fill value (used for Float64 and Int64 columns).
    pub fill_numeric: f64,
    /// String fill value (used for Str columns).
    pub fill_string: String,
    fitted: bool,
}

impl ConstantImputer {
    /// Create a new ConstantImputer with the given fill values.
    pub fn new(fill_numeric: f64, fill_string: &str) -> Self {
        Self {
            fill_numeric,
            fill_string: fill_string.to_string(),
            fitted: false,
        }
    }

    /// Create a ConstantImputer that fills numeric columns with 0 and strings with "".
    pub fn zeros() -> Self {
        Self::new(0.0, "")
    }
}

impl Default for ConstantImputer {
    fn default() -> Self {
        Self::zeros()
    }
}

impl Transform for ConstantImputer {
    fn name(&self) -> &str {
        "ConstantImputer"
    }

    fn fit(&mut self, _data: &DataBatch, _schema: &DatasetSchema) -> Result<(), ModelError> {
        // No parameters to learn -- just mark as fitted.
        self.fitted = true;
        Ok(())
    }

    fn transform(&self, data: &DataBatch) -> Result<DataBatch, ModelError> {
        assert_fitted(self)?;
        let mut columns = Vec::with_capacity(data.columns.len());

        for col in &data.columns {
            let new_col = match col {
                ColumnData::Float64(vals) => ColumnData::Float64(
                    vals.iter()
                        .map(|v| Some(v.unwrap_or(self.fill_numeric)))
                        .collect(),
                ),
                ColumnData::Int64(vals) => ColumnData::Int64(
                    vals.iter()
                        .map(|v| Some(v.unwrap_or(self.fill_numeric as i64)))
                        .collect(),
                ),
                ColumnData::Bool(vals) => {
                    ColumnData::Bool(vals.iter().map(|v| Some(v.unwrap_or(false))).collect())
                }
                ColumnData::Str(vals) => ColumnData::Str(
                    vals.iter()
                        .map(|v| Some(v.clone().unwrap_or_else(|| self.fill_string.clone())))
                        .collect(),
                ),
            };
            columns.push(new_col);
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
            "type": "ConstantImputer",
            "fill_numeric": self.fill_numeric,
            "fill_string": self.fill_string,
            "fitted": self.fitted,
        }))
    }

    fn from_json(json: &serde_json::Value) -> Result<Box<dyn Transform>, ModelError> {
        let fill_numeric = json
            .get("fill_numeric")
            .and_then(|v| v.as_f64())
            .unwrap_or(0.0);
        let fill_string = json
            .get("fill_string")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let fitted = json
            .get("fitted")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);

        Ok(Box::new(ConstantImputer {
            fill_numeric,
            fill_string,
            fitted,
        }))
    }
}
