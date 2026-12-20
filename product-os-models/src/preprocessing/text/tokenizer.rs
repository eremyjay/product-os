//! TextTokenizer: basic whitespace/punctuation tokenizer.
//!
//! Provides a simple text tokenization pipeline with optional lowercasing
//! and stopword removal. This transform replaces string columns with
//! tokenized string columns (space-separated tokens).

use std::collections::HashSet;

use crate::core::ModelError;
use crate::data::{ColumnData, ColumnType, DataBatch, DatasetSchema};
use crate::preprocessing::transform::{assert_fitted, Transform};

/// Default English stopwords (subset).
const DEFAULT_STOPWORDS: &[&str] = &[
    "a", "an", "the", "is", "was", "are", "were", "be", "been", "being", "have", "has", "had",
    "do", "does", "did", "will", "would", "could", "should", "may", "might", "shall", "can",
    "need", "dare", "ought", "used", "to", "of", "in", "for", "on", "with", "at", "by", "from",
    "as", "into", "through", "during", "before", "after", "above", "below", "between", "out",
    "off", "over", "under", "again", "further", "then", "once", "here", "there", "when", "where",
    "why", "how", "all", "both", "each", "few", "more", "most", "other", "some", "such", "no",
    "nor", "not", "only", "own", "same", "so", "than", "too", "very", "just", "and", "but", "or",
    "if", "while", "that", "this", "it", "i", "me", "my", "we", "our", "you", "your", "he", "him",
    "his", "she", "her", "they", "them", "their", "what", "which", "who", "whom",
];

/// A basic text tokenizer with optional lowercasing and stopword removal.
///
/// The tokenizer splits text on whitespace and punctuation, producing
/// a cleaned space-separated token string.
pub struct TextTokenizer {
    /// Whether to lowercase all tokens.
    pub lowercase: bool,
    /// Whether to remove stopwords.
    pub remove_stopwords: bool,
    /// Custom stopword set (if empty, uses defaults when `remove_stopwords` is true).
    pub stopwords: HashSet<String>,
    /// Indices of text columns.
    column_indices: Vec<usize>,
    fitted: bool,
}

impl TextTokenizer {
    /// Create a new TextTokenizer with default settings (lowercase + stopword removal).
    pub fn new() -> Self {
        Self {
            lowercase: true,
            remove_stopwords: true,
            stopwords: DEFAULT_STOPWORDS.iter().map(|s| s.to_string()).collect(),
            column_indices: Vec::new(),
            fitted: false,
        }
    }

    /// Create a tokenizer with custom settings.
    pub fn with_options(lowercase: bool, remove_stopwords: bool) -> Self {
        Self {
            lowercase,
            remove_stopwords,
            stopwords: if remove_stopwords {
                DEFAULT_STOPWORDS.iter().map(|s| s.to_string()).collect()
            } else {
                HashSet::new()
            },
            column_indices: Vec::new(),
            fitted: false,
        }
    }

    /// Tokenize a single text string.
    pub fn tokenize(&self, text: &str) -> Vec<String> {
        let processed = if self.lowercase {
            text.to_lowercase()
        } else {
            text.to_string()
        };

        processed
            .split(|c: char| !c.is_alphanumeric())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .filter(|s| !self.remove_stopwords || !self.stopwords.contains(s))
            .collect()
    }
}

impl Default for TextTokenizer {
    fn default() -> Self {
        Self::new()
    }
}

impl Transform for TextTokenizer {
    fn name(&self) -> &str {
        "TextTokenizer"
    }

    fn fit(&mut self, _data: &DataBatch, schema: &DatasetSchema) -> Result<(), ModelError> {
        self.column_indices = schema
            .columns
            .iter()
            .enumerate()
            .filter(|(_, c)| matches!(c.column_type, ColumnType::Text))
            .map(|(i, _)| i)
            .collect();
        self.fitted = true;
        Ok(())
    }

    fn transform(&self, data: &DataBatch) -> Result<DataBatch, ModelError> {
        assert_fitted(self)?;
        let mut columns = data.columns.clone();

        for &col_idx in &self.column_indices {
            if let ColumnData::Str(vals) = &data.columns[col_idx] {
                let tokenized: Vec<Option<String>> = vals
                    .iter()
                    .map(|v| v.as_ref().map(|text| self.tokenize(text).join(" ")))
                    .collect();
                columns[col_idx] = ColumnData::Str(tokenized);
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
        Ok(serde_json::json!({
            "type": "TextTokenizer",
            "lowercase": self.lowercase,
            "remove_stopwords": self.remove_stopwords,
            "column_indices": self.column_indices,
            "fitted": self.fitted,
        }))
    }

    fn from_json(json: &serde_json::Value) -> Result<Box<dyn Transform>, ModelError> {
        let lowercase = json
            .get("lowercase")
            .and_then(|v| v.as_bool())
            .unwrap_or(true);
        let remove_stopwords = json
            .get("remove_stopwords")
            .and_then(|v| v.as_bool())
            .unwrap_or(true);
        let column_indices: Vec<usize> = serde_json::from_value(
            json.get("column_indices")
                .cloned()
                .unwrap_or(serde_json::Value::Array(vec![])),
        )?;
        let fitted = json
            .get("fitted")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);

        Ok(Box::new(TextTokenizer {
            lowercase,
            remove_stopwords,
            stopwords: if remove_stopwords {
                DEFAULT_STOPWORDS.iter().map(|s| s.to_string()).collect()
            } else {
                HashSet::new()
            },
            column_indices,
            fitted,
        }))
    }
}
