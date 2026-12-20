//! ModeImputer: fills missing values with the most frequent value per column.
//!
//! Works with both numeric and string columns.

use std::collections::HashMap;

use crate::core::ModelError;
use crate::data::{ColumnData, DataBatch, DatasetSchema};
use crate::preprocessing::transform::{assert_fitted, Transform};

/// Fill value learned during fitting (either numeric or string).
#[derive(Debug, Clone)]
enum FillValue {
    Float(f64),
    Int(i64),
    Str(String),
    /// No mode could be determined (all values are null).
    None,
}

/// Fills missing values with the most frequent (mode) value per column.
pub struct ModeImputer {
    /// Per-column fill values.
    fill_values: Vec<FillValue>,
    fitted: bool,
}

impl ModeImputer {
    /// Create a new (unfitted) ModeImputer.
    pub fn new() -> Self {
        Self {
            fill_values: Vec::new(),
            fitted: false,
        }
    }
}

impl Default for ModeImputer {
    fn default() -> Self {
        Self::new()
    }
}

impl Transform for ModeImputer {
    fn name(&self) -> &str {
        "ModeImputer"
    }

    fn fit(&mut self, data: &DataBatch, _schema: &DatasetSchema) -> Result<(), ModelError> {
        self.fill_values = Vec::with_capacity(data.columns.len());

        for col in &data.columns {
            let fill = match col {
                ColumnData::Float64(vals) => {
                    let mut counts: HashMap<i64, usize> = HashMap::new();
                    for v in vals.iter().filter_map(|v| *v) {
                        // Use bit representation for hashing f64.
                        *counts.entry(v.to_bits() as i64).or_default() += 1;
                    }
                    if let Some((&bits, _)) = counts.iter().max_by_key(|(_, c)| *c) {
                        FillValue::Float(f64::from_bits(bits as u64))
                    } else {
                        FillValue::None
                    }
                }
                ColumnData::Int64(vals) => {
                    let mut counts: HashMap<i64, usize> = HashMap::new();
                    for v in vals.iter().filter_map(|v| *v) {
                        *counts.entry(v).or_default() += 1;
                    }
                    if let Some((&val, _)) = counts.iter().max_by_key(|(_, c)| *c) {
                        FillValue::Int(val)
                    } else {
                        FillValue::None
                    }
                }
                ColumnData::Bool(vals) => {
                    let mut trues = 0usize;
                    let mut falses = 0usize;
                    for v in vals.iter().filter_map(|v| *v) {
                        if v {
                            trues += 1;
                        } else {
                            falses += 1;
                        }
                    }
                    if trues + falses == 0 {
                        FillValue::None
                    } else {
                        FillValue::Int(if trues >= falses { 1 } else { 0 })
                    }
                }
                ColumnData::Str(vals) => {
                    let mut counts: HashMap<&str, usize> = HashMap::new();
                    for v in vals.iter().filter_map(|v| v.as_deref()) {
                        *counts.entry(v).or_default() += 1;
                    }
                    if let Some((&val, _)) = counts.iter().max_by_key(|(_, c)| *c) {
                        FillValue::Str(val.to_string())
                    } else {
                        FillValue::None
                    }
                }
            };
            self.fill_values.push(fill);
        }

        self.fitted = true;
        Ok(())
    }

    fn transform(&self, data: &DataBatch) -> Result<DataBatch, ModelError> {
        assert_fitted(self)?;
        let mut columns = Vec::with_capacity(data.columns.len());

        for (col_idx, col) in data.columns.iter().enumerate() {
            let fill = self.fill_values.get(col_idx).unwrap_or(&FillValue::None);

            let new_col = match (col, fill) {
                (ColumnData::Float64(vals), FillValue::Float(f)) => {
                    ColumnData::Float64(vals.iter().map(|v| Some(v.unwrap_or(*f))).collect())
                }
                (ColumnData::Int64(vals), FillValue::Int(i)) => {
                    ColumnData::Int64(vals.iter().map(|v| Some(v.unwrap_or(*i))).collect())
                }
                (ColumnData::Str(vals), FillValue::Str(s)) => ColumnData::Str(
                    vals.iter()
                        .map(|v| Some(v.clone().unwrap_or_else(|| s.clone())))
                        .collect(),
                ),
                _ => col.clone(),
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
        let fills: Vec<serde_json::Value> = self
            .fill_values
            .iter()
            .map(|f| match f {
                FillValue::Float(v) => serde_json::json!({"type": "float", "value": v}),
                FillValue::Int(v) => serde_json::json!({"type": "int", "value": v}),
                FillValue::Str(v) => serde_json::json!({"type": "str", "value": v}),
                FillValue::None => serde_json::json!({"type": "none"}),
            })
            .collect();
        Ok(serde_json::json!({
            "type": "ModeImputer",
            "fill_values": fills,
            "fitted": self.fitted,
        }))
    }

    fn from_json(json: &serde_json::Value) -> Result<Box<dyn Transform>, ModelError> {
        let fills: Vec<serde_json::Value> = serde_json::from_value(
            json.get("fill_values")
                .cloned()
                .unwrap_or(serde_json::Value::Array(vec![])),
        )?;
        let fill_values: Vec<FillValue> = fills
            .iter()
            .map(|f| {
                let ty = f.get("type").and_then(|v| v.as_str()).unwrap_or("none");
                match ty {
                    "float" => {
                        let v = f.get("value").and_then(|v| v.as_f64()).unwrap_or(0.0);
                        FillValue::Float(v)
                    }
                    "int" => {
                        let v = f.get("value").and_then(|v| v.as_i64()).unwrap_or(0);
                        FillValue::Int(v)
                    }
                    "str" => {
                        let v = f
                            .get("value")
                            .and_then(|v| v.as_str())
                            .unwrap_or("")
                            .to_string();
                        FillValue::Str(v)
                    }
                    _ => FillValue::None,
                }
            })
            .collect();
        let fitted = json
            .get("fitted")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);

        Ok(Box::new(ModeImputer {
            fill_values,
            fitted,
        }))
    }
}
