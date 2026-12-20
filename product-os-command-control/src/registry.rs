//! Node registry module
//!
//! Manages the registry of Product OS nodes in the cluster, including
//! node information, capabilities, services, and features.

use core::str::FromStr;
use std::prelude::v1::*;

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::sync::Arc;

use product_os_capabilities::{Features, ServiceError, Services, What};
use product_os_log_trace::LogTrace;
use product_os_security::{
    certificates::Certificates, AsByteVector, MlKemKeyStore, RandomGenerator,
    RandomGeneratorTemplate, SeedableRng, StdRng, RNG,
};
use product_os_store::ProductOSKeyValueStore;

use chrono::{DateTime, Utc};
use parking_lot::Mutex;
use product_os_request::Uri;

/// Represents a single server instance (node) in the Product OS cluster.
///
/// Each node has a unique identifier, machine ID, URI, and tracks its own
/// capabilities, services, features, and failure count.
#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Node {
    id: uuid::Uuid,
    machine_id: String,

    uri: String,
    process_id: u32,

    certificate: Vec<u8>,

    capabilities: Vec<String>,
    services: Services,
    features: Features,

    failures: u8,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
}

impl AsByteVector for &Node {
    fn as_byte_vector(&self) -> Vec<u8> {
        let mut bytes = vec![];

        bytes.extend_from_slice(self.id.as_bytes());
        bytes.extend_from_slice(self.machine_id.as_bytes());
        bytes.extend_from_slice(self.uri.as_bytes());
        bytes.extend_from_slice(&self.certificate);
        bytes.extend_from_slice(&[self.failures]);
        bytes.extend_from_slice(self.created_at.to_string().as_bytes());
        bytes.extend_from_slice(self.updated_at.to_string().as_bytes());

        bytes
    }
}

impl Node {
    /// Creates a new `Node` instance with the given configuration and certificates.
    ///
    /// Generates a unique UUID, retrieves the machine ID, and initialises
    /// the node with the configured URL address.
    ///
    /// # Panics
    ///
    /// Panics if the machine UID cannot be retrieved or if the configured
    /// URL address is not a valid URI.
    pub fn new(config: &crate::config::CommandControl, certificates: Certificates) -> Self {
        let machine_uid = match machine_uid::get() {
            Ok(uid) => uid,
            Err(e) => panic!("Unable to generate machine id: {}", e),
        };

        Self {
            id: uuid::Uuid::new_v4(),
            uri: Uri::from_str(config.url_address.as_str())
                .unwrap()
                .to_string(),
            process_id: std::process::id(),
            machine_id: product_os_security::create_string_hash(machine_uid.as_str()),
            certificate: certificates.certificates.first().unwrap().to_owned(),
            capabilities: Vec::new(),
            services: Services::new(),
            features: Features::new(),
            failures: 0,
            created_at: Utc::now(),
            updated_at: Utc::now(),
        }
    }

