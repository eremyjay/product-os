//! File-Based Queue Store Implementation
//!
//! This module provides a persistent queue store implementation using the
//! [redb](https://docs.rs/redb) embedded database with a file backend.
//!
//! # Overview
//!
//! The file queue store offers:
//!
//! - **Persistent storage**: Queued items survive application restarts
//! - **FIFO semantics**: First-in-first-out queue operations
//! - **Multiple queues**: Support for named queue instances
//! - **Durable operations**: ACID-compliant with disk persistence
//!
//! # Use Cases
//!
//! - **Task queues**: Persist tasks that survive restarts
//! - **Message buffers**: Store messages for later processing
//! - **Offline queuing**: Queue operations while disconnected
//!
//! # Feature Flag
//!
//! Requires the `file_queue_store` feature.

use std::fs;

use redb::{backends::FileBackend, Builder, Database};

use crate::queue_store::ProductOSQueueStoreEngine;
use crate::ProductOSStoreError;

/// A file-based persistent queue store using redb.
///
/// Queues are stored in a single database file with tables for each
/// queue and separate tracking of queue positions.
pub struct ProductOSFileQueueStore {
    /// The redb database instance (None until connected)
    store: Option<Database>,

    /// The filename for the database file
    filename: String,
    /// Current queue type
    queue_type: String,
    /// Current queue name for operations
    current_queue: String,
    /// Optional prefix prepended to queue names
    queue_prefix: Option<String>,
}

// Internal Functions
impl ProductOSFileQueueStore {
    /// Creates a new file-based queue store instance.
    ///
    /// The store is not connected until `connect()` is called. The database
    /// file will be created if it doesn't exist when `connect()` is called.
    ///
    /// # Arguments
    ///
    /// * `config` - Configuration including:
    ///   - `db_name`: Optional filename (defaults to "queue.store")
    ///   - `prefix`: Optional prefix for queue names
    pub fn new(config: &crate::QueueStore) -> Self {
        Self {
            store: None,
            filename: match &config.db_name {
                None => String::from("queue.store"),
                Some(n) => n.to_owned(),
            },

            queue_type: "queue".to_string(),
            current_queue: "".to_string(),
            queue_prefix: config.prefix.to_owned(),
        }
    }
}

impl ProductOSQueueStoreEngine for ProductOSFileQueueStore {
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

    fn set_queue(&mut self, queue: &str) {
        self.current_queue = queue.to_string();
    }

    fn set_queue_type(&mut self, queue_type: &str) {
        self.queue_type = queue_type.to_string();
    }

    fn queue_push(&self, value: &str) -> Result<(), ProductOSStoreError> {
        self.queue_specific_push(value, self.current_queue.as_str())
    }

    fn queue_insert(&self, position: u64, value: &str) -> Result<(), ProductOSStoreError> {
        self.queue_specific_insert(position, value, self.current_queue.as_str())
    }

    fn queue_pop(&self) -> Result<String, ProductOSStoreError> {
        self.queue_specific_pop(self.current_queue.as_str())
    }

    fn queue_remove(&self) -> Result<String, ProductOSStoreError> {
        self.queue_specific_remove(self.current_queue.as_str())
    }

    fn queue_specific_push(&self, value: &str, queue: &str) -> Result<(), ProductOSStoreError> {
        crate::redb_queue::push(
            self.store.as_ref(),
            self.queue_prefix.as_deref(),
            queue,
            value,
        )
    }

    fn queue_specific_insert(
        &self,
        _position: u64,
        _value: &str,
        _queue: &str,
    ) -> Result<(), ProductOSStoreError> {
        Err(ProductOSStoreError::UnsupportedFeature(
            "queue_specific_insert is not yet implemented for file queue store".to_string(),
        ))
    }

    fn queue_specific_pop(&self, queue: &str) -> Result<String, ProductOSStoreError> {
        crate::redb_queue::take(self.store.as_ref(), self.queue_prefix.as_deref(), queue)
    }

    fn queue_specific_remove(&self, queue: &str) -> Result<String, ProductOSStoreError> {
        crate::redb_queue::take(self.store.as_ref(), self.queue_prefix.as_deref(), queue)
    }
}
