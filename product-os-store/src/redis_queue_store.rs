//! Redis Queue Store Implementation
//!
//! This module provides a Redis-backed queue store implementation using
//! Redis lists for FIFO queue semantics.
//!
//! # Overview
//!
//! The Redis queue store offers:
//!
//! - **Network storage**: Access queues through Redis
//! - **Distributed queues**: Multiple consumers can share queues
//! - **Atomic operations**: LPUSH/RPOP are atomic in Redis
//!
//! # Redis Data Model
//!
//! This store uses Redis lists to implement queues:
//!
//! ```text
//! Redis List: "myapp:tasks"
//!   └── LPUSH "task:1" (add to front)
//!   └── RPOP (remove from back)
//! ```
//!
//! # Redis Commands Used
//!
//! - `LPUSH` - Push to the left (front) of the list
//! - `RPOP` - Pop from the right (back) of the list
//! - `LPOP` - Pop from the left (front) of the list
//! - `LINDEX` - Get element at index
//! - `LINSERT` - Insert before/after a pivot element
//!
//! # Feature Flag
//!
//! Requires the `redis_queue_store` feature.

use crate::queue_store::ProductOSQueueStoreEngine;
use crate::ProductOSStoreError;
use redis::ProtocolVersion;

/// A Redis-backed queue store using Redis lists.
///
/// Each queue is stored as a Redis list, providing O(1) push and pop
/// operations with FIFO semantics.
pub struct ProductOSRedisQueueStore {
    /// Redis client for creating connections
    client: redis::Client,
    /// Pool of reusable connections
    connection_pool: Vec<redis::Connection>,
    /// Number of connections to maintain
    pool_size: u8,

    /// Current queue type
    queue_type: String,
    /// Current queue name for operations
    current_queue: String,
    /// Optional prefix prepended to queue names
    queue_prefix: Option<String>,
}

impl ProductOSQueueStoreEngine for ProductOSRedisQueueStore {
    fn connect(&mut self) -> Result<(), ProductOSStoreError> {
        crate::ensure_quantum_tls_provider()?;
        for _ in 0..self.pool_size {
            let connection = self.client.get_connection();
            match connection {
                Ok(conn) => self.connection_pool.push(conn),
                Err(e) => {
                    return Err(ProductOSStoreError::from_redis(e, "connect"));
                }
            }
        }

        Ok(())
    }

    fn disconnect(&mut self) -> Result<(), ProductOSStoreError> {
        self.connection_pool.clear();

        Ok(())
    }

    fn set_queue(&mut self, queue: &str) {
        self.current_queue = queue.to_string();
    }

    fn set_queue_type(&mut self, queue_type: &str) {
        self.queue_type = queue_type.to_string();
    }

    fn queue_push(&self, value: &str) -> Result<(), ProductOSStoreError> {
        self.queue_internal_push(value)
    }

    fn queue_insert(&self, position: u64, value: &str) -> Result<(), ProductOSStoreError> {
        self.queue_internal_insert(position, value)
    }

    fn queue_pop(&self) -> Result<String, ProductOSStoreError> {
        self.queue_internal_pop()
    }

    fn queue_remove(&self) -> Result<String, ProductOSStoreError> {
        self.queue_internal_remove()
    }

    fn queue_specific_push(&self, value: &str, queue: &str) -> Result<(), ProductOSStoreError> {
        self.queue_internal_specific_push(value, queue)
    }

    fn queue_specific_insert(
        &self,
        position: u64,
        value: &str,
        queue: &str,
    ) -> Result<(), ProductOSStoreError> {
        self.queue_internal_specific_insert(position, value, queue)
    }

    fn queue_specific_pop(&self, queue: &str) -> Result<String, ProductOSStoreError> {
        self.queue_internal_specific_pop(queue)
    }

    fn queue_specific_remove(&self, queue: &str) -> Result<String, ProductOSStoreError> {
        self.queue_internal_specific_remove(queue)
    }
}

// Internal Functions
impl ProductOSRedisQueueStore {
    pub fn new(config: &crate::QueueStore) -> Self {
        Self::try_new(config)
            .unwrap_or_else(|_| panic!("Invalid Redis configuration; use try_new for diagnostics"))
    }

    /// Creates a Redis client with typed configuration errors.
    pub fn try_new(config: &crate::QueueStore) -> Result<Self, ProductOSStoreError> {
        if config.pool_size == 0 || config.host.trim().is_empty() || config.port == 0 {
            return Err(ProductOSStoreError::backend_failure(
                crate::StoreFailureKind::Configuration,
                "client_build",
                "Redis host, port, and pool size must be configured".into(),
            ));
        }
        let host = config.host.to_owned();
        let port: u16 = config.port.to_owned();
        let secure = config.secure.to_owned();
        let connection_address = match secure {
            true => redis::ConnectionAddr::TcpTls {
                host,
                port,
                insecure: !secure,
                tls_params: None,
            },
            false => redis::ConnectionAddr::Tcp(host, port),
        };

        let db_number: i64 = i64::from(config.db_number.to_owned());
        let username = config.username.to_owned();
        let password = config.password.to_owned();
        let mut redis_settings = redis::RedisConnectionInfo::default()
            .set_db(db_number)
            .set_protocol(ProtocolVersion::RESP3);
        if let Some(username) = username {
            redis_settings = redis_settings.set_username(username);
        }
        if let Some(password) = password {
            redis_settings = redis_settings.set_password(password);
        }
        let connection_config = redis::IntoConnectionInfo::into_connection_info(connection_address)
            .map_err(|error| ProductOSStoreError::from_redis(error, "client_address"))?
            .set_redis_settings(redis_settings);

        let client = redis::Client::open(connection_config)
            .map_err(|error| ProductOSStoreError::from_redis(error, "client_build"))?;
        let connection_pool: Vec<redis::Connection> = vec![];

        let pool_size: u8 = config.pool_size;

        Ok(Self {
            client,
            connection_pool,
            pool_size,

            queue_type: "queue".to_string(),
            current_queue: "".to_string(),
            queue_prefix: config.prefix.to_owned(),
            // scan_buffering: 100.to_string()
        })
    }

