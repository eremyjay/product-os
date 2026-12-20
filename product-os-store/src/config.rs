//! Store configuration types for key-value, queue, and relational stores.

use serde::{Deserialize, Serialize};

use product_os_configuration::{ConfigError, ProductOSConfig};

/// Type of key-value store
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum KeyValueKind {
    /// Redis key-value store
    Redis,
    /// In-memory key-value store
    Memory,
    /// File-based key-value store
    File,
    /// Null sink (no-op store)
    #[default]
    Sink,
}

/// Key-value store configuration
#[derive(Clone, Debug, Deserialize, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct KeyValueStore {
    /// Whether the key-value store is enabled
    pub enabled: bool,
    /// Type of key-value store
    pub kind: KeyValueKind,
    /// Store hostname
    pub host: String,
    /// Store port
    pub port: u16,
    /// Use secure connection (TLS/SSL)
    pub secure: bool,
    /// Database number (Redis-specific)
    pub db_number: u8,
    /// Database name (for stores that support it)
    pub db_name: Option<String>,
    /// Username for authentication
    #[serde(default)]
    pub username: Option<String>,
    /// Password for authentication (sensitive)
    #[serde(default)]
    pub password: Option<String>,
    /// Connection pool size
    pub pool_size: u8,
    /// Default limit for query results
    pub default_limit: u32,
    /// Default offset for query results
    pub default_offset: u32,
    /// Key prefix for namespacing
    pub prefix: Option<String>,
}

/// Type of queue store
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum QueueKind {
    /// Redis-based queue
    Redis,
    /// In-memory queue
    Memory,
    /// File-based queue
    File,
    /// Null sink (no-op queue)
    #[default]
    Sink,
}

/// Queue store configuration
#[derive(Clone, Debug, Deserialize, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct QueueStore {
    /// Whether the queue store is enabled
    pub enabled: bool,
    /// Type of queue store
    pub kind: QueueKind,
    /// Queue store hostname
    pub host: String,
    /// Queue store port
    pub port: u16,
    /// Use secure connection (TLS/SSL)
    pub secure: bool,
    /// Database number (Redis-specific)
    pub db_number: u8,
    /// Database name (for stores that support it)
    pub db_name: Option<String>,
    /// Username for authentication
    #[serde(default)]
    pub username: Option<String>,
    /// Password for authentication (sensitive)
    #[serde(default)]
    pub password: Option<String>,
    /// Connection pool size
    pub pool_size: u8,
    /// Default limit for query results
    pub default_limit: u32,
    /// Default offset for query results
    pub default_offset: u32,
    /// Key prefix for namespacing
    pub prefix: Option<String>,
}

/// Type of relational database
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum RelationalKind {
    /// `PostgreSQL` database
    Postgres,
    /// Microsoft SQL Server
    MSSql,
    /// `MySQL`/`MariaDB` database
    MySql,
    /// `SQLite` database
    Sqlite,
    /// In-memory database
    Memory,
    /// Null sink (no-op database)
    #[default]
    Sink,
}

/// Relational database configuration
#[derive(Clone, Debug, Deserialize, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct RelationalStore {
    /// Whether the relational store is enabled
    pub enabled: bool,
    /// Type of relational database
    pub kind: RelationalKind,
    /// Database hostname
    pub host: String,
    /// Database port
    pub port: u16,
    /// Use secure connection (TLS/SSL)
    pub secure: bool,
    /// Database name
    pub db_name: String,
    /// Username for authentication
    #[serde(default)]
    pub username: Option<String>,
    /// Password for authentication (sensitive)
    #[serde(default)]
    pub password: Option<String>,
    /// Connection pool size
    pub pool_size: u8,
    /// Default limit for query results
    pub default_limit: u32,
    /// Default offset for query results
    pub default_offset: u32,
    /// Table prefix for namespacing
    pub prefix: Option<String>,
    /// Complete database connection URL when the backend needs settings that
    /// cannot be represented by the structured fields (for example PostgreSQL
    /// TLS verification or client-certificate query parameters).
    #[serde(default)]
    pub connection_url: Option<String>,
}

