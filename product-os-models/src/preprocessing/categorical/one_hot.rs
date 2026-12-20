//! OneHotEncoder: converts categorical string columns into binary indicator columns.
//!
//! For each unique category value seen during fitting, a new binary column is created.
//! Unknown categories encountered during transform are handled according to the
//! configured strategy (ignore with all-zeros, or error).

use std::collections::{HashMap, HashSet};

use crate::core::ModelError;
use crate::data::{ColumnData, ColumnType, DataBatch, DatasetSchema};
use crate::preprocessing::transform::{assert_fitted, extract_str_column, Transform};

/// Strategy for handling unknown categories during transform.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnknownCategoryStrategy {
    /// Encode as all-zero vector (safe default).
    Ignore,
    /// Return an error if an unknown category is encountered.
    Error,
}

/// One-hot encodes categorical string columns.
///
/// # Example
///
/// Given a column `["cat", "dog", "cat"]`, produces two columns:
/// - `cat`: `[1, 0, 1]`
/// - `dog`: `[0, 1, 0]`
pub struct OneHotEncoder {
    /// How to handle unknown categories.
    pub unknown_strategy: UnknownCategoryStrategy,
    /// Per-column: mapping from category to its index in the one-hot vector.
    categories: HashMap<usize, Vec<String>>,
    /// Indices of categorical / text string columns.
    column_indices: Vec<usize>,
    fitted: bool,
}

impl OneHotEncoder {
    /// Create a new OneHotEncoder with the default `Ignore` strategy.
    pub fn new() -> Self {
        Self {
            unknown_strategy: UnknownCategoryStrategy::Ignore,
            categories: HashMap::new(),
            column_indices: Vec::new(),
            fitted: false,
        }
    }

    /// Create a OneHotEncoder with a custom unknown category strategy.
    pub fn with_strategy(strategy: UnknownCategoryStrategy) -> Self {
        Self {
            unknown_strategy: strategy,
            categories: HashMap::new(),
            column_indices: Vec::new(),
            fitted: false,
        }
    }
}

impl Default for OneHotEncoder {
    fn default() -> Self {
        Self::new()
    }
}

impl Transform for OneHotEncoder {
    fn name(&self) -> &str {
        "OneHotEncoder"
    }

    fn fit(&mut self, data: &DataBatch, schema: &DatasetSchema) -> Result<(), ModelError> {
        self.column_indices = schema
            .columns
            .iter()
            .enumerate()
            .filter(|(_, c)| matches!(c.column_type, ColumnType::Categorical | ColumnType::Text))
            .map(|(i, _)| i)
            .collect();

        self.categories.clear();

        for &col_idx in &self.column_indices {
            let values = extract_str_column(data, col_idx)?;
            let mut seen = HashSet::new();
            let mut categories = Vec::new();
            for v in &values {
                if let Some(s) = v {
                    if seen.insert(s.clone()) {
                        categories.push(s.clone());
                    }
                }
            }
            categories.sort(); // Deterministic ordering.
            self.categories.insert(col_idx, categories);
        }

        self.fitted = true;
        Ok(())
    }

    fn transform(&self, data: &DataBatch) -> Result<DataBatch, ModelError> {
        assert_fitted(self)?;

        let cat_set: HashSet<usize> = self.column_indices.iter().cloned().collect();
        let n = data.row_count;

        // Keep non-categorical columns.
        let mut result_columns: Vec<ColumnData> = Vec::new();
        for (idx, col) in data.columns.iter().enumerate() {
            if !cat_set.contains(&idx) {
                result_columns.push(col.clone());
            }
        }

        // Add one-hot columns for each categorical column.
        for &col_idx in &self.column_indices {
            let values = extract_str_column(data, col_idx)?;
            let cats = self.categories.get(&col_idx).ok_or_else(|| {
                ModelError::InvalidInput(format!("No categories learned for column {}", col_idx))
            })?;

            for cat in cats {
                let col_data: Vec<Option<f64>> = values
                    .iter()
                    .map(|v| match v {
                        Some(s) if s == cat => Some(1.0),
                        Some(s) => {
                            if self.unknown_strategy == UnknownCategoryStrategy::Error
                                && !cats.contains(s)
                            {
                                // This error case is handled below by checking return value.
                                Some(0.0) // Will be caught in the error-checking pass.
                            } else {
                                Some(0.0)
                            }
                        }
                        None => Some(0.0),
                    })
                    .collect();
                result_columns.push(ColumnData::Float64(col_data));
            }

            // Check for unknown categories if strategy is Error.
            if self.unknown_strategy == UnknownCategoryStrategy::Error {
                let known: HashSet<&str> = cats.iter().map(|s| s.as_str()).collect();
                for v in &values {
                    if let Some(s) = v {
                        if !known.contains(s.as_str()) {
                            return Err(ModelError::InvalidInput(format!(
                                "Unknown category '{}' in column {}",
                                s, col_idx
                            )));
                        }
                    }
                }
            }
        }

        Ok(DataBatch {
            columns: result_columns,
            row_count: n,
        })
    }

    fn is_fitted(&self) -> bool {
        self.fitted
    }

    fn to_json(&self) -> Result<serde_json::Value, ModelError> {
        let cats: HashMap<String, Vec<String>> = self
            .categories
            .iter()
            .map(|(k, v)| (k.to_string(), v.clone()))
            .collect();
        let strategy = match self.unknown_strategy {
            UnknownCategoryStrategy::Ignore => "ignore",
            UnknownCategoryStrategy::Error => "error",
        };
        Ok(serde_json::json!({
            "type": "OneHotEncoder",
            "categories": cats,
            "column_indices": self.column_indices,
            "unknown_strategy": strategy,
            "fitted": self.fitted,
        }))
    }

    fn from_json(json: &serde_json::Value) -> Result<Box<dyn Transform>, ModelError> {
        let cats_raw: HashMap<String, Vec<String>> = serde_json::from_value(
            json.get("categories")
                .cloned()
                .unwrap_or(serde_json::json!({})),
        )?;
        let categories: HashMap<usize, Vec<String>> = cats_raw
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
        let strategy = match json.get("unknown_strategy").and_then(|v| v.as_str()) {
            Some("error") => UnknownCategoryStrategy::Error,
            _ => UnknownCategoryStrategy::Ignore,
        };
        let fitted = json
            .get("fitted")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);

        Ok(Box::new(OneHotEncoder {
            unknown_strategy: strategy,
            categories,
            column_indices,
            fitted,
        }))
    }
}
