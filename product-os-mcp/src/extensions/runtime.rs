//! Server runtime extensions: subscriptions, cache metadata, input-required.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use tokio::sync::broadcast;

/// Cache metadata for list responses.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CacheMetadata {
    /// Monotonic registry revision this list reflects.
    pub registry_revision: u64,
    /// Suggested TTL in seconds for clients that cache capability lists.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ttl_secs: Option<u64>,
}

/// Input-required round-trip payload (future stateless MCP flows).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InputRequiredResult {
    /// Human-readable prompt for the user.
    pub message: String,
    /// JSON Schema for the requested input.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub input_schema: Option<Value>,
}

/// Active resource subscription.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResourceSubscription {
    /// Subscription id returned to the client.
    pub subscription_id: String,
    /// Subscribed resource URI.
    pub uri: String,
}

/// Queued server-to-client notification.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QueuedNotification {
    /// JSON-RPC notification method.
    pub method: String,
    /// Notification params payload.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub params: Option<Value>,
}

/// In-memory subscription store.
#[derive(Debug, Default)]
pub struct SubscriptionStore {
    subs: Mutex<HashMap<String, ResourceSubscription>>,
}

impl SubscriptionStore {
    /// Create an empty store.
    pub fn new() -> Self {
        Self::default()
    }

    /// Subscribe to a resource URI.
    pub fn subscribe(&self, uri: impl Into<String>) -> String {
        let id = format!("sub-{}", uuid_simple());
        let sub = ResourceSubscription {
            subscription_id: id.clone(),
            uri: uri.into(),
        };
        if let Ok(mut g) = self.subs.lock() {
            g.insert(id.clone(), sub);
        }
        id
    }

    /// Remove a subscription.
    pub fn unsubscribe(&self, subscription_id: &str) -> bool {
        self.subs
            .lock()
            .ok()
            .map(|mut g| g.remove(subscription_id).is_some())
            .unwrap_or(false)
    }

    /// Restore a subscription loaded from persistence.
    pub fn restore(&self, sub: ResourceSubscription) {
        if let Ok(mut g) = self.subs.lock() {
            g.insert(sub.subscription_id.clone(), sub);
        }
    }

    /// List active subscriptions.
    pub fn list(&self) -> Vec<ResourceSubscription> {
        self.subs
            .lock()
            .ok()
            .map(|g| g.values().cloned().collect())
            .unwrap_or_default()
    }
}

fn uuid_simple() -> String {
    use std::time::{SystemTime, UNIX_EPOCH};
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    format!("{nanos:x}")
}

/// Shared extension state wired into the MCP router.
#[derive(Clone)]
pub struct ExtensionRuntime {
    /// Resource subscriptions.
    pub subscriptions: Arc<SubscriptionStore>,
    /// Registry revision bumped when capabilities change.
    pub registry_revision: Arc<Mutex<u64>>,
    /// Outbound notifications queued for transports that can emit them.
    notifications: Arc<Mutex<VecDeque<QueuedNotification>>>,
    /// Optional live push channel for HTTP SSE subscribers.
    notification_broadcast: Arc<Mutex<Option<broadcast::Sender<String>>>>,
    /// Optional subscriptions persistence file.
    subscriptions_path: Option<PathBuf>,
    /// Optional product-os-store backend for subscriptions.
    #[cfg(feature = "persist-store")]
    subscriptions_store: Option<Arc<crate::extensibility::PersistStore>>,
}

impl ExtensionRuntime {
    /// Create runtime with default in-memory stores.
    pub fn new() -> Self {
        Self::default()
    }

    /// Create runtime with persisted subscriptions.
    pub fn with_persist_dir(dir: &crate::extensibility::PersistDir) -> crate::error::Result<Self> {
        let subscriptions = Arc::new(SubscriptionStore::new());
        let path = dir.path().join("subscriptions.json");
        crate::extensibility::load_subscriptions(&path, &subscriptions)?;
        Ok(Self {
            subscriptions,
            registry_revision: Arc::new(Mutex::new(1)),
            notifications: Arc::new(Mutex::new(VecDeque::new())),
            notification_broadcast: Arc::new(Mutex::new(None)),
            subscriptions_path: Some(path),
            #[cfg(feature = "persist-store")]
            subscriptions_store: None,
        })
    }

