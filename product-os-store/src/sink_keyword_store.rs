//! Sink (no-op) keyword store for testing.

use async_trait::async_trait;

use crate::keyword_store::{
    KeywordDocRecord, KeywordSearchQuery, ProductOSKeywordStoreEngine, ScoredKeywordRecord,
};
use crate::{KeywordStore, ProductOSStoreError};

/// No-op keyword store.
pub struct ProductOSSinkKeywordStore;

impl ProductOSSinkKeywordStore {
    pub fn new(_config: &KeywordStore) -> Self {
        Self
    }
}

#[async_trait]
impl ProductOSKeywordStoreEngine for ProductOSSinkKeywordStore {
    fn kind(&self) -> &'static str {
        "sink"
    }

    async fn connect(&mut self) -> Result<(), ProductOSStoreError> {
        Ok(())
    }

    async fn upsert(
        &self,
        _collection: &str,
        _batch: &[KeywordDocRecord],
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
        _query: &KeywordSearchQuery,
    ) -> Result<Vec<ScoredKeywordRecord>, ProductOSStoreError> {
        Ok(vec![])
    }
}
