//! Redis Key-Value Store Implementation
//!
//! This module provides a Redis-backed key-value store implementation using
//! Redis hashes to organize data into groups.
//!
//! # Overview
//!
//! The Redis key-value store offers:
//!
//! - **Network storage**: Access Redis from anywhere on the network
//! - **High availability**: Redis clustering and replication support
//! - **Fast performance**: In-memory data with optional persistence
//! - **Pattern matching**: Native SCAN operations for key discovery
//! - **Scalability**: Handle millions of keys efficiently
//!
//! # Redis Data Model
//!
//! This store uses Redis hashes to implement groups:
//!
//! ```text
//! Redis Hash: "myapp:users"
//!   └── HSET "user:1" '{"name": "John"}'
//!   └── HSET "user:2" '{"name": "Jane"}'
//!
//! Redis Hash: "myapp:sessions"
//!   └── HSET "sess:abc" '{"user_id": 1}'
//! ```
//!
//! # Connection Configuration
//!
//! Supports:
//! - Plain TCP connections
//! - TLS-encrypted connections
//! - Authentication (username/password)
//! - Database selection
//! - RESP3 protocol
//!
//! # Example
//!
//! ```ignore
//! use product_os_store::ProductOSRedisKeyValueStore;
//! use product_os_store::ProductOSKeyValueStoreEngine;
//!
//! let config = KeyValueStore {
//!     host: "localhost".to_string(),
//!     port: 6379,
//!     secure: false,
//!     username: None,
//!     password: Some("secret".to_string()),
//!     db_number: 0,
//!     pool_size: 4,
//!     prefix: Some("myapp".to_string()),
//!     // ...
//! };
//!
//! let mut store = ProductOSRedisKeyValueStore::new(&config);
//! store.connect()?;
//!
//! store.set_group("users");
//! store.group_set("user:123", r#"{"name": "John", "email": "john@example.com"}"#)?;
//!
//! let user = store.group_get("user:123")?;
//!
//! // Find users matching a pattern
//! let all_users = store.group_find(Some("user:*"))?;
//!
//! store.disconnect()?;
//! ```
//!
//! # Feature Flag
//!
//! Requires the `redis_key_value_store` feature:
//!
//! ```toml
//! [dependencies]
//! product-os-store = { version = "0.0.33", features = ["redis_key_value_store"] }
//! ```
//!
//! # Redis Commands Used
//!
//! - `HGET` - Get a field from a hash
//! - `HSET` - Set a field in a hash
//! - `HDEL` - Delete a field from a hash
//! - `HSCAN` - Iterate over hash fields matching a pattern

use crate::key_value_store::ProductOSKeyValueStoreEngine;
use crate::ProductOSStoreError;
use redis::ProtocolVersion;
use std::collections::BTreeMap;

/// A Redis-backed key-value store using Redis hashes.
///
/// Each group is stored as a separate Redis hash, with keys as hash fields
/// and values as the field values. This provides O(1) get/set operations
/// and efficient pattern-based scanning.
///
/// # Connection Pooling
///
/// The store maintains a configurable pool of connections to Redis.
/// Connections are reused across operations to minimize overhead.
pub struct ProductOSRedisKeyValueStore {
    /// Redis client for creating connections
    client: redis::Client,
    /// Pool of reusable connections
    connection_pool: Vec<redis::Connection>,
    /// Number of connections to maintain in the pool
    pool_size: u8,

    /// Current group type (always "hash" for Redis)
    group_type: String,
    /// Current hash (group) name for operations
    current_hash: String,
    /// Optional prefix prepended to all hash names
    hash_prefix: Option<String>,

    /// Buffer size for HSCAN operations (default: 100)
    scan_buffering: String,
}

impl ProductOSKeyValueStoreEngine for ProductOSRedisKeyValueStore {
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

    fn set_group(&mut self, group: &str) {
        self.current_hash = group.to_string();
    }

    fn set_group_type(&mut self, group_type: &str) {
        self.group_type = group_type.to_string();
    }

    fn group_get(&self, key: &str) -> Result<String, ProductOSStoreError> {
        self.hash_get(key)
    }

    fn group_set(&self, key: &str, value: &str) -> Result<(), ProductOSStoreError> {
        self.hash_set(key, value)
    }

