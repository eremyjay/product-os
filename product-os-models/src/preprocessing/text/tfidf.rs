//! TfidfVectorizer: converts text columns to TF-IDF feature vectors.
//!
//! TF-IDF (Term Frequency - Inverse Document Frequency) weights each term
//! by how common it is in a document (TF) and how rare it is across all
//! documents (IDF), producing features that highlight discriminative words.
//!
//! ```text
//! TF-IDF(t, d) = TF(t, d) * IDF(t)
//! where IDF(t) = ln(N / (1 + df(t)))
//! ```

use std::collections::HashMap;

use super::tokenizer::TextTokenizer;
use crate::core::ModelError;
use crate::data::{ColumnData, ColumnType, DataBatch, DatasetSchema};
use crate::preprocessing::transform::{assert_fitted, Transform};

/// Converts text columns to TF-IDF weighted feature vectors.
pub struct TfidfVectorizer {
    /// Maximum vocabulary size.
    pub max_features: Option<usize>,
    /// Internal tokenizer.
    tokenizer: TextTokenizer,
    /// Learned vocabulary: token -> index.
    vocabulary: HashMap<String, usize>,
    /// Ordered vocabulary list.
    vocab_list: Vec<String>,
    /// Inverse document frequency per term.
    idf: Vec<f64>,
    /// Total number of documents seen during fitting.
    n_documents: usize,
    /// Indices of text columns.
    column_indices: Vec<usize>,
    fitted: bool,
}

impl TfidfVectorizer {
    /// Create a new TfidfVectorizer with default settings.
    pub fn new() -> Self {
        Self {
            max_features: None,
            tokenizer: TextTokenizer::new(),
            vocabulary: HashMap::new(),
            vocab_list: Vec::new(),
            idf: Vec::new(),
            n_documents: 0,
            column_indices: Vec::new(),
            fitted: false,
        }
    }

    /// Create a TfidfVectorizer with a maximum vocabulary size.
    pub fn with_max_features(max_features: usize) -> Self {
        Self {
            max_features: Some(max_features),
            ..Self::new()
        }
    }
}

impl Default for TfidfVectorizer {
    fn default() -> Self {
        Self::new()
    }
}

impl Transform for TfidfVectorizer {
    fn name(&self) -> &str {
        "TfidfVectorizer"
    }

    fn fit(&mut self, data: &DataBatch, schema: &DatasetSchema) -> Result<(), ModelError> {
        self.column_indices = schema
            .columns
            .iter()
            .enumerate()
            .filter(|(_, c)| matches!(c.column_type, ColumnType::Text))
            .map(|(i, _)| i)
            .collect();

        // Collect all documents.
        let mut documents: Vec<Vec<String>> = Vec::new();
        let mut term_freq: HashMap<String, usize> = HashMap::new();

        for &col_idx in &self.column_indices {
            if let ColumnData::Str(vals) = &data.columns[col_idx] {
                for val in vals.iter() {
                    if let Some(text) = val {
                        let tokens = self.tokenizer.tokenize(text);
                        for t in &tokens {
                            *term_freq.entry(t.clone()).or_default() += 1;
                        }
                        documents.push(tokens);
                    } else {
                        documents.push(Vec::new());
                    }
                }
            }
        }

        self.n_documents = documents.len();

        // Build vocabulary sorted by frequency.
        let mut terms: Vec<(String, usize)> = term_freq.into_iter().collect();
        terms.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));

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

        // Compute IDF: count documents containing each term.
        let mut doc_freq: Vec<usize> = vec![0; self.vocab_list.len()];
        for doc in &documents {
            let unique_tokens: std::collections::HashSet<&str> =
                doc.iter().map(|s| s.as_str()).collect();
            for token in unique_tokens {
                if let Some(&idx) = self.vocabulary.get(token) {
                    doc_freq[idx] += 1;
                }
            }
        }

        let n = self.n_documents as f64;
        self.idf = doc_freq
            .iter()
            .map(|&df| (n / (1.0 + df as f64)).ln())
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

        // Compute TF-IDF for each text column.
        for &col_idx in &self.column_indices {
            let mut tfidf_matrix: Vec<Vec<f64>> = vec![vec![0.0; n]; vocab_size];

            if let ColumnData::Str(vals) = &data.columns[col_idx] {
                for (row, val) in vals.iter().enumerate() {
                    if let Some(text) = val {
                        let tokens = self.tokenizer.tokenize(text);
                        let doc_len = tokens.len() as f64;
                        if doc_len == 0.0 {
                            continue;
                        }

                        // Count term frequencies in this document.
                        let mut tf_counts: HashMap<usize, f64> = HashMap::new();
                        for token in &tokens {
                            if let Some(&idx) = self.vocabulary.get(token) {
                                *tf_counts.entry(idx).or_default() += 1.0;
                            }
                        }

                        // Compute TF-IDF.
                        for (term_idx, count) in &tf_counts {
                            let tf = count / doc_len;
                            tfidf_matrix[*term_idx][row] = tf * self.idf[*term_idx];
                        }
                    }
                }
            }

            for term_row in tfidf_matrix {
                result_columns.push(ColumnData::Float64(
                    term_row.into_iter().map(Some).collect(),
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
            "type": "TfidfVectorizer",
            "max_features": self.max_features,
            "vocab_list": self.vocab_list,
            "idf": self.idf,
            "n_documents": self.n_documents,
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
        let idf: Vec<f64> = serde_json::from_value(
            json.get("idf")
                .cloned()
                .unwrap_or(serde_json::Value::Array(vec![])),
        )?;
        let n_documents = json
            .get("n_documents")
            .and_then(|v| v.as_u64())
            .unwrap_or(0) as usize;
        let column_indices: Vec<usize> = serde_json::from_value(
            json.get("column_indices")
                .cloned()
                .unwrap_or(serde_json::Value::Array(vec![])),
        )?;
        let fitted = json
            .get("fitted")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);

        Ok(Box::new(TfidfVectorizer {
            max_features,
            tokenizer: TextTokenizer::new(),
            vocabulary,
            vocab_list,
            idf,
            n_documents,
            column_indices,
            fitted,
        }))
    }
}
