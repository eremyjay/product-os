//! In-RAM implementation of the memory-mapped store paradigm.
//!
//! Backed by `BTreeMap<Vec<u8>, Vec<u8>>` per group — keys are kept sorted so the
//! range scan API behaves identically to the LMDB backend, just without disk persistence
//! or mmap. Useful for tests, ephemeral workloads, and warm-loading from a file backend.

use std::collections::BTreeMap;
use std::sync::RwLock;

use crate::memory_mapped_store::{
    MemoryMappedAccessMode, MemoryMappedBatchOp, MemoryMappedReadOp, MemoryMappedReadResult,
    ProductOSMemoryMappedStoreEngine,
};
use crate::ProductOSStoreError;
use crate::ProductOSStoreError::WriteError;

pub struct ProductOSMemoryMemoryMappedStore {
    /// `groups[group_name] = BTreeMap<key, value>`. Wrapped in `RwLock` so the engine
    /// methods (`&self`, not `&mut self`) can still mutate per the trait signature.
    groups: RwLock<BTreeMap<String, BTreeMap<Vec<u8>, Vec<u8>>>>,
    current_group: String,
    access: MemoryMappedAccessMode,
    prefix: Option<String>,
    connected: bool,
}

impl ProductOSMemoryMemoryMappedStore {
    pub fn new(config: &crate::MemoryMappedStore) -> Self {
        Self {
            groups: RwLock::new(BTreeMap::new()),
            current_group: String::new(),
            access: MemoryMappedAccessMode::ReadWrite,
            prefix: config.prefix.clone(),
            connected: false,
        }
    }

    fn resolve(&self, group: &str) -> String {
        match &self.prefix {
            Some(p) if !p.is_empty() => format!("{}::{}", p, group),
            _ => group.to_string(),
        }
    }

    fn check_write(&self) -> Result<(), ProductOSStoreError> {
        if self.access == MemoryMappedAccessMode::ReadOnly {
            return Err(WriteError("memory-mapped store is read-only".into()));
        }
        if !self.connected {
            return Err(WriteError("memory-mapped store not connected".into()));
        }
        Ok(())
    }
}

impl ProductOSMemoryMappedStoreEngine for ProductOSMemoryMemoryMappedStore {
    fn connect(&mut self) -> Result<(), ProductOSStoreError> {
        self.connected = true;
        Ok(())
    }
    fn disconnect(&mut self) -> Result<(), ProductOSStoreError> {
        self.connected = false;
        Ok(())
    }
    fn set_access_mode(&mut self, mode: MemoryMappedAccessMode) {
        self.access = mode;
    }
    fn set_group(&mut self, group: &str) {
        self.current_group = group.to_string();
    }
    fn current_group(&self) -> &str {
        &self.current_group
    }
    fn ensure_group(&mut self, group: &str) -> Result<(), ProductOSStoreError> {
        let name = self.resolve(group);
        let mut g = self.groups.write().unwrap();
        g.entry(name).or_default();
        Ok(())
    }

    fn group_get(&self, key: &[u8]) -> Result<Option<Vec<u8>>, ProductOSStoreError> {
        self.group_specific_get(key, &self.current_group.clone())
    }
    fn group_set(&self, key: &[u8], value: &[u8]) -> Result<(), ProductOSStoreError> {
        self.group_specific_set(key, value, &self.current_group.clone())
    }
    fn group_remove(&self, key: &[u8]) -> Result<bool, ProductOSStoreError> {
        self.group_specific_remove(key, &self.current_group.clone())
    }
    fn group_range(
        &self,
        start: &[u8],
        end: &[u8],
        limit: usize,
    ) -> Result<Vec<(Vec<u8>, Vec<u8>)>, ProductOSStoreError> {
        self.group_specific_range(start, end, limit, &self.current_group.clone())
    }
    fn group_iter(
        &self,
        limit: Option<usize>,
    ) -> Result<Vec<(Vec<u8>, Vec<u8>)>, ProductOSStoreError> {
        self.group_specific_iter(limit, &self.current_group.clone())
    }
    fn group_len(&self) -> Result<usize, ProductOSStoreError> {
        self.group_specific_len(&self.current_group.clone())
    }