    fn group_remove(&self, key: &str) -> Result<(), ProductOSStoreError> {
        self.hash_clear(key)
    }

    fn group_find(
        &self,
        query: Option<&str>,
    ) -> Result<BTreeMap<String, String>, ProductOSStoreError> {
        self.hash_find_collect(query)
    }

    fn group_specific_get(&self, key: &str, group: &str) -> Result<String, ProductOSStoreError> {
        self.hash_specific_get(key, group)
    }

    fn group_specific_set(
        &self,
        key: &str,
        value: &str,
        group: &str,
    ) -> Result<(), ProductOSStoreError> {
        self.hash_specific_set(key, value, group)
    }

    fn group_specific_remove(&self, key: &str, group: &str) -> Result<(), ProductOSStoreError> {
        self.hash_specific_clear(key, group)
    }

    fn group_specific_find(
        &self,
        query: Option<&str>,
        group: &str,
    ) -> Result<BTreeMap<String, String>, ProductOSStoreError> {
        self.hash_specific_find_collect(query, group)
    }
}

impl ProductOSRedisKeyValueStore {
    /// Creates a new Redis key-value store instance.
    ///
    /// This sets up the Redis client but does not establish connections until
    /// `connect()` is called.
    ///
    /// # Arguments
    ///
    /// * `config` - Configuration including:
    ///   - `host`: Redis server hostname
    ///   - `port`: Redis server port (default: 6379)
    ///   - `secure`: Use TLS encryption
    ///   - `username`: Optional username for authentication
    ///   - `password`: Optional password for authentication
    ///   - `db_number`: Redis database number (0-15)
    ///   - `pool_size`: Number of connections to maintain
    ///   - `prefix`: Optional prefix for hash names
    ///
    /// # Panics
    ///
    /// Panics if the Redis client cannot be created from the configuration.
    /// This typically happens with invalid connection parameters.
    pub fn new(config: &crate::KeyValueStore) -> Self {
        Self::try_new(config)
            .unwrap_or_else(|_| panic!("Invalid Redis configuration; use try_new for diagnostics"))
    }

