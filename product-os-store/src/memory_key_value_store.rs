//! In-Memory Key-Value Store Implementation
//!
//! This module provides an in-memory key-value store implementation using the
//! [redb](https://docs.rs/redb) embedded database with an in-memory backend.
//!
//! # Overview
//!
//! The memory key-value store offers:
//!
//! - **Fast performance**: All data is stored in RAM
//! - **Transactional operations**: ACID-compliant reads and writes
//! - **Pattern matching**: Find keys using regex patterns
//! - **Group support**: Organize keys into logical namespaces
//!
//! # Use Cases
//!
//! - **Caching**: Fast, temporary storage for frequently accessed data
//! - **Testing**: In-memory storage that doesn't persist between runs
//! - **Session storage**: Store user session data without disk I/O
//! - **Development**: Quick iteration without external dependencies
//!
//! # Data Persistence
//!
//! **Important**: Data is NOT persisted. When the application exits or calls
//! `disconnect()`, all data is lost. For persistent storage, use
//! [`ProductOSFileKeyValueStore`](crate::ProductOSFileKeyValueStore) or
//! [`ProductOSRedisKeyValueStore`](crate::ProductOSRedisKeyValueStore).
//!
//! # Example
//!
//! ```ignore
//! use product_os_store::ProductOSMemoryKeyValueStore;
//! use product_os_store::ProductOSKeyValueStoreEngine;
//!
//! let config = KeyValueStore { /* ... */ };
//! let mut store = ProductOSMemoryKeyValueStore::new(&config);
//!
//! store.connect()?;
//! store.set_group("cache");
//!
//! // Store a value
//! store.group_set("user:123", r#"{"name": "John"}"#)?;
//!
//! // Retrieve it
//! let user = store.group_get("user:123")?;
//!
//! // Find matching keys
//! let users = store.group_find(Some("user:.*"))?;
//!
//! store.disconnect()?;
//! ```
//!
//! # Feature Flag
//!
//! Requires the `memory_key_value_store` feature:
//!
//! ```toml
//! [dependencies]
//! product-os-store = { version = "0.0.33", features = ["memory_key_value_store"] }
//! ```

use std::collections::BTreeMap;

use crate::key_value_store::ProductOSKeyValueStoreEngine;

use redb::{backends::InMemoryBackend, Builder, Database, ReadableTable, TableDefinition};

use crate::ProductOSStoreError;

/// An in-memory key-value store using redb's in-memory backend.
///
/// This store keeps all data in RAM, providing fast access but no persistence.
/// Each group is stored as a separate table within the redb database.
///
/// # Thread Safety
///
/// The underlying redb database handles concurrent access safely, but the
/// store instance itself should not be shared across threads without
/// external synchronization.
pub struct ProductOSMemoryKeyValueStore {
    /// The redb database instance (None until connected)
    store: Option<Database>,

    /// The current group type (e.g., "hash")
    group_type: String,
    /// The current group name for operations
    current_group: String,
    /// Optional prefix prepended to all group names
    group_prefix: Option<String>,
}

impl ProductOSMemoryKeyValueStore {
    /// Creates a new in-memory key-value store instance.
    ///
    /// The store is not connected until `connect()` is called.
    ///
    /// # Arguments
    ///
    /// * `config` - Configuration including optional prefix for group names
    ///
    /// # Example
    ///
    /// ```ignore
    /// let config = KeyValueStore {
    ///     prefix: Some("myapp".to_string()),
    ///     // ... other fields
    /// };
    /// let store = ProductOSMemoryKeyValueStore::new(&config);
    /// ```
    pub fn new(config: &crate::KeyValueStore) -> Self {
        Self {
            store: None,

            group_type: "hash".to_string(),
            current_group: "".to_string(),

            group_prefix: config.prefix.to_owned(),
        }
    }
}

