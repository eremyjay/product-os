//! Vector store trait and shared types for dense ANN indexes.

use async_trait::async_trait;

use crate::ProductOSStoreError;

/// Distance / similarity metric used by the index.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum VectorMetric {
    /// Cosine similarity (higher is more similar).
    #[default]
    Cosine,
    /// L2 (Euclidean) distance (lower is more similar).
    L2,
    /// Dot product (higher is more similar).
    Dot,
}

/// Specification used to ensure / create a logical collection.
#[derive(Debug, Clone)]
pub struct CollectionMeta {
    /// Logical collection name. Backends embed `(model_id, dim)` in physical names.
    pub name: String,
    /// Embedding model id this collection is bound to.
    pub model_id: String,
    /// Vector dimension this collection holds.
    pub dim: usize,
    /// Distance metric.
    pub metric: VectorMetric,
}

/// A chunk row stored in a vector index.
#[derive(Debug, Clone)]
pub struct ChunkVectorRecord {
    pub chunk_id: String,
    pub doc_id: String,
    pub parent_chunk_id: Option<String>,
    pub ord: u32,
    pub content_hash: String,
    pub text: String,
    pub vector: Vec<f32>,
    pub source_id: Option<String>,
    pub source_kind: Option<String>,
    pub source_uri: Option<String>,
    /// JSON object serialized as a string.
    pub metadata_json: String,
    pub span_start: Option<u64>,
    pub span_end: Option<u64>,
}

/// Dense vector search query.
#[derive(Debug, Clone)]
pub struct DenseSearchQuery {
    /// Logical collection to search.
    pub collection: String,
    /// Query embedding.
    pub embedding: Vec<f32>,
    /// Top-K to return.
    pub k: usize,
    /// Optional trusted backend-specific SQL predicate fragment. Never pass user input here.
    pub filter_sql: Option<String>,
}

/// A stored chunk with a similarity score (higher is better).
#[derive(Debug, Clone)]
pub struct ScoredVectorRecord {
    pub record: ChunkVectorRecord,
    pub score: f32,
}

/// Engine trait implemented by vector store backends.
#[async_trait]
pub trait ProductOSVectorStoreEngine: Send + Sync {
    /// Static kind discriminator, e.g. `"lancedb"`.
    fn kind(&self) -> &'static str;

    /// Open / create the backend connection. Idempotent.
    async fn connect(&mut self) -> Result<(), ProductOSStoreError>;

    /// Idempotently create / open a collection matching `spec`.
    async fn ensure_collection(&self, spec: &CollectionMeta) -> Result<(), ProductOSStoreError>;

    /// Upsert a batch of records. Idempotent by `chunk_id`.
    async fn upsert(
        &self,
        collection: &str,
        batch: &[ChunkVectorRecord],
    ) -> Result<(), ProductOSStoreError>;

    /// Delete every chunk for the given `doc_id` from `collection`.
    async fn delete_by_doc(
        &self,
        collection: &str,
        doc_id: &str,
    ) -> Result<(), ProductOSStoreError>;

    /// Run a dense ANN search.
    async fn search(
        &self,
        query: &DenseSearchQuery,
    ) -> Result<Vec<ScoredVectorRecord>, ProductOSStoreError>;

    /// Bulk-fetch records by chunk id.
    async fn get(
        &self,
        collection: &str,
        chunk_ids: &[String],
    ) -> Result<Vec<ChunkVectorRecord>, ProductOSStoreError>;

    /// List all chunks for a document (ordered by `ord` ascending).
    async fn list_by_doc(
        &self,
        collection: &str,
        doc_id: &str,
    ) -> Result<Vec<ChunkVectorRecord>, ProductOSStoreError> {
        let _ = (collection, doc_id);
        Err(ProductOSStoreError::VectorStoreError(
            "list_by_doc not supported".into(),
        ))
    }

    /// List every chunk in `collection` (full scan; ordered by `doc_id`, then `ord`).
    async fn list(&self, collection: &str) -> Result<Vec<ChunkVectorRecord>, ProductOSStoreError> {
        let _ = collection;
        Err(ProductOSStoreError::VectorStoreError(
            "list not supported".into(),
        ))
    }
}
