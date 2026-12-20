//! Sink (no-op) vector store for testing.

use async_trait::async_trait;

use crate::vector_store::{
    ChunkVectorRecord, CollectionMeta, DenseSearchQuery, ProductOSVectorStoreEngine,
    ScoredVectorRecord,
};
use crate::{ProductOSStoreError, VectorStore};

/// No-op vector store that accepts operations without persisting data.
pub struct ProductOSSinkVectorStore;

impl ProductOSSinkVectorStore {
    pub fn new(_config: &VectorStore) -> Self {
        Self
    }
}

#[async_trait]
impl ProductOSVectorStoreEngine for ProductOSSinkVectorStore {
    fn kind(&self) -> &'static str {
        "sink"
    }

    async fn connect(&mut self) -> Result<(), ProductOSStoreError> {
        Ok(())
    }

    async fn ensure_collection(&self, _spec: &CollectionMeta) -> Result<(), ProductOSStoreError> {
        Ok(())
    }

    async fn upsert(
        &self,
        _collection: &str,
        _batch: &[ChunkVectorRecord],
    ) -> Result<(), ProductOSStoreError> {
        Ok(())
    }

    async fn delete_by_doc(
        &self,
        _collection: &str,
        _doc_id: &str,
    ) -> Result<(), ProductOSStoreError> {
        Ok(())
    }

    async fn search(
        &self,
        _query: &DenseSearchQuery,
    ) -> Result<Vec<ScoredVectorRecord>, ProductOSStoreError> {
        Ok(vec![])
    }

    async fn get(
        &self,
        _collection: &str,
        _chunk_ids: &[String],
    ) -> Result<Vec<ChunkVectorRecord>, ProductOSStoreError> {
        Ok(vec![])
    }
}