impl ProductOSKeyValueStoreEngine for ProductOSMemoryKeyValueStore {
    fn connect(&mut self) -> Result<(), ProductOSStoreError> {
        let backend = InMemoryBackend::new();
        let database = match Builder::new().create_with_backend(backend) {
            Ok(db) => db,
            Err(e) => return Err(ProductOSStoreError::from_redb(e, "connect")),
        };

        self.store = Some(database);
        Ok(())
    }

    fn disconnect(&mut self) -> Result<(), ProductOSStoreError> {
        self.store = None;
        Ok(())
    }

    fn set_group(&mut self, group: &str) {
        self.current_group = group.to_string();
    }

    fn set_group_type(&mut self, group_type: &str) {
        self.group_type = group_type.to_string();
    }

    fn group_get(&self, key: &str) -> Result<String, ProductOSStoreError> {
        self.group_specific_get(key, self.current_group.as_str())
    }

    fn group_set(&self, key: &str, value: &str) -> Result<(), ProductOSStoreError> {
        self.group_specific_set(key, value, self.current_group.as_str())
    }

    fn group_remove(&self, key: &str) -> Result<(), ProductOSStoreError> {
        self.group_specific_remove(key, self.current_group.as_str())
    }

    fn group_find(
        &self,
        query: Option<&str>,
    ) -> Result<BTreeMap<String, String>, ProductOSStoreError> {
        self.group_specific_find(query, self.current_group.as_str())
    }

    fn group_specific_get(&self, key: &str, group: &str) -> Result<String, ProductOSStoreError> {
        let group_name = match &self.group_prefix {
            None => group.to_string(),
            Some(prefix) => {
                let mut group_name = prefix.to_owned();
                group_name.push_str(":");
                group_name.push_str(group);
                group_name
            }
        };

        match &self.store {
            Some(store) => match store.begin_read() {
                Ok(read_txn) => {
                    match read_txn
                        .open_table(TableDefinition::<&str, &str>::new(group_name.as_str()))
                    {
                        Ok(table) => match table.get(key) {
                            Ok(key_access) => match key_access {
                                Some(value) => Ok(value.value().to_string()),
                                None => Err(ProductOSStoreError::backend_failure(
                                    crate::StoreFailureKind::ValueMissing,
                                    "key_value_read",
                                    "No stored value".into(),
                                )),
                            },
                            Err(e) => Err(ProductOSStoreError::from_redb(e, "key_value_read")),
                        },
                        Err(e) => Err(ProductOSStoreError::from_redb(e, "key_value_read")),
                    }
                }
                Err(e) => Err(ProductOSStoreError::from_redb(e, "key_value_read")),
            },
            None => Err(ProductOSStoreError::backend_failure(
                crate::StoreFailureKind::NotConnected,
                "key_value_access",
                "No database set".into(),
            )),
        }
    }

    fn group_specific_set(
        &self,
        key: &str,
        value: &str,
        group: &str,
    ) -> Result<(), ProductOSStoreError> {
        let group_name = match &self.group_prefix {
            None => group.to_string(),
            Some(prefix) => {
                let mut group_name = prefix.to_owned();
                group_name.push_str(":");
                group_name.push_str(group);
                group_name
            }
        };

        match &self.store {
            Some(store) => match store.begin_write() {
                Ok(write_txn) => {
                    match write_txn
                        .open_table(TableDefinition::<&str, &str>::new(group_name.as_str()))
                    {
                        Ok(mut table) => match table.insert(key, value) {
                            Ok(_) => {}
                            Err(e) => {
                                return Err(ProductOSStoreError::from_redb(e, "key_value_write"));
                            }
                        },
                        Err(e) => {
                            return Err(ProductOSStoreError::from_redb(e, "key_value_write"));
                        }
                    }

                    match write_txn.commit() {
                        Ok(_) => Ok(()),
                        Err(e) => Err(ProductOSStoreError::from_redb(e, "key_value_write")),
                    }
                }
                Err(e) => Err(ProductOSStoreError::from_redb(e, "key_value_write")),
            },
            None => Err(ProductOSStoreError::backend_failure(
                crate::StoreFailureKind::NotConnected,
                "key_value_access",
                "No database set".into(),
            )),
        }
    }