    /// Create runtime with product-os-store backed subscriptions.
    #[cfg(feature = "persist-store")]
    pub fn with_persist_store(
        backend: Arc<crate::extensibility::PersistStore>,
    ) -> crate::error::Result<Self> {
        let subscriptions = Arc::new(SubscriptionStore::new());
        crate::extensibility::store_persist::load_subscriptions_from_store(
            backend.as_ref(),
            &subscriptions,
        )?;
        Ok(Self {
            subscriptions,
            registry_revision: Arc::new(Mutex::new(1)),
            notifications: Arc::new(Mutex::new(VecDeque::new())),
            notification_broadcast: Arc::new(Mutex::new(None)),
            subscriptions_path: None,
            subscriptions_store: Some(backend),
        })
    }

    /// Wire a broadcast channel for proactive HTTP SSE delivery.
    pub fn set_notification_broadcast(&self, tx: broadcast::Sender<String>) {
        if let Ok(mut g) = self.notification_broadcast.lock() {
            *g = Some(tx);
        }
    }

    fn publish_notification(&self, envelope: &Value) {
        if let Ok(guard) = self.notification_broadcast.lock() {
            if let Some(tx) = guard.as_ref() {
                if let Ok(data) = serde_json::to_string(envelope) {
                    let _ = tx.send(data);
                }
            }
        }
    }

    fn persist_subscriptions(&self) {
        if let Some(path) = &self.subscriptions_path {
            let _ = crate::extensibility::save_subscriptions(path, &self.subscriptions);
        }
        #[cfg(feature = "persist-store")]
        if let Some(store) = &self.subscriptions_store {
            let _ = crate::extensibility::store_persist::save_subscriptions_to_store(
                store,
                &self.subscriptions,
            );
        }
    }

    /// Subscribe and optionally persist.
    pub fn subscribe(&self, uri: impl Into<String>) -> String {
        let id = self.subscriptions.subscribe(uri);
        self.persist_subscriptions();
        id
    }

    /// Unsubscribe and optionally persist.
    pub fn unsubscribe(&self, subscription_id: &str) -> bool {
        let ok = self.subscriptions.unsubscribe(subscription_id);
        if ok {
            self.persist_subscriptions();
        }
        ok
    }

    /// Current registry revision.
    pub fn revision(&self) -> u64 {
        self.registry_revision.lock().map(|g| *g).unwrap_or(0)
    }

    /// Bump revision after registry changes (invalidates cached lists).
    pub fn bump_revision(&self) {
        if let Ok(mut g) = self.registry_revision.lock() {
            *g += 1;
        }
        self.enqueue_notification("notifications/tools/list_changed", None);
    }

    /// Set the initial registry revision without notifying clients.
    pub fn initialize_revision(&self, revision: u64) {
        if let Ok(mut g) = self.registry_revision.lock() {
            *g = revision;
        }
    }

    /// Cache metadata for list endpoints.
    pub fn cache_metadata(&self) -> CacheMetadata {
        CacheMetadata {
            registry_revision: self.revision(),
            ttl_secs: Some(60),
        }
    }

    /// Queue an outbound protocol notification.
    pub fn enqueue_notification(&self, method: impl Into<String>, params: Option<Value>) {
        let notification = QueuedNotification {
            method: method.into(),
            params,
        };
        let envelope = product_os_jsonrpc::notification(
            notification.method.clone(),
            notification.params.clone(),
        );
        if let Ok(mut g) = self.notifications.lock() {
            g.push_back(notification);
        }
        self.publish_notification(&envelope);
    }

    /// Drain all pending outbound notifications.
    pub fn drain_notifications(&self) -> Vec<QueuedNotification> {
        self.notifications
            .lock()
            .map(|mut g| g.drain(..).collect())
            .unwrap_or_default()
    }

    /// Drain queued notifications as JSON-RPC envelopes.
    pub fn drain_notification_envelopes(&self) -> Vec<serde_json::Value> {
        self.drain_notifications()
            .into_iter()
            .map(|n| product_os_jsonrpc::notification(n.method, n.params))
            .collect()
    }
}

impl Default for ExtensionRuntime {
    fn default() -> Self {
        Self {
            subscriptions: Arc::new(SubscriptionStore::new()),
            registry_revision: Arc::new(Mutex::new(0)),
            notifications: Arc::new(Mutex::new(VecDeque::new())),
            notification_broadcast: Arc::new(Mutex::new(None)),
            subscriptions_path: None,
            #[cfg(feature = "persist-store")]
            subscriptions_store: None,
        }
    }
}