    fn group_specific_get(
        &self,
        key: &[u8],
        group: &str,
    ) -> Result<Option<Vec<u8>>, ProductOSStoreError> {
        let name = self.resolve(group);
        let g = self.groups.read().unwrap();
        Ok(g.get(&name).and_then(|m| m.get(key).cloned()))
    }

    fn group_specific_set(
        &self,
        key: &[u8],
        value: &[u8],
        group: &str,
    ) -> Result<(), ProductOSStoreError> {
        self.check_write()?;
        let name = self.resolve(group);
        let mut g = self.groups.write().unwrap();
        g.entry(name)
            .or_default()
            .insert(key.to_vec(), value.to_vec());
        Ok(())
    }

    fn group_specific_remove(&self, key: &[u8], group: &str) -> Result<bool, ProductOSStoreError> {
        self.check_write()?;
        let name = self.resolve(group);
        let mut g = self.groups.write().unwrap();
        Ok(g.get_mut(&name).and_then(|m| m.remove(key)).is_some())
    }

    fn group_specific_range(
        &self,
        start: &[u8],
        end: &[u8],
        limit: usize,
        group: &str,
    ) -> Result<Vec<(Vec<u8>, Vec<u8>)>, ProductOSStoreError> {
        if start > end {
            return Err(ProductOSStoreError::QueryError(
                "range start exceeds end".into(),
            ));
        }
        let name = self.resolve(group);
        let g = self.groups.read().unwrap();
        let Some(map) = g.get(&name) else {
            return Ok(Vec::new());
        };
        let mut out = Vec::new();
        for (k, v) in map.range(start.to_vec()..=end.to_vec()) {
            if out.len() >= limit {
                break;
            }
            out.push((k.clone(), v.clone()));
        }
        Ok(out)
    }

    fn group_specific_iter(
        &self,
        limit: Option<usize>,
        group: &str,
    ) -> Result<Vec<(Vec<u8>, Vec<u8>)>, ProductOSStoreError> {
        let name = self.resolve(group);
        let g = self.groups.read().unwrap();
        let Some(map) = g.get(&name) else {
            return Ok(Vec::new());
        };
        let cap = limit.unwrap_or(usize::MAX);
        Ok(map
            .iter()
            .take(cap)
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect())
    }

    fn group_specific_len(&self, group: &str) -> Result<usize, ProductOSStoreError> {
        let name = self.resolve(group);
        let g = self.groups.read().unwrap();
        Ok(g.get(&name).map(|m| m.len()).unwrap_or(0))
    }

    fn batch_write(&self, ops: &[MemoryMappedBatchOp]) -> Result<(), ProductOSStoreError> {
        self.check_write()?;
        let mut g = self.groups.write().unwrap();
        for op in ops {
            let name = self.resolve(&op.group);
            let map = g.entry(name).or_default();
            match &op.value {
                Some(v) => {
                    map.insert(op.key.clone(), v.clone());
                }
                None => {
                    map.remove(&op.key);
                }
            }
        }
        Ok(())
    }

    fn read_many(
        &self,
        ops: &[MemoryMappedReadOp],
    ) -> Result<Vec<MemoryMappedReadResult>, ProductOSStoreError> {
        // Hold the read lock once for the whole batch.
        let g = self.groups.read().unwrap();
        let mut out = Vec::with_capacity(ops.len());
        for op in ops {
            match op {
                MemoryMappedReadOp::Get { group, key } => {
                    let name = self.resolve(group);
                    let val = g.get(&name).and_then(|m| m.get(key).cloned());
                    out.push(MemoryMappedReadResult::Get(val));
                }
                MemoryMappedReadOp::Range {
                    group,
                    start,
                    end,
                    limit,
                } => {
                    if start > end {
                        return Err(ProductOSStoreError::QueryError(
                            "range start exceeds end".into(),
                        ));
                    }
                    let name = self.resolve(group);
                    let mut rows = Vec::new();
                    if let Some(map) = g.get(&name) {
                        for (k, v) in map.range(start.clone()..=end.clone()) {
                            if rows.len() >= *limit {
                                break;
                            }
                            rows.push((k.clone(), v.clone()));
                        }
                    }
                    out.push(MemoryMappedReadResult::Range(rows));
                }
            }
        }
        Ok(out)
    }
}
