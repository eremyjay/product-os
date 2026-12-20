//! Optional file-backed extension stores.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use serde_json::Value;

use crate::error::{ProductOSMcpError, Result};
use crate::extensibility::{CollisionPolicy, ExtensibilityRuntime, IdempotencyStore, TaskStore};
use crate::extensions::{ResourceSubscription, SubscriptionStore, TaskHandle};

/// Directory used to persist extension state across restarts.
#[derive(Debug, Clone)]
pub struct PersistDir {
    path: PathBuf,
}

impl PersistDir {
    /// Open or create a persistence directory.
    pub fn open(path: impl Into<PathBuf>) -> Result<Self> {
        let path = path.into();
        fs::create_dir_all(&path).map_err(|e| ProductOSMcpError::Other(e.to_string()))?;
        Ok(Self { path })
    }

    /// Absolute path to the directory.
    pub fn path(&self) -> &Path {
        &self.path
    }

    fn file(&self, name: &str) -> PathBuf {
        self.path.join(name)
    }
}

/// Idempotency store backend.
pub trait IdempotencyBackend: Send + Sync {
    /// Fetch a stored result for an idempotency key.
    fn get(&self, key: &str) -> Option<Value>;
    /// Store a result against an idempotency key.
    fn put(&self, key: String, value: Value);
}

impl IdempotencyBackend for IdempotencyStore {
    fn get(&self, key: &str) -> Option<Value> {
        IdempotencyStore::get(self, key)
    }

    fn put(&self, key: String, value: Value) {
        IdempotencyStore::put(self, key, value);
    }
}

/// File-backed idempotency store.
#[derive(Debug)]
pub struct PersistentIdempotencyStore {
    path: PathBuf,
    inner: Mutex<HashMap<String, Value>>,
}

impl PersistentIdempotencyStore {
    /// Load or create the store at `path`.
    pub fn open(path: PathBuf) -> Result<Arc<Self>> {
        let inner = if path.exists() {
            let text =
                fs::read_to_string(&path).map_err(|e| ProductOSMcpError::Other(e.to_string()))?;
            serde_json::from_str(&text).unwrap_or_default()
        } else {
            HashMap::new()
        };
        Ok(Arc::new(Self {
            path,
            inner: Mutex::new(inner),
        }))
    }

    fn save(&self, data: &HashMap<String, Value>) -> Result<()> {
        let text = serde_json::to_string_pretty(data)
            .map_err(|e| ProductOSMcpError::Other(e.to_string()))?;
        fs::write(&self.path, text).map_err(|e| ProductOSMcpError::Other(e.to_string()))
    }
}

impl IdempotencyBackend for PersistentIdempotencyStore {
    fn get(&self, key: &str) -> Option<Value> {
        self.inner.lock().ok()?.get(key).cloned()
    }

    fn put(&self, key: String, value: Value) {
        if let Ok(mut g) = self.inner.lock() {
            g.insert(key, value);
            let _ = self.save(&g);
        }
    }
}

/// File-backed task store.
#[derive(Debug)]
pub struct PersistentTaskStore {
    path: PathBuf,
    inner: Mutex<HashMap<String, TaskHandle>>,
}

impl PersistentTaskStore {
    /// Load or create the store at `path`.
    pub fn open(path: PathBuf) -> Result<Arc<Self>> {
        let inner = if path.exists() {
            let text =
                fs::read_to_string(&path).map_err(|e| ProductOSMcpError::Other(e.to_string()))?;
            serde_json::from_str(&text).unwrap_or_default()
        } else {
            HashMap::new()
        };
        Ok(Arc::new(Self {
            path,
            inner: Mutex::new(inner),
        }))
    }

    fn save(&self, data: &HashMap<String, TaskHandle>) -> Result<()> {
        let text = serde_json::to_string_pretty(data)
            .map_err(|e| ProductOSMcpError::Other(e.to_string()))?;
        fs::write(&self.path, text).map_err(|e| ProductOSMcpError::Other(e.to_string()))
    }
}

#[async_trait]
impl TaskStore for PersistentTaskStore {
    async fn get(&self, task_id: &str) -> Option<TaskHandle> {
        self.inner.lock().ok()?.get(task_id).cloned()
    }

    async fn put(&self, handle: TaskHandle) {
        if let Ok(mut g) = self.inner.lock() {
            g.insert(handle.task_id.clone(), handle);
            let _ = self.save(&g);
        }
    }
}

/// Load subscriptions from disk into a store.
pub fn load_subscriptions(path: &Path, store: &SubscriptionStore) -> Result<()> {
    if !path.exists() {
        return Ok(());
    }
    let text = fs::read_to_string(path).map_err(|e| ProductOSMcpError::Other(e.to_string()))?;
    let subs: Vec<ResourceSubscription> =
        serde_json::from_str(&text).map_err(|e| ProductOSMcpError::Other(e.to_string()))?;
    for sub in subs {
        store.restore(sub);
    }
    Ok(())
}

/// Persist current subscriptions to disk.
pub fn save_subscriptions(path: &Path, store: &SubscriptionStore) -> Result<()> {
    let subs = store.list();
    let text =
        serde_json::to_string_pretty(&subs).map_err(|e| ProductOSMcpError::Other(e.to_string()))?;
    fs::write(path, text).map_err(|e| ProductOSMcpError::Other(e.to_string()))
}

impl ExtensibilityRuntime {
    /// Create runtime with file-backed task and idempotency stores.
    pub fn with_persist_dir(collision_policy: CollisionPolicy, dir: &PersistDir) -> Result<Self> {
        Ok(Self {
            collision_policy,
            task_store: PersistentTaskStore::open(dir.file("tasks.json"))?,
            idempotency: PersistentIdempotencyStore::open(dir.file("idempotency.json"))?,
            backpressure: Arc::new(crate::extensibility::BackpressureState::new(256)),
        })
    }
}
