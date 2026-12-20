//! LMDB-backed memory-mapped store using the `heed` crate.
//!
//! LMDB stores a single-writer, many-reader B+tree in a memory-mapped file.
//! Read transactions snapshot a root pointer and read through the kernel page cache.
//!
//! ## Groups → LMDB sub-databases
//!
//! Each [`set_group`] / [`ensure_group`] target maps to a *named sub-database* inside
//! one LMDB environment. All groups share one mmap and one lock file. The total
//! number of named sub-databases is bounded by [`MemoryMappedStore::max_groups`]
//! (default 64).
//!
//! ## Map size
//!
//! LMDB requires the map size to be set at open time. It is a *virtual-address-space*
//! allocation, not a disk allocation. The default is 16 GiB; override it via
//! [`MemoryMappedStore::max_size_bytes`].
//!
//! ## Read-only mode
//!
//! When opened read-only, the backend rejects writes at the trait level. Group
//! creation (`ensure_group`) is not allowed in read-only mode; the caller must
//! either pre-create groups in a read-write run or know which groups exist.

use std::collections::HashMap;
use std::ops::Bound;
use std::path::PathBuf;
use std::sync::RwLock;

use heed::types::Bytes;
use heed::{Database, Env, EnvFlags, EnvOpenOptions};

use crate::memory_mapped_store::{
    MemoryMappedAccessMode, MemoryMappedBatchOp, MemoryMappedReadOp, MemoryMappedReadResult,
    ProductOSMemoryMappedStoreEngine,
};
use crate::ProductOSStoreError;
use crate::ProductOSStoreError::{ConnectionError, ReadError, WriteError};

type ByteDb = Database<Bytes, Bytes>;

const DEFAULT_MAP_SIZE_BYTES: u64 = 16 * 1024 * 1024 * 1024; // 16 GiB
const DEFAULT_MAX_GROUPS: u32 = 64;

pub struct ProductOSLmdbMemoryMappedStore {
    env: Option<Env>,
    /// Cache of opened sub-databases keyed by the *resolved* group name.
    dbs: RwLock<HashMap<String, ByteDb>>,
    current_group: String,
    access: MemoryMappedAccessMode,
    path: PathBuf,
    map_size: u64,
    max_groups: u32,
    prefix: Option<String>,
}

impl ProductOSLmdbMemoryMappedStore {
    pub fn new(config: &crate::MemoryMappedStore) -> Self {
        let path = config
            .path
            .clone()
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("./lmdb"));
        Self {
            env: None,
            dbs: RwLock::new(HashMap::new()),
            current_group: String::new(),
            access: if config.read_only {
                MemoryMappedAccessMode::ReadOnly
            } else {
                MemoryMappedAccessMode::ReadWrite
            },
            path,
            map_size: config.max_size_bytes.unwrap_or(DEFAULT_MAP_SIZE_BYTES),
            max_groups: config.max_groups.unwrap_or(DEFAULT_MAX_GROUPS),
            prefix: config.prefix.clone(),
        }
    }

    fn resolve_group(&self, group: &str) -> String {
        match &self.prefix {
            Some(p) if !p.is_empty() => format!("{}::{}", p, group),
            _ => group.to_string(),
        }
    }

    fn env(&self) -> Result<&Env, ProductOSStoreError> {
        self.env
            .as_ref()
            .ok_or_else(|| ConnectionError("LMDB store not connected".into()))
    }

    fn check_write(&self) -> Result<(), ProductOSStoreError> {
        if self.access == MemoryMappedAccessMode::ReadOnly {
            return Err(WriteError("LMDB store is read-only".into()));
        }
        Ok(())
    }

    /// Returns the opened sub-database handle for `resolved_name`, opening — or in
    /// read-write mode creating if missing — it if not yet cached.
    ///
    /// LMDB requires `mdb_dbi_open` to be called before any reads on a sub-database
    /// each time the environment is opened. In ReadWrite mode we always go through
    /// `create_database` (idempotent: opens an existing sub-db without altering it,
    /// creates one if missing); in ReadOnly mode we go through `open_database` which
    /// returns `None` if the sub-database was never created.
    fn db_handle(
        &self,
        resolved_name: &str,
        _create_if_missing: bool,
    ) -> Result<ByteDb, ProductOSStoreError> {
        if let Some(db) = self.dbs.read().unwrap().get(resolved_name).copied() {
            return Ok(db);
        }
        let env = self.env()?;
        let mut cache = self.dbs.write().unwrap();
        if let Some(db) = cache.get(resolved_name).copied() {
            return Ok(db);
        }
        let db = if self.access == MemoryMappedAccessMode::ReadWrite {
            let mut wtxn = env.write_txn().map_err(|e| WriteError(e.to_string()))?;
            let db: ByteDb = env
                .create_database(&mut wtxn, Some(resolved_name))
                .map_err(|e| WriteError(e.to_string()))?;
            wtxn.commit().map_err(|e| WriteError(e.to_string()))?;
            db
        } else {
            let rtxn = env.read_txn().map_err(|e| ReadError(e.to_string()))?;
            let db: ByteDb = env
                .open_database(&rtxn, Some(resolved_name))
                .map_err(|e| ReadError(e.to_string()))?
                .ok_or_else(|| ReadError(format!("group {resolved_name:?} not found")))?;
            rtxn.commit().map_err(|e| ReadError(e.to_string()))?;
            db
        };
        cache.insert(resolved_name.to_string(), db);
        Ok(db)
    }
}

