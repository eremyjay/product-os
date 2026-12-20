//! # Product OS Store
//!
//! Interfaces for key-value stores, queues, and relational databases.
//!
//! ## Overview
//!
//! Product OS Store provides a consistent interface across different storage paradigms:
//! - **Key-Value Stores**: Redis, in-memory, and file-based storage
//! - **Queue Stores**: Redis queues, in-memory queues, and file-based queues
//! - **Relational Stores**: PostgreSQL and SQLite with a query builder
//!
//! ## Features
//!
//! The crate uses feature flags to enable different storage backends:
//!
//! ### Key-Value Store Features
//! - `key_value_store`: Core key-value store functionality
//! - `redis_key_value_store`: Redis backend support
//! - `memory_key_value_store`: In-memory backend
//! - `file_key_value_store`: File-based backend
//!
//! ### Queue Store Features
//! - `queue_store`: Core queue functionality
//! - `redis_queue_store`: Redis queue backend
//! - `memory_queue_store`: In-memory queue backend
//! - `file_queue_store`: File-based queue backend
//!
//! ### Relational Store Features
//! - `relational_store`: Core relational database functionality
//! - `postgres_relational_store`: PostgreSQL backend
//! - `sqlite_relational_store`: SQLite backend
//! - `sql_relational_store`: SQL query building and processing
//!
//! ## Example Usage
//!
//! ### Key-Value Store
//!
//! ```ignore
//! use product_os_store::{ProductOSKeyValueStore, ProductOSStoreError};
//! use product_os_store::{KeyValueStore, KeyValueKind};
//!
//! # fn main() -> Result<(), ProductOSStoreError> {
//! // Create a sink store (for testing/examples)
//! let config = KeyValueStore {
//!     enabled: true,
//!     kind: KeyValueKind::Sink,
//!     host: "localhost".to_string(),
//!     port: 6379,
//!     secure: false,
//!     db_number: 0,
//!     db_name: None,
//!     username: None,
//!     password: None,
//!     pool_size: 1,
//!     default_limit: 100,
//!     default_offset: 0,
//!     prefix: None,
//! };
//!
//! let mut store = ProductOSKeyValueStore::new(&config);
//! store.connect()?;
//! store.set_group("users");
//!
//! // Store and retrieve values
//! store.group_set("user:1", "{\"name\":\"John\"}")?;
//! let value = store.group_get("user:1")?;
//! # Ok(())
//! # }
//! ```
//!
//! ### Relational Store with Query Builder
//!
//! ```ignore
//! use product_os_store::{
//!     ProductOSRelationalStore, Query, Fields, Table, Expression
//! };
//! use product_os_store::{RelationalStore, RelationalKind};
//!
//! # async fn example() -> Result<(), product_os_store::ProductOSStoreError> {
//! let config = RelationalStore {
//!     enabled: true,
//!     kind: RelationalKind::Sink,
//!     host: "localhost".to_string(),
//!     port: 5432,
//!     secure: false,
//!     db_name: "test".to_string(),
//!     username: None,
//!     password: None,
//!     pool_size: 1,
//!     default_limit: 100,
//!     default_offset: 0,
//!     prefix: None,
//! };
//!
//! let mut store = ProductOSRelationalStore::new(&config);
//! store.connect().await?;
//!
//! // Build and execute a query using the high-level API
//! let query = Query::QueryComplete(
//!     Table::Table("users".to_string()),
//!     None, // join
//!     Some(Fields::All),
//!     None, // distinct
//!     Some(Expression::EqualTo("status".to_string(), "active".to_string())),
//!     None, // group_by
//!     None, // having
//!     None, // sort_by
//!     None, // fetch
//!     None, // into
//! );
//!
//! // Use the query directly with the store methods
//! let rows = store.get_all_specific(&query).await?;
//! # Ok(())
//! # }
//! ```
//!
//! ## No-Std Support
//!
//! This crate supports `no_std` environments with the `alloc` feature.
//! Enable the `std` feature (part of default) for full functionality.
//!
//! ## Safety and Error Handling
//!
//! All I/O operations return `Result<T, ProductOSStoreError>` for proper error handling.
//! SQL injection protection is built into the query builder through input validation.

pub mod binary_keys;

mod diagnostics;
/// Stable structured event descriptors emitted by Product OS Store.
pub mod events;
#[cfg(any(
    feature = "key_value_store",
    feature = "queue_store",
    feature = "relational_store"
))]
mod operation_observation;
#[cfg(any(feature = "memory_queue_store", feature = "file_queue_store"))]
mod redb_queue;
pub use diagnostics::StoreFailureKind;

mod config;
pub use config::{
    KeyValueKind, KeyValueStore, KeywordKind, KeywordStore, MemoryMappedKind, MemoryMappedStore,
    QueueKind, QueueStore, RelationalKind, RelationalStore, Stores, VectorKind, VectorStore,
};

use core::fmt::Formatter;
use std::fmt::Display;

/// Stable domain-type re-exports used by generated store mappings. These are not
/// driver types.
#[cfg(feature = "relational_store")]
pub use chrono;
#[cfg(feature = "relational_store")]
pub use uuid;

// Key-Value Store modules
#[cfg(feature = "key_value_store")]
#[cfg(feature = "file_key_value_store")]
mod file_key_value_store;
#[cfg(feature = "key_value_store")]
mod key_value_store;
#[cfg(feature = "key_value_store")]
#[cfg(feature = "memory_key_value_store")]
mod memory_key_value_store;
#[cfg(feature = "key_value_store")]
#[cfg(feature = "redis_key_value_store")]
mod redis_key_value_store;
#[cfg(feature = "key_value_store")]
mod sink_key_value_store;

#[cfg(feature = "file_key_value_store")]
use crate::file_key_value_store::ProductOSFileKeyValueStore;
#[cfg(feature = "key_value_store")]
use crate::key_value_store::ProductOSKeyValueStoreEngine;
#[cfg(feature = "memory_key_value_store")]
use crate::memory_key_value_store::ProductOSMemoryKeyValueStore;
#[cfg(feature = "redis_key_value_store")]
use crate::redis_key_value_store::ProductOSRedisKeyValueStore;
#[cfg(feature = "key_value_store")]
use crate::sink_key_value_store::ProductOSSinkKeyValueStore;
#[cfg(feature = "key_value_store")]
use std::collections::BTreeMap;

// Queue Store modules
#[cfg(feature = "queue_store")]
#[cfg(feature = "file_queue_store")]
mod file_queue_store;
#[cfg(feature = "queue_store")]
#[cfg(feature = "memory_queue_store")]
mod memory_queue_store;
#[cfg(feature = "queue_store")]
mod queue_store;
#[cfg(feature = "queue_store")]
#[cfg(feature = "redis_queue_store")]
mod redis_queue_store;
#[cfg(feature = "queue_store")]
mod sink_queue_store;

#[cfg(feature = "file_queue_store")]
use crate::file_queue_store::ProductOSFileQueueStore;
#[cfg(feature = "memory_queue_store")]
use crate::memory_queue_store::ProductOSMemoryQueueStore;
#[cfg(feature = "queue_store")]
use crate::queue_store::ProductOSQueueStoreEngine;
#[cfg(feature = "redis_queue_store")]
use crate::redis_queue_store::ProductOSRedisQueueStore;
#[cfg(feature = "queue_store")]
use crate::sink_queue_store::ProductOSSinkQueueStore;

// Relational Store modules
#[cfg(feature = "analytics_outbox")]
pub mod analytics_outbox;
#[cfg(feature = "relational_store")]
#[allow(deprecated)]
mod memory_relational_store;
#[cfg(feature = "relational_store")]
mod neutral_relational;
#[cfg(feature = "relational_store")]
#[cfg(feature = "postgres_relational_store")]
mod postgres_relational_store;
#[cfg(any(
    feature = "postgres_relational_store",
    feature = "pgvector_vector_store"
))]
mod postgres_tls;
#[cfg(all(test, feature = "sqlite_relational_store"))]
mod relational_json;
#[cfg(feature = "relational_store")]
mod relational_store;
#[cfg(feature = "rusqlite_relational_store")]
mod rusqlite_relational_store;
#[cfg(feature = "relational_store")]
mod sink_relational_store;
#[cfg(feature = "relational_store")]
mod sql_query_processing;
#[cfg(feature = "relational_store")]
#[cfg(feature = "sqlite_relational_store")]
mod sqlite_relational_store;
#[cfg(any(
    feature = "postgres_relational_store",
    feature = "sqlite_relational_store"
))]
mod sqlx_relational;

#[cfg(feature = "relational_store")]
pub use bigdecimal::BigDecimal;
#[cfg(feature = "relational_store")]
pub use neutral_relational::{
    DbValue, ExecuteResult, FromDbValue, FromStoreRow, RelationalExecutor, Row, RowIndex, Statement,
};
#[cfg(feature = "relational_store")]
pub use relational_store::{
    Action, Constraint, ConstraintAction, ConstraintFunction, DataType, DistinctType, Expression,
    Fetch, Field, Fields, Instruction, InstructionType, Join, Operation, ProductOSRelationalObject,
    Query, Sharding, SortOrder, Table, Target, Value,
};
#[cfg(feature = "rusqlite_relational_store")]
pub use rusqlite_relational_store::RusqliteRelationalStore;

#[cfg(feature = "relational_store")]
use crate::relational_store::{ProductOSRelationalStoreEngine, RelationalRow};
#[cfg(feature = "relational_store")]
use crate::sql_query_processing::{process_instruction_to_string, process_query_to_string};

#[cfg(feature = "sqlx-extension")]
#[deprecated(
    since = "0.0.36",
    note = "Use the driver-neutral `Row` API unless SQLx-specific type metadata is required."
)]
#[allow(deprecated)]
mod from_row;

#[cfg(feature = "postgres_relational_store")]
use postgres_relational_store::ProductOSPostgresRelationalStore;
#[cfg(feature = "relational_store")]
use sink_relational_store::ProductOSSinkRelationalStore;
#[cfg(feature = "sqlite_relational_store")]
use sqlite_relational_store::ProductOSSqliteRelationalStore;

#[cfg(feature = "postgres_relational_store")]
pub(crate) use sqlx::Postgres;
#[cfg(any(
    feature = "postgres_relational_store",
    feature = "sqlite_relational_store"
))]
pub(crate) use sqlx::Row as ProductOSRow;
#[cfg(feature = "sqlite_relational_store")]
pub(crate) use sqlx::Sqlite;

/// Explicit opt-in access to SQLx implementation details. Normal relational
/// consumers use `Row`, `Statement`, and `ExecuteResult` instead.
#[cfg(feature = "sqlx-extension")]
pub mod sqlx_extension {
    #[cfg(feature = "postgres_relational_store")]
    pub use crate::postgres_relational_store::ProductOSPostgresRelationalStore;
    pub use crate::relational_store::{
        ProductOSRelationalStoreEngine, RelationalColumn, RelationalError, RelationalResult,
        RelationalRow, RelationalTransaction,
    };
    #[cfg(feature = "sqlite_relational_store")]
    pub use crate::sqlite_relational_store::ProductOSSqliteRelationalStore;
    pub use sqlx::{
        error::UnexpectedNullError as SqlNullError, types, Column, Error, FromRow, Row,
    };
    #[cfg(feature = "postgres_relational_store")]
    #[allow(deprecated)]
    pub mod from_row {
        pub use crate::from_row::*;
    }
    #[cfg(feature = "postgres_relational_store")]
    pub use sqlx::{
        postgres::{PgQueryResult, PgRow},
        Postgres,
    };
    #[cfg(feature = "sqlite_relational_store")]
    pub use sqlx::{
        sqlite::{SqliteQueryResult, SqliteRow},
        Sqlite,
    };
}

// Memory-Mapped Store modules
#[cfg(feature = "memory_mapped_store")]
#[cfg(feature = "lmdb_memory_mapped_store")]
mod lmdb_memory_mapped_store;
#[cfg(feature = "memory_mapped_store")]
mod memory_mapped_store;
#[cfg(feature = "memory_mapped_store")]
#[cfg(feature = "memory_memory_mapped_store")]
mod memory_memory_mapped_store;
#[cfg(feature = "memory_mapped_store")]
mod sink_memory_mapped_store;

#[cfg(feature = "lmdb_memory_mapped_store")]
use crate::lmdb_memory_mapped_store::ProductOSLmdbMemoryMappedStore;
#[cfg(feature = "memory_memory_mapped_store")]
use crate::memory_memory_mapped_store::ProductOSMemoryMemoryMappedStore;
#[cfg(feature = "memory_mapped_store")]
use crate::sink_memory_mapped_store::ProductOSSinkMemoryMappedStore;
#[cfg(feature = "memory_mapped_store")]
pub use memory_mapped_store::{
    MemoryMappedAccessMode, MemoryMappedBatchOp, MemoryMappedReadOp, MemoryMappedReadResult,
    ProductOSMemoryMappedStoreEngine,
};

/// Storage backend types for memory-mapped stores.
#[cfg(feature = "memory_mapped_store")]
pub enum ProductOSMemoryMappedStorageType {
    /// LMDB-backed memory-mapped store (canonical)
    Lmdb,
    /// In-RAM `BTreeMap` backend
    Memory,
    /// Sink (no-op) backend for testing
    Sink,
}

/// Internal dispatch enum across memory-mapped storage backends.
#[cfg(feature = "memory_mapped_store")]
pub enum ProductOSMemoryMappedStorage {
    #[cfg(feature = "lmdb_memory_mapped_store")]
    Lmdb(ProductOSLmdbMemoryMappedStore),
    #[cfg(feature = "memory_memory_mapped_store")]
    Memory(ProductOSMemoryMemoryMappedStore),
    Sink(ProductOSSinkMemoryMappedStore),
}

/// A unified memory-mapped store that dispatches operations to the configured backend.
///
/// Provides binary keys, binary values, prefix range scans, and atomic batch writes —
/// the access pattern needed for skip-gram / graph / co-occurrence workloads.
/// Supports LMDB (`Lmdb`), in-RAM `BTreeMap` (`Memory`), and sink (`Sink`) backends.
#[cfg(feature = "memory_mapped_store")]
pub struct ProductOSMemoryMappedStore {
    store: ProductOSMemoryMappedStorage,
}