    /*
    fn new_connection(&mut self) -> Result<&mut redis::Connection, ProductOSStoreError> {
        let new_connection = self.client.get_connection();

        match new_connection {
            Ok(new_conn) => {
                self.connection_pool.push(new_conn);
                Ok(self.connection_pool.last_mut().unwrap())
            }
            Err(e) => {
                Err(ProductOSStoreError::from_redis(e, "connect"))
            }
        }
    }
    */

    fn get_connection(&self) -> Result<redis::Connection, ProductOSStoreError> {
        /*
        let selection = rand::thread_rng().gen_range(0..self.connection_pool.len());

        match self.connection_pool.get(selection) {
            Some(conn) => {
                if conn.is_open() {
                    return Ok(self.connection_pool.get_mut(selection).unwrap());
                }
            }
            None => ()
        }

        self.connection_pool.remove(selection);
        self.new_connection()
        */

        match self.client.get_connection() {
            Ok(conn) => Ok(conn),
            Err(e) => Err(ProductOSStoreError::from_redis(e, "connect")),
        }
    }

    fn queue_internal_push(&self, value: &str) -> Result<(), ProductOSStoreError> {
        let queue = self.current_queue.as_str();
        self.queue_internal_specific_push(value, queue)
    }
    fn queue_internal_insert(&self, position: u64, value: &str) -> Result<(), ProductOSStoreError> {
        let queue = self.current_queue.as_str();
        self.queue_internal_specific_insert(position, value, queue)
    }
    fn queue_internal_pop(&self) -> Result<String, ProductOSStoreError> {
        let queue = self.current_queue.as_str();
        self.queue_internal_specific_pop(queue)
    }
    fn queue_internal_remove(&self) -> Result<String, ProductOSStoreError> {
        let queue = self.current_queue.as_str();
        self.queue_internal_specific_remove(queue)
    }

    fn queue_internal_specific_push(
        &self,
        value: &str,
        queue: &str,
    ) -> Result<(), ProductOSStoreError> {
        let conn = self.get_connection();

        let queue_name = match &self.queue_prefix {
            None => queue.to_string(),
            Some(prefix) => {
                let mut queue_name = prefix.to_owned();
                queue_name.push_str(":");
                queue_name.push_str(queue);
                queue_name
            }
        };

        match conn {
            Ok(mut c) => {
                match redis::cmd("LPUSH")
                    .arg(queue_name.as_str())
                    .arg(value)
                    .query::<i32>(&mut c)
                {
                    Ok(_) => Ok(()),
                    Err(e) => Err(ProductOSStoreError::from_redis(e, "queue_write")),
                }
            }
            Err(e) => Err(e),
        }
    }
    fn queue_internal_specific_insert(
        &self,
        position: u64,
        value: &str,
        queue: &str,
    ) -> Result<(), ProductOSStoreError> {
        let conn = self.get_connection();

        let queue_name = match &self.queue_prefix {
            None => queue.to_string(),
            Some(prefix) => {
                let mut queue_name = prefix.to_owned();
                queue_name.push_str(":");
                queue_name.push_str(queue);
                queue_name
            }
        };

        match conn {
            Ok(mut c) => {
                match redis::cmd("LINDEX")
                    .arg(queue_name.as_str())
                    .arg(position)
                    .query::<String>(&mut c)
                {
                    Ok(pivot) => {
                        match redis::cmd("LINSERT")
                            .arg(queue_name.as_str())
                            .arg("BEFORE")
                            .arg(pivot.as_str())
                            .arg(value)
                            .query::<i32>(&mut c)
                        {
                            Ok(_) => Ok(()),
                            Err(e) => Err(ProductOSStoreError::from_redis(e, "queue_write")),
                        }
                    }
                    Err(e) => Err(ProductOSStoreError::from_redis(e, "queue_write")),
                }
            }
            Err(e) => Err(e),
        }
    }

    fn queue_internal_specific_pop(&self, queue: &str) -> Result<String, ProductOSStoreError> {
        let conn = self.get_connection();

        let queue_name = match &self.queue_prefix {
            None => queue.to_string(),
            Some(prefix) => {
                let mut queue_name = prefix.to_owned();
                queue_name.push_str(":");
                queue_name.push_str(queue);
                queue_name
            }
        };

        match conn {
            Ok(mut c) => {
                match redis::cmd("RPOP")
                    .arg(queue_name.as_str())
                    .query::<redis::Value>(&mut c)
                {
                    Ok(val) => ProductOSStoreError::decode_redis_value(val, true),
                    Err(e) => Err(ProductOSStoreError::from_redis(e, "queue_read")),
                }
            }
            Err(e) => Err(e),
        }
    }
    fn queue_internal_specific_remove(&self, queue: &str) -> Result<String, ProductOSStoreError> {
        // Both public removal methods consume the front of the FIFO queue.
        self.queue_internal_specific_pop(queue)
    }
}
