//! OrdinalEncoder: maps categories to integers with a user-specified ordering.
//!
//! Unlike [`LabelEncoder`](super::LabelEncoder) which sorts categories
//! alphabetically, `OrdinalEncoder` respects an explicit ordering provided
//! by the user (e.g., `["low", "medium", "high"]` -> `[0, 1, 2]`).

use std::collections::HashMap;

use crate::core::ModelError;
use crate::data::{ColumnData, ColumnType, DataBatch, DatasetSchema};
use crate::preprocessing::transform::{assert_fitted, extract_str_column, Transform};

/// Encodes categorical columns using a user-defined ordinal mapping.
///
/// # Example
///
/// ```rust,ignore
/// let mut enc = OrdinalEncoder::new();
/// enc.set_ordering("size", &["small", "medium", "large"]);
/// // After fitting: "small"->0, "medium"->1, "large"->2
/// ```
pub struct OrdinalEncoder {
    /// Per-column-name: the ordered list of categories.
    orderings: HashMap<String, Vec<String>>,
    /// Per-column-index: forward mapping (category -> ordinal).
    mappings: HashMap<usize, HashMap<String, i64>>,
    /// Indices of categorical columns.
    column_indices: Vec<usize>,
    fitted: bool,
}

impl OrdinalEncoder {
    /// Create a new (unfitted) OrdinalEncoder.
    pub fn new() -> Self {
        Self {
            orderings: HashMap::new(),
            mappings: HashMap::new(),
            column_indices: Vec::new(),
            fitted: false,
        }
    }

    /// Set the category ordering for a specific column by name.
    ///
    /// Categories not in the ordering will be assigned the next available integer.
    pub fn set_ordering(&mut self, column_name: &str, categories: &[&str]) -> &mut Self {
        self.orderings.insert(
            column_name.to_string(),
            categories.iter().map(|s| s.to_string()).collect(),
        );
        self
    }
}

impl Default for OrdinalEncoder {
    fn default() -> Self {
        Self::new()
    }
}

impl Transform for OrdinalEncoder {
    fn name(&self) -> &str {
        "OrdinalEncoder"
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

        for &col_idx in &self.column_indices {
            let col_name = &schema.columns[col_idx].name;
            let values = extract_str_column(data, col_idx)?;

            let mut mapping = HashMap::new();

            if let Some(ordering) = self.orderings.get(col_name) {
                // Use the explicit ordering.
                for (i, cat) in ordering.iter().enumerate() {
                    mapping.insert(cat.clone(), i as i64);
                }
                // Assign remaining unseen categories.
                let mut next = ordering.len() as i64;
                let mut extra: Vec<String> = values
                    .iter()
                    .filter_map(|v| v.clone())
                    .filter(|s| !mapping.contains_key(s))
                    .collect::<std::collections::HashSet<_>>()
                    .into_iter()
                    .collect();
                extra.sort();
                for cat in extra {
                    mapping.insert(cat, next);
                    next += 1;
                }
            } else {
                // Fall back to alphabetical ordering (like LabelEncoder).
                let mut unique: Vec<String> = values
                    .iter()
                    .filter_map(|v| v.clone())
                    .collect::<std::collections::HashSet<_>>()
                    .into_iter()
                    .collect();
                unique.sort();
                for (i, cat) in unique.into_iter().enumerate() {
                    mapping.insert(cat, i as i64);
                }
            }

            self.mappings.insert(col_idx, mapping);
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
            "type": "OrdinalEncoder",
            "orderings": self.orderings,
            "mappings": mappings,
            "column_indices": self.column_indices,
            "fitted": self.fitted,
        }))
    }

    fn from_json(json: &serde_json::Value) -> Result<Box<dyn Transform>, ModelError> {
        let orderings: HashMap<String, Vec<String>> = serde_json::from_value(
            json.get("orderings")
                .cloned()
                .unwrap_or(serde_json::json!({})),
        )?;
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
        let column_indices: Vec<usize> = serde_json::from_value(
            json.get("column_indices")
                .cloned()
                .unwrap_or(serde_json::Value::Array(vec![])),
        )?;
        let fitted = json
            .get("fitted")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);

        Ok(Box::new(OrdinalEncoder {
            orderings,
            mappings,
            column_indices,
            fitted,
        }))
    }
}
