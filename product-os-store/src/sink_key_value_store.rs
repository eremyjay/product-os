//! Sink (No-Op) Key-Value Store Implementation
//!
//! This module provides a no-operation key-value store implementation that
//! silently accepts all operations without actually storing any data.
//!
//! # Purpose
//!
//! The sink store is primarily used for:
//!
//! - **Testing**: Allows testing application logic without external dependencies
//! - **Mocking**: Provides a predictable backend for unit tests
//! - **Development**: Enables running applications without setting up infrastructure
//! - **Benchmarking**: Isolates application performance from storage performance
//!
//! # Behavior
//!
//! - `connect()` and `disconnect()` always succeed
//! - `group_set()` accepts values but doesn't store them
//! - `group_get()` always returns an empty string
//! - `group_find()` always returns an empty map
//! - `group_remove()` always succeeds
//!
//! # Example
//!
//! ```ignore
//! use product_os_store::ProductOSKeyValueStore;
//! use product_os_store::{KeyValueStore, KeyValueKind};
//!
//! let config = KeyValueStore {
//!     kind: KeyValueKind::Sink,
//!     // ... other config fields
//! };
//!
//! let mut store = ProductOSKeyValueStore::new(&config);
//! store.connect().unwrap(); // Always succeeds
//! store.group_set("key", "value").unwrap(); // Accepted but not stored
//! let value = store.group_get("key").unwrap(); // Returns ""
//! ```

use std::collections::BTreeMap;

use crate::key_value_store::ProductOSKeyValueStoreEngine;
use crate::ProductOSStoreError;

/// A no-operation key-value store that silently accepts all operations.
///
/// This implementation is useful for testing and development scenarios where
/// you want to run code that uses a key-value store without actually storing data.
///
/// All write operations succeed immediately, and all read operations return
/// empty/default values.
pub struct ProductOSSinkKeyValueStore {}

impl ProductOSSinkKeyValueStore {
    /// Creates a new sink key-value store.
    ///
    /// The configuration is accepted but ignored since this store doesn't
    /// actually connect to anything.
    ///
    /// # Arguments
    ///
    /// * `config` - Configuration (ignored)
    pub fn new(_config: &crate::KeyValueStore) -> Self {
        Self {}
    }
}

impl ProductOSKeyValueStoreEngine for ProductOSSinkKeyValueStore {
    fn connect(&mut self) -> Result<(), ProductOSStoreError> {
        Ok(())
    }
    fn disconnect(&mut self) -> Result<(), ProductOSStoreError> {
        Ok(())
    }
    fn set_group(&mut self, _group: &str) {}
    fn set_group_type(&mut self, _group_type: &str) {}
    fn group_get(&self, _key: &str) -> Result<String, ProductOSStoreError> {
        Ok(String::new())
    }
    fn group_set(&self, _key: &str, _value: &str) -> Result<(), ProductOSStoreError> {
        Ok(())
    }
    fn group_remove(&self, _key: &str) -> Result<(), ProductOSStoreError> {
        Ok(())
    }
    fn group_find(
        &self,
        _query: Option<&str>,
    ) -> Result<BTreeMap<String, String>, ProductOSStoreError> {
        Ok(BTreeMap::new())
    }
    fn group_specific_get(&self, _key: &str, _group: &str) -> Result<String, ProductOSStoreError> {
        Ok(String::new())
    }
    fn group_specific_set(
        &self,
        _key: &str,
        _value: &str,
        _group: &str,
    ) -> Result<(), ProductOSStoreError> {
        Ok(())
    }
    fn group_specific_remove(&self, _key: &str, _group: &str) -> Result<(), ProductOSStoreError> {
        Ok(())
    }
    fn group_specific_find(
        &self,
        _query: Option<&str>,
        _group: &str,
    ) -> Result<BTreeMap<String, String>, ProductOSStoreError> {
        Ok(BTreeMap::new())
    }
}
