//! Keyword store trait and shared types for BM25 / full-text indexes.

use async_trait::async_trait;

use crate::ProductOSStoreError;

/// Metadata filter for keyword search (field names: `source_id`, `source_kind`, `source_uri`, `doc_id`).
#[derive(Debug, Clone)]
pub enum KeywordFilter {
    /// Exact match on a stored string field.
    Eq {
        /// Field name.
        field: String,
        /// Value to match.
        value: String,
    },
    /// Match any of the given values.
    In {
        /// Field name.
        field: String,
        /// Candidate values.
        values: Vec<String>,
    },
    /// All sub-filters must match.
    And(Vec<KeywordFilter>),
    /// Any sub-filter may match.
    Or(Vec<KeywordFilter>),
    /// Negate an inner filter.
    Not(Box<KeywordFilter>),
}

/// A chunk document stored in a keyword index (no embedding vector).
#[derive(Debug, Clone)]
pub struct KeywordDocRecord {
    pub chunk_id: String,
    pub doc_id: String,
    pub parent_chunk_id: Option<String>,
    pub ord: u32,
    pub content_hash: String,
    /// Chunk body stored for display / snippets.
    pub text: String,
    /// Text indexed for BM25 (path/heading boosts + body). When empty, `text` is indexed.
    pub keyword_index_text: String,
    pub source_id: Option<String>,
    pub source_kind: Option<String>,
    pub source_uri: Option<String>,
    pub last_modified: Option<String>,
    /// JSON object serialized as a string.
    pub metadata_json: String,
    pub span_start: Option<u64>,
    pub span_end: Option<u64>,
}

/// Keyword (BM25) search query.
#[derive(Debug, Clone)]
pub struct KeywordSearchQuery {
    /// Logical collection / index name.
    pub collection: String,
    /// Raw query string.
    pub text: String,
    /// Top-K to return.
    pub k: usize,
    /// Optional metadata filter.
    pub filter: Option<KeywordFilter>,
}

/// A keyword hit with BM25 score.
#[derive(Debug, Clone)]
pub struct ScoredKeywordRecord {
    pub record: KeywordDocRecord,
    pub score: f32,
}

/// Engine trait implemented by keyword store backends (Tantivy, sink, …).
#[async_trait]
pub trait ProductOSKeywordStoreEngine: Send + Sync {
    /// Static kind discriminator, e.g. `"tantivy"`.
    fn kind(&self) -> &'static str;

    /// Prepare the backend (create root directory, etc.). Idempotent.
    async fn connect(&mut self) -> Result<(), ProductOSStoreError>;

    /// Upsert documents. Idempotent by `chunk_id`.
    async fn upsert(
        &self,
        collection: &str,
        batch: &[KeywordDocRecord],
    ) -> Result<(), ProductOSStoreError>;

    /// Delete every chunk for the given `doc_id`.
    async fn delete_by_doc(
        &self,
        collection: &str,
        doc_id: &str,
    ) -> Result<(), ProductOSStoreError>;

    /// Run a keyword search.
    async fn search(
        &self,
        query: &KeywordSearchQuery,
    ) -> Result<Vec<ScoredKeywordRecord>, ProductOSStoreError>;
}
