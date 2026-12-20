//! File-Based Key-Value Store Implementation
//!
//! This module provides a persistent key-value store implementation using the
//! [redb](https://docs.rs/redb) embedded database with a file backend.
//!
//! # Overview
//!
//! The file key-value store offers:
//!
//! - **Persistent storage**: Data survives application restarts
//! - **ACID transactions**: Durable, consistent operations
//! - **Pattern matching**: Find keys using regex patterns
//! - **Group support**: Organize keys into logical namespaces
//! - **Single file**: All data stored in one database file
//!
//! # Use Cases
//!
//! - **Application configuration**: Persist settings between runs
//! - **Local caching**: Cache data that can survive restarts
//! - **Embedded applications**: No external database required
//! - **Desktop applications**: Simple local storage solution
//!
//! # Performance Characteristics
//!
//! - **Reads**: Fast, memory-mapped file access
//! - **Writes**: ACID-compliant with fsync for durability
//! - **Size**: Efficient B-tree storage structure
//!
//! # Example
//!
//! ```ignore
//! use product_os_store::ProductOSFileKeyValueStore;
//! use product_os_store::ProductOSKeyValueStoreEngine;
//!
//! let config = KeyValueStore {
//!     db_name: Some("myapp.db".to_string()),
//!     prefix: Some("cache".to_string()),
//!     // ... other fields
//! };
//!
//! let mut store = ProductOSFileKeyValueStore::new(&config);
//! store.connect()?;
//!
//! store.set_group("settings");
//! store.group_set("theme", "dark")?;
//! store.group_set("language", "en")?;
//!
//! // Data persists after disconnect
//! store.disconnect()?;
//!
//! // Reconnect and data is still there
//! store.connect()?;
//! let theme = store.group_get("theme")?; // Returns "dark"
//! ```
//!
//! # Feature Flag
//!
//! Requires the `file_key_value_store` feature:
//!
//! ```toml
//! [dependencies]
//! product-os-store = { version = "0.0.33", features = ["file_key_value_store"] }
//! ```

use std::collections::BTreeMap;

use crate::key_value_store::ProductOSKeyValueStoreEngine;

use crate::ProductOSStoreError;

use redb::{backends::FileBackend, Builder, Database, ReadableTable, TableDefinition};
use std::fs;

/// A file-based persistent key-value store using redb.
///
/// This store persists all data to a single database file, providing
/// durability across application restarts. Each group is stored as
/// a separate table within the redb database.
///
/// # File Handling
///
/// The database file is created automatically if it doesn't exist.
/// The file is locked while the connection is open to prevent
/// concurrent access from multiple processes.
pub struct ProductOSFileKeyValueStore {
    /// The redb database instance (None until connected)
    store: Option<Database>,
    /// Path to the database file
    filename: String,

    /// The current group type (e.g., "hash")
    group_type: String,
    /// The current group name for operations
    current_group: String,
    /// Optional prefix prepended to all group names
    group_prefix: Option<String>,
}

impl ProductOSFileKeyValueStore {
    /// Creates a new file-based key-value store instance.
    ///
    /// The store is not connected until `connect()` is called. The database
    /// file will be created if it doesn't exist when `connect()` is called.
    ///
    /// # Arguments
    ///
    /// * `config` - Configuration including:
    ///   - `db_name`: Optional filename (defaults to "key_value.store")
    ///   - `prefix`: Optional prefix for group names
    ///
    /// # Example
    ///
    /// ```ignore
    /// let config = KeyValueStore {
    ///     db_name: Some("myapp_data.db".to_string()),
    ///     prefix: Some("v1".to_string()),
    ///     // ... other fields
    /// };
    /// let store = ProductOSFileKeyValueStore::new(&config);
    /// ```
    pub fn new(config: &crate::KeyValueStore) -> Self {
        Self {
            store: None,
            filename: match &config.db_name {
                None => String::from("key_value.store"),
                Some(n) => n.to_owned(),
            },

            group_type: "hash".to_string(),
            current_group: "".to_string(),

            group_prefix: config.prefix.to_owned(),
        }
    }
}

impl ProductOSKeyValueStoreEngine for ProductOSFileKeyValueStore {
    fn connect(&mut self) -> Result<(), ProductOSStoreError> {
        let mut file_options = fs::OpenOptions::new();
        file_options.create(true);
        file_options.write(true);
        file_options.read(true);

        let file = match file_options.open(self.filename.as_str()) {
            Ok(f) => f,
            Err(e) => return Err(ProductOSStoreError::from_redb(e, "file_open")),
        };

        match FileBackend::new(file) {
            Ok(backend) => {
                let database = match Builder::new().create_with_backend(backend) {
                    Ok(db) => db,
                    Err(e) => return Err(ProductOSStoreError::from_redb(e, "connect")),
                };

                self.store = Some(database);
                Ok(())
            }
            Err(e) => Err(ProductOSStoreError::from_redb(e, "file_backend_open")),
        }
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
