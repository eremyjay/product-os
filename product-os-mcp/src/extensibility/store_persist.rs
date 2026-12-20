//! product-os-store backed extension persistence for clustered deployments.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use serde_json::Value;

use crate::error::{ProductOSMcpError, Result};
use crate::extensibility::{CollisionPolicy, ExtensibilityRuntime, IdempotencyBackend, TaskStore};
use crate::extensions::{ResourceSubscription, SubscriptionStore, TaskHandle};

#[cfg(feature = "persist-store")]
use product_os_store::{KeyValueKind, KeyValueStore, ProductOSKeyValueStore, ProductOSStoreError};

const GROUP_TASKS: &str = "mcp-tasks";
const GROUP_IDEMPOTENCY: &str = "mcp-idempotency";
const GROUP_SUBSCRIPTIONS: &str = "mcp-subscriptions";
const SUBSCRIPTIONS_KEY: &str = "all";

/// Shared key-value backend for MCP extension state.
#[cfg(feature = "persist-store")]
pub struct PersistStore {
    store: Arc<Mutex<ProductOSKeyValueStore>>,
}

#[cfg(feature = "persist-store")]
impl PersistStore {
    fn default_config(kind: KeyValueKind, db_name: Option<String>) -> KeyValueStore {
        KeyValueStore {
            enabled: true,
            kind,
            db_name,
            ..Default::default()
        }
    }

    /// Open a file-backed store at `path` (suitable for single-node production).
    pub fn open_file(path: impl Into<String>) -> Result<Arc<Self>> {
        let config = Self::default_config(KeyValueKind::File, Some(path.into()));
        Self::open_config(config)
    }

    /// Open an in-memory store (tests and ephemeral deployments).
    pub fn open_memory() -> Result<Arc<Self>> {
        let config = Self::default_config(KeyValueKind::Memory, None);
        Self::open_config(config)
    }

    fn open_config(config: KeyValueStore) -> Result<Arc<Self>> {
        let mut store = ProductOSKeyValueStore::try_new(&config)
            .map_err(|e: ProductOSStoreError| ProductOSMcpError::Other(e.to_string()))?;
        store
            .connect()
            .map_err(|e| ProductOSMcpError::Other(e.to_string()))?;
        Ok(Arc::new(Self {
            store: Arc::new(Mutex::new(store)),
        }))
    }

    fn group_get(&self, group: &str, key: &str) -> Option<String> {
        let store = self.store.lock().ok()?;
        store.group_specific_get(key, group).ok()
    }

    fn group_set(&self, group: &str, key: &str, value: &str) -> Result<()> {
        let store = self
            .store
            .lock()
            .map_err(|_| ProductOSMcpError::Other("persist store lock poisoned".into()))?;
        store
            .group_specific_set(key, value, group)
            .map_err(|e| ProductOSMcpError::Other(e.to_string()))
    }

    fn group_load_map<T: serde::de::DeserializeOwned>(&self, group: &str) -> HashMap<String, T> {
        let Ok(store) = self.store.lock() else {
            return HashMap::new();
        };
        let Ok(entries) = store.group_specific_find(Some(".*"), group) else {
            return HashMap::new();
        };
        entries
            .into_iter()
            .filter_map(|(key, value)| serde_json::from_str(&value).ok().map(|v| (key, v)))
            .collect()
    }
}

#[cfg(feature = "persist-store")]
impl Drop for PersistStore {
    fn drop(&mut self) {
        if let Ok(mut store) = self.store.lock() {
            let _ = store.disconnect();
        }
    }
}

/// Store-backed idempotency keys.
#[cfg(feature = "persist-store")]
pub struct StoreIdempotencyStore {
    backend: Arc<PersistStore>,
}

#[cfg(feature = "persist-store")]
impl StoreIdempotencyStore {
    /// Create a store-backed idempotency backend.
    pub fn new(backend: Arc<PersistStore>) -> Arc<Self> {
        Arc::new(Self { backend })
    }
}

#[cfg(feature = "persist-store")]
impl IdempotencyBackend for StoreIdempotencyStore {
    fn get(&self, key: &str) -> Option<Value> {
        self.backend
            .group_get(GROUP_IDEMPOTENCY, key)
            .and_then(|text| serde_json::from_str(&text).ok())
    }

    fn put(&self, key: String, value: Value) {
        if let Ok(text) = serde_json::to_string(&value) {
            let _ = self.backend.group_set(GROUP_IDEMPOTENCY, &key, &text);
        }
    }
}

/// Store-backed long-running task handles.
#[cfg(feature = "persist-store")]
pub struct StoreTaskStore {
    backend: Arc<PersistStore>,
    inner: Mutex<HashMap<String, TaskHandle>>,
}

#[cfg(feature = "persist-store")]
impl StoreTaskStore {
    /// Create a store-backed task store, loading existing tasks from the backend.
    pub fn new(backend: Arc<PersistStore>) -> Arc<Self> {
        let inner = backend.group_load_map(GROUP_TASKS);
        Arc::new(Self {
            backend,
            inner: Mutex::new(inner),
        })
    }

    fn persist(&self, data: &HashMap<String, TaskHandle>) {
        for (key, handle) in data {
            if let Ok(text) = serde_json::to_string(handle) {
                let _ = self.backend.group_set(GROUP_TASKS, key, &text);
            }
        }
    }
}

#[cfg(feature = "persist-store")]
#[async_trait]
impl TaskStore for StoreTaskStore {
    async fn get(&self, task_id: &str) -> Option<TaskHandle> {
        self.inner.lock().ok()?.get(task_id).cloned()
    }

    async fn put(&self, handle: TaskHandle) {
        if let Ok(mut g) = self.inner.lock() {
            g.insert(handle.task_id.clone(), handle);
            self.persist(&g);
        }
    }
}

#[cfg(feature = "persist-store")]
pub fn load_subscriptions_from_store(
    backend: &PersistStore,
    store: &SubscriptionStore,
) -> Result<()> {
    if let Some(text) = backend.group_get(GROUP_SUBSCRIPTIONS, SUBSCRIPTIONS_KEY) {
        let subs: Vec<ResourceSubscription> =
            serde_json::from_str(&text).map_err(|e| ProductOSMcpError::Other(e.to_string()))?;
        for sub in subs {
            store.restore(sub);
        }
    }
    Ok(())
}

#[cfg(feature = "persist-store")]
pub fn save_subscriptions_to_store(
    backend: &PersistStore,
    store: &SubscriptionStore,
) -> Result<()> {
    let subs = store.list();
    let text =
        serde_json::to_string_pretty(&subs).map_err(|e| ProductOSMcpError::Other(e.to_string()))?;
    backend.group_set(GROUP_SUBSCRIPTIONS, SUBSCRIPTIONS_KEY, &text)
}

#[cfg(feature = "persist-store")]
impl ExtensibilityRuntime {
    /// Create runtime with product-os-store backed task and idempotency stores.
    pub fn with_persist_store(
        collision_policy: CollisionPolicy,
        backend: Arc<PersistStore>,
    ) -> Result<Self> {
        Ok(Self {
            collision_policy,
            task_store: StoreTaskStore::new(backend.clone()),
            idempotency: StoreIdempotencyStore::new(backend),
            backpressure: Arc::new(crate::extensibility::BackpressureState::new(256)),
        })
    }
}