#[cfg(feature = "memory_mapped_store")]
impl ProductOSMemoryMappedStore {
    pub fn try_new(config: &MemoryMappedStore) -> Result<Self, ProductOSStoreError> {
        match config.kind {
            #[cfg(feature = "lmdb_memory_mapped_store")]
            MemoryMappedKind::Lmdb => Ok(Self {
                store: ProductOSMemoryMappedStorage::Lmdb(ProductOSLmdbMemoryMappedStore::new(config)),
            }),
            #[cfg(feature = "memory_memory_mapped_store")]
            MemoryMappedKind::Memory => Ok(Self {
                store: ProductOSMemoryMappedStorage::Memory(ProductOSMemoryMemoryMappedStore::new(config)),
            }),
            MemoryMappedKind::Sink => Ok(Self {
                store: ProductOSMemoryMappedStorage::Sink(ProductOSSinkMemoryMappedStore::new(config)),
            }),
            #[allow(unreachable_patterns)]
            _ => Err(ProductOSStoreError::UnsupportedFeature(format!(
                "Memory-mapped store kind {:?} not currently supported. Enable the corresponding feature flag.",
                config.kind
            ))),
        }
    }

    pub fn connect(&mut self) -> Result<(), ProductOSStoreError> {
        match &mut self.store {
            #[cfg(feature = "lmdb_memory_mapped_store")]
            ProductOSMemoryMappedStorage::Lmdb(s) => s.connect(),
            #[cfg(feature = "memory_memory_mapped_store")]
            ProductOSMemoryMappedStorage::Memory(s) => s.connect(),
            ProductOSMemoryMappedStorage::Sink(s) => s.connect(),
        }
    }

    pub fn disconnect(&mut self) -> Result<(), ProductOSStoreError> {
        match &mut self.store {
            #[cfg(feature = "lmdb_memory_mapped_store")]
            ProductOSMemoryMappedStorage::Lmdb(s) => s.disconnect(),
            #[cfg(feature = "memory_memory_mapped_store")]
            ProductOSMemoryMappedStorage::Memory(s) => s.disconnect(),
            ProductOSMemoryMappedStorage::Sink(s) => s.disconnect(),
        }
    }

    pub fn set_access_mode(&mut self, mode: MemoryMappedAccessMode) {
        match &mut self.store {
            #[cfg(feature = "lmdb_memory_mapped_store")]
            ProductOSMemoryMappedStorage::Lmdb(s) => s.set_access_mode(mode),
            #[cfg(feature = "memory_memory_mapped_store")]
            ProductOSMemoryMappedStorage::Memory(s) => s.set_access_mode(mode),
            ProductOSMemoryMappedStorage::Sink(s) => s.set_access_mode(mode),
        }
    }

    pub fn set_group(&mut self, group: &str) {
        match &mut self.store {
            #[cfg(feature = "lmdb_memory_mapped_store")]
            ProductOSMemoryMappedStorage::Lmdb(s) => s.set_group(group),
            #[cfg(feature = "memory_memory_mapped_store")]
            ProductOSMemoryMappedStorage::Memory(s) => s.set_group(group),
            ProductOSMemoryMappedStorage::Sink(s) => s.set_group(group),
        }
    }

    pub fn current_group(&self) -> &str {
        match &self.store {
            #[cfg(feature = "lmdb_memory_mapped_store")]
            ProductOSMemoryMappedStorage::Lmdb(s) => s.current_group(),
            #[cfg(feature = "memory_memory_mapped_store")]
            ProductOSMemoryMappedStorage::Memory(s) => s.current_group(),
            ProductOSMemoryMappedStorage::Sink(s) => s.current_group(),
        }
    }

    pub fn ensure_group(&mut self, group: &str) -> Result<(), ProductOSStoreError> {
        match &mut self.store {
            #[cfg(feature = "lmdb_memory_mapped_store")]
            ProductOSMemoryMappedStorage::Lmdb(s) => s.ensure_group(group),
            #[cfg(feature = "memory_memory_mapped_store")]
            ProductOSMemoryMappedStorage::Memory(s) => s.ensure_group(group),
            ProductOSMemoryMappedStorage::Sink(s) => s.ensure_group(group),
        }
    }

    pub fn group_get(&self, key: &[u8]) -> Result<Option<Vec<u8>>, ProductOSStoreError> {
        match &self.store {
            #[cfg(feature = "lmdb_memory_mapped_store")]
            ProductOSMemoryMappedStorage::Lmdb(s) => s.group_get(key),
            #[cfg(feature = "memory_memory_mapped_store")]
            ProductOSMemoryMappedStorage::Memory(s) => s.group_get(key),
            ProductOSMemoryMappedStorage::Sink(s) => s.group_get(key),
        }
    }

    pub fn group_set(&self, key: &[u8], value: &[u8]) -> Result<(), ProductOSStoreError> {
        match &self.store {
            #[cfg(feature = "lmdb_memory_mapped_store")]
            ProductOSMemoryMappedStorage::Lmdb(s) => s.group_set(key, value),
            #[cfg(feature = "memory_memory_mapped_store")]
            ProductOSMemoryMappedStorage::Memory(s) => s.group_set(key, value),
            ProductOSMemoryMappedStorage::Sink(s) => s.group_set(key, value),
        }
    }

    pub fn group_remove(&self, key: &[u8]) -> Result<bool, ProductOSStoreError> {
        match &self.store {
            #[cfg(feature = "lmdb_memory_mapped_store")]
            ProductOSMemoryMappedStorage::Lmdb(s) => s.group_remove(key),
            #[cfg(feature = "memory_memory_mapped_store")]
            ProductOSMemoryMappedStorage::Memory(s) => s.group_remove(key),
            ProductOSMemoryMappedStorage::Sink(s) => s.group_remove(key),
        }
    }

    pub fn group_range(
        &self,
        start: &[u8],
        end: &[u8],
        limit: usize,
    ) -> Result<Vec<(Vec<u8>, Vec<u8>)>, ProductOSStoreError> {
        match &self.store {
            #[cfg(feature = "lmdb_memory_mapped_store")]
            ProductOSMemoryMappedStorage::Lmdb(s) => s.group_range(start, end, limit),
            #[cfg(feature = "memory_memory_mapped_store")]
            ProductOSMemoryMappedStorage::Memory(s) => s.group_range(start, end, limit),
            ProductOSMemoryMappedStorage::Sink(s) => s.group_range(start, end, limit),
        }
    }

    pub fn group_iter(
        &self,
        limit: Option<usize>,
    ) -> Result<Vec<(Vec<u8>, Vec<u8>)>, ProductOSStoreError> {
        match &self.store {
            #[cfg(feature = "lmdb_memory_mapped_store")]
            ProductOSMemoryMappedStorage::Lmdb(s) => s.group_iter(limit),
            #[cfg(feature = "memory_memory_mapped_store")]
            ProductOSMemoryMappedStorage::Memory(s) => s.group_iter(limit),
            ProductOSMemoryMappedStorage::Sink(s) => s.group_iter(limit),
        }
    }

    pub fn group_len(&self) -> Result<usize, ProductOSStoreError> {
        match &self.store {
            #[cfg(feature = "lmdb_memory_mapped_store")]
            ProductOSMemoryMappedStorage::Lmdb(s) => s.group_len(),
            #[cfg(feature = "memory_memory_mapped_store")]
            ProductOSMemoryMappedStorage::Memory(s) => s.group_len(),
            ProductOSMemoryMappedStorage::Sink(s) => s.group_len(),
        }
    }

    pub fn group_specific_get(
        &self,
        key: &[u8],
        group: &str,
    ) -> Result<Option<Vec<u8>>, ProductOSStoreError> {
        match &self.store {
            #[cfg(feature = "lmdb_memory_mapped_store")]
            ProductOSMemoryMappedStorage::Lmdb(s) => s.group_specific_get(key, group),
            #[cfg(feature = "memory_memory_mapped_store")]
            ProductOSMemoryMappedStorage::Memory(s) => s.group_specific_get(key, group),
            ProductOSMemoryMappedStorage::Sink(s) => s.group_specific_get(key, group),
        }
    }

    pub fn group_specific_set(
        &self,
        key: &[u8],
        value: &[u8],
        group: &str,
    ) -> Result<(), ProductOSStoreError> {
        match &self.store {
            #[cfg(feature = "lmdb_memory_mapped_store")]
            ProductOSMemoryMappedStorage::Lmdb(s) => s.group_specific_set(key, value, group),
            #[cfg(feature = "memory_memory_mapped_store")]
            ProductOSMemoryMappedStorage::Memory(s) => s.group_specific_set(key, value, group),
            ProductOSMemoryMappedStorage::Sink(s) => s.group_specific_set(key, value, group),
        }
    }

    pub fn group_specific_remove(
        &self,
        key: &[u8],
        group: &str,
    ) -> Result<bool, ProductOSStoreError> {
        match &self.store {
            #[cfg(feature = "lmdb_memory_mapped_store")]
            ProductOSMemoryMappedStorage::Lmdb(s) => s.group_specific_remove(key, group),
            #[cfg(feature = "memory_memory_mapped_store")]
            ProductOSMemoryMappedStorage::Memory(s) => s.group_specific_remove(key, group),
            ProductOSMemoryMappedStorage::Sink(s) => s.group_specific_remove(key, group),
        }
    }

    pub fn group_specific_range(
        &self,
        start: &[u8],
        end: &[u8],
        limit: usize,
        group: &str,
    ) -> Result<Vec<(Vec<u8>, Vec<u8>)>, ProductOSStoreError> {
        match &self.store {
            #[cfg(feature = "lmdb_memory_mapped_store")]
            ProductOSMemoryMappedStorage::Lmdb(s) => {
                s.group_specific_range(start, end, limit, group)
            }
            #[cfg(feature = "memory_memory_mapped_store")]
            ProductOSMemoryMappedStorage::Memory(s) => {
                s.group_specific_range(start, end, limit, group)
            }
            ProductOSMemoryMappedStorage::Sink(s) => {
                s.group_specific_range(start, end, limit, group)
            }
        }
    }

    pub fn group_specific_iter(
        &self,
        limit: Option<usize>,
        group: &str,
    ) -> Result<Vec<(Vec<u8>, Vec<u8>)>, ProductOSStoreError> {
        match &self.store {
            #[cfg(feature = "lmdb_memory_mapped_store")]
            ProductOSMemoryMappedStorage::Lmdb(s) => s.group_specific_iter(limit, group),
            #[cfg(feature = "memory_memory_mapped_store")]
            ProductOSMemoryMappedStorage::Memory(s) => s.group_specific_iter(limit, group),
            ProductOSMemoryMappedStorage::Sink(s) => s.group_specific_iter(limit, group),
        }
    }

    pub fn group_specific_len(&self, group: &str) -> Result<usize, ProductOSStoreError> {
        match &self.store {
            #[cfg(feature = "lmdb_memory_mapped_store")]
            ProductOSMemoryMappedStorage::Lmdb(s) => s.group_specific_len(group),
            #[cfg(feature = "memory_memory_mapped_store")]
            ProductOSMemoryMappedStorage::Memory(s) => s.group_specific_len(group),
            ProductOSMemoryMappedStorage::Sink(s) => s.group_specific_len(group),
        }
    }

    pub fn batch_write(&self, ops: &[MemoryMappedBatchOp]) -> Result<(), ProductOSStoreError> {
        match &self.store {
            #[cfg(feature = "lmdb_memory_mapped_store")]
            ProductOSMemoryMappedStorage::Lmdb(s) => s.batch_write(ops),
            #[cfg(feature = "memory_memory_mapped_store")]
            ProductOSMemoryMappedStorage::Memory(s) => s.batch_write(ops),
            ProductOSMemoryMappedStorage::Sink(s) => s.batch_write(ops),
        }
    }

    pub fn read_many(
        &self,
        ops: &[MemoryMappedReadOp],
    ) -> Result<Vec<MemoryMappedReadResult>, ProductOSStoreError> {
        match &self.store {
            #[cfg(feature = "lmdb_memory_mapped_store")]
            ProductOSMemoryMappedStorage::Lmdb(s) => s.read_many(ops),
            #[cfg(feature = "memory_memory_mapped_store")]
            ProductOSMemoryMappedStorage::Memory(s) => s.read_many(ops),
            ProductOSMemoryMappedStorage::Sink(s) => s.read_many(ops),
        }
    }

    /// Stable hash over all `(group, key, value)` tuples in sorted group/key order.
    ///
    /// Used to validate derived snapshots (e.g. `semion.snap`) without a full CSR compare.
    pub fn content_digest(&self, groups: &[&str]) -> Result<u64, ProductOSStoreError> {
        let mut names: Vec<&str> = groups.to_vec();
        names.sort_unstable();

        let mut hash = fnv1a64_offset();
        for group in names {
            hash = fnv1a64_append_str(hash, group);
            let entries = self.group_specific_iter(None, group)?;
            for (key, value) in entries {
                hash = fnv1a64_append_bytes(hash, &key);
                hash = fnv1a64_append_bytes(hash, &value);
            }
        }
        Ok(hash)
    }
}

#[cfg(feature = "memory_mapped_store")]
const FNV1A64_OFFSET: u64 = 0xcbf29ce484222325;
#[cfg(feature = "memory_mapped_store")]
const FNV1A64_PRIME: u64 = 0x00000100000001B3;

#[cfg(feature = "memory_mapped_store")]
fn fnv1a64_offset() -> u64 {
    FNV1A64_OFFSET
}

#[cfg(feature = "memory_mapped_store")]
fn fnv1a64_append_bytes(mut hash: u64, bytes: &[u8]) -> u64 {
    for &b in bytes {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(FNV1A64_PRIME);
    }
    hash
}

#[cfg(feature = "memory_mapped_store")]
fn fnv1a64_append_str(hash: u64, s: &str) -> u64 {
    fnv1a64_append_bytes(hash, s.as_bytes())
}

// Vector Store modules
#[cfg(feature = "vector_store")]
#[cfg(any())]
mod lancedb_vector_store;
#[cfg(feature = "pgvector_vector_store")]
mod pgvector_vector_store;
#[cfg(feature = "vector_store")]
mod sink_vector_store;
#[cfg(feature = "vector_store")]
mod vector_store;

#[cfg(any())]
use crate::lancedb_vector_store::ProductOSLanceDbVectorStore;
#[cfg(feature = "pgvector_vector_store")]
use crate::pgvector_vector_store::ProductOSPgvectorVectorStore;
#[cfg(feature = "vector_store")]
use crate::sink_vector_store::ProductOSSinkVectorStore;
#[cfg(feature = "vector_store")]
pub use vector_store::{
    ChunkVectorRecord, CollectionMeta, DenseSearchQuery, ProductOSVectorStoreEngine,
    ScoredVectorRecord, VectorMetric,
};

/// Storage backend types for vector stores.
#[cfg(feature = "vector_store")]
pub enum ProductOSVectorStorageType {
    /// PostgreSQL pgvector backend.
    Pgvector,
    /// Sink (no-op) backend for testing.
    Sink,
}

