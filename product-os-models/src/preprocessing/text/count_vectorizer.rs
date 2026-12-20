//! CountVectorizer: converts text columns to bag-of-words count features.
//!
//! During fitting, a vocabulary is learned from the training data. During
//! transformation, each text document is converted to a vector of token counts.

use std::collections::HashMap;

use super::tokenizer::TextTokenizer;
use crate::core::ModelError;
use crate::data::{ColumnData, ColumnType, DataBatch, DatasetSchema};
use crate::preprocessing::transform::{assert_fitted, Transform};

/// Converts text columns to numeric count features using a learned vocabulary.
///
/// Each unique token in the training data becomes a new numeric column.
pub struct CountVectorizer {
    /// Maximum vocabulary size (if set, keeps only the most frequent terms).
    pub max_features: Option<usize>,
    /// Internal tokenizer.
    tokenizer: TextTokenizer,
    /// Learned vocabulary: token -> index.
    vocabulary: HashMap<String, usize>,
    /// Ordered vocabulary (for deterministic column ordering).
    vocab_list: Vec<String>,
    /// Indices of text columns to vectorize.
    column_indices: Vec<usize>,
    fitted: bool,
}

impl CountVectorizer {
    /// Create a new CountVectorizer with default settings.
    pub fn new() -> Self {
        Self {
            max_features: None,
            tokenizer: TextTokenizer::new(),
            vocabulary: HashMap::new(),
            vocab_list: Vec::new(),
            column_indices: Vec::new(),
            fitted: false,
        }
    }

    /// Create a CountVectorizer with a maximum vocabulary size.
    pub fn with_max_features(max_features: usize) -> Self {
        Self {
            max_features: Some(max_features),
            tokenizer: TextTokenizer::new(),
            vocabulary: HashMap::new(),
            vocab_list: Vec::new(),
            column_indices: Vec::new(),
            fitted: false,
        }
    }
}

impl Default for CountVectorizer {
    fn default() -> Self {
        Self::new()
    }
}

impl Transform for CountVectorizer {
    fn name(&self) -> &str {
        "CountVectorizer"
    }

    fn fit(&mut self, data: &DataBatch, schema: &DatasetSchema) -> Result<(), ModelError> {
        self.column_indices = schema
            .columns
            .iter()
            .enumerate()
            .filter(|(_, c)| matches!(c.column_type, ColumnType::Text))
            .map(|(i, _)| i)
            .collect();

        // Count term frequencies across all text columns.
        let mut term_freq: HashMap<String, usize> = HashMap::new();

        for &col_idx in &self.column_indices {
            if let ColumnData::Str(vals) = &data.columns[col_idx] {
                for val in vals.iter().filter_map(|v| v.as_ref()) {
                    let tokens = self.tokenizer.tokenize(val);
                    for token in tokens {
                        *term_freq.entry(token).or_default() += 1;
                    }
                }
            }
        }

        // Sort by frequency descending, then alphabetically for ties.
        let mut terms: Vec<(String, usize)> = term_freq.into_iter().collect();
        terms.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));

        // Apply max_features limit.
        if let Some(max) = self.max_features {
            terms.truncate(max);
        }

        self.vocab_list = terms.into_iter().map(|(t, _)| t).collect();
        self.vocabulary = self
            .vocab_list
            .iter()
            .enumerate()
            .map(|(i, t)| (t.clone(), i))
            .collect();

        self.fitted = true;
        Ok(())
    }

    fn transform(&self, data: &DataBatch) -> Result<DataBatch, ModelError> {
        assert_fitted(self)?;

        let n = data.row_count;
        let vocab_size = self.vocab_list.len();

        // Keep non-text columns.
        let text_set: std::collections::HashSet<usize> =
            self.column_indices.iter().cloned().collect();
        let mut result_columns: Vec<ColumnData> = Vec::new();
        for (idx, col) in data.columns.iter().enumerate() {
            if !text_set.contains(&idx) {
                result_columns.push(col.clone());
            }
        }

        // Create count vectors for each text column.
        for &col_idx in &self.column_indices {
            // Initialize count matrix.
            let mut counts: Vec<Vec<f64>> = vec![vec![0.0; n]; vocab_size];

            if let ColumnData::Str(vals) = &data.columns[col_idx] {
                for (row, val) in vals.iter().enumerate() {
                    if let Some(text) = val {
                        let tokens = self.tokenizer.tokenize(text);
                        for token in &tokens {
                            if let Some(&idx) = self.vocabulary.get(token) {
                                counts[idx][row] += 1.0;
                            }
                        }
                    }
                }
            }

            // Add a column per vocabulary term.
            for term_counts in counts {
                result_columns.push(ColumnData::Float64(
                    term_counts.into_iter().map(Some).collect(),
                ));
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
        Ok(serde_json::json!({
            "type": "CountVectorizer",
            "max_features": self.max_features,
            "vocab_list": self.vocab_list,
            "column_indices": self.column_indices,
            "fitted": self.fitted,
        }))
    }

    fn from_json(json: &serde_json::Value) -> Result<Box<dyn Transform>, ModelError> {
        let max_features = json
            .get("max_features")
            .and_then(|v| v.as_u64())
            .map(|v| v as usize);
        let vocab_list: Vec<String> = serde_json::from_value(
            json.get("vocab_list")
                .cloned()
                .unwrap_or(serde_json::Value::Array(vec![])),
        )?;
        let vocabulary: HashMap<String, usize> = vocab_list
            .iter()
            .enumerate()
            .map(|(i, t)| (t.clone(), i))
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

        Ok(Box::new(CountVectorizer {
            max_features,
            tokenizer: TextTokenizer::new(),
            vocabulary,
            vocab_list,
            column_indices,
            fitted,
        }))
    }
}