impl ProductOSMemoryMappedStoreEngine for ProductOSLmdbMemoryMappedStore {
    fn connect(&mut self) -> Result<(), ProductOSStoreError> {
        if !self.path.exists() {
            if self.access == MemoryMappedAccessMode::ReadOnly {
                return Err(ConnectionError(format!(
                    "LMDB read-only path does not exist: {}",
                    self.path.display()
                )));
            }
            std::fs::create_dir_all(&self.path).map_err(|e| ConnectionError(e.to_string()))?;
        } else if !self.path.is_dir() {
            return Err(ConnectionError(format!(
                "LMDB path is not a directory: {}",
                self.path.display()
            )));
        }
        let mut opts = EnvOpenOptions::new();
        opts.map_size(self.map_size as usize);
        opts.max_dbs(self.max_groups);
        if self.access == MemoryMappedAccessMode::ReadOnly {
            unsafe {
                opts.flags(EnvFlags::READ_ONLY);
            }
        }
        // SAFETY: caller asserts the directory is not concurrently written by
        // another process incompatibly. heed enforces single-writer within the env
        // via its own file lock.
        let env = unsafe {
            opts.open(&self.path)
                .map_err(|e| ConnectionError(e.to_string()))?
        };
        self.env = Some(env);
        Ok(())
    }

    fn disconnect(&mut self) -> Result<(), ProductOSStoreError> {
        self.dbs.write().unwrap().clear();
        self.env = None;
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
        if self.access == MemoryMappedAccessMode::ReadOnly {
            return Ok(());
        }
        let resolved = self.resolve_group(group);
        self.db_handle(&resolved, true)?;
        Ok(())
    }

    fn group_get(&self, key: &[u8]) -> Result<Option<Vec<u8>>, ProductOSStoreError> {
        let cur = self.current_group.clone();
        self.group_specific_get(key, &cur)
    }

    fn group_set(&self, key: &[u8], value: &[u8]) -> Result<(), ProductOSStoreError> {
        let cur = self.current_group.clone();
        self.group_specific_set(key, value, &cur)
    }

    fn group_remove(&self, key: &[u8]) -> Result<bool, ProductOSStoreError> {
        let cur = self.current_group.clone();
        self.group_specific_remove(key, &cur)
    }