/// Internal dispatch enum across vector storage backends.
#[cfg(feature = "vector_store")]
pub enum ProductOSVectorStorage {
    #[cfg(any())]
    LanceDb(ProductOSLanceDbVectorStore),
    #[cfg(feature = "pgvector_vector_store")]
    Pgvector(ProductOSPgvectorVectorStore),
    Sink(ProductOSSinkVectorStore),
}

/// Unified vector store dispatching to the available vector backends.
#[cfg(feature = "vector_store")]
pub struct ProductOSVectorStore {
    store: ProductOSVectorStorage,
}

#[cfg(feature = "vector_store")]
impl ProductOSVectorStore {
    pub fn try_new(config: &VectorStore) -> Result<Self, ProductOSStoreError> {
        match config.kind {
            #[cfg(any())]
            VectorKind::Lancedb => Ok(Self {
                store: ProductOSVectorStorage::LanceDb(ProductOSLanceDbVectorStore::new(config)),
            }),
            #[cfg(feature = "pgvector_vector_store")]
            VectorKind::Pgvector => Ok(Self {
                store: ProductOSVectorStorage::Pgvector(ProductOSPgvectorVectorStore::new(config)),
            }),
            VectorKind::Sink => Ok(Self {
                store: ProductOSVectorStorage::Sink(ProductOSSinkVectorStore::new(config)),
            }),
            #[allow(unreachable_patterns)]
            _ => Err(ProductOSStoreError::UnsupportedFeature(format!(
                "Vector store kind {:?} not currently supported. Enable the corresponding feature flag.",
                config.kind
            ))),
        }
    }

    pub async fn connect(&mut self) -> Result<(), ProductOSStoreError> {
        match &mut self.store {
            #[cfg(any())]
            ProductOSVectorStorage::LanceDb(s) => s.connect().await,
            #[cfg(feature = "pgvector_vector_store")]
            ProductOSVectorStorage::Pgvector(s) => s.connect().await,
            ProductOSVectorStorage::Sink(s) => s.connect().await,
        }
    }

    pub fn kind(&self) -> &'static str {
        match &self.store {
            #[cfg(any())]
            ProductOSVectorStorage::LanceDb(s) => s.kind(),
            #[cfg(feature = "pgvector_vector_store")]
            ProductOSVectorStorage::Pgvector(s) => s.kind(),
            ProductOSVectorStorage::Sink(s) => s.kind(),
        }
    }

    pub async fn ensure_collection(
        &self,
        spec: &CollectionMeta,
    ) -> Result<(), ProductOSStoreError> {
        match &self.store {
            #[cfg(any())]
            ProductOSVectorStorage::LanceDb(s) => s.ensure_collection(spec).await,
            #[cfg(feature = "pgvector_vector_store")]
            ProductOSVectorStorage::Pgvector(s) => s.ensure_collection(spec).await,
            ProductOSVectorStorage::Sink(s) => s.ensure_collection(spec).await,
        }
    }

    pub async fn upsert(
        &self,
        collection: &str,
        batch: &[ChunkVectorRecord],
    ) -> Result<(), ProductOSStoreError> {
        #[cfg(feature = "distributed-tracing")]
        let span = {
            static DESCRIPTOR: product_os_log_trace::spans::SpanDescriptor =
                product_os_log_trace::spans::SpanDescriptor::new(
                    "product_os.store.upsert",
                    product_os_log_trace::spans::SpanKind::Client,
                    &[],
                );
            product_os_log_trace::opentelemetry::start_span(&DESCRIPTOR)
        };
        let operation = async {
            match &self.store {
                #[cfg(any())]
                ProductOSVectorStorage::LanceDb(s) => s.upsert(collection, batch).await,
                #[cfg(feature = "pgvector_vector_store")]
                ProductOSVectorStorage::Pgvector(s) => s.upsert(collection, batch).await,
                ProductOSVectorStorage::Sink(s) => s.upsert(collection, batch).await,
            }
        };
        #[cfg(feature = "distributed-tracing")]
        let operation = span.instrument_result(operation);
        operation.await
    }

    pub async fn delete_by_doc(
        &self,
        collection: &str,
        doc_id: &str,
    ) -> Result<(), ProductOSStoreError> {
        match &self.store {
            #[cfg(any())]
            ProductOSVectorStorage::LanceDb(s) => s.delete_by_doc(collection, doc_id).await,
            #[cfg(feature = "pgvector_vector_store")]
            ProductOSVectorStorage::Pgvector(s) => s.delete_by_doc(collection, doc_id).await,
            ProductOSVectorStorage::Sink(s) => s.delete_by_doc(collection, doc_id).await,
        }
    }

    pub async fn search(
        &self,
        query: &DenseSearchQuery,
    ) -> Result<Vec<ScoredVectorRecord>, ProductOSStoreError> {
        match &self.store {
            #[cfg(any())]
            ProductOSVectorStorage::LanceDb(s) => s.search(query).await,
            #[cfg(feature = "pgvector_vector_store")]
            ProductOSVectorStorage::Pgvector(s) => s.search(query).await,
            ProductOSVectorStorage::Sink(s) => s.search(query).await,
        }
    }

    pub async fn get(
        &self,
        collection: &str,
        chunk_ids: &[String],
    ) -> Result<Vec<ChunkVectorRecord>, ProductOSStoreError> {
        match &self.store {
            #[cfg(any())]
            ProductOSVectorStorage::LanceDb(s) => s.get(collection, chunk_ids).await,
            #[cfg(feature = "pgvector_vector_store")]
            ProductOSVectorStorage::Pgvector(s) => s.get(collection, chunk_ids).await,
            ProductOSVectorStorage::Sink(s) => s.get(collection, chunk_ids).await,
        }
    }

    pub async fn list_by_doc(
        &self,
        collection: &str,
        doc_id: &str,
    ) -> Result<Vec<ChunkVectorRecord>, ProductOSStoreError> {
        match &self.store {
            #[cfg(any())]
            ProductOSVectorStorage::LanceDb(s) => s.list_by_doc(collection, doc_id).await,
            #[cfg(feature = "pgvector_vector_store")]
            ProductOSVectorStorage::Pgvector(s) => s.list_by_doc(collection, doc_id).await,
            ProductOSVectorStorage::Sink(s) => s.list_by_doc(collection, doc_id).await,
        }
    }

    /// Full-collection scan of chunk rows.
    pub async fn list(
        &self,
        collection: &str,
    ) -> Result<Vec<ChunkVectorRecord>, ProductOSStoreError> {
        match &self.store {
            #[cfg(any())]
            ProductOSVectorStorage::LanceDb(s) => s.list(collection).await,
            #[cfg(feature = "pgvector_vector_store")]
            ProductOSVectorStorage::Pgvector(s) => s.list(collection).await,
            ProductOSVectorStorage::Sink(s) => s.list(collection).await,
        }
    }
}

// Keyword Store modules
#[cfg(feature = "keyword_store")]
mod keyword_store;
#[cfg(feature = "keyword_store")]
mod sink_keyword_store;
#[cfg(feature = "keyword_store")]
#[cfg(feature = "tantivy_keyword_store")]
mod tantivy_keyword_store;

#[cfg(feature = "keyword_store")]
use crate::sink_keyword_store::ProductOSSinkKeywordStore;
#[cfg(feature = "tantivy_keyword_store")]
use crate::tantivy_keyword_store::ProductOSTantivyKeywordStore;
#[cfg(feature = "keyword_store")]
pub use keyword_store::{
    KeywordDocRecord, KeywordFilter, KeywordSearchQuery, ProductOSKeywordStoreEngine,
    ScoredKeywordRecord,
};

/// Storage backend types for keyword stores.
#[cfg(feature = "keyword_store")]
pub enum ProductOSKeywordStorageType {
    /// Tantivy BM25 index.
    Tantivy,
    /// Sink (no-op) backend for testing.
    Sink,
}

/// Internal dispatch enum across keyword storage backends.
#[cfg(feature = "keyword_store")]
pub enum ProductOSKeywordStorage {
    #[cfg(feature = "tantivy_keyword_store")]
    Tantivy(ProductOSTantivyKeywordStore),
    Sink(ProductOSSinkKeywordStore),
}

/// Unified keyword store dispatching to Tantivy, sink, or future backends.
#[cfg(feature = "keyword_store")]
pub struct ProductOSKeywordStore {
    store: ProductOSKeywordStorage,
}

#[cfg(feature = "keyword_store")]
impl ProductOSKeywordStore {
    pub fn try_new(config: &KeywordStore) -> Result<Self, ProductOSStoreError> {
        match config.kind {
            #[cfg(feature = "tantivy_keyword_store")]
            KeywordKind::Tantivy => Ok(Self {
                store: ProductOSKeywordStorage::Tantivy(ProductOSTantivyKeywordStore::new(config)),
            }),
            KeywordKind::Sink => Ok(Self {
                store: ProductOSKeywordStorage::Sink(ProductOSSinkKeywordStore::new(config)),
            }),
            #[allow(unreachable_patterns)]
            _ => Err(ProductOSStoreError::UnsupportedFeature(format!(
                "Keyword store kind {:?} not currently supported. Enable the corresponding feature flag.",
                config.kind
            ))),
        }
    }

    pub async fn connect(&mut self) -> Result<(), ProductOSStoreError> {
        match &mut self.store {
            #[cfg(feature = "tantivy_keyword_store")]
            ProductOSKeywordStorage::Tantivy(s) => s.connect().await,
            ProductOSKeywordStorage::Sink(s) => s.connect().await,
        }
    }

    pub fn kind(&self) -> &'static str {
        match &self.store {
            #[cfg(feature = "tantivy_keyword_store")]
            ProductOSKeywordStorage::Tantivy(s) => s.kind(),
            ProductOSKeywordStorage::Sink(s) => s.kind(),
        }
    }

    pub async fn upsert(
        &self,
        collection: &str,
        batch: &[KeywordDocRecord],
    ) -> Result<(), ProductOSStoreError> {
        match &self.store {
            #[cfg(feature = "tantivy_keyword_store")]
            ProductOSKeywordStorage::Tantivy(s) => s.upsert(collection, batch).await,
            ProductOSKeywordStorage::Sink(s) => s.upsert(collection, batch).await,
        }
    }

    pub async fn delete_by_doc(
        &self,
        collection: &str,
        doc_id: &str,
    ) -> Result<(), ProductOSStoreError> {
        match &self.store {
            #[cfg(feature = "tantivy_keyword_store")]
            ProductOSKeywordStorage::Tantivy(s) => s.delete_by_doc(collection, doc_id).await,
            ProductOSKeywordStorage::Sink(s) => s.delete_by_doc(collection, doc_id).await,
        }
    }

    pub async fn search(
        &self,
        query: &KeywordSearchQuery,
    ) -> Result<Vec<ScoredKeywordRecord>, ProductOSStoreError> {
        match &self.store {
            #[cfg(feature = "tantivy_keyword_store")]
            ProductOSKeywordStorage::Tantivy(s) => s.search(query).await,
            ProductOSKeywordStorage::Sink(s) => s.search(query).await,
        }
    }
}

#[cfg(feature = "document_store")]
mod document_store;
// https://github.com/robconery/dox

#[cfg(feature = "event_store")]
mod event_store;
// https://medium.com/@tobyhede/event-sourcing-with-postgresql-28c5e8f211a2

/// Errors that can occur when working with Product OS stores.
///
/// This enum represents all possible error conditions that can occur
/// when interacting with key-value stores, queue stores, or relational databases.
#[derive(Debug)]
pub enum ProductOSStoreError {
    /// A driver failure with a safe cause/stage and original text for the caller.
    BackendError {
        /// Reviewed backend failure category.
        kind: StoreFailureKind,
        /// Static stage at which the driver failed.
        stage: &'static str,
        /// Driver detail retained for the caller, never copied into operational events.
        message: String,
        /// Validated crate-relative producer call site, when available.
        location: Option<product_os_log_trace::CodeLocation>,
    },
    /// Transaction execution failed; retain both the original and rollback outcomes.
    TransactionError {
        /// The original execution error.
        primary: Box<ProductOSStoreError>,
        /// Rollback error, or None if rollback succeeded.
        rollback: Option<Box<ProductOSStoreError>>,
        /// Driver-confirmed statement results before rollback, when available.
        progress: Option<TransactionProgress>,
    },
    /// Commit failed after statements returned; the durable outcome is unconfirmed.
    TransactionCommitError {
        primary: Box<ProductOSStoreError>,
        progress: TransactionProgress,
    },
    /// A nontransactional batch stopped after some statements returned.
    BatchError {
        primary: Box<ProductOSStoreError>,
        progress: TransactionProgress,
    },
    /// Error occurred while establishing or maintaining a connection to the store
    ConnectionError(String),
    /// Error occurred while executing a query
    QueryError(String),
    /// Error occurred while writing data to the store
    WriteError(String),
    /// Error occurred while reading data from the store
    ReadError(String),
    /// Error occurred while deleting data from the store
    DeleteError(String),
    /// The requested feature or store type is not supported or not enabled
    UnsupportedFeature(String),
    /// Vector store operation failed.
    VectorStoreError(String),
    /// Keyword index operation failed.
    KeywordStoreError(String),
    /// Collection was created with a different `(model_id, dim)` than requested.
    EmbedderMismatch {
        /// Model id recorded for the collection.
        collection_model: String,
        /// Dimension recorded for the collection.
        collection_dim: usize,
        /// Model id of the current request.
        embedder_model: String,
        /// Dimension of the current request.
        embedder_dim: usize,
    },
}

/// Results returned by statements before a transaction failed.
/// Affected rows here may have been rolled back.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TransactionProgress {
    pub statements_completed: u64,
    pub rows_affected: u64,
}

#[cfg(any(
    feature = "redis",
    feature = "sql_relational_store",
    feature = "pgvector_vector_store"
))]
pub(crate) fn ensure_quantum_tls_provider() -> Result<(), ProductOSStoreError> {
    if product_os_security::install_quantum_tls_provider() {
        Ok(())
    } else {
        Err(ProductOSStoreError::ConnectionError(
            "a non-Product OS TLS provider is already installed".into(),
        ))
    }
}