/// Type of memory-mapped store backend.
///
/// The `MemoryMapped` paradigm offers binary keys, binary values, prefix range scans,
/// and atomic batch writes — the access pattern needed by skip-gram / graph / co-occurrence
/// workloads. The canonical implementation is LMDB (via `heed`), where reads are direct
/// pointer dereferences into the mapped pages. Read transactions snapshot a root pointer.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum MemoryMappedKind {
    /// LMDB-backed memory-mapped store (via the `heed` crate). The canonical implementation.
    Lmdb,
    /// Pure in-RAM `BTreeMap` implementation. Useful for tests and ephemeral workloads.
    Memory,
    /// Null sink (no-op store).
    #[default]
    Sink,
}

/// Memory-mapped store configuration.
///
/// Unlike the key-value, queue, and relational stores, the memory-mapped store works with
/// **binary keys and binary values**. Each "group" maps to a named sub-database inside the
/// LMDB environment so multiple logical tables can share one mmap.
#[derive(Clone, Debug, Deserialize, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct MemoryMappedStore {
    /// Whether the store is enabled.
    pub enabled: bool,
    /// Backend implementation.
    pub kind: MemoryMappedKind,
    /// Filesystem path (LMDB only). For LMDB this is a *directory* path that will
    /// hold `data.mdb` and `lock.mdb`. Ignored for `Memory` and `Sink`.
    pub path: Option<String>,
    /// Open the store read-only. Required when multiple processes need to read the
    /// same LMDB environment concurrently.
    #[serde(default)]
    pub read_only: bool,
    /// Upper bound on the mmap'd file size (LMDB only). LMDB requires the map size
    /// to be set up front; reads use it as virtual-address-space allocation, not as a
    /// disk allocation, so being generous is cheap. Defaults to 16 GiB if `None`.
    #[serde(default)]
    pub max_size_bytes: Option<u64>,
    /// Maximum number of named sub-databases (groups) inside one LMDB env. Defaults to 64.
    #[serde(default)]
    pub max_groups: Option<u32>,
    /// Optional prefix prepended to all group names.
    #[serde(default)]
    pub prefix: Option<String>,
}

/// Type of vector (dense ANN) store backend.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum VectorKind {
    /// PostgreSQL pgvector extension.
    Pgvector,
    /// Null sink (no-op store).
    #[default]
    Sink,
}

/// Vector store configuration.
///
/// Vector stores hold dense embeddings keyed by chunk id, with logical collections
/// mapped to physical tables that embed `(model_id, dim)` in the name.
#[derive(Clone, Debug, Deserialize, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct VectorStore {
    /// Whether the vector store is enabled.
    pub enabled: bool,
    /// Backend implementation.
    pub kind: VectorKind,
    /// Backend-specific local filesystem path.
    #[serde(default)]
    pub path: String,
    /// Postgres connection URL (pgvector only). Falls back to `path` when empty.
    #[serde(default)]
    pub database_url: String,
    /// Optional prefix for namespacing.
    #[serde(default)]
    pub prefix: Option<String>,
}

/// Type of keyword (BM25) store backend.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum KeywordKind {
    /// Tantivy full-text / BM25 index.
    Tantivy,
    /// Null sink (no-op store).
    #[default]
    Sink,
}

/// Keyword store configuration.
///
/// Keyword stores index chunk text for BM25 retrieval. Each logical collection
/// maps to a subdirectory under `path` (Tantivy only).
#[derive(Clone, Debug, Deserialize, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct KeywordStore {
    /// Whether the keyword store is enabled.
    pub enabled: bool,
    /// Backend implementation.
    pub kind: KeywordKind,
    /// Root directory for on-disk indexes (Tantivy only).
    #[serde(default)]
    pub path: String,
    /// Optional prefix for namespacing.
    #[serde(default)]
    pub prefix: Option<String>,
}

/// Container for all store configurations
#[derive(Clone, Debug, Deserialize, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct Stores {
    /// Key-value store configuration (e.g., Redis)
    pub key_value: Option<KeyValueStore>,
    /// Queue store configuration
    pub queue: Option<QueueStore>,
    /// Relational database configuration
    pub relational: Option<RelationalStore>,
    /// Memory-mapped store configuration (binary keys/values, range scans).
    pub memory_mapped: Option<MemoryMappedStore>,
    /// Dense vector (ANN) store configuration.
    pub vector: Option<VectorStore>,
    /// Keyword (BM25) store configuration.
    pub keyword: Option<KeywordStore>,
}

impl ProductOSConfig for Stores {
    const SECTION_KEY: &'static str = "store";

    fn validate(&self) -> Result<(), ConfigError> {
        Ok(())
    }
}