    /// Creates a Redis client with typed configuration errors.
    pub fn try_new(config: &crate::KeyValueStore) -> Result<Self, ProductOSStoreError> {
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

        let pool_size: u8 = config.pool_size.to_owned();

        Ok(Self {
            client,
            connection_pool,
            pool_size,

            group_type: "hash".to_string(),
            current_hash: "".to_string(),

            hash_prefix: config.prefix.to_owned(),
            scan_buffering: 100.to_string(),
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

    fn hash_get(&self, key: &str) -> Result<String, ProductOSStoreError> {
        let hash = self.current_hash.as_str();
        self.hash_specific_get(key, hash)
    }

    fn hash_specific_get(&self, key: &str, hash: &str) -> Result<String, ProductOSStoreError> {
        let conn = self.get_connection();

        let hash_name = match &self.hash_prefix {
            None => hash.to_string(),
            Some(prefix) => {
                let mut hash_name = prefix.to_owned();
                hash_name.push_str(":");
                hash_name.push_str(hash);
                hash_name
            }
        };

        match conn {
            Ok(mut c) => {
                match redis::cmd("HGET")
                    .arg(hash_name.as_str())
                    .arg(key)
                    .query::<redis::Value>(&mut c)
                {
                    Ok(val) => ProductOSStoreError::decode_redis_value(val, false),
                    Err(e) => Err(ProductOSStoreError::from_redis(e, "key_value_read")),
                }
            }
            Err(e) => Err(e),
        }
    }

    fn hash_set(&self, key: &str, value: &str) -> Result<(), ProductOSStoreError> {
        let hash = self.current_hash.as_str();
        self.hash_specific_set(key, value, hash)
    }

    fn hash_specific_set(
        &self,
        key: &str,
        value: &str,
        hash: &str,
    ) -> Result<(), ProductOSStoreError> {
        let conn = self.get_connection();

        let hash_name = match &self.hash_prefix {
            None => hash.to_string(),
            Some(prefix) => {
                let mut hash_name = prefix.to_owned();
                hash_name.push_str(":");
                hash_name.push_str(hash);
                hash_name
            }
        };

        match conn {
            Ok(mut c) => {
                match redis::cmd("HSET")
                    .arg(hash_name.as_str())
                    .arg(key)
                    .arg(value)
                    .query::<i32>(&mut c)
                {
                    Ok(_) => Ok(()),
                    Err(e) => Err(ProductOSStoreError::from_redis(e, "key_value_write")),
                }
            }
            Err(e) => Err(e),
        }
    }

    fn hash_clear(&self, key: &str) -> Result<(), ProductOSStoreError> {
        let hash = self.current_hash.as_str();
        self.hash_specific_clear(key, hash)
    }

    fn hash_specific_clear(&self, key: &str, hash: &str) -> Result<(), ProductOSStoreError> {
        let conn = self.get_connection();

        let hash_name = match &self.hash_prefix {
            None => hash.to_string(),
            Some(prefix) => {
                let mut hash_name = prefix.to_owned();
                hash_name.push_str(":");
                hash_name.push_str(hash);
                hash_name
            }
        };

        match conn {
            Ok(mut c) => {
                match redis::cmd("HDEL")
                    .arg(hash_name.as_str())
                    .arg(key)
                    .query::<i32>(&mut c)
                {
                    Ok(_) => Ok(()),
                    Err(e) => Err(ProductOSStoreError::from_redis(e, "key_value_delete")),
                }
            }
            Err(e) => Err(e),
        }
    }

    fn hash_find(&self, query: Option<&str>) -> Result<Vec<String>, ProductOSStoreError> {
        let hash = self.current_hash.as_str();
        self.hash_specific_find(query, hash)
    }

    fn hash_specific_find(
        &self,
        query: Option<&str>,
        hash: &str,
    ) -> Result<Vec<String>, ProductOSStoreError> {
        let buffering = self.scan_buffering.to_owned();
        let conn = self.get_connection();

        let hash_name = match &self.hash_prefix {
            None => hash.to_string(),
            Some(prefix) => {
                let mut hash_name = prefix.to_owned();
                hash_name.push_str(":");
                hash_name.push_str(hash);
                hash_name
            }
        };

        match conn {
            Ok(mut c) => {
                let q = match query {
                    Some(s) => s,
                    None => "*",
                };

                // HSCAN hash cursor [MATCH pattern] [COUNT count] [TYPE type]
                match redis::cmd("HSCAN")
                    .arg(hash_name.as_str())
                    .cursor_arg(0)
                    .arg("MATCH")
                    .arg(q)
                    .arg("COUNT")
                    .arg(buffering.as_str())
                    .to_owned()
                    .iter(&mut c)
                {
                    Ok(iterator) => iterator
                        .collect::<Result<Vec<_>, _>>()
                        .map_err(|e| ProductOSStoreError::from_redis(e, "key_value_read")),
                    Err(e) => Err(ProductOSStoreError::from_redis(e, "key_value_read")),
                }
            }
            Err(e) => Err(e),
        }
    }

    fn hash_find_collect(
        &self,
        query: Option<&str>,
    ) -> Result<BTreeMap<String, String>, ProductOSStoreError> {
        match self.hash_find(query) {
            Ok(iteration) => {
                let mut result: BTreeMap<String, String> = BTreeMap::new();
                let mut iteration_counter = 0;

                let mut key = String::new();

                for element in iteration {
                    if iteration_counter % 2 == 0 {
                        key = element;
                    } else {
                        result.insert(key.to_owned(), element);
                    }

                    iteration_counter = iteration_counter + 1;
                }

                Ok(result)
            }
            Err(e) => Err(e),
        }
    }

    fn hash_specific_find_collect(
        &self,
        query: Option<&str>,
        hash: &str,
    ) -> Result<BTreeMap<String, String>, ProductOSStoreError> {
        match self.hash_specific_find(query, hash) {
            Ok(iteration) => {
                let mut result: BTreeMap<String, String> = BTreeMap::new();
                let mut iteration_counter = 0;

                let mut key = String::new();

                for element in iteration {
                    if iteration_counter % 2 == 0 {
                        key = element;
                    } else {
                        result.insert(key.to_owned(), element);
                    }

                    iteration_counter = iteration_counter + 1;
                }

                Ok(result)
            }
            Err(e) => Err(e),
        }
    }
}
