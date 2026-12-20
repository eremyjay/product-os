//! Sink (no-op) implementation of the memory-mapped store paradigm.
//!
//! Useful as a placeholder in tests where the store interface is required but no
//! actual persistence is wanted. Every read returns `None` / empty; every write
//! succeeds silently.

use crate::memory_mapped_store::{
    MemoryMappedAccessMode, MemoryMappedBatchOp, MemoryMappedReadOp, MemoryMappedReadResult,
    ProductOSMemoryMappedStoreEngine,
};
use crate::ProductOSStoreError;

/// No-op backend. All reads return empty; all writes are accepted and discarded.
pub struct ProductOSSinkMemoryMappedStore {
    group: String,
    #[allow(dead_code)]
    access: MemoryMappedAccessMode,
    #[allow(dead_code)]
    prefix: Option<String>,
}

impl ProductOSSinkMemoryMappedStore {
    pub fn new(config: &crate::MemoryMappedStore) -> Self {
        Self {
            group: String::new(),
            access: MemoryMappedAccessMode::ReadWrite,
            prefix: config.prefix.clone(),
        }
    }
}

impl ProductOSMemoryMappedStoreEngine for ProductOSSinkMemoryMappedStore {
    fn connect(&mut self) -> Result<(), ProductOSStoreError> {
        Ok(())
    }
    fn disconnect(&mut self) -> Result<(), ProductOSStoreError> {
        Ok(())
    }
    fn set_access_mode(&mut self, mode: MemoryMappedAccessMode) {
        self.access = mode;
    }
    fn set_group(&mut self, group: &str) {
        self.group = group.to_string();
    }
    fn current_group(&self) -> &str {
        &self.group
    }
    fn ensure_group(&mut self, _group: &str) -> Result<(), ProductOSStoreError> {
        Ok(())
    }

    fn group_get(&self, _key: &[u8]) -> Result<Option<Vec<u8>>, ProductOSStoreError> {
        Ok(None)
    }
    fn group_set(&self, _key: &[u8], _value: &[u8]) -> Result<(), ProductOSStoreError> {
        Ok(())
    }
    fn group_remove(&self, _key: &[u8]) -> Result<bool, ProductOSStoreError> {
        Ok(false)
    }
    fn group_range(
        &self,
        _start: &[u8],
        _end: &[u8],
        _limit: usize,
    ) -> Result<Vec<(Vec<u8>, Vec<u8>)>, ProductOSStoreError> {
        Ok(Vec::new())
    }
    fn group_iter(
        &self,
        _limit: Option<usize>,
    ) -> Result<Vec<(Vec<u8>, Vec<u8>)>, ProductOSStoreError> {
        Ok(Vec::new())
    }
    fn group_len(&self) -> Result<usize, ProductOSStoreError> {
        Ok(0)
    }

    fn group_specific_get(
        &self,
        _key: &[u8],
        _group: &str,
    ) -> Result<Option<Vec<u8>>, ProductOSStoreError> {
        Ok(None)
    }
    fn group_specific_set(
        &self,
        _key: &[u8],
        _value: &[u8],
        _group: &str,
    ) -> Result<(), ProductOSStoreError> {
        Ok(())
    }
    fn group_specific_remove(
        &self,
        _key: &[u8],
        _group: &str,
    ) -> Result<bool, ProductOSStoreError> {
        Ok(false)
    }
    fn group_specific_range(
        &self,
        _start: &[u8],
        _end: &[u8],
        _limit: usize,
        _group: &str,
    ) -> Result<Vec<(Vec<u8>, Vec<u8>)>, ProductOSStoreError> {
        Ok(Vec::new())
    }
    fn group_specific_iter(
        &self,
        _limit: Option<usize>,
        _group: &str,
    ) -> Result<Vec<(Vec<u8>, Vec<u8>)>, ProductOSStoreError> {
        Ok(Vec::new())
    }
    fn group_specific_len(&self, _group: &str) -> Result<usize, ProductOSStoreError> {
        Ok(0)
    }

    fn batch_write(&self, _ops: &[MemoryMappedBatchOp]) -> Result<(), ProductOSStoreError> {
        Ok(())
    }

    fn read_many(
        &self,
        ops: &[MemoryMappedReadOp],
    ) -> Result<Vec<MemoryMappedReadResult>, ProductOSStoreError> {
        Ok(ops
            .iter()
            .map(|op| match op {
                MemoryMappedReadOp::Get { .. } => MemoryMappedReadResult::Get(None),
                MemoryMappedReadOp::Range { .. } => MemoryMappedReadResult::Range(Vec::new()),
            })
            .collect())
    }
}
