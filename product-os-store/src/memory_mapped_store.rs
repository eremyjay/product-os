//! Memory-Mapped Store Engine Trait
//!
//! This paradigm exposes **binary keys**, **binary values**, **prefix range scans**, and
//! **atomic batch writes** — the access pattern needed by skip-gram / graph / co-occurrence
//! workloads where the existing string-keyed key-value store paradigm is too thin.
//!
//! The LMDB backend uses `heed`. Read transactions snapshot a root pointer and
//! access the kernel page cache through mmap. Each environment can contain multiple
//! named sub-databases, called groups here.
//!
//! ## Groups
//!
//! Each "group" corresponds to a separate named sub-database within the LMDB environment.
//! This lets a single backing store hold multiple logical tables (e.g. atoms, edges,
//! unigrams, edge totals) with isolated keyspaces, all under one mmap.
//!
//! ## Access modes
//!
//! [`MemoryMappedAccessMode`] is set on the backend before `connect()` and controls
//! whether write methods are accepted. `ReadOnly` lets multiple processes share the
//! same LMDB environment for concurrent inference.

use crate::ProductOSStoreError;

/// Access mode for a memory-mapped store. `ReadOnly` rejects mutations and allows
/// concurrent reader processes on the same backing path.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum MemoryMappedAccessMode {
    /// Reads only — `*_set`, `*_remove`, and `batch_write` will return errors.
    #[default]
    ReadOnly,
    /// Reads and writes.
    ReadWrite,
}

/// One operation in a batched read across one or more groups.
///
/// Used with [`ProductOSMemoryMappedStoreEngine::read_many`] to issue many
/// point or range reads against a single underlying read transaction —
/// the LMDB backend pays the txn cost once, not once per call.
#[derive(Clone, Debug)]
pub enum MemoryMappedReadOp {
    /// Single point lookup. Result is [`MemoryMappedReadResult::Get`].
    Get { group: String, key: Vec<u8> },
    /// Inclusive `[start, end]` range scan, capped at `limit`. Result is
    /// [`MemoryMappedReadResult::Range`].
    Range {
        group: String,
        start: Vec<u8>,
        end: Vec<u8>,
        limit: usize,
    },
}

/// Result paired with a [`MemoryMappedReadOp`] of the same variant.
#[derive(Clone, Debug)]
pub enum MemoryMappedReadResult {
    Get(Option<Vec<u8>>),
    Range(Vec<(Vec<u8>, Vec<u8>)>),
}

/// One operation in a batched write across one or more groups.
///
/// `value = None` requests a delete; `Some(bytes)` requests an insert/overwrite.
/// Batches commit atomically: either all ops are applied or none.
#[derive(Clone, Debug)]
pub struct MemoryMappedBatchOp {
    /// Target group (sub-database). Will be created on first write if missing.
    pub group: String,
    /// Key bytes.
    pub key: Vec<u8>,
    /// `Some(bytes)` = upsert; `None` = delete.
    pub value: Option<Vec<u8>>,
}

impl MemoryMappedBatchOp {
    /// Convenience constructor for an upsert.
    pub fn put(
        group: impl Into<String>,
        key: impl Into<Vec<u8>>,
        value: impl Into<Vec<u8>>,
    ) -> Self {
        Self {
            group: group.into(),
            key: key.into(),
            value: Some(value.into()),
        }
    }
    /// Convenience constructor for a delete.
    pub fn delete(group: impl Into<String>, key: impl Into<Vec<u8>>) -> Self {
        Self {
            group: group.into(),
            key: key.into(),
            value: None,
        }
    }
}

/// Core trait every memory-mapped backend implements.
///
/// All operations on keys take `&[u8]` (binary) and all values are returned as
/// `Vec<u8>`. Implementations may panic if asked to write before `connect()`; this
/// trait is designed to be used through the [`ProductOSMemoryMappedStore`] wrapper.
pub trait ProductOSMemoryMappedStoreEngine {
    /// Opens the backing store. For LMDB this opens the environment and acquires
    /// the file lock; for in-memory this is a no-op.
    fn connect(&mut self) -> Result<(), ProductOSStoreError>;