    /// Creates a new `Node` instance with the given configuration and certificates.
    #[deprecated(
        since = "0.0.28",
        note = "Renamed to Node::new() to follow Rust conventions"
    )]
    pub fn default(config: &crate::config::CommandControl, certificates: Certificates) -> Self {
        Self::new(config, certificates)
    }

    /// Returns the unique identifier for this node as a string.
    pub fn get_identifier(&self) -> String {
        self.id.to_string()
    }

    /// Returns the URI protocol scheme (e.g., "https") for this node.
    ///
    /// Returns an empty string if the URI has no scheme.
    #[deprecated(
        since = "0.0.28",
        note = "Use try_get_protocol() to avoid potential panics"
    )]
    pub fn get_protocol(&self) -> String {
        let uri = Uri::from_str(self.uri.as_str()).unwrap();
        match uri.scheme() {
            None => String::new(),
            Some(s) => s.to_string(),
        }
    }

    /// Returns the URI protocol scheme (e.g., "https") for this node, or `None` if the URI is invalid.
    pub fn try_get_protocol(&self) -> Option<String> {
        Uri::from_str(self.uri.as_str())
            .ok()
            .and_then(|uri| uri.scheme().map(|s| s.to_string()))
    }

    /// Returns the parsed URI address for this node.
    ///
    /// # Panics
    ///
    /// Panics if the stored URI string is not valid. This should not happen
    /// if the node was constructed via `Node::new()`.
    #[deprecated(
        since = "0.0.28",
        note = "Use try_get_address() to avoid potential panics"
    )]
    pub fn get_address(&self) -> Uri {
        Uri::from_str(self.uri.as_str()).unwrap()
    }

    /// Returns the parsed URI address for this node, or `None` if the URI is invalid.
    pub fn try_get_address(&self) -> Option<Uri> {
        Uri::from_str(self.uri.as_str()).ok()
    }

    /// Returns the OS process ID of this node.
    pub fn get_process_id(&self) -> u32 {
        self.process_id
    }

    /// Returns a copy of the certificate bytes for this node.
    pub fn get_certificate(&self) -> Vec<u8> {
        self.certificate.to_owned()
    }

    /// Returns the current failure count for this node.
    pub fn get_failures(&self) -> u8 {
        self.failures
    }

    /// Returns a reference to this node's registered features.
    pub fn get_features(&self) -> &Features {
        &self.features
    }

    /// Returns a reference to this node's registered services.
    pub fn get_services(&self) -> &Services {
        &self.services
    }

    /// Tests whether this node matches a single selector/value pair.
    ///
    /// Supported selectors:
    /// - `"feature"` - checks if the node has the named feature
    /// - `"capability"` - checks if the node has the named capability (empty capabilities match nothing)
    /// - `"service.kind"` - checks if the node has a service of the given kind
    /// - `"service.enabled"` - checks if all services match the enabled state
    /// - `"service.active"` - checks if all services match the active state
    pub fn match_node(&self, selector: &str, search_value: &str) -> bool {
        match selector {
            "feature" => self.features.get(search_value).is_some(),
            "capability" => self.capabilities.contains(&search_value.to_string()),
            "service.kind" => self.services.find(search_value).is_some(),
            "service.enabled" => self
                .services
                .list()
                .all(|(_, service)| service.enabled.to_string() == search_value),
            "service.active" => self
                .services
                .list()
                .all(|(_, service)| service.active.to_string() == search_value),
            _ => true,
        }
    }

    /// Tests whether this node matches all selector/value pairs in the query.
    ///
    /// Returns `true` only if every entry in the query matches.
    /// An empty query always matches.
    pub fn match_node_query(&self, query: &BTreeMap<&str, &str>) -> bool {
        query
            .iter()
            .all(|(selector, value)| self.match_node(selector, value))
    }

    /// Returns the timestamp when this node was created.
    pub fn get_created_at(&self) -> DateTime<Utc> {
        self.created_at
    }

    /// Returns the timestamp when this node was last updated.
    pub fn get_last_updated_at(&self) -> DateTime<Utc> {
        self.updated_at
    }
}

/// Manages the collection of known nodes in the Product OS cluster.
///
/// The registry tracks the local node ("me"), remote nodes discovered
/// from the key-value store, and cryptographic key sessions for
/// authenticated communication.
pub struct Registry {
    me: Node,
    nodes: BTreeMap<String, Node>,
    key_store: MlKemKeyStore,

    store: Arc<ProductOSKeyValueStore>,

    log_trace: LogTrace,

    max_failures: u8,
}

impl Registry {
    /// Creates a new registry with the given configuration and certificates.
    ///
    /// Initialises the local node and an empty set of remote nodes.
    pub fn new(
        config: &crate::config::CommandControl,
        key_value_store: Arc<ProductOSKeyValueStore>,
        certificates: Certificates,
        log_trace: LogTrace,
    ) -> Self {
        let me = Node::new(config, certificates);

        Registry {
            me,
            nodes: BTreeMap::new(),
            key_store: MlKemKeyStore::new(),
            store: key_value_store,
            log_trace,
            max_failures: config.max_failures,
        }
    }

    pub fn set_log_trace(&mut self, log_trace: LogTrace) {
        self.log_trace = log_trace;
    }

    /// Returns the maximum number of failures before a node is removed.
    pub fn get_max_failures(&self) -> u8 {
        self.max_failures
    }

