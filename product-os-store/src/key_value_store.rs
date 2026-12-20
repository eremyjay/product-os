//! Key-Value Store Engine Trait
//!
//! This module defines the core trait for key-value store implementations.
//! All key-value store backends (Redis, Memory, File, Sink) implement this trait.
//!
//! # Overview
//!
//! The [`ProductOSKeyValueStoreEngine`] trait provides a unified interface for
//! key-value operations across different storage backends. It supports:
//!
//! - **Groups**: Logical namespaces for organizing keys (similar to Redis hashes)
//! - **CRUD Operations**: Get, set, remove, and find operations
//! - **Pattern Matching**: Find keys matching glob patterns
//!
//! # Group Concept
//!
//! Keys are organized into groups, which act as namespaces:
//!
//! ```text
//! Group: "users"
//!   ├── "user:1" -> "{\"name\": \"John\"}"
//!   ├── "user:2" -> "{\"name\": \"Jane\"}"
//!   └── "user:3" -> "{\"name\": \"Bob\"}"
//!
//! Group: "sessions"
//!   ├── "sess:abc123" -> "{\"user_id\": 1}"
//!   └── "sess:def456" -> "{\"user_id\": 2}"
//! ```
//!
//! # Usage
//!
//! Implementations of this trait are not used directly. Instead, use the
//! high-level [`ProductOSKeyValueStore`](crate::ProductOSKeyValueStore) wrapper
//! which provides a consistent API and handles backend selection.

use crate::ProductOSStoreError;
use std::collections::BTreeMap;

/// Core trait for key-value store engine implementations.
///
/// This trait defines the interface that all key-value store backends must implement.
/// It provides methods for connection management, group operations, and key-value CRUD.
///
/// # Implementors
///
/// - `ProductOSRedisKeyValueStore` - Redis backend
/// - `ProductOSMemoryKeyValueStore` - In-memory backend using redb
/// - `ProductOSFileKeyValueStore` - File-based backend using redb
/// - `ProductOSSinkKeyValueStore` - No-op backend for testing
///
/// # Example Implementation
///
/// ```ignore
/// use product_os_store::{ProductOSKeyValueStoreEngine, ProductOSStoreError};
/// use std::collections::BTreeMap;
///
/// struct MyKeyValueStore {
///     data: BTreeMap<String, BTreeMap<String, String>>,
///     current_group: String,
/// }
///
/// impl ProductOSKeyValueStoreEngine for MyKeyValueStore {
///     fn connect(&mut self) -> Result<(), ProductOSStoreError> {
///         Ok(())
///     }
///
///     fn disconnect(&mut self) -> Result<(), ProductOSStoreError> {
///         Ok(())
///     }
///
///     fn set_group(&mut self, group: &str) {
///         self.current_group = group.to_string();
///     }
///
///     // ... implement other methods
/// }
/// ```
pub trait ProductOSKeyValueStoreEngine {
    /// Establishes a connection to the key-value store backend.
    ///
    /// Must be called before performing any operations.
    /// For backends like Redis, this establishes the network connection.
    /// For in-memory or file backends, this may initialize internal structures.
    ///
    /// # Errors
    ///
    /// Returns `ProductOSStoreError::ConnectionError` if the connection fails.
    ///
    /// # Example
    ///
    /// ```ignore
    /// let mut store = MyKeyValueStore::new(&config);
    /// store.connect()?;
    /// // Now ready for operations
    /// ```
    fn connect(&mut self) -> Result<(), ProductOSStoreError>;

    /// Closes the connection to the key-value store backend.
    ///
    /// Should be called when the store is no longer needed.
    /// Releases resources such as network connections or file handles.
    ///
    /// # Errors
    ///
    /// Returns `ProductOSStoreError::ConnectionError` if disconnection fails.
    fn disconnect(&mut self) -> Result<(), ProductOSStoreError>;

    /// Sets the current group (namespace) for subsequent operations.
    ///
    /// Groups act as logical namespaces for keys. All `group_*` methods
    /// (without the `_specific` suffix) operate on this group.
    ///
    /// # Arguments
    ///
    /// * `group` - The name of the group to use for subsequent operations
    ///
    /// # Example
    ///
    /// ```ignore
    /// store.set_group("users");
    /// store.group_set("user:1", "{\"name\": \"John\"}")?;
    /// // Key is stored in the "users" group
    /// ```
    fn set_group(&mut self, group: &str);

    /// Sets the group type for the current group.
    ///
    /// This is used by some backends to differentiate how data is stored
    /// or accessed. For example, Redis can use different data structures
    /// (hashes, sets, sorted sets) based on the group type.
    ///
    /// # Arguments
    ///
    /// * `group_type` - The type identifier for the group (e.g., "hash", "set")
    fn set_group_type(&mut self, group_type: &str);

    /// Retrieves a value by key from the current group.
    ///
    /// # Arguments
    ///
    /// * `key` - The key to look up
    ///
    /// # Returns
    ///
    /// The value associated with the key as a `String`.
    ///
    /// # Errors
    ///
    /// - `ProductOSStoreError::ReadError` - If the key doesn't exist or read fails
    /// - `ProductOSStoreError::ConnectionError` - If not connected
    ///
    /// # Example
    ///
    /// ```ignore
    /// store.set_group("users");
    /// let user_data = store.group_get("user:1")?;
    /// println!("User data: {}", user_data);
    /// ```
    fn group_get(&self, key: &str) -> Result<String, ProductOSStoreError>;