    /// Closes the backing store and releases resources.
    fn disconnect(&mut self) -> Result<(), ProductOSStoreError>;

    /// Sets the access mode for subsequent operations. Must be called *before* `connect()`.
    fn set_access_mode(&mut self, mode: MemoryMappedAccessMode);

    /// Sets the current group (sub-database) for subsequent group-default operations.
    fn set_group(&mut self, group: &str);

    /// Returns the name of the current group.
    fn current_group(&self) -> &str;

    /// Ensures a named group exists. For LMDB this opens / creates the sub-database;
    /// for in-memory this allocates the corresponding map.
    fn ensure_group(&mut self, group: &str) -> Result<(), ProductOSStoreError>;

    // ---- current-group operations ----

    /// Returns the value bytes for `key`, or `None` if missing.
    fn group_get(&self, key: &[u8]) -> Result<Option<Vec<u8>>, ProductOSStoreError>;

    /// Inserts or overwrites `(key, value)`.
    fn group_set(&self, key: &[u8], value: &[u8]) -> Result<(), ProductOSStoreError>;

    /// Removes the entry for `key`. Returns `true` if a row was deleted.
    fn group_remove(&self, key: &[u8]) -> Result<bool, ProductOSStoreError>;

    /// Returns entries in `[start, end]` inclusive, key-ascending, capped at `limit`.
    fn group_range(
        &self,
        start: &[u8],
        end: &[u8],
        limit: usize,
    ) -> Result<Vec<(Vec<u8>, Vec<u8>)>, ProductOSStoreError>;

    /// Returns up to `limit` entries from the current group in key order. `None` = all.
    fn group_iter(
        &self,
        limit: Option<usize>,
    ) -> Result<Vec<(Vec<u8>, Vec<u8>)>, ProductOSStoreError>;

    /// Returns the number of entries in the current group.
    fn group_len(&self) -> Result<usize, ProductOSStoreError>;

    // ---- explicit-group operations (without changing current) ----

    fn group_specific_get(
        &self,
        key: &[u8],
        group: &str,
    ) -> Result<Option<Vec<u8>>, ProductOSStoreError>;

    fn group_specific_set(
        &self,
        key: &[u8],
        value: &[u8],
        group: &str,
    ) -> Result<(), ProductOSStoreError>;

    fn group_specific_remove(&self, key: &[u8], group: &str) -> Result<bool, ProductOSStoreError>;

    fn group_specific_range(
        &self,
        start: &[u8],
        end: &[u8],
        limit: usize,
        group: &str,
    ) -> Result<Vec<(Vec<u8>, Vec<u8>)>, ProductOSStoreError>;

    fn group_specific_iter(
        &self,
        limit: Option<usize>,
        group: &str,
    ) -> Result<Vec<(Vec<u8>, Vec<u8>)>, ProductOSStoreError>;

    fn group_specific_len(&self, group: &str) -> Result<usize, ProductOSStoreError>;

    /// Applies all operations atomically. On LMDB this opens a single write txn,
    /// applies all ops, and commits. Mixing groups is supported.
    fn batch_write(&self, ops: &[MemoryMappedBatchOp]) -> Result<(), ProductOSStoreError>;

    /// Performs many reads against a single underlying read transaction. The result
    /// vector is parallel to `ops`. The LMDB backend pays the read-transaction cost
    /// once for the whole batch; in-memory and sink backends just iterate.
    ///
    /// This is the high-throughput primitive for the "read current value, compute
    /// delta, queue new value" pattern that arises in commit-style workloads.
    fn read_many(
        &self,
        ops: &[MemoryMappedReadOp],
    ) -> Result<Vec<MemoryMappedReadResult>, ProductOSStoreError>;
}