    fn group_range(
        &self,
        start: &[u8],
        end: &[u8],
        limit: usize,
    ) -> Result<Vec<(Vec<u8>, Vec<u8>)>, ProductOSStoreError> {
        let cur = self.current_group.clone();
        self.group_specific_range(start, end, limit, &cur)
    }

    fn group_iter(
        &self,
        limit: Option<usize>,
    ) -> Result<Vec<(Vec<u8>, Vec<u8>)>, ProductOSStoreError> {
        let cur = self.current_group.clone();
        self.group_specific_iter(limit, &cur)
    }

    fn group_len(&self) -> Result<usize, ProductOSStoreError> {
        let cur = self.current_group.clone();
        self.group_specific_len(&cur)
    }

    fn group_specific_get(
        &self,
        key: &[u8],
        group: &str,
    ) -> Result<Option<Vec<u8>>, ProductOSStoreError> {
        let resolved = self.resolve_group(group);
        let db = self.db_handle(&resolved, false)?;
        let env = self.env()?;
        let rtxn = env.read_txn().map_err(|e| ReadError(e.to_string()))?;
        let val: Option<&[u8]> = db.get(&rtxn, key).map_err(|e| ReadError(e.to_string()))?;
        let out = val.map(|v| v.to_vec());
        Ok(out)
    }

    fn group_specific_set(
        &self,
        key: &[u8],
        value: &[u8],
        group: &str,
    ) -> Result<(), ProductOSStoreError> {
        self.check_write()?;
        let resolved = self.resolve_group(group);
        let db = self.db_handle(&resolved, true)?;
        let env = self.env()?;
        let mut wtxn = env.write_txn().map_err(|e| WriteError(e.to_string()))?;
        db.put(&mut wtxn, key, value)
            .map_err(|e| WriteError(e.to_string()))?;
        wtxn.commit().map_err(|e| WriteError(e.to_string()))?;
        Ok(())
    }

    fn group_specific_remove(&self, key: &[u8], group: &str) -> Result<bool, ProductOSStoreError> {
        self.check_write()?;
        let resolved = self.resolve_group(group);
        let db = self.db_handle(&resolved, false)?;
        let env = self.env()?;
        let mut wtxn = env.write_txn().map_err(|e| WriteError(e.to_string()))?;
        let removed = db
            .delete(&mut wtxn, key)
            .map_err(|e| WriteError(e.to_string()))?;
        wtxn.commit().map_err(|e| WriteError(e.to_string()))?;
        Ok(removed)
    }

    fn group_specific_range(
        &self,
        start: &[u8],
        end: &[u8],
        limit: usize,
        group: &str,
    ) -> Result<Vec<(Vec<u8>, Vec<u8>)>, ProductOSStoreError> {
        let resolved = self.resolve_group(group);
        let db = self.db_handle(&resolved, false)?;
        let env = self.env()?;
        let rtxn = env.read_txn().map_err(|e| ReadError(e.to_string()))?;
        let bounds: (Bound<&[u8]>, Bound<&[u8]>) = (Bound::Included(start), Bound::Included(end));
        let iter = db
            .range(&rtxn, &bounds)
            .map_err(|e| ReadError(e.to_string()))?;
        let mut out = Vec::new();
        for entry in iter {
            if out.len() >= limit {
                break;
            }
            let (k, v) = entry.map_err(|e| ReadError(e.to_string()))?;
            out.push((k.to_vec(), v.to_vec()));
        }
        Ok(out)
    }

    fn group_specific_iter(
        &self,
        limit: Option<usize>,
        group: &str,
    ) -> Result<Vec<(Vec<u8>, Vec<u8>)>, ProductOSStoreError> {
        let resolved = self.resolve_group(group);
        let db = self.db_handle(&resolved, false)?;
        let env = self.env()?;
        let rtxn = env.read_txn().map_err(|e| ReadError(e.to_string()))?;
        let iter = db.iter(&rtxn).map_err(|e| ReadError(e.to_string()))?;
        let cap = limit.unwrap_or(usize::MAX);
        let mut out = Vec::new();
        for entry in iter {
            if out.len() >= cap {
                break;
            }
            let (k, v) = entry.map_err(|e| ReadError(e.to_string()))?;
            out.push((k.to_vec(), v.to_vec()));
        }
        Ok(out)
    }

