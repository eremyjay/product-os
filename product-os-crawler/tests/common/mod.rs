//! Common test utilities and mocks for product-os-crawler tests

#![allow(dead_code)]

use parking_lot::Mutex;
use std::sync::Arc;

/// Mock key-value store for testing
pub struct MockKeyValueStore {
    data: Arc<Mutex<std::collections::HashMap<String, std::collections::HashMap<String, String>>>>,
}

impl MockKeyValueStore {
    pub fn new() -> Self {
        Self {
            data: Arc::new(Mutex::new(std::collections::HashMap::new())),
        }
    }

    pub fn get_data(
        &self,
    ) -> Arc<Mutex<std::collections::HashMap<String, std::collections::HashMap<String, String>>>>
    {
        Arc::clone(&self.data)
    }
}

impl Default for MockKeyValueStore {
    fn default() -> Self {
        Self::new()
    }
}

/// Mock queue store for testing
pub struct MockQueueStore {
    queues: Arc<Mutex<std::collections::HashMap<String, Vec<String>>>>,
}

impl MockQueueStore {
    pub fn new() -> Self {
        Self {
            queues: Arc::new(Mutex::new(std::collections::HashMap::new())),
        }
    }

    pub fn get_queues(&self) -> Arc<Mutex<std::collections::HashMap<String, Vec<String>>>> {
        Arc::clone(&self.queues)
    }
}

impl Default for MockQueueStore {
    fn default() -> Self {
        Self::new()
    }
}

/// Create a test URL
pub fn test_url(url_str: &str) -> url::Url {
    url::Url::parse(url_str).expect("Invalid test URL")
}

/// Create a test configuration for crawler
pub fn test_crawler_config() -> product_os_crawler::config::Crawler {
    product_os_crawler::config::Crawler::default()
}

/// Create a test configuration for browser
pub fn test_browser_config() -> product_os_browser::Browser {
    product_os_browser::Browser::default()
}

/// Create test key-value store configuration
pub fn test_kv_store_config() -> product_os_store::KeyValueStore {
    product_os_store::KeyValueStore::default()
}

/// Create test queue store configuration
pub fn test_queue_store_config() -> product_os_store::QueueStore {
    product_os_store::QueueStore::default()
}
