//! Sink (No-Op) Relational Store Implementation
//!
//! This module provides a no-operation relational store implementation that
//! silently accepts all operations without actually executing any SQL.
//!
//! # Purpose
//!
//! The sink store is primarily used for:
//!
//! - **Testing**: Unit tests that need a relational store without a database
//! - **Mocking**: Integration tests that want to isolate from the database
//! - **Development**: Running applications without database infrastructure
//! - **API Testing**: Testing the public API shape and type system
//!
//! # Behavior
//!
//! - All connections succeed immediately
//! - All queries return empty result sets
//! - All inserts/updates/deletes succeed with no side effects
//! - All counts return 0
//!
//! # Example
//!
//! ```ignore
//! use product_os_store::ProductOSSinkRelationalStore;
//! use product_os_store::sqlx_extension::ProductOSRelationalStoreEngine;
//!
//! let config = RelationalStore { kind: RelationalKind::Sink, /* ... */ };
//! let mut store = ProductOSSinkRelationalStore::new(&config);
//!
//! store.connect().await.unwrap(); // Always succeeds
//!
//! // Queries return empty results
//! let users: Vec<User> = store.get_all(&query).await.unwrap(); // []
//!
//! // Inserts succeed but don't store anything
//! store.insert(&instruction).await.unwrap();
//! ```

use crate::relational_store::{ProductOSRelationalStoreEngine, RelationalResult, RelationalRow};
use crate::{Instruction, ProductOSStoreError, Query};

/// A no-operation relational store that accepts all operations without side effects.
///
/// Useful for testing and development when you don't need actual database connectivity.
pub struct ProductOSSinkRelationalStore {}

impl ProductOSSinkRelationalStore {
    pub fn new(_config: &crate::RelationalStore) -> Self {
        Self {}
    }
}

impl ProductOSRelationalStoreEngine for ProductOSSinkRelationalStore {
    async fn connect(&mut self) -> Result<(), ProductOSStoreError> {
        Ok(())
    }
    fn connect_sync(&mut self) -> Result<(), ProductOSStoreError> {
        Ok(())
    }
    async fn disconnect(&mut self) -> Result<(), ProductOSStoreError> {
        Ok(())
    }
    async fn get_raw(&self, _query: &str) -> Result<Vec<RelationalRow>, ProductOSStoreError> {
        Ok(vec![])
    }
    async fn execute_raw(
        &self,
        _instruction: &str,
    ) -> Result<RelationalResult, ProductOSStoreError> {
        Ok(RelationalResult::Sink(()))
    }
    async fn get_one_raw(
        &self,
        _query: &str,
    ) -> Result<Option<RelationalRow>, ProductOSStoreError> {
        Ok(None)
    }
    async fn get_all_raw(&self, _query: &str) -> Result<Vec<RelationalRow>, ProductOSStoreError> {
        Ok(vec![])
    }
    async fn transaction_raw(
        &self,
        _instructions: &[String],
    ) -> Result<Vec<RelationalResult>, ProductOSStoreError> {
        Ok(vec![])
    }
    #[allow(deprecated)]
    async fn transaction_raw_legacy(
        &self,
        _instructions: &[String],
    ) -> Result<Vec<RelationalResult>, ProductOSStoreError> {
        Ok(vec![])
    }
    async fn transaction(
        &self,
        _instructions: &[Instruction],
    ) -> Result<Vec<RelationalResult>, ProductOSStoreError> {
        Ok(vec![])
    }
    #[cfg(feature = "sqlx-extension")]
    async fn get_one<IRO>(&self, _query: &Query) -> Result<Option<IRO>, ProductOSStoreError>
    where
        IRO: crate::FromStoreRow,
    {
        Ok(None)
    }
    async fn get_one_specific(
        &self,
        _query: &Query,
    ) -> Result<Option<RelationalRow>, ProductOSStoreError> {
        Ok(None)
    }
    #[cfg(feature = "sqlx-extension")]
    async fn get_all<IRO>(&self, _query: &Query) -> Result<Vec<IRO>, ProductOSStoreError>
    where
        IRO: crate::FromStoreRow,
    {
        Ok(vec![])
    }
    async fn get_all_specific(
        &self,
        _query: &Query,
    ) -> Result<Vec<RelationalRow>, ProductOSStoreError> {
        Ok(vec![])
    }
    async fn count(
        &self,
        _query: &Query,
        _identifier_name: &str,
    ) -> Result<i64, ProductOSStoreError> {
        Ok(0)
    }
    async fn execute(
        &self,
        _instruction: &Instruction,
    ) -> Result<RelationalResult, ProductOSStoreError> {
        Ok(RelationalResult::Sink(()))
    }
    async fn create(
        &self,
        _instruction: &Instruction,
    ) -> Result<RelationalResult, ProductOSStoreError> {
        Ok(RelationalResult::Sink(()))
    }
    async fn alter(
        &self,
        _instruction: &Instruction,
    ) -> Result<RelationalResult, ProductOSStoreError> {
        Ok(RelationalResult::Sink(()))
    }
    async fn drop(
        &self,
        _instruction: &Instruction,
    ) -> Result<RelationalResult, ProductOSStoreError> {
        Ok(RelationalResult::Sink(()))
    }
    async fn insert(
        &self,
        _instruction: &Instruction,
    ) -> Result<RelationalResult, ProductOSStoreError> {
        Ok(RelationalResult::Sink(()))
    }
    async fn update(
        &self,
        _instruction: &Instruction,
    ) -> Result<RelationalResult, ProductOSStoreError> {
        Ok(RelationalResult::Sink(()))
    }
    async fn upsert(
        &self,
        _instruction: &Instruction,
    ) -> Result<RelationalResult, ProductOSStoreError> {
        Ok(RelationalResult::Sink(()))
    }
    async fn delete(
        &self,
        _instruction: &Instruction,
    ) -> Result<RelationalResult, ProductOSStoreError> {
        Ok(RelationalResult::Sink(()))
    }
    async fn index(&self, _table: Option<&str>) -> Result<RelationalResult, ProductOSStoreError> {
        Ok(RelationalResult::Sink(()))
    }
    async fn total(&self, _table: &str) -> Result<i64, ProductOSStoreError> {
        Ok(0)
    }
}
