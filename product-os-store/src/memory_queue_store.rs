//! In-Memory Queue Store Implementation
//!
//! This module provides an in-memory queue store implementation using the
//! [redb](https://docs.rs/redb) embedded database with an in-memory backend.
//!
//! # Overview
//!
//! The memory queue store offers:
//!
//! - **Fast performance**: All data is stored in RAM
//! - **FIFO semantics**: First-in-first-out queue operations
//! - **Multiple queues**: Support for named queue instances
//! - **Transactional operations**: ACID-compliant pushes and pops
//!
//! # Data Persistence
//!
//! **Important**: Data is NOT persisted. When the application exits or calls
//! `disconnect()`, all queued items are lost.
//!
//! # Feature Flag
//!
//! Requires the `memory_queue_store` feature.

use redb::{backends::InMemoryBackend, Builder, Database};

use crate::queue_store::ProductOSQueueStoreEngine;
use crate::ProductOSStoreError;

/// An in-memory queue store using redb's in-memory backend.
///
/// Queues are stored as tables with integer keys for ordering and
/// string values for the queued items.
pub struct ProductOSMemoryQueueStore {
    /// The redb database instance (None until connected)
    store: Option<Database>,

    /// Current queue type
    queue_type: String,
    /// Current queue name for operations
    current_queue: String,
    /// Optional prefix prepended to queue names
    queue_prefix: Option<String>,
}

// Internal Functions
impl ProductOSMemoryQueueStore {
    pub fn new(config: &crate::QueueStore) -> Self {
        Self {
            store: None,

            queue_type: "queue".to_string(),
            current_queue: "".to_string(),
            queue_prefix: config.prefix.to_owned(),
        }
    }
}

impl ProductOSQueueStoreEngine for ProductOSMemoryQueueStore {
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
            "queue_specific_insert is not yet implemented for memory queue store".to_string(),
        ))
    }

    fn queue_specific_pop(&self, queue: &str) -> Result<String, ProductOSStoreError> {
        crate::redb_queue::take(self.store.as_ref(), self.queue_prefix.as_deref(), queue)
    }

    fn queue_specific_remove(&self, queue: &str) -> Result<String, ProductOSStoreError> {
        crate::redb_queue::take(self.store.as_ref(), self.queue_prefix.as_deref(), queue)
    }
}
