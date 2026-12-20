//! LabelEncoder: maps categorical string values to integer labels.
//!
//! Each unique category value is assigned a unique integer (starting from 0).
//! The mapping is learned during fitting and stored for consistent encoding.

use std::collections::HashMap;

use crate::core::ModelError;
use crate::data::{ColumnData, ColumnType, DataBatch, DatasetSchema};
use crate::preprocessing::transform::{assert_fitted, extract_str_column, Transform};

/// Encodes categorical string columns as integer labels.
///
/// # Example
///
/// Given `["cat", "dog", "cat", "bird"]`, produces `[1, 2, 1, 0]`
/// (categories sorted alphabetically: bird=0, cat=1, dog=2).
pub struct LabelEncoder {
    /// Per-column: mapping from category string to integer label.
    mappings: HashMap<usize, HashMap<String, i64>>,
    /// Per-column: reverse mapping from label to category string.
    reverse_mappings: HashMap<usize, HashMap<i64, String>>,
    /// Indices of categorical / text columns.
    column_indices: Vec<usize>,
    fitted: bool,
}

impl LabelEncoder {
    /// Create a new (unfitted) LabelEncoder.
    pub fn new() -> Self {
        Self {
            mappings: HashMap::new(),
            reverse_mappings: HashMap::new(),
            column_indices: Vec::new(),
            fitted: false,
        }
    }
}

impl Default for LabelEncoder {
    fn default() -> Self {
        Self::new()
    }
}

impl Transform for LabelEncoder {
    fn name(&self) -> &str {
        "LabelEncoder"
    }

    fn fit(&mut self, data: &DataBatch, schema: &DatasetSchema) -> Result<(), ModelError> {
        self.column_indices = schema
            .columns
            .iter()
            .enumerate()
            .filter(|(_, c)| matches!(c.column_type, ColumnType::Categorical | ColumnType::Text))
            .map(|(i, _)| i)
            .collect();

        self.mappings.clear();
        self.reverse_mappings.clear();

        for &col_idx in &self.column_indices {
            let values = extract_str_column(data, col_idx)?;
            let mut unique: Vec<String> = values
                .iter()
                .filter_map(|v| v.clone())
                .collect::<std::collections::HashSet<_>>()
                .into_iter()
                .collect();
            unique.sort(); // Deterministic ordering.

            let mut forward = HashMap::new();
            let mut reverse = HashMap::new();
            for (i, cat) in unique.into_iter().enumerate() {
                forward.insert(cat.clone(), i as i64);
                reverse.insert(i as i64, cat);
            }
            self.mappings.insert(col_idx, forward);
            self.reverse_mappings.insert(col_idx, reverse);
        }

        self.fitted = true;
        Ok(())
    }

    fn transform(&self, data: &DataBatch) -> Result<DataBatch, ModelError> {
        assert_fitted(self)?;
        let mut columns = data.columns.clone();

        for &col_idx in &self.column_indices {
            let values = extract_str_column(data, col_idx)?;
            let mapping = self.mappings.get(&col_idx).ok_or_else(|| {
                ModelError::InvalidInput(format!("No mapping for column {}", col_idx))
            })?;

            let encoded: Vec<Option<i64>> = values
                .iter()
                .map(|v| match v {
                    Some(s) => mapping.get(s).copied().or(Some(-1)),
                    None => None,
                })
                .collect();
            columns[col_idx] = ColumnData::Int64(encoded);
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
            let col = data.columns.get(col_idx).ok_or_else(|| {
                ModelError::InvalidInput(format!("Column {} out of range", col_idx))
            })?;

            let reverse = self.reverse_mappings.get(&col_idx).ok_or_else(|| {
                ModelError::InvalidInput(format!("No reverse mapping for column {}", col_idx))
            })?;

            match col {
                ColumnData::Int64(vals) => {
                    let decoded: Vec<Option<String>> = vals
                        .iter()
                        .map(|v| v.and_then(|i| reverse.get(&i).cloned()))
                        .collect();
                    columns[col_idx] = ColumnData::Str(decoded);
                }
                _ => {
                    return Err(ModelError::InvalidInput(format!(
                        "Expected Int64 column for inverse label encoding at column {}",
                        col_idx
                    )));
                }
            }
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
        let mappings: HashMap<String, HashMap<String, i64>> = self
            .mappings
            .iter()
            .map(|(k, v)| (k.to_string(), v.clone()))
            .collect();
        Ok(serde_json::json!({
            "type": "LabelEncoder",
            "mappings": mappings,
            "column_indices": self.column_indices,
            "fitted": self.fitted,
        }))
    }

    fn from_json(json: &serde_json::Value) -> Result<Box<dyn Transform>, ModelError> {
        let mappings_raw: HashMap<String, HashMap<String, i64>> = serde_json::from_value(
            json.get("mappings")
                .cloned()
                .unwrap_or(serde_json::json!({})),
        )?;
        let mappings: HashMap<usize, HashMap<String, i64>> = mappings_raw
            .into_iter()
            .map(|(k, v)| {
                k.parse::<usize>()
                    .map(|idx| (idx, v))
                    .map_err(|_| ModelError::Serialization("invalid column index".into()))
            })
            .collect::<Result<_, _>>()?;

        // Build reverse mappings.
        let reverse_mappings: HashMap<usize, HashMap<i64, String>> = mappings
            .iter()
            .map(|(col, fwd)| {
                let rev: HashMap<i64, String> = fwd.iter().map(|(k, v)| (*v, k.clone())).collect();
                (*col, rev)
            })
            .collect();

        let column_indices: Vec<usize> = serde_json::from_value(
            json.get("column_indices")
                .cloned()
                .unwrap_or(serde_json::Value::Array(vec![])),
        )?;
        let fitted = json
            .get("fitted")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);

        Ok(Box::new(LabelEncoder {
            mappings,
            reverse_mappings,
            column_indices,
            fitted,
        }))
    }
}