impl Display for ProductOSStoreError {
    fn fmt(&self, f: &mut Formatter) -> std::fmt::Result {
        match self {
            ProductOSStoreError::BackendError { message, .. } => f.write_str(message),
            ProductOSStoreError::TransactionError {
                primary, rollback, ..
            } => {
                write!(f, "transaction failed: {primary}")?;
                if let Some(error) = rollback {
                    write!(f, "; rollback failed: {error}")?;
                }
                Ok(())
            }
            ProductOSStoreError::TransactionCommitError { primary, .. } => {
                write!(f, "transaction commit failed: {primary}")
            }
            ProductOSStoreError::BatchError { primary, .. } => {
                write!(f, "batch failed: {primary}")
            }
            ProductOSStoreError::ConnectionError(m) => write!(f, "connection error: {}", m),
            ProductOSStoreError::QueryError(m) => write!(f, "query error: {}", m),
            ProductOSStoreError::WriteError(m) => write!(f, "write error: {}", m),
            ProductOSStoreError::ReadError(m) => write!(f, "read error: {}", m),
            ProductOSStoreError::DeleteError(m) => write!(f, "delete error: {}", m),
            ProductOSStoreError::UnsupportedFeature(m) => write!(f, "unsupported feature: {}", m),
            ProductOSStoreError::VectorStoreError(m) => write!(f, "vector store error: {}", m),
            ProductOSStoreError::KeywordStoreError(m) => write!(f, "keyword store error: {}", m),
            ProductOSStoreError::EmbedderMismatch {
                collection_model,
                collection_dim,
                embedder_model,
                embedder_dim,
            } => write!(
                f,
                "embedder/index mismatch: collection ({}, {}) vs ({}, {})",
                collection_model, collection_dim, embedder_model, embedder_dim
            ),
        }
    }
}

impl std::error::Error for ProductOSStoreError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::TransactionError { primary, .. }
            | Self::TransactionCommitError { primary, .. }
            | Self::BatchError { primary, .. } => Some(primary.as_ref()),
            _ => None,
        }
    }
}

#[cfg(any(
    feature = "key_value_store",
    feature = "queue_store",
    feature = "relational_store"
))]
fn store_error_kind(error: &ProductOSStoreError) -> &'static str {
    error.diagnostic_detail().0
}

#[cfg(any(feature = "key_value_store", feature = "queue_store"))]
macro_rules! store_operation {
    ($store:expr, $operation:literal, $expression:expr) => {{
        let mut observation = crate::operation_observation::Operation::new(
            $store.log_trace.clone(),
            $store.backend_code(),
            $operation,
        );
        let result = $expression;
        observation.finish(&result);
        result
    }};
}

#[cfg(all(test, feature = "relational_store"))]
fn emit_store_operation<T>(
    log_trace: &product_os_log_trace::LogTrace,
    backend: &'static str,
    operation: &'static str,
    result: &Result<T, ProductOSStoreError>,
    duration_ms: u64,
) {
    emit_store_operation_measured(
        log_trace,
        backend,
        operation,
        result,
        duration_ms,
        StoreMeasures::default(),
    );
}

#[cfg(any(
    feature = "key_value_store",
    feature = "queue_store",
    feature = "relational_store"
))]
#[derive(Clone, Copy, Default)]
struct StoreMeasures {
    statement_count: Option<u64>,
    statements_completed: Option<u64>,
    rows_affected: Option<u64>,
    result_count: Option<u64>,
}

#[cfg(any(
    feature = "key_value_store",
    feature = "queue_store",
    feature = "relational_store"
))]
fn emit_store_operation_measured<T>(
    log_trace: &product_os_log_trace::LogTrace,
    backend: &'static str,
    operation: &'static str,
    result: &Result<T, ProductOSStoreError>,
    duration_ms: u64,
    mut measures: StoreMeasures,
) {
    use product_os_log_trace::{Event, EventField, Explanation, FieldValue};
    if let Err(error) = result {
        let progress = match error {
            ProductOSStoreError::TransactionError { progress, .. } => *progress,
            ProductOSStoreError::TransactionCommitError { progress, .. } => Some(*progress),
            ProductOSStoreError::BatchError { progress, .. } => Some(*progress),
            _ => None,
        };
        if let Some(progress) = progress {
            measures.statements_completed = Some(progress.statements_completed);
            measures.rows_affected = Some(progress.rows_affected);
        }
    }
    let mut fields = vec![
        EventField::new("backend", FieldValue::Code(backend)),
        EventField::new("operation", FieldValue::Code(operation)),
        EventField::new(
            "outcome",
            FieldValue::Code(if result.is_ok() {
                "succeeded"
            } else if result
                .as_ref()
                .err()
                .is_some_and(ProductOSStoreError::is_empty_outcome)
            {
                "empty"
            } else if result
                .as_ref()
                .err()
                .is_some_and(ProductOSStoreError::is_rejection)
            {
                "rejected"
            } else {
                "failed"
            }),
        ),
        EventField::new("duration_ms", FieldValue::DurationMs(duration_ms)),
    ];
    for (key, value) in [
        ("statement_count", measures.statement_count),
        ("statements_completed", measures.statements_completed),
        ("rows_affected", measures.rows_affected),
        ("result_count", measures.result_count),
    ] {
        if let Some(value) = value {
            fields.push(EventField::new(key, FieldValue::Count(value)));
        }
    }
    let commit_explanation = match result {
        Err(error @ ProductOSStoreError::TransactionCommitError { .. }) => {
            let (_, explanation) = error.diagnostic_detail();
            Some(format!("{explanation} The commit was not confirmed. Check durable state before retrying. Statement counts describe returned statements and may not be committed."))
        }
        _ => None,
    };
    let descriptor = if let Err(error) = result {
        let (reason, explanation) = error.diagnostic_detail();
        let explanation = commit_explanation.as_deref().unwrap_or(explanation);
        fields.extend([
            EventField::new("error_kind", FieldValue::Code(store_error_kind(error))),
            EventField::new("reason", FieldValue::Code(reason)),
            EventField::new(
                "explanation",
                FieldValue::Explanation(
                    Explanation::from_reviewed(explanation).expect("reviewed store explanation"),
                ),
            ),
            EventField::new(
                "stage",
                FieldValue::Code(if operation == "decode_rows" {
                    "row_mapping"
                } else {
                    error.diagnostic_stage()
                }),
            ),
        ]);
        if let Some(location) = error.diagnostic_location() {
            fields.push(EventField::new(
                "code_location",
                FieldValue::CodeLocation(location),
            ));
        }
        if let ProductOSStoreError::TransactionError { rollback, .. } = error {
            let (depth, truncated) = error.diagnostic_cause_depth();
            fields.push(EventField::new("cause_depth", FieldValue::Count(depth)));
            fields.push(EventField::new(
                "cause_truncated",
                FieldValue::Bool(truncated),
            ));
            fields.push(EventField::new(
                "rollback_outcome",
                FieldValue::Code(if rollback.is_some() {
                    "failed"
                } else {
                    "succeeded"
                }),
            ));
            if let Some(rollback) = rollback {
                let (reason, explanation) = rollback.diagnostic_detail();
                fields.push(EventField::new("rollback_reason", FieldValue::Code(reason)));
                fields.push(EventField::new(
                    "rollback_explanation",
                    FieldValue::Explanation(
                        Explanation::from_reviewed(explanation)
                            .expect("reviewed rollback explanation"),
                    ),
                ));
            }
        }
        if error.is_empty_outcome() {
            &events::OPERATION_EMPTY
        } else if error.is_rejection() {
            &events::OPERATION_REJECTED
        } else {
            &events::OPERATION_FAILED
        }
    } else {
        let (reason, explanation) = match operation {
            "decode_rows" => ("row_mapping_returned", "Caller row mapping returned successfully, possibly for no rows. This does not establish that any rows were present or that caller-side effects are durable."),
            "connect" => ("connect_returned", "The backend connect call returned successfully; this does not verify later operation availability."),
            "disconnect" => ("disconnect_returned", "The backend disconnect call returned successfully; this event does not independently verify persistence or remote resource cleanup."),
            "read" => ("read_returned", "The backend read call returned successfully; the result may be empty and has not been validated by the caller."),
            "write" => ("write_returned", "The backend write call returned successfully; retention and durability depend on the backend and its configuration."),
            "delete" => ("delete_returned", "The backend delete call returned successfully; this event does not establish that an existing item was removed."),
            "enqueue" => ("enqueue_returned", "The backend enqueue call returned successfully; this does not establish later delivery or processing."),
            "dequeue" => ("dequeue_returned", "The backend dequeue call returned successfully; this does not establish downstream processing or acknowledgment."),
            "execute" => ("execute_returned", "The backend execution call returned successfully; this event does not establish a nonzero affected-row count."),
            "batch" => ("batch_returned", "The legacy sequential batch returned successfully without transaction wrapping. Earlier statements may remain applied if a later statement fails or execution is interrupted."),
            "count" => ("count_returned", "The backend count call returned successfully; this does not establish a nonzero count or a stable snapshot for later operations."),
            "create" | "alter" | "drop" | "index" => ("schema_call_returned", "The backend schema operation returned successfully; this does not independently verify the resulting schema or durable persistence."),
            "insert" | "update" | "upsert" => ("mutation_returned", "The backend mutation returned successfully; this event does not establish a nonzero affected-row count or durable persistence."),
            "transaction" => ("transaction_returned", "The backend transaction call returned successfully; durability depends on the backend and its configuration."),
            _ => ("operation_returned", "The backend call returned successfully; no stronger business outcome is inferred."),
        };
        let (scope, backend_explanation) = match backend {
            "sink" => ("none", "The sink backend does not retain data. A successful return is a no-op acknowledgment."),
            "memory" => ("volatile", "The memory backend retains data only in memory; process loss discards it."),
            "file" => ("local_file", "The file backend uses local storage; this event does not independently verify crash durability, backups or replication."),
            "sqlite" => ("configuration_dependent", "SQLite may use memory or a file. Persistence and durability depend on connection and journal settings."),
            "redis" | "postgres" => ("remote", "The remote backend returned successfully; persistence, replication and failover guarantees depend on server configuration."),
            _ => ("unknown", "The backend persistence scope is not classified; consult its implementation and configuration."),
        };
        fields.extend([
            EventField::new("reason", FieldValue::Code(reason)),
            EventField::new(
                "explanation",
                FieldValue::Explanation(
                    Explanation::from_reviewed(explanation)
                        .expect("reviewed store return explanation"),
                ),
            ),
            EventField::new(
                "stage",
                FieldValue::Code(if operation == "decode_rows" {
                    "row_mapping"
                } else {
                    "backend_returned"
                }),
            ),
            EventField::new("backend_scope", FieldValue::Code(scope)),
            EventField::new(
                "backend_explanation",
                FieldValue::Explanation(
                    Explanation::from_reviewed(backend_explanation)
                        .expect("reviewed store backend explanation"),
                ),
            ),
        ]);
        &events::OPERATION_COMPLETED
    };
    let _ = log_trace.emit(&Event::new(descriptor, &fields));
}

/// Storage backend types for key-value stores.
///
/// This enum is available with the `key_value_store` feature enabled.
#[cfg(feature = "key_value_store")]
pub enum ProductOSKeyValueStorageType {
    /// Redis key-value store backend
    Redis,
    /// In-memory key-value store backend
    Memory,
    /// File-based key-value store backend
    File,
    /// Sink (no-op) backend for testing
    Sink,
}

/// Internal enum representing different key-value storage backend implementations.
///
/// Each variant wraps a specific backend implementation. The available variants
/// depend on which features are enabled at compile time.
#[cfg(feature = "key_value_store")]
pub enum ProductOSKeyValueStorage {
    /// Redis backend (requires `redis_key_value_store` feature)
    #[cfg(feature = "redis_key_value_store")]
    Redis(ProductOSRedisKeyValueStore),
    /// In-memory backend (requires `memory_key_value_store` feature)
    #[cfg(feature = "memory_key_value_store")]
    Memory(ProductOSMemoryKeyValueStore),
    /// File-based backend (requires `file_key_value_store` feature)
    #[cfg(feature = "file_key_value_store")]
    File(ProductOSFileKeyValueStore),
    /// Sink (no-op) backend for testing
    Sink(ProductOSSinkKeyValueStore),
}

/// A unified key-value store that works with multiple backend implementations.
///
/// `ProductOSKeyValueStore` provides a consistent interface for key-value operations
/// regardless of the underlying storage backend (Redis, in-memory, file-based, or sink).
///
/// # Examples
///
/// ```no_run
/// use product_os_store::ProductOSKeyValueStore;
/// use product_os_store::{KeyValueStore, KeyValueKind};
///
/// # fn main() -> Result<(), product_os_store::ProductOSStoreError> {
/// let config = KeyValueStore {
///     enabled: true,
///     kind: KeyValueKind::Sink,
///     host: "localhost".to_string(),
///     port: 6379,
///     secure: false,
///     db_number: 0,
///     db_name: None,
///     username: None,
///     password: None,
///     pool_size: 1,
///     default_limit: 100,
///     default_offset: 0,
///     prefix: None,
/// };
///
/// let mut store = ProductOSKeyValueStore::new(&config);
/// store.connect()?;
/// store.set_group("my_group");
/// store.group_set("key1", "value1")?;
/// let value = store.group_get("key1")?;
/// # Ok(())
/// # }
/// ```
#[cfg(feature = "key_value_store")]
pub struct ProductOSKeyValueStore {
    store: ProductOSKeyValueStorage,
    log_trace: product_os_log_trace::LogTrace,
}

#[cfg(feature = "key_value_store")]
impl ProductOSKeyValueStore {
    /// Creates a new key-value store from the given configuration.
    ///
    /// # Arguments
    ///
    /// * `config` - Configuration specifying the store type and connection details
    ///
    /// # Panics
    ///
    /// Panics if the requested store kind is not supported or the required feature is not enabled.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// use product_os_store::ProductOSKeyValueStore;
    /// use product_os_store::{KeyValueStore, KeyValueKind};
    ///
    /// let config = KeyValueStore {
    ///     enabled: true,
    ///     kind: KeyValueKind::Sink,
    ///     host: "localhost".to_string(),
    ///     port: 6379,
    ///     secure: false,
    ///     db_number: 0,
    ///     db_name: None,
    ///     username: None,
    ///     password: None,
    ///     pool_size: 1,
    ///     default_limit: 100,
    ///     default_offset: 0,
    ///     prefix: None,
    /// };
    ///
    /// let store = ProductOSKeyValueStore::new(&config);
    /// ```
    /// Creates a new key-value store from the given configuration.
    ///
    /// # Returns
    ///
    /// Returns `Ok(Self)` on success, or `Err(ProductOSStoreError::UnsupportedFeature(...))`
    /// if the requested store kind is not enabled via feature flags.
    pub fn try_new(config: &KeyValueStore) -> Result<Self, ProductOSStoreError> {
        match config.kind {
            #[cfg(feature = "redis_key_value_store")]
            KeyValueKind::Redis => Ok(Self {
                store: ProductOSKeyValueStorage::Redis(ProductOSRedisKeyValueStore::try_new(config)?),
                log_trace: product_os_log_trace::LogTrace::noop(),
            }),
            KeyValueKind::Sink => Ok(Self {
                store: ProductOSKeyValueStorage::Sink(ProductOSSinkKeyValueStore::new(config)),
                log_trace: product_os_log_trace::LogTrace::noop(),
            }),
            #[cfg(feature = "memory_key_value_store")]
            KeyValueKind::Memory => Ok(Self {
                store: ProductOSKeyValueStorage::Memory(ProductOSMemoryKeyValueStore::new(config)),
                log_trace: product_os_log_trace::LogTrace::noop(),
            }),
            #[cfg(feature = "file_key_value_store")]
            KeyValueKind::File => Ok(Self {
                store: ProductOSKeyValueStorage::File(ProductOSFileKeyValueStore::new(config)),
                log_trace: product_os_log_trace::LogTrace::noop(),
            }),
            #[allow(unreachable_patterns)]
            _ => Err(ProductOSStoreError::UnsupportedFeature(
                format!("Key value store kind {:?} not currently supported. Enable the corresponding feature flag.", config.kind)
            ))
        }
    }

