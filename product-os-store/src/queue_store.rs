//! Queue Store Engine Trait
//!
//! This module defines the core trait for queue store implementations.
//! All queue store backends (Redis, Memory, File, Sink) implement this trait.
//!
//! # Overview
//!
//! The [`ProductOSQueueStoreEngine`] trait provides a unified interface for
//! queue operations across different storage backends. It supports:
//!
//! - **Named Queues**: Multiple independent queues identified by name
//! - **FIFO Operations**: Push to back, pop from front
//! - **Position Insert**: Insert at specific positions in the queue
//!
//! # Queue Operations
//!
//! ```text
//! Queue: "tasks"
//!   Front                              Back
//!   [task:1] <- [task:2] <- [task:3] <- [new task pushed here]
//!      ^
//!      |
//!   pop() removes from here
//! ```
//!
//! # Usage
//!
//! Implementations of this trait are not used directly. Instead, use the
//! high-level [`ProductOSQueueStore`](crate::ProductOSQueueStore) wrapper
//! which provides a consistent API and handles backend selection.
//!
//! # Example
//!
//! ```ignore
//! use product_os_store::ProductOSQueueStore;
//!
//! let mut store = ProductOSQueueStore::new(&config);
//! store.connect()?;
//! store.set_queue("tasks");
//!
//! // Add tasks to the queue
//! store.queue_push("task:process_order:123")?;
//! store.queue_push("task:send_email:456")?;
//!
//! // Process tasks in order
//! let next_task = store.queue_pop()?;
//! ```

use crate::ProductOSStoreError;

/// Core trait for queue store engine implementations.
///
/// This trait defines the interface that all queue store backends must implement.
/// It provides methods for connection management and queue operations.
///
/// # Implementors
///
/// - `ProductOSRedisQueueStore` - Redis backend using lists
/// - `ProductOSMemoryQueueStore` - In-memory backend using redb
/// - `ProductOSFileQueueStore` - File-based backend using redb
/// - `ProductOSSinkQueueStore` - No-op backend for testing
///
/// # Queue Semantics
///
/// - **Push**: Adds an item to the back of the queue
/// - **Pop**: Removes and returns the item from the front of the queue
/// - **Insert**: Inserts an item at a specific position (0 = front)
/// - **Remove**: Alias for pop, removes from the front
pub trait ProductOSQueueStoreEngine {
    /// Establishes a connection to the queue store backend.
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
    /// let mut store = MyQueueStore::new(&config);
    /// store.connect()?;
    /// // Now ready for operations
    /// ```
    fn connect(&mut self) -> Result<(), ProductOSStoreError>;

    /// Closes the connection to the queue store backend.
    ///
    /// Should be called when the store is no longer needed.
    /// Releases resources such as network connections or file handles.
    ///
    /// # Errors
    ///
    /// Returns `ProductOSStoreError::ConnectionError` if disconnection fails.
    fn disconnect(&mut self) -> Result<(), ProductOSStoreError>;

    /// Sets the current queue for subsequent operations.
    ///
    /// All `queue_*` methods (without the `_specific` suffix) operate on this queue.
    ///
    /// # Arguments
    ///
    /// * `queue` - The name of the queue to use for subsequent operations
    ///
    /// # Example
    ///
    /// ```ignore
    /// store.set_queue("email_tasks");
    /// store.queue_push("send_welcome_email:user123")?;
    /// ```
    fn set_queue(&mut self, queue: &str);

    /// Sets the queue type for the current queue.
    ///
    /// This is used by some backends to differentiate how data is stored
    /// or accessed. Different queue types may have different performance
    /// characteristics or ordering guarantees.
    ///
    /// # Arguments
    ///
    /// * `queue_type` - The type identifier for the queue (e.g., "fifo", "priority")
    fn set_queue_type(&mut self, queue_type: &str);

    /// Pushes a value to the back of the current queue.
    ///
    /// This is the standard way to add items to a queue. Items pushed
    /// will be processed in FIFO (First-In-First-Out) order.
    ///
    /// # Arguments
    ///
    /// * `value` - The value to add to the queue
    ///
    /// # Errors
    ///
    /// - `ProductOSStoreError::WriteError` - If the push operation fails
    /// - `ProductOSStoreError::ConnectionError` - If not connected
    ///
    /// # Example
    ///
    /// ```ignore
    /// store.set_queue("notifications");
    /// store.queue_push(r#"{"user_id": 123, "message": "Hello!"}"#)?;
    /// ```
    fn queue_push(&self, value: &str) -> Result<(), ProductOSStoreError>;

