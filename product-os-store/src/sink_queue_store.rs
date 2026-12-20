//! Sink (No-Op) Queue Store Implementation
//!
//! This module provides a no-operation queue store implementation that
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
//! - `queue_push()` and `queue_insert()` accept values but don't store them
//! - `queue_pop()` and `queue_remove()` always return an empty string
//!
//! # Feature Flag
//!
//! This is available by default with the `queue_store` feature.

use crate::queue_store::ProductOSQueueStoreEngine;
use crate::ProductOSStoreError;

/// A no-operation queue store that silently accepts all operations.
///
/// All push/insert operations succeed immediately, and all pop/remove
/// operations return empty strings. Useful for testing and development.
pub struct ProductOSSinkQueueStore {}

impl ProductOSSinkQueueStore {
    pub fn new(_config: &crate::QueueStore) -> Self {
        Self {}
    }
}

impl ProductOSQueueStoreEngine for ProductOSSinkQueueStore {
    fn connect(&mut self) -> Result<(), ProductOSStoreError> {
        Ok(())
    }
    fn disconnect(&mut self) -> Result<(), ProductOSStoreError> {
        Ok(())
    }
    fn set_queue(&mut self, _queue: &str) {}
    fn set_queue_type(&mut self, _queue_type: &str) {}
    fn queue_push(&self, _value: &str) -> Result<(), ProductOSStoreError> {
        Ok(())
    }
    fn queue_insert(&self, _position: u64, _value: &str) -> Result<(), ProductOSStoreError> {
        Ok(())
    }
    fn queue_pop(&self) -> Result<String, ProductOSStoreError> {
        Ok(String::new())
    }
    fn queue_remove(&self) -> Result<String, ProductOSStoreError> {
        Ok(String::new())
    }
    fn queue_specific_push(&self, _value: &str, _queue: &str) -> Result<(), ProductOSStoreError> {
        Ok(())
    }
    fn queue_specific_insert(
        &self,
        _position: u64,
        _value: &str,
        _queue: &str,
    ) -> Result<(), ProductOSStoreError> {
        Ok(())
    }
    fn queue_specific_pop(&self, _queue: &str) -> Result<String, ProductOSStoreError> {
        Ok(String::new())
    }
    fn queue_specific_remove(&self, _queue: &str) -> Result<String, ProductOSStoreError> {
        Ok(String::new())
    }
}