    fn group_specific_remove(&self, key: &str, group: &str) -> Result<(), ProductOSStoreError> {
        let group_name = match &self.group_prefix {
            None => group.to_string(),
            Some(prefix) => {
                let mut group_name = prefix.to_owned();
                group_name.push_str(":");
                group_name.push_str(group);
                group_name
            }
        };

        match &self.store {
            Some(store) => match store.begin_write() {
                Ok(write_txn) => {
                    match write_txn
                        .open_table(TableDefinition::<&str, &str>::new(group_name.as_str()))
                    {
                        Ok(mut table) => match table.remove(key) {
                            Ok(_) => {}
                            Err(e) => {
                                return Err(ProductOSStoreError::from_redb(e, "key_value_write"));
                            }
                        },
                        Err(e) => {
                            return Err(ProductOSStoreError::from_redb(e, "key_value_write"));
                        }
                    }

                    match write_txn.commit() {
                        Ok(_) => Ok(()),
                        Err(e) => Err(ProductOSStoreError::from_redb(e, "key_value_write")),
                    }
                }
                Err(e) => Err(ProductOSStoreError::from_redb(e, "key_value_write")),
            },
            None => Err(ProductOSStoreError::backend_failure(
                crate::StoreFailureKind::NotConnected,
                "key_value_access",
                "No database set".into(),
            )),
        }
    }

    fn group_specific_find(
        &self,
        query: Option<&str>,
        group: &str,
    ) -> Result<BTreeMap<String, String>, ProductOSStoreError> {
        let group_name = match &self.group_prefix {
            None => group.to_string(),
            Some(prefix) => {
                let mut group_name = prefix.to_owned();
                group_name.push_str(":");
                group_name.push_str(group);
                group_name
            }
        };

        match query {
            None => Err(ProductOSStoreError::backend_failure(
                crate::StoreFailureKind::InvalidPattern,
                "search_pattern",
                "No search pattern specified".into(),
            )),
            Some(query) => match regex::Regex::new(query) {
                Ok(regex_query) => match &self.store {
                    Some(store) => match store.begin_read() {
                        Ok(read_txn) => {
                            match read_txn
                                .open_table(TableDefinition::<&str, &str>::new(group_name.as_str()))
                            {
                                Ok(table) => match table.iter() {
                                    Ok(range_access) => {
                                        let mut result = BTreeMap::new();

                                        for element in range_access {
                                            match element {
                                                Ok((el_k, el_v)) => {
                                                    if regex_query.is_match(el_k.value()) {
                                                        result.insert(
                                                            el_k.value().to_string(),
                                                            el_v.value().to_string(),
                                                        );
                                                    }
                                                }
                                                Err(e) => {
                                                    return Err(ProductOSStoreError::from_redb(
                                                        e,
                                                        "key_value_read",
                                                    ));
                                                }
                                            }
                                        }

                                        Ok(result)
                                    }
                                    Err(e) => {
                                        Err(ProductOSStoreError::from_redb(e, "key_value_read"))
                                    }
                                },
                                Err(e) => Err(ProductOSStoreError::from_redb(e, "key_value_read")),
                            }
                        }
                        Err(e) => Err(ProductOSStoreError::from_redb(e, "key_value_read")),
                    },
                    None => Err(ProductOSStoreError::backend_failure(
                        crate::StoreFailureKind::NotConnected,
                        "key_value_access",
                        "No database set".into(),
                    )),
                },
                Err(e) => Err(ProductOSStoreError::backend_failure(
                    crate::StoreFailureKind::InvalidPattern,
                    "search_pattern",
                    e.to_string(),
                )),
            },
        }
    }
}