    /// Inserts a value at a specific position in the current queue.
    ///
    /// Position 0 is the front of the queue (next to be popped).
    /// This allows for priority insertion when needed.
    ///
    /// # Arguments
    ///
    /// * `position` - The index at which to insert (0-based)
    /// * `value` - The value to insert
    ///
    /// # Errors
    ///
    /// - `ProductOSStoreError::WriteError` - If the insert operation fails
    /// - `ProductOSStoreError::ConnectionError` - If not connected
    ///
    /// # Example
    ///
    /// ```ignore
    /// store.set_queue("tasks");
    /// // Insert a high-priority task at the front
    /// store.queue_insert(0, "urgent_task:critical_update")?;
    /// ```
    fn queue_insert(&self, position: u64, value: &str) -> Result<(), ProductOSStoreError>;

    /// Removes and returns the value from the front of the current queue.
    ///
    /// This is the standard way to consume items from a queue.
    /// Items are returned in FIFO order.
    ///
    /// # Returns
    ///
    /// The value from the front of the queue.
    ///
    /// # Errors
    ///
    /// - `ProductOSStoreError::ReadError` - If the queue is empty or pop fails
    /// - `ProductOSStoreError::ConnectionError` - If not connected
    ///
    /// # Example
    ///
    /// ```ignore
    /// store.set_queue("tasks");
    /// let next_task = store.queue_pop()?;
    /// process_task(&next_task);
    /// ```
    fn queue_pop(&self) -> Result<String, ProductOSStoreError>;

    /// Removes and returns the value from the front of the current queue.
    ///
    /// This is an alias for `queue_pop()` and behaves identically.
    /// It removes and returns the first item in the queue.
    ///
    /// # Returns
    ///
    /// The value from the front of the queue.
    ///
    /// # Errors
    ///
    /// - `ProductOSStoreError::ReadError` - If the queue is empty or remove fails
    /// - `ProductOSStoreError::ConnectionError` - If not connected
    fn queue_remove(&self) -> Result<String, ProductOSStoreError>;

    /// Pushes a value to the back of a specific queue.
    ///
    /// Unlike `queue_push`, this method allows specifying the queue directly
    /// without changing the current queue setting.
    ///
    /// # Arguments
    ///
    /// * `value` - The value to add to the queue
    /// * `queue` - The name of the queue to push to
    ///
    /// # Errors
    ///
    /// - `ProductOSStoreError::WriteError` - If the push operation fails
    /// - `ProductOSStoreError::ConnectionError` - If not connected
    ///
    /// # Example
    ///
    /// ```ignore
    /// // Push to a specific queue without changing the current queue
    /// store.queue_specific_push("high_priority_task", "urgent_queue")?;
    /// ```
    fn queue_specific_push(&self, value: &str, queue: &str) -> Result<(), ProductOSStoreError>;

    /// Inserts a value at a specific position in a specific queue.
    ///
    /// Unlike `queue_insert`, this method allows specifying the queue directly
    /// without changing the current queue setting.
    ///
    /// # Arguments
    ///
    /// * `position` - The index at which to insert (0-based)
    /// * `value` - The value to insert
    /// * `queue` - The name of the queue to insert into
    ///
    /// # Errors
    ///
    /// - `ProductOSStoreError::WriteError` - If the insert operation fails
    /// - `ProductOSStoreError::ConnectionError` - If not connected
    fn queue_specific_insert(
        &self,
        position: u64,
        value: &str,
        queue: &str,
    ) -> Result<(), ProductOSStoreError>;

    /// Removes and returns the value from the front of a specific queue.
    ///
    /// Unlike `queue_pop`, this method allows specifying the queue directly
    /// without changing the current queue setting.
    ///
    /// # Arguments
    ///
    /// * `queue` - The name of the queue to pop from
    ///
    /// # Returns
    ///
    /// The value from the front of the specified queue.
    ///
    /// # Errors
    ///
    /// - `ProductOSStoreError::ReadError` - If the queue is empty or pop fails
    /// - `ProductOSStoreError::ConnectionError` - If not connected
    fn queue_specific_pop(&self, queue: &str) -> Result<String, ProductOSStoreError>;

    /// Removes and returns the value from the front of a specific queue.
    ///
    /// This is an alias for `queue_specific_pop()` and behaves identically.
    ///
    /// # Arguments
    ///
    /// * `queue` - The name of the queue to remove from
    ///
    /// # Returns
    ///
    /// The value from the front of the specified queue.
    ///
    /// # Errors
    ///
    /// - `ProductOSStoreError::ReadError` - If the queue is empty or remove fails
    /// - `ProductOSStoreError::ConnectionError` - If not connected
    fn queue_specific_remove(&self, queue: &str) -> Result<String, ProductOSStoreError>;
}