    #[deprecated(
        since = "0.0.36",
        note = "Use try_new() which returns Result instead of panicking"
    )]
    pub fn new(config: &KeyValueStore) -> Self {
        Self::try_new(config).expect("Key value store kind not currently supported")
    }

    /// Injects the consuming application's structured event hook.
    pub fn set_log_trace(&mut self, log_trace: product_os_log_trace::LogTrace) {
        self.log_trace = log_trace;
    }

    fn backend_code(&self) -> &'static str {
        match &self.store {
            #[cfg(feature = "redis_key_value_store")]
            ProductOSKeyValueStorage::Redis(_) => "redis",
            ProductOSKeyValueStorage::Sink(_) => "sink",
            #[cfg(feature = "memory_key_value_store")]
            ProductOSKeyValueStorage::Memory(_) => "memory",
            #[cfg(feature = "file_key_value_store")]
            ProductOSKeyValueStorage::File(_) => "file",
        }
    }

    /// Establishes a connection to the key-value store backend.
    ///
    /// Must be called before performing any operations on the store.
    ///
    /// # Errors
    ///
    /// Returns `ProductOSStoreError::ConnectionError` if the connection fails.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// # use product_os_store::ProductOSKeyValueStore;
    /// # use product_os_store::{KeyValueStore, KeyValueKind};
    /// # fn main() -> Result<(), product_os_store::ProductOSStoreError> {
    /// # let config = KeyValueStore {
    /// #     enabled: true,
    /// #     kind: KeyValueKind::Sink,
    /// #     host: "localhost".to_string(),
    /// #     port: 6379,
    /// #     secure: false,
    /// #     db_number: 0,
    /// #     db_name: None,
    /// #     username: None,
    /// #     password: None,
    /// #     pool_size: 1,
    /// #     default_limit: 100,
    /// #     default_offset: 0,
    /// #     prefix: None,
    /// # };
    /// let mut store = ProductOSKeyValueStore::new(&config);
    /// store.connect()?;
    /// # Ok(())
    /// # }
    /// ```
    pub fn connect(&mut self) -> Result<(), ProductOSStoreError> {
        store_operation!(
            self,
            "connect",
            match &mut self.store {
                #[cfg(feature = "redis_key_value_store")]
                ProductOSKeyValueStorage::Redis(store) => store.connect(),
                ProductOSKeyValueStorage::Sink(store) => store.connect(),
                #[cfg(feature = "memory_key_value_store")]
                ProductOSKeyValueStorage::Memory(store) => store.connect(),
                #[cfg(feature = "file_key_value_store")]
                ProductOSKeyValueStorage::File(store) => store.connect(),
            }
        )
    }

    /// Disconnects from the key-value store backend.
    ///
    /// # Errors
    ///
    /// Returns an error if disconnection fails.
    pub fn disconnect(&mut self) -> Result<(), ProductOSStoreError> {
        store_operation!(
            self,
            "disconnect",
            match &mut self.store {
                #[cfg(feature = "redis_key_value_store")]
                ProductOSKeyValueStorage::Redis(store) => store.disconnect(),
                ProductOSKeyValueStorage::Sink(store) => store.disconnect(),
                #[cfg(feature = "memory_key_value_store")]
                ProductOSKeyValueStorage::Memory(store) => store.disconnect(),
                #[cfg(feature = "file_key_value_store")]
                ProductOSKeyValueStorage::File(store) => store.disconnect(),
            }
        )
    }

    /// Sets the current group (namespace) for subsequent operations.
    ///
    /// Groups provide a way to organize keys into logical namespaces.
    /// All subsequent operations will use this group unless explicitly overridden.
    ///
    /// # Arguments
    ///
    /// * `group` - The group name to set as current
    ///
    /// # Examples
    ///
    /// ```no_run
    /// # use product_os_store::ProductOSKeyValueStore;
    /// # use product_os_store::{KeyValueStore, KeyValueKind};
    /// # fn main() -> Result<(), product_os_store::ProductOSStoreError> {
    /// # let config = KeyValueStore {
    /// #     enabled: true,
    /// #     kind: KeyValueKind::Sink,
    /// #     host: "localhost".to_string(),
    /// #     port: 6379,
    /// #     secure: false,
    /// #     db_number: 0,
    /// #     db_name: None,
    /// #     username: None,
    /// #     password: None,
    /// #     pool_size: 1,
    /// #     default_limit: 100,
    /// #     default_offset: 0,
    /// #     prefix: None,
    /// # };
    /// let mut store = ProductOSKeyValueStore::new(&config);
    /// store.connect()?;
    /// store.set_group("users");  // All operations now use the "users" group
    /// store.group_set("user:1", "{\"name\":\"John\"}")?;
    /// # Ok(())
    /// # }
    /// ```
    pub fn set_group(&mut self, group: &str) {
        match &mut self.store {
            #[cfg(feature = "redis_key_value_store")]
            ProductOSKeyValueStorage::Redis(store) => store.set_group(group),
            ProductOSKeyValueStorage::Sink(store) => store.set_group(group),
            #[cfg(feature = "memory_key_value_store")]
            ProductOSKeyValueStorage::Memory(store) => store.set_group(group),
            #[cfg(feature = "file_key_value_store")]
            ProductOSKeyValueStorage::File(store) => store.set_group(group),
        }
    }

    pub fn set_group_type(&mut self, group_type: &str) {
        match &mut self.store {
            #[cfg(feature = "redis_key_value_store")]
            ProductOSKeyValueStorage::Redis(store) => store.set_group_type(group_type),
            ProductOSKeyValueStorage::Sink(store) => store.set_group_type(group_type),
            #[cfg(feature = "memory_key_value_store")]
            ProductOSKeyValueStorage::Memory(store) => store.set_group_type(group_type),
            #[cfg(feature = "file_key_value_store")]
            ProductOSKeyValueStorage::File(store) => store.set_group_type(group_type),
        }
    }

    pub fn group_get(&self, key: &str) -> Result<String, ProductOSStoreError> {
        store_operation!(
            self,
            "read",
            match &self.store {
                #[cfg(feature = "redis_key_value_store")]
                ProductOSKeyValueStorage::Redis(store) => store.group_get(key),
                ProductOSKeyValueStorage::Sink(store) => store.group_get(key),
                #[cfg(feature = "memory_key_value_store")]
                ProductOSKeyValueStorage::Memory(store) => store.group_get(key),
                #[cfg(feature = "file_key_value_store")]
                ProductOSKeyValueStorage::File(store) => store.group_get(key),
            }
        )
    }

    pub fn group_set(&self, key: &str, value: &str) -> Result<(), ProductOSStoreError> {
        store_operation!(
            self,
            "write",
            match &self.store {
                #[cfg(feature = "redis_key_value_store")]
                ProductOSKeyValueStorage::Redis(store) => store.group_set(key, value),
                ProductOSKeyValueStorage::Sink(store) => store.group_set(key, value),
                #[cfg(feature = "memory_key_value_store")]
                ProductOSKeyValueStorage::Memory(store) => store.group_set(key, value),
                #[cfg(feature = "file_key_value_store")]
                ProductOSKeyValueStorage::File(store) => store.group_set(key, value),
            }
        )
    }

    pub fn group_remove(&self, key: &str) -> Result<(), ProductOSStoreError> {
        store_operation!(
            self,
            "delete",
            match &self.store {
                #[cfg(feature = "redis_key_value_store")]
                ProductOSKeyValueStorage::Redis(store) => store.group_remove(key),
                ProductOSKeyValueStorage::Sink(store) => store.group_remove(key),
                #[cfg(feature = "memory_key_value_store")]
                ProductOSKeyValueStorage::Memory(store) => store.group_remove(key),
                #[cfg(feature = "file_key_value_store")]
                ProductOSKeyValueStorage::File(store) => store.group_remove(key),
            }
        )
    }

    pub fn group_find(
        &self,
        query: Option<&str>,
    ) -> Result<BTreeMap<String, String>, ProductOSStoreError> {
        store_operation!(
            self,
            "read",
            match &self.store {
                #[cfg(feature = "redis_key_value_store")]
                ProductOSKeyValueStorage::Redis(store) => store.group_find(query),
                ProductOSKeyValueStorage::Sink(store) => store.group_find(query),
                #[cfg(feature = "memory_key_value_store")]
                ProductOSKeyValueStorage::Memory(store) => store.group_find(query),
                #[cfg(feature = "file_key_value_store")]
                ProductOSKeyValueStorage::File(store) => store.group_find(query),
            }
        )
    }

    pub fn group_specific_get(
        &self,
        key: &str,
        group: &str,
    ) -> Result<String, ProductOSStoreError> {
        store_operation!(
            self,
            "read",
            match &self.store {
                #[cfg(feature = "redis_key_value_store")]
                ProductOSKeyValueStorage::Redis(store) => store.group_specific_get(key, group),
                ProductOSKeyValueStorage::Sink(store) => store.group_specific_get(key, group),
                #[cfg(feature = "memory_key_value_store")]
                ProductOSKeyValueStorage::Memory(store) => store.group_specific_get(key, group),
                #[cfg(feature = "file_key_value_store")]
                ProductOSKeyValueStorage::File(store) => store.group_specific_get(key, group),
            }
        )
    }

    pub fn group_specific_set(
        &self,
        key: &str,
        value: &str,
        group: &str,
    ) -> Result<(), ProductOSStoreError> {
        store_operation!(
            self,
            "write",
            match &self.store {
                #[cfg(feature = "redis_key_value_store")]
                ProductOSKeyValueStorage::Redis(store) =>
                    store.group_specific_set(key, value, group),
                ProductOSKeyValueStorage::Sink(store) =>
                    store.group_specific_set(key, value, group),
                #[cfg(feature = "memory_key_value_store")]
                ProductOSKeyValueStorage::Memory(store) =>
                    store.group_specific_set(key, value, group),
                #[cfg(feature = "file_key_value_store")]
                ProductOSKeyValueStorage::File(store) =>
                    store.group_specific_set(key, value, group),
            }
        )
    }

    pub fn group_specific_remove(&self, key: &str, group: &str) -> Result<(), ProductOSStoreError> {
        store_operation!(
            self,
            "delete",
            match &self.store {
                #[cfg(feature = "redis_key_value_store")]
                ProductOSKeyValueStorage::Redis(store) => store.group_specific_remove(key, group),
                ProductOSKeyValueStorage::Sink(store) => store.group_specific_remove(key, group),
                #[cfg(feature = "memory_key_value_store")]
                ProductOSKeyValueStorage::Memory(store) => store.group_specific_remove(key, group),
                #[cfg(feature = "file_key_value_store")]
                ProductOSKeyValueStorage::File(store) => store.group_specific_remove(key, group),
            }
        )
    }

    pub fn group_specific_find(
        &self,
        query: Option<&str>,
        group: &str,
    ) -> Result<BTreeMap<String, String>, ProductOSStoreError> {
        store_operation!(
            self,
            "read",
            match &self.store {
                #[cfg(feature = "redis_key_value_store")]
                ProductOSKeyValueStorage::Redis(store) => store.group_specific_find(query, group),
                ProductOSKeyValueStorage::Sink(store) => store.group_specific_find(query, group),
                #[cfg(feature = "memory_key_value_store")]
                ProductOSKeyValueStorage::Memory(store) => store.group_specific_find(query, group),
                #[cfg(feature = "file_key_value_store")]
                ProductOSKeyValueStorage::File(store) => store.group_specific_find(query, group),
            }
        )
    }
}

#[cfg(feature = "queue_store")]
pub enum ProductOSQueueStorageType {
    Redis,
    Memory,
    File,
    Sink,
}

#[cfg(feature = "queue_store")]
pub enum ProductOSQueueStorage {
    #[cfg(feature = "redis_queue_store")]
    Redis(ProductOSRedisQueueStore),
    Sink(ProductOSSinkQueueStore),
    #[cfg(feature = "memory_queue_store")]
    Memory(ProductOSMemoryQueueStore),
    #[cfg(feature = "file_queue_store")]
    File(ProductOSFileQueueStore),
}

/// A unified queue store that dispatches operations to the configured backend.
///
/// Supports Redis, in-memory, file-based, and sink (no-op) queue backends.
/// Use [`try_new`](Self::try_new) to create a new instance, then call
/// [`connect`](Self::connect) before performing queue operations.
///
/// # Queue Operations
///
/// - `queue_push` / `queue_pop` - Push to back, pop from back of the current queue
/// - `queue_insert` / `queue_remove` - Insert at position, remove from front
/// - `queue_specific_*` - Operate on a named queue different from the current one
/// - `set_queue` / `set_queue_type` - Configure the active queue name and type
#[cfg(feature = "queue_store")]
pub struct ProductOSQueueStore {
    store: ProductOSQueueStorage,
    log_trace: product_os_log_trace::LogTrace,
}

