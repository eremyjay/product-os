//! Extensibility and scale primitives.

mod persist;
#[cfg(feature = "persist-store")]
pub(crate) mod store_persist;

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;

use crate::extensions::TaskHandle;
use crate::registry::McpRegistry;

pub use persist::{
    load_subscriptions, save_subscriptions, IdempotencyBackend, PersistDir,
    PersistentIdempotencyStore, PersistentTaskStore,
};
#[cfg(feature = "persist-store")]
pub use store_persist::PersistStore;

/// Namespace collision policy when merging modules.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CollisionPolicy {
    /// Reject duplicate names.
    #[default]
    Reject,
    /// Prefix with module id.
    Prefix,
    /// Last registration wins.
    Override,
}

/// Stable capability contract metadata.
#[derive(Debug, Clone)]
pub struct CapabilityContract {
    /// Capability identifier.
    pub id: String,
    /// Contract version.
    pub version: String,
    /// Owning team or service.
    pub owner: String,
    /// Whether the capability is deprecated.
    pub deprecated: bool,
    /// Replacement capability id, when deprecated.
    pub replacement: Option<String>,
}

/// In-memory task store trait for long-running operations.
#[async_trait]
pub trait TaskStore: Send + Sync {
    /// Fetch a task handle by id.
    async fn get(&self, task_id: &str) -> Option<TaskHandle>;
    /// Insert or update a task handle.
    async fn put(&self, handle: TaskHandle);
}

/// Default in-memory task store.
#[derive(Debug, Default)]
pub struct InMemoryTaskStore {
    tasks: Mutex<HashMap<String, TaskHandle>>,
}

#[async_trait]
impl TaskStore for InMemoryTaskStore {
    async fn get(&self, task_id: &str) -> Option<TaskHandle> {
        self.tasks.lock().ok().and_then(|g| g.get(task_id).cloned())
    }

    async fn put(&self, handle: TaskHandle) {
        if let Ok(mut g) = self.tasks.lock() {
            g.insert(handle.task_id.clone(), handle);
        }
    }
}

/// Idempotency key store for safe retries.
#[derive(Debug, Default)]
pub struct IdempotencyStore {
    keys: Mutex<HashMap<String, serde_json::Value>>,
}

impl IdempotencyStore {
    /// Create an empty idempotency store.
    pub fn new() -> Self {
        Self::default()
    }

    /// Fetch a stored result for an idempotency key.
    pub fn get(&self, key: &str) -> Option<serde_json::Value> {
        self.keys.lock().ok().and_then(|g| g.get(key).cloned())
    }

    /// Store a result against an idempotency key.
    pub fn put(&self, key: String, value: serde_json::Value) {
        if let Ok(mut g) = self.keys.lock() {
            g.insert(key, value);
        }
    }
}

/// Federated gateway metadata for merged tool naming.
#[derive(Debug, Clone)]
pub struct FederatedToolRef {
    /// Upstream server identifier.
    pub server_id: String,
    /// Tool name on the upstream server.
    pub tool_name: String,
}

impl FederatedToolRef {
    /// Build the merged `mcp__<server>__<tool>` name.
    pub fn merged_name(&self) -> String {
        format!("mcp__{}__{}", self.server_id, self.tool_name)
    }
}

/// Server manifest for machine-readable discovery.
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerManifest {
    /// Server name.
    pub name: String,
    /// Server version.
    pub version: String,
    /// Number of registered tools.
    pub tool_count: usize,
    /// Number of registered resources.
    pub resource_count: usize,
    /// Number of registered prompts.
    pub prompt_count: usize,
}

impl ServerManifest {
    /// Build a manifest by counting capabilities in a registry.
    pub fn from_registry(name: &str, version: &str, registry: &McpRegistry) -> Self {
        Self {
            name: name.to_string(),
            version: version.to_string(),
            tool_count: registry.list_tools(&[]).len(),
            resource_count: registry.list_resources().len(),
            prompt_count: registry.list_prompts().len(),
        }
    }
}

/// Backpressure: concurrent call semaphore metadata.
#[derive(Debug, Clone)]
pub struct BackpressureState {
    /// Count of in-flight calls.
    pub active_calls: Arc<Mutex<u32>>,
    /// Maximum concurrent calls permitted.
    pub max_concurrent: u32,
}

impl BackpressureState {
    /// Create state allowing `max_concurrent` in-flight calls.
    pub fn new(max_concurrent: u32) -> Self {
        Self {
            active_calls: Arc::new(Mutex::new(0)),
            max_concurrent,
        }
    }

    /// Try to reserve a slot; returns false if at capacity.
    pub fn try_acquire(&self) -> bool {
        let Ok(mut g) = self.active_calls.lock() else {
            return false;
        };
        if *g >= self.max_concurrent {
            return false;
        }
        *g += 1;
        true
    }

    /// Release a previously acquired slot.
    pub fn release(&self) {
        if let Ok(mut g) = self.active_calls.lock() {
            *g = g.saturating_sub(1);
        }
    }
}

impl Default for BackpressureState {
    fn default() -> Self {
        Self::new(256)
    }
}

/// Shared extensibility state on a built server.
#[derive(Clone)]
pub struct ExtensibilityRuntime {
    /// Namespace collision policy used during registration.
    pub collision_policy: CollisionPolicy,
    /// Long-running task store.
    pub task_store: Arc<dyn TaskStore>,
    /// Idempotency key store.
    pub idempotency: Arc<dyn IdempotencyBackend>,
    /// Concurrent call backpressure.
    pub backpressure: Arc<BackpressureState>,
}

impl ExtensibilityRuntime {
    /// Create runtime with the given collision policy and in-memory stores.
    pub fn new(collision_policy: CollisionPolicy) -> Self {
        Self {
            collision_policy,
            task_store: Arc::new(InMemoryTaskStore::default()),
            idempotency: Arc::new(IdempotencyStore::new()),
            backpressure: Arc::new(BackpressureState::new(256)),
        }
    }
}

impl Default for ExtensibilityRuntime {
    fn default() -> Self {
        Self::new(CollisionPolicy::default())
    }
}