    fn group_specific_len(&self, group: &str) -> Result<usize, ProductOSStoreError> {
        let resolved = self.resolve_group(group);
        let db = self.db_handle(&resolved, false)?;
        let env = self.env()?;
        let rtxn = env.read_txn().map_err(|e| ReadError(e.to_string()))?;
        let n = db.len(&rtxn).map_err(|e| ReadError(e.to_string()))? as usize;
        Ok(n)
    }

    fn read_many(
        &self,
        ops: &[MemoryMappedReadOp],
    ) -> Result<Vec<MemoryMappedReadResult>, ProductOSStoreError> {
        if ops.is_empty() {
            return Ok(Vec::new());
        }
        let env = self.env()?;
        // Single read transaction for the whole batch.
        let rtxn = env.read_txn().map_err(|e| ReadError(e.to_string()))?;
        let mut out = Vec::with_capacity(ops.len());
        for op in ops {
            match op {
                MemoryMappedReadOp::Get { group, key } => {
                    let resolved = self.resolve_group(group);
                    let db = self.db_handle(&resolved, false)?;
                    let val = db
                        .get(&rtxn, key)
                        .map_err(|e| ReadError(e.to_string()))?
                        .map(|v| v.to_vec());
                    out.push(MemoryMappedReadResult::Get(val));
                }
                MemoryMappedReadOp::Range {
                    group,
                    start,
                    end,
                    limit,
                } => {
                    let resolved = self.resolve_group(group);
                    let db = self.db_handle(&resolved, false)?;
                    let bounds: (Bound<&[u8]>, Bound<&[u8]>) = (
                        Bound::Included(start.as_slice()),
                        Bound::Included(end.as_slice()),
                    );
                    let iter = db
                        .range(&rtxn, &bounds)
                        .map_err(|e| ReadError(e.to_string()))?;
                    let mut rows = Vec::new();
                    for entry in iter {
                        if rows.len() >= *limit {
                            break;
                        }
                        let (k, v) = entry.map_err(|e| ReadError(e.to_string()))?;
                        rows.push((k.to_vec(), v.to_vec()));
                    }
                    out.push(MemoryMappedReadResult::Range(rows));
                }
            }
        }
        // rtxn drops here (read-only, no commit needed)
        Ok(out)
    }

    fn batch_write(&self, ops: &[MemoryMappedBatchOp]) -> Result<(), ProductOSStoreError> {
        self.check_write()?;
        if ops.is_empty() {
            return Ok(());
        }
        let env = self.env()?;
        // Pre-resolve and ensure all sub-databases exist (each ensure may take a separate
        // write txn, but that happens before the main batch txn). This means each unique
        // group in `ops` is opened once.
        let mut handles: HashMap<String, ByteDb> = HashMap::new();
        for op in ops {
            let resolved = self.resolve_group(&op.group);
            if !handles.contains_key(&resolved) {
                let db = self.db_handle(&resolved, true)?;
                handles.insert(resolved, db);
            }
        }
        let mut wtxn = env.write_txn().map_err(|e| WriteError(e.to_string()))?;
        for op in ops {
            let resolved = self.resolve_group(&op.group);
            let db = handles[&resolved];
            match &op.value {
                Some(v) => {
                    db.put(&mut wtxn, &op.key, v)
                        .map_err(|e| WriteError(e.to_string()))?;
                }
                None => {
                    let _ = db
                        .delete(&mut wtxn, &op.key)
                        .map_err(|e| WriteError(e.to_string()))?;
                }
            }
        }
        wtxn.commit().map_err(|e| WriteError(e.to_string()))?;
        Ok(())
    }
}