    async fn upsert_me_remote(&mut self) -> Result<(), &'static str> {
        let serialized = match serde_json::to_string(&self.me) {
            Ok(value) => value,
            Err(_) => {
                crate::events::emit_registry_failed(
                    &self.log_trace,
                    "upsert_self",
                    "node_encode_failed",
                );
                return Err("node_encode_failed");
            }
        };
        match self
            .store
            .group_set(self.me.id.to_string().as_str(), &serialized)
        {
            Ok(()) => Ok(()),
            Err(error) => {
                self.report_store_failure("upsert_self", "registry_write", &error);
                Err("registry_write_failed")
            }
        }
    }

    async fn upsert_node_remote(&mut self, node: &Node) {
        let serialized = match serde_json::to_string(node) {
            Ok(value) => value,
            Err(_) => {
                crate::events::emit_registry_failed(
                    &self.log_trace,
                    "upsert_node",
                    "node_encode_failed",
                );
                return;
            }
        };
        if let Err(error) = self
            .store
            .group_set(node.id.to_string().as_str(), &serialized)
        {
            self.report_store_failure("upsert_node", "registry_write", &error);
        }
    }

    fn report_store_failure(
        &self,
        operation: &'static str,
        stage: &'static str,
        error: &product_os_store::ProductOSStoreError,
    ) {
        let detail = error.diagnostic_detail();
        crate::events::emit_registry_detail(&self.log_trace, operation, detail.0, detail.1, stage);
    }

    async fn remove_node_remote(&mut self, identifier: &str) {
        if let Err(error) = self.store.group_remove(identifier) {
            self.report_store_failure("remove_node", "registry_delete", &error);
        }
    }

    async fn get_node_remote(&mut self, id: &str) -> Option<Node> {
        match self.store.group_get(id) {
            Ok(value) => decode_remote_node(&self.log_trace, "get_node", &value),
            Err(error) => {
                self.report_store_failure("get_node", "registry_read", &error);
                None
            }
        }
    }

    /// Checks if the local node still exists in the remote store.
    ///
    /// Returns `Some` reference to self if the remote node matches,
    /// `None` if the node was lost or has a mismatched ID.
    pub async fn check_me_remote(&mut self) -> Option<&Node> {
        let id = self.me.id.to_string();

        match self.get_node_remote(id.as_str()).await {
            Some(node) => {
                if node.id != self.me.id {
                    None
                } else {
                    Some(&self.me)
                }
            }
            None => None,
        }
    }

    /// Returns a reference to the local node.
    pub fn get_me(&self) -> &Node {
        &self.me
    }

    /// Persists the local node's current state and reports its timed outcome.
    pub async fn update_me(&mut self) {
        self.update_me_with_operation("registry_update").await;
    }

    /// Persists the local node and reports the observed lifecycle outcome.
    pub(crate) async fn update_me_with_operation(&mut self, operation: &'static str) {
        let started = std::time::Instant::now();
        match self.upsert_me_remote().await {
            Ok(()) => crate::events::emit_completed_with_duration(
                &self.log_trace,
                operation,
                started.elapsed(),
            ),
            Err(reason) => crate::events::emit_failed_with_duration(
                &self.log_trace,
                operation,
                reason,
                None,
                started.elapsed(),
            ),
        }
    }

    /// Updates the local node's failure status and returns whether the node is still alive.
    ///
    /// If `success` is `true`, resets the failure counter. If `false`, increments it.
    /// Returns `false` (dead) when the failure count reaches `max_failures`.
    pub fn update_me_status(&mut self, success: bool) -> bool {
        let failures = if success { 0 } else { self.me.failures + 1 };

        if failures < self.max_failures {
            self.me.failures = failures;
            self.me.updated_at = Utc::now();

            true
        } else {
            false
        }
    }

    /// Updates a remote node's pulse status and returns whether the node is still alive.
    ///
    /// Fetches the node from the remote store, updates its failure count,
    /// and removes it if the failure threshold is exceeded.
    pub async fn update_pulse_status(&mut self, id: &str, success: bool) -> bool {
        match self.get_node_remote(id).await {
            Some(mut node) => {
                let failures = if success { 0 } else { node.failures + 1 };

                if failures < self.max_failures {
                    node.failures = failures;
                    node.updated_at = Utc::now();

                    self.upsert_node_remote(&node).await;
                    self.nodes.insert(node.id.to_string(), node);

                    true
                } else {
                    self.remove_node(node.id.to_string().as_str()).await;

                    false
                }
            }
            None => false,
        }
    }

    /// Inserts or updates a node in the local registry (not persisted to remote store).
    pub fn upsert_node_local(&mut self, identifier: String, mut node: Node) {
        let _ = node.features.setup_router();
        self.nodes.insert(identifier, node);
    }

    /// Finds all nodes matching the given query, optionally excluding the local node.
    pub fn find_nodes(
        &self,
        query: BTreeMap<&str, &str>,
        exclude_me: bool,
    ) -> BTreeMap<String, &Node> {
        let mut result = BTreeMap::new();
        let me = self.me.id.to_string();

        for (id, node) in &self.nodes {
            if (!exclude_me || !me.eq(id)) && node.match_node_query(&query) {
                result.insert(id.to_string(), node);
            }
        }

        result
    }

    /// Returns a reference to the node with the given ID, if present in the local registry.
    pub fn get_node(&self, id: &str) -> Option<&Node> {
        self.nodes.get(id)
    }

    /// Returns a map of nodes, optionally skipping the first `skip` entries and excluding the local node.
    pub fn get_nodes(&self, skip: u8, exclude_me: bool) -> BTreeMap<String, &Node> {
        let me = self.me.id.to_string();

        self.nodes
            .iter()
            .filter(|(id, _)| !exclude_me || !me.eq(*id))
            .skip(skip as usize)
            .map(|(id, node)| (id.to_string(), node))
            .collect()
    }

    /// Returns certificate bytes for nodes, optionally skipping entries and excluding the local node.
    #[deprecated(
        since = "0.0.28",
        note = "Use get_nodes_raw_certificates instead, which has identical behavior"
    )]
    pub fn get_nodes_certificates(&self, skip: u8, exclude_me: bool) -> Vec<Vec<u8>> {
        self.get_nodes_raw_certificates(skip, exclude_me)
    }

    /// Returns raw certificate bytes for nodes, optionally skipping entries and excluding the local node.
    pub fn get_nodes_raw_certificates(&self, skip: u8, exclude_me: bool) -> Vec<Vec<u8>> {
        let me = self.me.id.to_string();

        self.nodes
            .iter()
            .filter(|(id, _)| !exclude_me || !me.eq(*id))
            .skip(skip as usize)
            .map(|(_, node)| node.get_certificate())
            .collect()
    }

    /// Returns a map of node endpoints (URI + optional key), skipping entries and optionally excluding the local node.
    pub fn get_nodes_endpoints(
        &self,
        skip: u8,
        exclude_me: bool,
    ) -> BTreeMap<String, (Uri, Option<Vec<u8>>)> {
        let me = self.me.id.to_string();

        #[allow(deprecated)]
        self.nodes
            .iter()
            .filter(|(id, _)| !exclude_me || !me.eq(*id))
            .skip(skip as usize)
            .map(|(id, node)| {
                let address = node.get_address();
                let key = self.get_key(id);
                (id.to_string(), (address, key))
            })
            .collect()
    }

    /// Removes a node from both the local registry and the remote store.
    pub async fn remove_node(&mut self, identifier: &str) -> Option<Node> {
        match self.nodes.remove(identifier) {
            Some(node) => {
                self.remove_node_remote(node.id.to_string().as_str()).await;
                Some(node)
            }
            None => None,
        }
    }

    /// Picks a random node from those matching the query.
    pub fn pick_node(&self, query: BTreeMap<&str, &str>) -> Option<&Node> {
        let eligible_nodes: Vec<&Node> = self.find_nodes(query, false).values().copied().collect();
        let select = RandomGenerator::new(Some(RNG::Std(StdRng::from_entropy())))
            .get_random_usize(0, eligible_nodes.len());

        eligible_nodes.get(select).copied()
    }

    /// Picks a random node that has the specified capability.
    pub fn pick_node_for_capability(&self, capability: &str) -> Option<&Node> {
        let mut query = BTreeMap::new();
        query.insert("capability", capability);
        self.pick_node(query)
    }

    /// Registers a feature on the local node and updates the remote store.
    pub async fn add_feature(
        &mut self,
        feature: Arc<dyn product_os_capabilities::Feature>,
        base_path: String,
        router: &mut product_os_routing::backend::ProductOSRouter,
    ) {
        let _ = self.me.features.add(feature, base_path, router).await;
        self.update_me().await;
    }

    /// Registers a mutable feature on the local node and updates the remote store.
    pub async fn add_feature_mut(
        &mut self,
        feature: Arc<Mutex<dyn product_os_capabilities::Feature>>,
        base_path: String,
        router: &mut product_os_routing::backend::ProductOSRouter,
    ) {
        let _ = self.me.features.add_mut(feature, base_path, router).await;
        self.update_me().await;
    }

    /// Picks a random node that has the specified feature.
    pub fn pick_node_for_feature(&self, feature: &str) -> Option<&Node> {
        let mut query = BTreeMap::new();
        query.insert("feature", feature);
        self.pick_node(query)
    }

    /// Removes a feature from the local node and updates the remote store.
    pub async fn remove_feature(&mut self, identifier: &str) {
        let _ = self.me.features.remove(identifier);
        self.update_me().await;
    }

    /// Registers a service on the local node and updates the remote store.
    pub async fn add_service(&mut self, service: Arc<dyn product_os_capabilities::Service>) {
        self.me.services.add(service).await;
        self.update_me().await;
    }

    /// Registers a mutable service on the local node and updates the remote store.
    pub async fn add_service_mut(
        &mut self,
        service: Arc<Mutex<dyn product_os_capabilities::Service>>,
    ) {
        let _ = self.me.services.add_mut(service).await;
        self.update_me().await;
    }

    /// Sets the active status of a service on the local node and updates the remote store.
    pub async fn set_service_active(&mut self, identifier: String, status: bool) {
        let id = identifier.as_str();
        match self.me.services.get_mut(id) {
            None => (),
            Some(s) => {
                s.active = status;
                self.update_me().await;
            }
        }
    }

    /// Removes a service from the local node and updates the remote store.
    pub async fn remove_service(&mut self, identifier: &str) {
        self.me.services.remove(identifier);
        self.update_me().await;
    }

    /// Removes all inactive services matching the query and updates the remote store.
    pub async fn remove_inactive_services(&mut self, query: BTreeMap<&str, &str>) {
        let mut matches = Vec::new();

        for (identifier, _) in self.find_nodes(query, true) {
            matches.push(identifier.to_owned());
        }

        for identifier in &matches {
            self.remove_service(identifier).await;
        }

        if !matches.is_empty() {
            self.update_me().await
        };
    }

    /// Starts all registered services on the local node.
    pub async fn start_services(&mut self) -> Result<(), ()> {
        for (_, service) in self.me.services.list_mut() {
            match service.start().await {
                Ok(_) => {}
                Err(_) => return Err(()),
            }
        }

        Ok(())
    }

    /// Starts the service with the given identifier on the local node.
    pub async fn start_service(&mut self, identifier: &str) -> Result<(), ()> {
        #[cfg(feature = "distributed-tracing")]
        let span = {
            static DESCRIPTOR: product_os_log_trace::spans::SpanDescriptor =
                product_os_log_trace::spans::SpanDescriptor::new(
                    "product_os.command_control.start_service",
                    product_os_log_trace::spans::SpanKind::Internal,
                    &[],
                );
            product_os_log_trace::opentelemetry::start_span(&DESCRIPTOR)
        };
        let operation = async {
            match self.me.services.get_mut(identifier) {
                None => Err(()),
                Some(s) => s.start().await,
            }
        };
        #[cfg(feature = "distributed-tracing")]
        let operation = span.instrument_result(operation);
        operation.await
    }

    /// Stops the service with the given identifier on the local node.
    pub async fn stop_service(&mut self, identifier: &str) -> Result<(), ()> {
        match self.me.services.get_mut(identifier) {
            None => Err(()),
            Some(s) => s.stop().await,
        }
    }

    /// Restarts the service with the given identifier on the local node.
    pub async fn restart_service(&mut self, identifier: &str) -> Result<(), ()> {
        match self.me.services.get_mut(identifier) {
            None => Err(()),
            Some(s) => s.restart().await,
        }
    }

    /// Calls a service action with the given input on the local node.
    pub async fn call_service(
        &mut self,
        identifier: &str,
        action: &What,
        input: &Option<serde_json::Value>,
    ) -> Result<Option<serde_json::Value>, ServiceError> {
        #[cfg(feature = "distributed-tracing")]
        let span = {
            static DESCRIPTOR: product_os_log_trace::spans::SpanDescriptor =
                product_os_log_trace::spans::SpanDescriptor::new(
                    "product_os.command_control.call_service",
                    product_os_log_trace::spans::SpanKind::Internal,
                    &[],
                );
            product_os_log_trace::opentelemetry::start_span(&DESCRIPTOR)
        };
        let operation = async {
            match self.me.services.get_mut(identifier) {
                None => Err(ServiceError::GenericError(format!(
                    "Service {} not found",
                    identifier
                ))),
                Some(s) => s.call(action, input).await,
            }
        };
        #[cfg(feature = "distributed-tracing")]
        let operation = span.instrument_result(operation);
        operation.await
    }

    /// Discovers nodes from the remote key-value store and imports them into the local registry.
    pub async fn discover_nodes(&mut self) {
        let started = std::time::Instant::now();
        let mut nodes = BTreeMap::new();
        let mut discovered_count = 0_u64;
        let mut skipped_count = 0_u64;
        let mut error_count = 0_u64;
        let mut stage = "registry_scan";

        match self.store.group_find(None) {
            Ok(ns) => {
                nodes = ns;
            }
            Err(error) => {
                self.report_store_failure("discover_nodes", "registry_read", &error);
                error_count = error_count.saturating_add(1);
                stage = "registry_read";
            }
        }

        for (id, node) in nodes {
            match serde_json::from_str(node.as_str()) {
                Ok(n) => {
                    let mut node: Node = n;
                    if node.features.setup_router().is_err() {
                        crate::events::emit_registry_failed(
                            &self.log_trace,
                            "discover_nodes",
                            "node_routes_invalid",
                        );
                        skipped_count = skipped_count.saturating_add(1);
                        error_count = error_count.saturating_add(1);
                        stage = "node_import";
                        continue;
                    }
                    self.upsert_node_local(node.id.to_string(), node);
                    discovered_count = discovered_count.saturating_add(1);
                }
                Err(_) => {
                    crate::events::emit_registry_failed(
                        &self.log_trace,
                        "discover_nodes",
                        "stored_node_decode_failed",
                    );
                    self.remove_node_remote(id.as_str()).await;
                    skipped_count = skipped_count.saturating_add(1);
                    error_count = error_count.saturating_add(1);
                    stage = "node_import";
                }
            }
        }

        crate::events::emit_discovery_summary(
            &self.log_trace,
            discovered_count,
            skipped_count,
            error_count,
            stage,
            started.elapsed(),
        );
    }

    /// Returns the cryptographic key associated with the given node identifier.
    pub fn get_key(&self, identifier: &str) -> Option<Vec<u8>> {
        self.key_store.get_key(identifier).map(|k| k.to_vec())
    }

    /// Creates an ML-KEM-768 session and returns its ID and encapsulation key.
    pub fn create_key_session(
        &mut self,
    ) -> Result<(String, Vec<u8>), product_os_security::KeyError> {
        self.key_store.create_session()
    }

    /// Decapsulates an ML-KEM-768 response and stores the derived channel key.
    pub fn decapsulate_key(
        &mut self,
        session_identifier: &str,
        ciphertext: &[u8],
        association: String,
    ) -> Result<(), product_os_security::KeyError> {
        self.key_store
            .decapsulate_key(session_identifier, ciphertext, association)
    }

    /// Encapsulates to an ML-KEM-768 peer and stores the derived channel key.
    pub fn encapsulate_key(
        &mut self,
        peer_public_key: &[u8],
        association: String,
    ) -> Result<Vec<u8>, product_os_security::KeyError> {
        self.key_store.encapsulate_key(peer_public_key, association)
    }
}