#[cfg(feature = "queue_store")]
impl ProductOSQueueStore {
    /// Creates a new queue store from the given configuration.
    ///
    /// # Returns
    ///
    /// Returns `Ok(Self)` on success, or `Err(ProductOSStoreError::UnsupportedFeature(...))`
    /// if the requested store kind is not enabled via feature flags.
    pub fn try_new(config: &QueueStore) -> Result<Self, ProductOSStoreError> {
        match config.kind {
            #[cfg(feature = "redis_queue_store")]
            QueueKind::Redis => Ok(Self {
                store: ProductOSQueueStorage::Redis(ProductOSRedisQueueStore::try_new(config)?),
                log_trace: product_os_log_trace::LogTrace::noop(),
            }),
            QueueKind::Sink => Ok(Self {
                store: ProductOSQueueStorage::Sink(ProductOSSinkQueueStore::new(config)),
                log_trace: product_os_log_trace::LogTrace::noop(),
            }),
            #[cfg(feature = "memory_queue_store")]
            QueueKind::Memory => Ok(Self {
                store: ProductOSQueueStorage::Memory(ProductOSMemoryQueueStore::new(config)),
                log_trace: product_os_log_trace::LogTrace::noop(),
            }),
            #[cfg(feature = "file_queue_store")]
            QueueKind::File => Ok(Self {
                store: ProductOSQueueStorage::File(ProductOSFileQueueStore::new(config)),
                log_trace: product_os_log_trace::LogTrace::noop(),
            }),
            #[allow(unreachable_patterns)]
            _ => Err(ProductOSStoreError::UnsupportedFeature(
                format!("Queue store kind {:?} not currently supported. Enable the corresponding feature flag.", config.kind)
            ))
        }
    }

    #[deprecated(
        since = "0.0.36",
        note = "Use try_new() which returns Result instead of panicking"
    )]
    pub fn new(config: &QueueStore) -> Self {
        Self::try_new(config).expect("Queue kind module not loaded")
    }

    /// Injects the consuming application's structured event hook.
    pub fn set_log_trace(&mut self, log_trace: product_os_log_trace::LogTrace) {
        self.log_trace = log_trace;
    }

    fn backend_code(&self) -> &'static str {
        match &self.store {
            #[cfg(feature = "redis_queue_store")]
            ProductOSQueueStorage::Redis(_) => "redis",
            ProductOSQueueStorage::Sink(_) => "sink",
            #[cfg(feature = "memory_queue_store")]
            ProductOSQueueStorage::Memory(_) => "memory",
            #[cfg(feature = "file_queue_store")]
            ProductOSQueueStorage::File(_) => "file",
        }
    }

    pub fn connect(&mut self) -> Result<(), ProductOSStoreError> {
        store_operation!(
            self,
            "connect",
            match &mut self.store {
                #[cfg(feature = "redis_queue_store")]
                ProductOSQueueStorage::Redis(store) => store.connect(),
                ProductOSQueueStorage::Sink(store) => store.connect(),
                #[cfg(feature = "memory_queue_store")]
                ProductOSQueueStorage::Memory(store) => store.connect(),
                #[cfg(feature = "file_queue_store")]
                ProductOSQueueStorage::File(store) => store.connect(),
            }
        )
    }

    pub fn disconnect(&mut self) -> Result<(), ProductOSStoreError> {
        store_operation!(
            self,
            "disconnect",
            match &mut self.store {
                #[cfg(feature = "redis_queue_store")]
                ProductOSQueueStorage::Redis(store) => store.disconnect(),
                ProductOSQueueStorage::Sink(store) => store.disconnect(),
                #[cfg(feature = "memory_queue_store")]
                ProductOSQueueStorage::Memory(store) => store.disconnect(),
                #[cfg(feature = "file_queue_store")]
                ProductOSQueueStorage::File(store) => store.disconnect(),
            }
        )
    }

    pub fn set_queue(&mut self, queue: &str) {
        match &mut self.store {
            #[cfg(feature = "redis_queue_store")]
            ProductOSQueueStorage::Redis(store) => store.set_queue(queue),
            ProductOSQueueStorage::Sink(store) => store.set_queue(queue),
            #[cfg(feature = "memory_queue_store")]
            ProductOSQueueStorage::Memory(store) => store.set_queue(queue),
            #[cfg(feature = "file_queue_store")]
            ProductOSQueueStorage::File(store) => store.set_queue(queue),
        }
    }

    pub fn set_queue_type(&mut self, queue_type: &str) {
        match &mut self.store {
            #[cfg(feature = "redis_queue_store")]
            ProductOSQueueStorage::Redis(store) => store.set_queue_type(queue_type),
            ProductOSQueueStorage::Sink(store) => store.set_queue_type(queue_type),
            #[cfg(feature = "memory_queue_store")]
            ProductOSQueueStorage::Memory(store) => store.set_queue_type(queue_type),
            #[cfg(feature = "file_queue_store")]
            ProductOSQueueStorage::File(store) => store.set_queue_type(queue_type),
        }
    }

    pub fn queue_push(&self, value: &str) -> Result<(), ProductOSStoreError> {
        store_operation!(
            self,
            "enqueue",
            match &self.store {
                #[cfg(feature = "redis_queue_store")]
                ProductOSQueueStorage::Redis(store) => store.queue_push(value),
                ProductOSQueueStorage::Sink(store) => store.queue_push(value),
                #[cfg(feature = "memory_queue_store")]
                ProductOSQueueStorage::Memory(store) => store.queue_push(value),
                #[cfg(feature = "file_queue_store")]
                ProductOSQueueStorage::File(store) => store.queue_push(value),
            }
        )
    }

    pub fn queue_insert(&self, position: u64, value: &str) -> Result<(), ProductOSStoreError> {
        store_operation!(
            self,
            "enqueue",
            match &self.store {
                #[cfg(feature = "redis_queue_store")]
                ProductOSQueueStorage::Redis(store) => store.queue_insert(position, value),
                ProductOSQueueStorage::Sink(store) => store.queue_insert(position, value),
                #[cfg(feature = "memory_queue_store")]
                ProductOSQueueStorage::Memory(store) => store.queue_insert(position, value),
                #[cfg(feature = "file_queue_store")]
                ProductOSQueueStorage::File(store) => store.queue_insert(position, value),
            }
        )
    }

    pub fn queue_remove(&self) -> Result<String, ProductOSStoreError> {
        store_operation!(
            self,
            "dequeue",
            match &self.store {
                #[cfg(feature = "redis_queue_store")]
                ProductOSQueueStorage::Redis(store) => store.queue_remove(),
                ProductOSQueueStorage::Sink(store) => store.queue_remove(),
                #[cfg(feature = "memory_queue_store")]
                ProductOSQueueStorage::Memory(store) => store.queue_remove(),
                #[cfg(feature = "file_queue_store")]
                ProductOSQueueStorage::File(store) => store.queue_remove(),
            }
        )
    }

    pub fn queue_pop(&self) -> Result<String, ProductOSStoreError> {
        store_operation!(
            self,
            "dequeue",
            match &self.store {
                #[cfg(feature = "redis_queue_store")]
                ProductOSQueueStorage::Redis(store) => store.queue_pop(),
                ProductOSQueueStorage::Sink(store) => store.queue_pop(),
                #[cfg(feature = "memory_queue_store")]
                ProductOSQueueStorage::Memory(store) => store.queue_pop(),
                #[cfg(feature = "file_queue_store")]
                ProductOSQueueStorage::File(store) => store.queue_pop(),
            }
        )
    }

    pub fn queue_specific_push(&self, value: &str, queue: &str) -> Result<(), ProductOSStoreError> {
        store_operation!(
            self,
            "enqueue",
            match &self.store {
                #[cfg(feature = "redis_queue_store")]
                ProductOSQueueStorage::Redis(store) => store.queue_specific_push(value, queue),
                ProductOSQueueStorage::Sink(store) => store.queue_specific_push(value, queue),
                #[cfg(feature = "memory_queue_store")]
                ProductOSQueueStorage::Memory(store) => store.queue_specific_push(value, queue),
                #[cfg(feature = "file_queue_store")]
                ProductOSQueueStorage::File(store) => store.queue_specific_push(value, queue),
            }
        )
    }

    pub fn queue_specific_insert(
        &self,
        position: u64,
        value: &str,
        queue: &str,
    ) -> Result<(), ProductOSStoreError> {
        store_operation!(
            self,
            "enqueue",
            match &self.store {
                #[cfg(feature = "redis_queue_store")]
                ProductOSQueueStorage::Redis(store) => {
                    store.queue_specific_insert(position, value, queue)
                }
                ProductOSQueueStorage::Sink(store) => {
                    store.queue_specific_insert(position, value, queue)
                }
                #[cfg(feature = "memory_queue_store")]
                ProductOSQueueStorage::Memory(store) => {
                    store.queue_specific_insert(position, value, queue)
                }
                #[cfg(feature = "file_queue_store")]
                ProductOSQueueStorage::File(store) => {
                    store.queue_specific_insert(position, value, queue)
                }
            }
        )
    }

    pub fn queue_specific_remove(&self, queue: &str) -> Result<String, ProductOSStoreError> {
        store_operation!(
            self,
            "dequeue",
            match &self.store {
                #[cfg(feature = "redis_queue_store")]
                ProductOSQueueStorage::Redis(store) => store.queue_specific_remove(queue),
                ProductOSQueueStorage::Sink(store) => store.queue_specific_remove(queue),
                #[cfg(feature = "memory_queue_store")]
                ProductOSQueueStorage::Memory(store) => store.queue_specific_remove(queue),
                #[cfg(feature = "file_queue_store")]
                ProductOSQueueStorage::File(store) => store.queue_specific_remove(queue),
            }
        )
    }

    pub fn queue_specific_pop(&self, queue: &str) -> Result<String, ProductOSStoreError> {
        store_operation!(
            self,
            "dequeue",
            match &self.store {
                #[cfg(feature = "redis_queue_store")]
                ProductOSQueueStorage::Redis(store) => store.queue_specific_pop(queue),
                ProductOSQueueStorage::Sink(store) => store.queue_specific_pop(queue),
                #[cfg(feature = "memory_queue_store")]
                ProductOSQueueStorage::Memory(store) => store.queue_specific_pop(queue),
                #[cfg(feature = "file_queue_store")]
                ProductOSQueueStorage::File(store) => store.queue_specific_pop(queue),
            }
        )
    }
}

#[cfg(feature = "relational_store")]
pub enum ProductOSRelationalStorageType {
    Postgres,
    Sqlite,
    Sink,
}

#[cfg(feature = "relational_store")]
enum ProductOSRelationalStorage {
    #[cfg(feature = "postgres_relational_store")]
    Postgres(ProductOSPostgresRelationalStore<Postgres>),
    #[cfg(feature = "sqlite_relational_store")]
    Sqlite(ProductOSSqliteRelationalStore<Sqlite>),
    Sink(ProductOSSinkRelationalStore),
}

/// A unified relational store that dispatches operations to the configured backend.
///
/// Supports PostgreSQL, SQLite, and sink (no-op) relational backends.
/// Use [`try_new`](Self::try_new) to create a new instance, then call
/// [`connect`](Self::connect) before performing database operations.
///
/// # Operations
///
/// - Raw SQL: `get_raw`, `execute_raw`, `transaction_raw`
/// - Type-safe queries: `get_one`, `get_all`, `count`
/// - DDL/DML via query builder: `create`, `alter`, `drop`, `insert`, `update`, `upsert`, `delete`
/// - SQL generation: `get_query`, `get_instruction` (static methods)
#[cfg(feature = "relational_store")]
pub struct ProductOSRelationalStore {
    store: ProductOSRelationalStorage,
    log_trace: product_os_log_trace::LogTrace,
}

#[cfg(feature = "relational_store")]
impl ProductOSRelationalStore {
    /// Creates a new relational store from the given configuration.
    ///
    /// # Returns
    ///
    /// Returns `Ok(Self)` on success, or `Err(ProductOSStoreError::UnsupportedFeature(...))`
    /// if the requested store kind is not enabled via feature flags.
    pub fn try_new(config: &RelationalStore) -> Result<Self, ProductOSStoreError> {
        match config.kind {
            #[cfg(feature = "postgres_relational_store")]
            RelationalKind::Postgres => Ok(Self {
                store: ProductOSRelationalStorage::Postgres(ProductOSPostgresRelationalStore::new(config)),
                log_trace: product_os_log_trace::LogTrace::noop(),
            }),
            #[cfg(feature = "sqlite_relational_store")]
            RelationalKind::Sqlite => Ok(Self {
                store: ProductOSRelationalStorage::Sqlite(ProductOSSqliteRelationalStore::new(config)),
                log_trace: product_os_log_trace::LogTrace::noop(),
            }),
            RelationalKind::Sink => Ok(Self {
                store: ProductOSRelationalStorage::Sink(ProductOSSinkRelationalStore::new(config)),
                log_trace: product_os_log_trace::LogTrace::noop(),
            }),
            _ => Err(ProductOSStoreError::UnsupportedFeature(
                format!("Relational store kind {:?} not currently supported. Enable the corresponding feature flag.", config.kind)
            ))
        }
    }

