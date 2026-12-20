//! In-Memory Relational Store (deprecated no-op).
//!
//! All operations are no-ops. Use the SQLite store with `:memory:` instead.

use crate::relational_store::{ProductOSRelationalStoreEngine, RelationalResult, RelationalRow};
use crate::{Instruction, ProductOSStoreError, Query};

/// Deprecated no-op in-memory relational store. Use SQLite with `:memory:` instead.
#[deprecated(
    since = "0.0.36",
    note = "No-op stub. Use SQLite with ':memory:' database instead."
)]
#[allow(dead_code)]
pub struct ProductOSMemoryRelationalStore {}

#[allow(dead_code)]
impl ProductOSMemoryRelationalStore {
    pub fn new(_config: &crate::RelationalStore) -> Self {
        Self {}
    }
}

impl ProductOSRelationalStoreEngine for ProductOSMemoryRelationalStore {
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