fn decode_remote_node(
    log_trace: &product_os_log_trace::LogTrace,
    operation: &'static str,
    value: &str,
) -> Option<Node> {
    let mut node: Node = match serde_json::from_str(value) {
        Ok(node) => node,
        Err(_) => {
            crate::events::emit_registry_failed(log_trace, operation, "stored_node_decode_failed");
            return None;
        }
    };
    if node.features.setup_router().is_err() {
        crate::events::emit_registry_failed(log_trace, operation, "node_routes_invalid");
        return None;
    }
    Some(node)
}

#[cfg(test)]
mod logging_tests {
    use super::*;
    use product_os_log_trace::{EmitError, Event, EventHook, FieldValue};
    struct Capture(std::sync::Mutex<Vec<String>>);
    impl EventHook for Capture {
        fn emit(&self, event: &Event<'_>) -> Result<(), EmitError> {
            event.validate().unwrap();
            for field in event.fields {
                if field.key == "reason" {
                    if let FieldValue::Code(reason) = field.value {
                        self.0.lock().unwrap().push(reason.into());
                    }
                }
            }
            Ok(())
        }
    }
    #[test]
    fn diagnostics_corrupt_stored_node_returns_none_instead_of_panicking() {
        let capture = Box::leak(Box::new(Capture(std::sync::Mutex::new(Vec::new()))));
        let trace = LogTrace::from_static(capture);
        assert!(decode_remote_node(&trace, "get_node", "{PRIVATE_CORRUPT_NODE").is_none());
        assert_eq!(&*capture.0.lock().unwrap(), &["stored_node_decode_failed"]);
    }
}