    /// Stores a key-value pair in the current group.
    ///
    /// If the key already exists, its value is overwritten.
    ///
    /// # Arguments
    ///
    /// * `key` - The key to store
    /// * `value` - The value to associate with the key
    ///
    /// # Errors
    ///
    /// - `ProductOSStoreError::WriteError` - If the write operation fails
    /// - `ProductOSStoreError::ConnectionError` - If not connected
    ///
    /// # Example
    ///
    /// ```ignore
    /// store.set_group("users");
    /// store.group_set("user:1", r#"{"name": "John", "email": "john@example.com"}"#)?;
    /// ```
    fn group_set(&self, key: &str, value: &str) -> Result<(), ProductOSStoreError>;

    /// Removes a key-value pair from the current group.
    ///
    /// # Arguments
    ///
    /// * `key` - The key to remove
    ///
    /// # Errors
    ///
    /// - `ProductOSStoreError::DeleteError` - If the delete operation fails
    /// - `ProductOSStoreError::ConnectionError` - If not connected
    ///
    /// # Example
    ///
    /// ```ignore
    /// store.set_group("sessions");
    /// store.group_remove("expired_session_id")?;
    /// ```
    fn group_remove(&self, key: &str) -> Result<(), ProductOSStoreError>;

    /// Finds all key-value pairs in the current group matching a pattern.
    ///
    /// # Arguments
    ///
    /// * `query` - Optional glob pattern to filter keys. If `None`, returns all keys.
    ///   - `*` matches any sequence of characters
    ///   - `?` matches any single character
    ///   - `[abc]` matches any character in the brackets
    ///
    /// # Returns
    ///
    /// A `BTreeMap` containing all matching key-value pairs, sorted by key.
    ///
    /// # Errors
    ///
    /// - `ProductOSStoreError::ReadError` - If the find operation fails
    /// - `ProductOSStoreError::ConnectionError` - If not connected
    ///
    /// # Example
    ///
    /// ```ignore
    /// store.set_group("users");
    ///
    /// // Get all keys
    /// let all_users = store.group_find(None)?;
    ///
    /// // Get keys matching a pattern
    /// let admins = store.group_find(Some("admin:*"))?;
    /// ```
    fn group_find(
        &self,
        query: Option<&str>,
    ) -> Result<BTreeMap<String, String>, ProductOSStoreError>;

    /// Retrieves a value by key from a specific group.
    ///
    /// Unlike `group_get`, this method allows specifying the group directly
    /// without changing the current group setting.
    ///
    /// # Arguments
    ///
    /// * `key` - The key to look up
    /// * `group` - The group to search in
    ///
    /// # Returns
    ///
    /// The value associated with the key as a `String`.
    ///
    /// # Errors
    ///
    /// - `ProductOSStoreError::ReadError` - If the key doesn't exist or read fails
    /// - `ProductOSStoreError::ConnectionError` - If not connected
    ///
    /// # Example
    ///
    /// ```ignore
    /// // Read from a specific group without changing the current group
    /// let admin_data = store.group_specific_get("admin:1", "admins")?;
    /// ```
    fn group_specific_get(&self, key: &str, group: &str) -> Result<String, ProductOSStoreError>;

    /// Stores a key-value pair in a specific group.
    ///
    /// Unlike `group_set`, this method allows specifying the group directly
    /// without changing the current group setting.
    ///
    /// # Arguments
    ///
    /// * `key` - The key to store
    /// * `value` - The value to associate with the key
    /// * `group` - The group to store in
    ///
    /// # Errors
    ///
    /// - `ProductOSStoreError::WriteError` - If the write operation fails
    /// - `ProductOSStoreError::ConnectionError` - If not connected
    fn group_specific_set(
        &self,
        key: &str,
        value: &str,
        group: &str,
    ) -> Result<(), ProductOSStoreError>;

    /// Removes a key-value pair from a specific group.
    ///
    /// Unlike `group_remove`, this method allows specifying the group directly
    /// without changing the current group setting.
    ///
    /// # Arguments
    ///
    /// * `key` - The key to remove
    /// * `group` - The group to remove from
    ///
    /// # Errors
    ///
    /// - `ProductOSStoreError::DeleteError` - If the delete operation fails
    /// - `ProductOSStoreError::ConnectionError` - If not connected
    fn group_specific_remove(&self, key: &str, group: &str) -> Result<(), ProductOSStoreError>;

    /// Finds all key-value pairs in a specific group matching a pattern.
    ///
    /// Unlike `group_find`, this method allows specifying the group directly
    /// without changing the current group setting.
    ///
    /// # Arguments
    ///
    /// * `query` - Optional glob pattern to filter keys
    /// * `group` - The group to search in
    ///
    /// # Returns
    ///
    /// A `BTreeMap` containing all matching key-value pairs, sorted by key.
    ///
    /// # Errors
    ///
    /// - `ProductOSStoreError::ReadError` - If the find operation fails
    /// - `ProductOSStoreError::ConnectionError` - If not connected
    fn group_specific_find(
        &self,
        query: Option<&str>,
        group: &str,
    ) -> Result<BTreeMap<String, String>, ProductOSStoreError>;
}