    /// Creates a new relational store from the given configuration.
    ///
    /// # Panics
    ///
    /// Panics if the requested store kind is not enabled via feature flags.
    /// Prefer [`try_new`](Self::try_new) which returns a `Result` instead.
    #[deprecated(
        since = "0.0.36",
        note = "Use try_new() which returns Result instead of panicking"
    )]
    pub fn new(config: &RelationalStore) -> Self {
        Self::try_new(config).expect("Relational store kind not currently supported")
    }

    /// Injects the consuming application's structured event hook.
    pub fn set_log_trace(&mut self, log_trace: product_os_log_trace::LogTrace) {
        self.log_trace = log_trace;
    }

    /// Returns the configured relational backend identifier.
    pub fn kind(&self) -> &'static str {
        self.backend_code()
    }

    fn backend_code(&self) -> &'static str {
        match &self.store {
            #[cfg(feature = "postgres_relational_store")]
            ProductOSRelationalStorage::Postgres(_) => "postgres",
            #[cfg(feature = "sqlite_relational_store")]
            ProductOSRelationalStorage::Sqlite(_) => "sqlite",
            ProductOSRelationalStorage::Sink(_) => "sink",
        }
    }

    pub async fn connect(&mut self) -> Result<(), ProductOSStoreError> {
        let mut observation = operation_observation::Operation::new(
            self.log_trace.clone(),
            self.backend_code(),
            "connect",
        );
        let result = async {
            let result = match &mut self.store {
                #[cfg(feature = "postgres_relational_store")]
                ProductOSRelationalStorage::Postgres(store) => store.connect().await,
                #[cfg(feature = "sqlite_relational_store")]
                ProductOSRelationalStorage::Sqlite(store) => store.connect().await,
                ProductOSRelationalStorage::Sink(store) => store.connect().await,
            };
            result
        }
        .await;
        observation.finish(&result);
        result
    }

    pub fn connect_sync(&mut self) -> Result<(), ProductOSStoreError> {
        let mut observation = operation_observation::Operation::new(
            self.log_trace.clone(),
            self.backend_code(),
            "connect",
        );
        let result = match &mut self.store {
            #[cfg(feature = "postgres_relational_store")]
            ProductOSRelationalStorage::Postgres(store) => store.connect_sync(),
            #[cfg(feature = "sqlite_relational_store")]
            ProductOSRelationalStorage::Sqlite(store) => store.connect_sync(),
            ProductOSRelationalStorage::Sink(store) => store.connect_sync(),
        };
        observation.finish(&result);
        result
    }

    pub async fn disconnect(&mut self) -> Result<(), ProductOSStoreError> {
        let mut observation = operation_observation::Operation::new(
            self.log_trace.clone(),
            self.backend_code(),
            "disconnect",
        );
        let result = async {
            let result = match &mut self.store {
                #[cfg(feature = "postgres_relational_store")]
                ProductOSRelationalStorage::Postgres(store) => store.disconnect().await,
                #[cfg(feature = "sqlite_relational_store")]
                ProductOSRelationalStorage::Sqlite(store) => store.disconnect().await,
                ProductOSRelationalStorage::Sink(store) => store.disconnect().await,
            };
            result
        }
        .await;
        observation.finish(&result);
        result
    }

    pub async fn get_one_raw(&self, query: &str) -> Result<Option<Row>, ProductOSStoreError> {
        let mut observation = operation_observation::Operation::new(
            self.log_trace.clone(),
            self.backend_code(),
            "read",
        );
        let result = async {
            let result = match &self.store {
                #[cfg(feature = "postgres_relational_store")]
                ProductOSRelationalStorage::Postgres(store) => store
                    .get_one_raw(query)
                    .await
                    .and_then(|row| row.map(RelationalRow::into_store_row).transpose()),
                #[cfg(feature = "sqlite_relational_store")]
                ProductOSRelationalStorage::Sqlite(store) => store
                    .get_one_raw(query)
                    .await
                    .and_then(|row| row.map(RelationalRow::into_store_row).transpose()),
                ProductOSRelationalStorage::Sink(store) => store
                    .get_one_raw(query)
                    .await
                    .and_then(|row| row.map(RelationalRow::into_store_row).transpose()),
            };
            result
        }
        .await;
        observation.finish_optional(&result);
        result
    }

    /// Runs a parameterized query. Use PostgreSQL's `$1` placeholders or
    /// SQLite's `?1` placeholders, as appropriate for the configured backend.
    pub async fn query_statement(
        &self,
        _statement: &Statement,
    ) -> Result<Vec<Row>, ProductOSStoreError> {
        let mut observation = operation_observation::Operation::new(
            self.log_trace.clone(),
            self.backend_code(),
            "read",
        );
        let result = async {
            match &self.store {
                #[cfg(feature = "postgres_relational_store")]
                ProductOSRelationalStorage::Postgres(store) => {
                    crate::sqlx_relational::postgres::query(store.pool()?, _statement).await
                }
                #[cfg(feature = "sqlite_relational_store")]
                ProductOSRelationalStorage::Sqlite(store) => {
                    crate::sqlx_relational::sqlite::query(store.pool()?, _statement).await
                }
                ProductOSRelationalStorage::Sink(_) => Ok(Vec::new()),
            }
        }
        .await;
        observation.finish_rows(&result);
        result
    }

    /// Executes a statement with bound parameters.
    pub async fn execute_statement(
        &self,
        _statement: &Statement,
    ) -> Result<ExecuteResult, ProductOSStoreError> {
        let mut observation = operation_observation::Operation::new(
            self.log_trace.clone(),
            self.backend_code(),
            "execute",
        );
        let result = async {
            match &self.store {
                #[cfg(feature = "postgres_relational_store")]
                ProductOSRelationalStorage::Postgres(store) => {
                    crate::sqlx_relational::postgres::execute(store.pool()?, _statement).await
                }
                #[cfg(feature = "sqlite_relational_store")]
                ProductOSRelationalStorage::Sqlite(store) => {
                    crate::sqlx_relational::sqlite::execute(store.pool()?, _statement).await
                }
                ProductOSRelationalStorage::Sink(_) => Ok(ExecuteResult::default()),
            }
        }
        .await;
        observation.finish_execute(&result);
        result
    }

    /// Executes bound statements atomically, rolling back if a statement fails.
    pub async fn transaction_statements(
        &self,
        statements: &[Statement],
    ) -> Result<Vec<ExecuteResult>, ProductOSStoreError> {
        let mut observation = operation_observation::Operation::new(
            self.log_trace.clone(),
            self.backend_code(),
            "transaction",
        )
        .with_statement_count(statements.len());
        let result = async {
            match &self.store {
                #[cfg(feature = "postgres_relational_store")]
                ProductOSRelationalStorage::Postgres(store) => {
                    crate::sqlx_relational::postgres::transaction(store.pool()?, statements).await
                }
                #[cfg(feature = "sqlite_relational_store")]
                ProductOSRelationalStorage::Sqlite(store) => {
                    crate::sqlx_relational::sqlite::transaction(store.pool()?, statements).await
                }
                ProductOSRelationalStorage::Sink(_) => {
                    Ok(vec![ExecuteResult::default(); statements.len()])
                }
            }
        }
        .await;
        observation.finish_transaction(&result);
        result
    }

    pub async fn get_all_raw(&self, query: &str) -> Result<Vec<Row>, ProductOSStoreError> {
        let mut observation = operation_observation::Operation::new(
            self.log_trace.clone(),
            self.backend_code(),
            "read",
        );
        let result = async {
            let result = match &self.store {
                #[cfg(feature = "postgres_relational_store")]
                ProductOSRelationalStorage::Postgres(store) => {
                    store.get_all_raw(query).await.and_then(|rows| {
                        rows.into_iter()
                            .map(RelationalRow::into_store_row)
                            .collect()
                    })
                }
                #[cfg(feature = "sqlite_relational_store")]
                ProductOSRelationalStorage::Sqlite(store) => {
                    store.get_all_raw(query).await.and_then(|rows| {
                        rows.into_iter()
                            .map(RelationalRow::into_store_row)
                            .collect()
                    })
                }
                ProductOSRelationalStorage::Sink(store) => {
                    store.get_all_raw(query).await.and_then(|rows| {
                        rows.into_iter()
                            .map(RelationalRow::into_store_row)
                            .collect()
                    })
                }
            };
            result
        }
        .await;
        observation.finish_rows(&result);
        result
    }

    pub async fn get_raw(&self, query: &str) -> Result<Vec<Row>, ProductOSStoreError> {
        let mut observation = operation_observation::Operation::new(
            self.log_trace.clone(),
            self.backend_code(),
            "read",
        );
        let result = async {
            let result = match &self.store {
                #[cfg(feature = "postgres_relational_store")]
                ProductOSRelationalStorage::Postgres(store) => {
                    store.get_raw(query).await.and_then(|rows| {
                        rows.into_iter()
                            .map(RelationalRow::into_store_row)
                            .collect()
                    })
                }
                #[cfg(feature = "sqlite_relational_store")]
                ProductOSRelationalStorage::Sqlite(store) => {
                    store.get_raw(query).await.and_then(|rows| {
                        rows.into_iter()
                            .map(RelationalRow::into_store_row)
                            .collect()
                    })
                }
                ProductOSRelationalStorage::Sink(store) => {
                    store.get_raw(query).await.and_then(|rows| {
                        rows.into_iter()
                            .map(RelationalRow::into_store_row)
                            .collect()
                    })
                }
            };
            result
        }
        .await;
        observation.finish_rows(&result);
        result
    }

    pub async fn execute_raw(
        &self,
        instruction: &str,
    ) -> Result<ExecuteResult, ProductOSStoreError> {
        #[cfg(feature = "distributed-tracing")]
        let span = {
            static DESCRIPTOR: product_os_log_trace::spans::SpanDescriptor =
                product_os_log_trace::spans::SpanDescriptor::new(
                    "product_os.store.execute_raw",
                    product_os_log_trace::spans::SpanKind::Client,
                    &[],
                );
            product_os_log_trace::opentelemetry::start_span(&DESCRIPTOR)
        };
        let operation = async {
            let mut observation = operation_observation::Operation::new(
                self.log_trace.clone(),
                self.backend_code(),
                "execute",
            );
            let result = async {
                let result = match &self.store {
                    #[cfg(feature = "postgres_relational_store")]
                    ProductOSRelationalStorage::Postgres(store) => {
                        store.execute_raw(instruction).await
                    }
                    #[cfg(feature = "sqlite_relational_store")]
                    ProductOSRelationalStorage::Sqlite(store) => {
                        store.execute_raw(instruction).await
                    }
                    ProductOSRelationalStorage::Sink(store) => store.execute_raw(instruction).await,
                }
                .map(Into::into);
                result
            }
            .await;
            observation.finish_execute(&result);
            result
        };
        #[cfg(feature = "distributed-tracing")]
        let operation = span.instrument_result(operation);
        operation.await
    }

    pub async fn transaction_raw(
        &self,
        instructions: &[String],
    ) -> Result<Vec<ExecuteResult>, ProductOSStoreError> {
        let mut observation = operation_observation::Operation::new(
            self.log_trace.clone(),
            self.backend_code(),
            "transaction",
        )
        .with_statement_count(instructions.len());
        let result = async {
            let result = match &self.store {
                #[cfg(feature = "postgres_relational_store")]
                ProductOSRelationalStorage::Postgres(store) => {
                    store.transaction_raw(instructions).await
                }
                #[cfg(feature = "sqlite_relational_store")]
                ProductOSRelationalStorage::Sqlite(store) => {
                    store.transaction_raw(instructions).await
                }
                ProductOSRelationalStorage::Sink(store) => {
                    store.transaction_raw(instructions).await
                }
            }
            .map(|results| results.into_iter().map(Into::into).collect());
            result
        }
        .await;
        observation.finish_transaction(&result);
        result
    }

    /// Executes multiple raw SQL instructions sequentially without transaction wrapping.
    #[deprecated(
        since = "0.0.36",
        note = "Use transaction_raw() which now uses proper BEGIN/COMMIT/ROLLBACK."
    )]
    #[allow(deprecated)]
    pub async fn transaction_raw_legacy(
        &self,
        instructions: &[String],
    ) -> Result<Vec<ExecuteResult>, ProductOSStoreError> {
        let mut observation = operation_observation::Operation::new(
            self.log_trace.clone(),
            self.backend_code(),
            "batch",
        )
        .with_statement_count(instructions.len());
        let result = async {
            match &self.store {
                #[cfg(feature = "postgres_relational_store")]
                ProductOSRelationalStorage::Postgres(store) => {
                    store.transaction_raw_legacy(instructions).await
                }
                #[cfg(feature = "sqlite_relational_store")]
                ProductOSRelationalStorage::Sqlite(store) => {
                    store.transaction_raw_legacy(instructions).await
                }
                ProductOSRelationalStorage::Sink(store) => {
                    store.transaction_raw_legacy(instructions).await
                }
            }
            .map(|results| results.into_iter().map(Into::into).collect())
        }
        .await;
        observation.finish_transaction(&result);
        result
    }

    pub async fn transaction(
        &self,
        instructions: &[Instruction],
    ) -> Result<Vec<ExecuteResult>, ProductOSStoreError> {
        #[cfg(feature = "distributed-tracing")]
        let span = {
            static DESCRIPTOR: product_os_log_trace::spans::SpanDescriptor =
                product_os_log_trace::spans::SpanDescriptor::new(
                    "product_os.store.transaction",
                    product_os_log_trace::spans::SpanKind::Client,
                    &[],
                );
            product_os_log_trace::opentelemetry::start_span(&DESCRIPTOR)
        };
        let operation = async {
            let mut observation = operation_observation::Operation::new(
                self.log_trace.clone(),
                self.backend_code(),
                "transaction",
            )
            .with_statement_count(instructions.len());
            let result = async {
                match &self.store {
                    #[cfg(feature = "postgres_relational_store")]
                    ProductOSRelationalStorage::Postgres(store) => {
                        store.transaction(instructions).await
                    }
                    #[cfg(feature = "sqlite_relational_store")]
                    ProductOSRelationalStorage::Sqlite(store) => {
                        store.transaction(instructions).await
                    }
                    ProductOSRelationalStorage::Sink(store) => {
                        store.transaction(instructions).await
                    }
                }
                .map(|results| results.into_iter().map(Into::into).collect())
            }
            .await;
            observation.finish_transaction(&result);
            result
        };
        #[cfg(feature = "distributed-tracing")]
        let operation = span.instrument_result(operation);
        operation.await
    }

    pub async fn get_one<IRO>(&self, query: &Query) -> Result<Option<IRO>, ProductOSStoreError>
    where
        IRO: FromStoreRow,
    {
        let row = self.get_one_specific(query).await?;
        let mut observation = operation_observation::Operation::new(
            self.log_trace.clone(),
            self.backend_code(),
            "decode_rows",
        );
        let result = row.map(|row| IRO::from_store_row(&row)).transpose();
        observation.finish_optional(&result);
        result
    }

    pub async fn get_one_specific(
        &self,
        query: &Query,
    ) -> Result<Option<Row>, ProductOSStoreError> {
        let mut observation = operation_observation::Operation::new(
            self.log_trace.clone(),
            self.backend_code(),
            "read",
        );
        let result = async {
            match &self.store {
                #[cfg(feature = "postgres_relational_store")]
                ProductOSRelationalStorage::Postgres(store) => store
                    .get_one_specific(query)
                    .await?
                    .map(RelationalRow::into_store_row)
                    .transpose(),
                #[cfg(feature = "sqlite_relational_store")]
                ProductOSRelationalStorage::Sqlite(store) => store
                    .get_one_specific(query)
                    .await?
                    .map(RelationalRow::into_store_row)
                    .transpose(),
                ProductOSRelationalStorage::Sink(store) => store
                    .get_one_specific(query)
                    .await?
                    .map(RelationalRow::into_store_row)
                    .transpose(),
            }
        }
        .await;
        observation.finish_optional(&result);
        result
    }

    pub async fn get_all<IRO>(&self, query: &Query) -> Result<Vec<IRO>, ProductOSStoreError>
    where
        IRO: FromStoreRow,
    {
        let rows = self.get_all_specific(query).await?;
        let mut observation = operation_observation::Operation::new(
            self.log_trace.clone(),
            self.backend_code(),
            "decode_rows",
        );
        let result = rows.iter().map(IRO::from_store_row).collect();
        observation.finish_rows(&result);
        result
    }

    pub async fn get_all_specific(&self, query: &Query) -> Result<Vec<Row>, ProductOSStoreError> {
        let mut observation = operation_observation::Operation::new(
            self.log_trace.clone(),
            self.backend_code(),
            "read",
        );
        let result = async {
            match &self.store {
                #[cfg(feature = "postgres_relational_store")]
                ProductOSRelationalStorage::Postgres(store) => store
                    .get_all_specific(query)
                    .await?
                    .into_iter()
                    .map(RelationalRow::into_store_row)
                    .collect(),
                #[cfg(feature = "sqlite_relational_store")]
                ProductOSRelationalStorage::Sqlite(store) => store
                    .get_all_specific(query)
                    .await?
                    .into_iter()
                    .map(RelationalRow::into_store_row)
                    .collect(),
                ProductOSRelationalStorage::Sink(store) => store
                    .get_all_specific(query)
                    .await?
                    .into_iter()
                    .map(RelationalRow::into_store_row)
                    .collect(),
            }
        }
        .await;
        observation.finish_rows(&result);
        result
    }

    pub async fn count(
        &self,
        query: &Query,
        identifier_name: &str,
    ) -> Result<i64, ProductOSStoreError> {
        #[cfg(feature = "distributed-tracing")]
        let span = {
            static DESCRIPTOR: product_os_log_trace::spans::SpanDescriptor =
                product_os_log_trace::spans::SpanDescriptor::new(
                    "product_os.store.count",
                    product_os_log_trace::spans::SpanKind::Client,
                    &[],
                );
            product_os_log_trace::opentelemetry::start_span(&DESCRIPTOR)
        };
        let operation = async {
            let mut observation = operation_observation::Operation::new(
                self.log_trace.clone(),
                self.backend_code(),
                "count",
            );
            let result = async {
                match &self.store {
                    #[cfg(feature = "postgres_relational_store")]
                    ProductOSRelationalStorage::Postgres(store) => {
                        store.count(query, identifier_name).await
                    }
                    #[cfg(feature = "sqlite_relational_store")]
                    ProductOSRelationalStorage::Sqlite(store) => {
                        store.count(query, identifier_name).await
                    }
                    ProductOSRelationalStorage::Sink(store) => {
                        store.count(query, identifier_name).await
                    }
                }
            }
            .await;
            observation.finish(&result);
            result
        };
        #[cfg(feature = "distributed-tracing")]
        let operation = span.instrument_result(operation);
        operation.await
    }

    pub async fn execute(
        &self,
        instruction: &Instruction,
    ) -> Result<ExecuteResult, ProductOSStoreError> {
        #[cfg(feature = "distributed-tracing")]
        let span = {
            static DESCRIPTOR: product_os_log_trace::spans::SpanDescriptor =
                product_os_log_trace::spans::SpanDescriptor::new(
                    "product_os.store.execute",
                    product_os_log_trace::spans::SpanKind::Client,
                    &[],
                );
            product_os_log_trace::opentelemetry::start_span(&DESCRIPTOR)
        };
        let operation = async {
            let mut observation = operation_observation::Operation::new(
                self.log_trace.clone(),
                self.backend_code(),
                "execute",
            );
            let result = async {
                match &self.store {
                    #[cfg(feature = "postgres_relational_store")]
                    ProductOSRelationalStorage::Postgres(store) => store.execute(instruction).await,
                    #[cfg(feature = "sqlite_relational_store")]
                    ProductOSRelationalStorage::Sqlite(store) => store.execute(instruction).await,
                    ProductOSRelationalStorage::Sink(store) => store.execute(instruction).await,
                }
                .map(Into::into)
            }
            .await;
            observation.finish(&result);
            result
        };
        #[cfg(feature = "distributed-tracing")]
        let operation = span.instrument_result(operation);
        operation.await
    }

    pub async fn create(
        &self,
        instruction: &Instruction,
    ) -> Result<ExecuteResult, ProductOSStoreError> {
        #[cfg(feature = "distributed-tracing")]
        let span = {
            static DESCRIPTOR: product_os_log_trace::spans::SpanDescriptor =
                product_os_log_trace::spans::SpanDescriptor::new(
                    "product_os.store.create",
                    product_os_log_trace::spans::SpanKind::Client,
                    &[],
                );
            product_os_log_trace::opentelemetry::start_span(&DESCRIPTOR)
        };
        let operation = async {
            let mut observation = operation_observation::Operation::new(
                self.log_trace.clone(),
                self.backend_code(),
                "create",
            );
            let result = async {
                match &self.store {
                    #[cfg(feature = "postgres_relational_store")]
                    ProductOSRelationalStorage::Postgres(store) => store.create(instruction).await,
                    #[cfg(feature = "sqlite_relational_store")]
                    ProductOSRelationalStorage::Sqlite(store) => store.create(instruction).await,
                    ProductOSRelationalStorage::Sink(store) => store.create(instruction).await,
                }
                .map(Into::into)
            }
            .await;
            observation.finish_execute(&result);
            result
        };
        #[cfg(feature = "distributed-tracing")]
        let operation = span.instrument_result(operation);
        operation.await
    }

    pub async fn alter(
        &self,
        instruction: &Instruction,
    ) -> Result<ExecuteResult, ProductOSStoreError> {
        #[cfg(feature = "distributed-tracing")]
        let span = {
            static DESCRIPTOR: product_os_log_trace::spans::SpanDescriptor =
                product_os_log_trace::spans::SpanDescriptor::new(
                    "product_os.store.alter",
                    product_os_log_trace::spans::SpanKind::Client,
                    &[],
                );
            product_os_log_trace::opentelemetry::start_span(&DESCRIPTOR)
        };
        let operation = async {
            let mut observation = operation_observation::Operation::new(
                self.log_trace.clone(),
                self.backend_code(),
                "alter",
            );
            let result = async {
                match &self.store {
                    #[cfg(feature = "postgres_relational_store")]
                    ProductOSRelationalStorage::Postgres(store) => store.alter(instruction).await,
                    #[cfg(feature = "sqlite_relational_store")]
                    ProductOSRelationalStorage::Sqlite(store) => store.alter(instruction).await,
                    ProductOSRelationalStorage::Sink(store) => store.alter(instruction).await,
                }
                .map(Into::into)
            }
            .await;
            observation.finish_execute(&result);
            result
        };
        #[cfg(feature = "distributed-tracing")]
        let operation = span.instrument_result(operation);
        operation.await
    }

    pub async fn drop(
        &self,
        instruction: &Instruction,
    ) -> Result<ExecuteResult, ProductOSStoreError> {
        let mut observation = operation_observation::Operation::new(
            self.log_trace.clone(),
            self.backend_code(),
            "drop",
        );
        let result = async {
            match &self.store {
                #[cfg(feature = "postgres_relational_store")]
                ProductOSRelationalStorage::Postgres(store) => store.drop(instruction).await,
                #[cfg(feature = "sqlite_relational_store")]
                ProductOSRelationalStorage::Sqlite(store) => store.drop(instruction).await,
                ProductOSRelationalStorage::Sink(store) => store.drop(instruction).await,
            }
            .map(Into::into)
        }
        .await;
        observation.finish_execute(&result);
        result
    }

    pub async fn insert(
        &self,
        instruction: &Instruction,
    ) -> Result<ExecuteResult, ProductOSStoreError> {
        #[cfg(feature = "distributed-tracing")]
        let span = {
            static DESCRIPTOR: product_os_log_trace::spans::SpanDescriptor =
                product_os_log_trace::spans::SpanDescriptor::new(
                    "product_os.store.insert",
                    product_os_log_trace::spans::SpanKind::Client,
                    &[],
                );
            product_os_log_trace::opentelemetry::start_span(&DESCRIPTOR)
        };
        let operation = async {
            let mut observation = operation_observation::Operation::new(
                self.log_trace.clone(),
                self.backend_code(),
                "insert",
            );
            let result = async {
                match &self.store {
                    #[cfg(feature = "postgres_relational_store")]
                    ProductOSRelationalStorage::Postgres(store) => store.insert(instruction).await,
                    #[cfg(feature = "sqlite_relational_store")]
                    ProductOSRelationalStorage::Sqlite(store) => store.insert(instruction).await,
                    ProductOSRelationalStorage::Sink(store) => store.insert(instruction).await,
                }
                .map(Into::into)
            }
            .await;
            observation.finish_execute(&result);
            result
        };
        #[cfg(feature = "distributed-tracing")]
        let operation = span.instrument_result(operation);
        operation.await
    }

    pub async fn update(
        &self,
        instruction: &Instruction,
    ) -> Result<ExecuteResult, ProductOSStoreError> {
        #[cfg(feature = "distributed-tracing")]
        let span = {
            static DESCRIPTOR: product_os_log_trace::spans::SpanDescriptor =
                product_os_log_trace::spans::SpanDescriptor::new(
                    "product_os.store.update",
                    product_os_log_trace::spans::SpanKind::Client,
                    &[],
                );
            product_os_log_trace::opentelemetry::start_span(&DESCRIPTOR)
        };
        let operation = async {
            let mut observation = operation_observation::Operation::new(
                self.log_trace.clone(),
                self.backend_code(),
                "update",
            );
            let result = async {
                match &self.store {
                    #[cfg(feature = "postgres_relational_store")]
                    ProductOSRelationalStorage::Postgres(store) => store.update(instruction).await,
                    #[cfg(feature = "sqlite_relational_store")]
                    ProductOSRelationalStorage::Sqlite(store) => store.update(instruction).await,
                    ProductOSRelationalStorage::Sink(store) => store.update(instruction).await,
                }
                .map(Into::into)
            }
            .await;
            observation.finish_execute(&result);
            result
        };
        #[cfg(feature = "distributed-tracing")]
        let operation = span.instrument_result(operation);
        operation.await
    }

    pub async fn upsert(
        &self,
        instruction: &Instruction,
    ) -> Result<ExecuteResult, ProductOSStoreError> {
        #[cfg(feature = "distributed-tracing")]
        let span = {
            static DESCRIPTOR: product_os_log_trace::spans::SpanDescriptor =
                product_os_log_trace::spans::SpanDescriptor::new(
                    "product_os.store.relational.upsert",
                    product_os_log_trace::spans::SpanKind::Client,
                    &[],
                );
            product_os_log_trace::opentelemetry::start_span(&DESCRIPTOR)
        };
        let operation = async {
            let mut observation = operation_observation::Operation::new(
                self.log_trace.clone(),
                self.backend_code(),
                "upsert",
            );
            let result = async {
                match &self.store {
                    #[cfg(feature = "postgres_relational_store")]
                    ProductOSRelationalStorage::Postgres(store) => store.upsert(instruction).await,
                    #[cfg(feature = "sqlite_relational_store")]
                    ProductOSRelationalStorage::Sqlite(store) => store.upsert(instruction).await,
                    ProductOSRelationalStorage::Sink(store) => store.upsert(instruction).await,
                }
                .map(Into::into)
            }
            .await;
            observation.finish_execute(&result);
            result
        };
        #[cfg(feature = "distributed-tracing")]
        let operation = span.instrument_result(operation);
        operation.await
    }

    pub async fn delete(
        &self,
        instruction: &Instruction,
    ) -> Result<ExecuteResult, ProductOSStoreError> {
        #[cfg(feature = "distributed-tracing")]
        let span = {
            static DESCRIPTOR: product_os_log_trace::spans::SpanDescriptor =
                product_os_log_trace::spans::SpanDescriptor::new(
                    "product_os.store.delete",
                    product_os_log_trace::spans::SpanKind::Client,
                    &[],
                );
            product_os_log_trace::opentelemetry::start_span(&DESCRIPTOR)
        };
        let operation = async {
            let mut observation = operation_observation::Operation::new(
                self.log_trace.clone(),
                self.backend_code(),
                "delete",
            );
            let result = async {
                match &self.store {
                    #[cfg(feature = "postgres_relational_store")]
                    ProductOSRelationalStorage::Postgres(store) => store.delete(instruction).await,
                    #[cfg(feature = "sqlite_relational_store")]
                    ProductOSRelationalStorage::Sqlite(store) => store.delete(instruction).await,
                    ProductOSRelationalStorage::Sink(store) => store.delete(instruction).await,
                }
                .map(Into::into)
            }
            .await;
            observation.finish_execute(&result);
            result
        };
        #[cfg(feature = "distributed-tracing")]
        let operation = span.instrument_result(operation);
        operation.await
    }

    pub async fn index(&self, table: Option<&str>) -> Result<ExecuteResult, ProductOSStoreError> {
        let mut observation = operation_observation::Operation::new(
            self.log_trace.clone(),
            self.backend_code(),
            "index",
        );
        let result = async {
            match &self.store {
                #[cfg(feature = "postgres_relational_store")]
                ProductOSRelationalStorage::Postgres(store) => store.index(table).await,
                #[cfg(feature = "sqlite_relational_store")]
                ProductOSRelationalStorage::Sqlite(store) => store.index(table).await,
                ProductOSRelationalStorage::Sink(store) => store.index(table).await,
            }
            .map(Into::into)
        }
        .await;
        observation.finish_execute(&result);
        result
    }

    pub async fn total(&self, table: &str) -> Result<i64, ProductOSStoreError> {
        let mut observation = operation_observation::Operation::new(
            self.log_trace.clone(),
            self.backend_code(),
            "count",
        );
        let result = async {
            match &self.store {
                #[cfg(feature = "postgres_relational_store")]
                ProductOSRelationalStorage::Postgres(store) => store.total(table).await,
                #[cfg(feature = "sqlite_relational_store")]
                ProductOSRelationalStorage::Sqlite(store) => store.total(table).await,
                ProductOSRelationalStorage::Sink(store) => store.total(table).await,
            }
        }
        .await;
        observation.finish(&result);
        result
    }

    pub fn get_query(
        query: &Query,
        relational_type: ProductOSRelationalStorageType,
    ) -> Result<String, ProductOSStoreError> {
        process_query_to_string(query, &relational_type)
    }

    pub fn get_instruction(
        instruction: &Instruction,
        relational_type: ProductOSRelationalStorageType,
    ) -> Result<String, ProductOSStoreError> {
        process_instruction_to_string(instruction, &relational_type)
    }
}

// Store APIs accept SQL statements from trusted callers. Values from users must
// be bound as parameters; SQLx does not sanitize these statement strings.
#[cfg(any(feature = "sql_relational_store", feature = "pgvector_vector_store"))]
pub(crate) fn trusted_sql(sql: &str) -> sqlx::AssertSqlSafe<&str> {
    sqlx::AssertSqlSafe(sql)
}
