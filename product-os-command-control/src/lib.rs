//! # Product OS Command and Control
//!
//! This crate provides a distributed command and control system for coordinating
//! multiple Product OS server instances. It enables secure communication, service
//! discovery, and workload distribution across a cluster of nodes.
//!
//! ## Features
//!
//! - **Secure Communication**: Authentication framework using ML-KEM-768 key encapsulation
//! - **Service Discovery**: Automatic node registration and discovery
//! - **Load Balancing**: Smart routing to available nodes based on capabilities
//! - **Health Monitoring**: Pulse checks and automatic failure detection
//! - **Feature Management**: Dynamic feature and service registration
//!
//! ## Basic Usage
//!
//! ```no_run
//! use product_os_command_control::ProductOSController;
//! use product_os_command_control::CommandControl;
//! use product_os_security::certificates::Certificates;
//!
//! # async fn example() {
//! let config = CommandControl::default();
//! let certs = Certificates::new_self_signed(
//!     vec![("CN".to_string(), "localhost".to_string())],
//!     None, None, None, None, None,
//! );
//!
//! let controller = ProductOSController::new(
//!     config,
//!     certs,
//!     None, // Optional key-value store
//!     #[cfg(feature = "relational_store")]
//!     None, // Optional relational store
//! );
//!
//! let registry = controller.get_registry();
//! let my_node = registry.get_me();
//! println!("Node ID: {}", my_node.get_identifier());
//! # }
//! ```
//!
//! ## Architecture
//!
//! The command and control system consists of several key components:
//!
//! - **ProductOSController**: Main coordinator that manages nodes and services
//! - **Registry**: Tracks available nodes and their capabilities
//! - **Node**: Represents a single server instance in the cluster
//! - **Commands**: Structured way to send instructions to remote nodes
//!
//! ## Security
//!
//! All node-to-node communication is secured using:
//! - TLS/SSL certificates for transport security
//! - ML-KEM-768 key encapsulation for establishing shared secrets
//! - Message authentication using HMAC
//!
//! ## Cargo Features
//!
//! | Feature | Default | Description |
//! |---------|---------|-------------|
//! | `std_base` | Yes | Std support with core Product OS dependencies |
//! | `framework_axum` | No | Axum HTTP framework |
//! | `framework_flow` | Yes | Flow HTTP framework |
//! | `pathway-service` | Yes | Pathway service execution for Flow |
//! | `tower-service` | No | Tower service execution for Flow |
//! | `monitor` | Yes | Monitoring via `product-os-monitoring` |
//! | `tokio` | No | Tokio async executor |
//! | `distributed` | No | Distributed node discovery (placeholder) |
//! | `relational_store` | No | Base relational store support |
//! | `postgres_store` | No | PostgreSQL relational store |
//! | `sqlite_store` | No | SQLite relational store |
//! | `redis_key_value_store` | No | Redis key-value store |
//! | `memory_key_value_store` | No | In-memory key-value store |
//! | `file_key_value_store` | No | File-based key-value store |
//! | `redis_queue_store` | No | Redis queue store |
//! | `memory_queue_store` | No | In-memory queue store |

#![no_std]
#![warn(rust_2018_idioms)]
#![warn(clippy::all)]
#![allow(clippy::module_name_repetitions)]
#![allow(clippy::must_use_candidate)]
#![allow(clippy::too_many_arguments)]
#![allow(clippy::missing_errors_doc)]
#![allow(clippy::missing_panics_doc)]
#![allow(missing_docs)]
#![allow(ambiguous_glob_imports)]
#![allow(ambiguous_panic_imports)]

extern crate no_std_compat as std;

use std::prelude::v1::*;

mod config;
pub use config::CommandControl;

pub mod authentication;
pub mod commands;
pub mod events;
#[cfg(feature = "monitor")]
pub mod monitor_health;
mod registry;

use std::collections::BTreeMap;

use parking_lot::Mutex;
#[cfg(feature = "distributed")]
use parking_lot::MutexGuard;
#[cfg(not(feature = "relational_store"))]
use product_os_store::{KeyValueKind, KeyValueStore};
#[cfg(feature = "relational_store")]
use product_os_store::{KeyValueKind, KeyValueStore, RelationalKind, RelationalStore};
use std::sync::Arc;

use std::str::FromStr;
use std::time::Duration;

pub use product_os_request::Method;
use product_os_request::{ProductOSClient, ProductOSResponse};
pub use registry::Node;

/// Constant for the "true" string used in query maps.
const ENABLED_STR: &str = "true";

/// Main controller for managing a distributed command and control system.
///
/// `ProductOSController` is the primary interface for coordinating multiple
/// Product OS server instances. It handles node discovery, service management,
/// secure communication, and workload distribution.
///
/// # Examples
///
/// ```no_run
/// use product_os_command_control::ProductOSController;
/// use product_os_command_control::CommandControl;
/// use product_os_security::certificates::Certificates;
///
/// let config = CommandControl::default();
/// let certs = Certificates::new_self_signed(
///     vec![("CN".to_string(), "localhost".to_string())],
///     None, None, None, None, None,
/// );
///
/// let controller = ProductOSController::new(
///     config,
///     certs,
///     None,
///     #[cfg(feature = "relational_store")]
///     None,
/// );
/// ```
pub struct ProductOSController {
    command_control: crate::config::CommandControl,

    certificates: product_os_security::certificates::Certificates,

    max_servers: u8,

    registry: registry::Registry,

    pulse_check: bool,
    pulse_check_cron: String,

    #[cfg(feature = "monitor")]
    monitor: bool,
    #[cfg(feature = "monitor")]
    monitor_cron: String,
    #[cfg(feature = "monitor")]
    monitor_health_policy: Option<monitor_health::MonitorHealthPolicy>,

    requester: product_os_request::ProductOSRequester,
    client: product_os_request::ProductOSRequestClient,
    log_trace: product_os_log_trace::LogTrace,

    #[cfg(feature = "relational_store")]
    relational_store: Arc<product_os_store::ProductOSRelationalStore>,
    key_value_store: Arc<product_os_store::ProductOSKeyValueStore>,

    /// Optional callback invoked when the node loses its presence on the remote registry.
    /// If `None`, `std::process::exit(8)` is called instead (the legacy behavior).
    pub on_presence_lost: Option<Arc<dyn Fn() + Send + Sync>>,
}

impl ProductOSController {
    /// Creates a new `ProductOSController` instance.
    ///
    /// Initializes the command and control system with the provided configuration,
    /// certificates, and optional data stores.
    ///
    /// # Arguments
    ///
    /// * `command_control` - Command and control configuration
    /// * `certificates` - TLS/SSL certificates for secure communication
    /// * `key_value_store` - Optional key-value store for node registry persistence
    /// * `relational_store` - Optional relational database store (requires `relational_store` feature)
    pub fn new(
        command_control: crate::config::CommandControl,
        certificates: product_os_security::certificates::Certificates,
        key_value_store: Option<Arc<product_os_store::ProductOSKeyValueStore>>,
        #[cfg(feature = "relational_store")] relational_store: Option<
            Arc<product_os_store::ProductOSRelationalStore>,
        >,
    ) -> Self {
        let key_value_store: Arc<product_os_store::ProductOSKeyValueStore> = key_value_store
            .unwrap_or_else(|| {
                Arc::new(
                    product_os_store::ProductOSKeyValueStore::try_new(&KeyValueStore {
                        enabled: false,
                        kind: KeyValueKind::Sink,
                        host: "".to_string(),
                        port: 0,
                        secure: false,
                        db_number: 0,
                        db_name: None,
                        username: None,
                        password: None,
                        pool_size: 0,
                        default_limit: 0,
                        default_offset: 0,
                        prefix: None,
                    })
                    .expect("Sink key-value store creation should not fail"),
                )
            });

        #[cfg(feature = "relational_store")]
        let relational_store: Arc<product_os_store::ProductOSRelationalStore> = relational_store
            .unwrap_or_else(|| {
                Arc::new(
                    product_os_store::ProductOSRelationalStore::try_new(&RelationalStore {
                        enabled: false,
                        kind: RelationalKind::Sink,
                        host: "".to_string(),
                        port: 0,
                        secure: false,
                        db_name: "".to_string(),
                        username: None,
                        password: None,
                        pool_size: 0,
                        default_limit: 0,
                        default_offset: 0,
                        prefix: None,
                        connection_url: None,
                    })
                    .expect("Sink relational store creation should not fail"),
                )
            });

        let log_trace = product_os_log_trace::LogTrace::noop();
        let registry = registry::Registry::new(
            &command_control,
            key_value_store.clone(),
            certificates.to_owned(),
            log_trace.clone(),
        );

        let mut requester = product_os_request::ProductOSRequester::new();
        requester.set_log_trace(log_trace.clone());
        requester.add_header(
            "x-product-os-command",
            registry.get_me().get_identifier().as_str(),
            false,
        );
        let mut request_client = product_os_request::ProductOSRequestClient::new();
        request_client.build(&requester);

        Self {
            certificates,

            max_servers: command_control.max_servers,

            pulse_check: command_control.pulse_check,
            pulse_check_cron: command_control.pulse_check_cron.clone(),

            #[cfg(feature = "monitor")]
            monitor: command_control.monitor,
            #[cfg(feature = "monitor")]
            monitor_cron: command_control.monitor_cron.clone(),
            #[cfg(feature = "monitor")]
            monitor_health_policy: None,

            command_control,

            #[cfg(feature = "relational_store")]
            relational_store,
            key_value_store,

            registry,

            requester,
            client: request_client,
            log_trace,

            on_presence_lost: None,
        }
    }

    /// Replaces the no-op event handler with one owned by the consuming application.
    pub fn set_log_trace(&mut self, log_trace: product_os_log_trace::LogTrace) {
        self.registry.set_log_trace(log_trace.clone());
        self.requester.set_log_trace(log_trace.clone());
        self.client.build(&self.requester);
        self.log_trace = log_trace;
    }

    /// Configure freshness and optional utilization thresholds for the monitor.
    /// Call this before starting the controller. Values are percent multiplied
    /// by 1000, and CPU utilization may exceed 100 percent.
    #[cfg(feature = "monitor")]
    pub fn set_monitor_health_policy(&mut self, policy: monitor_health::MonitorHealthPolicy) {
        self.monitor_health_policy = Some(policy);
    }

    /// Returns this controller configured with the consuming application's event handler.
    pub fn with_log_trace(mut self, log_trace: product_os_log_trace::LogTrace) -> Self {
        self.set_log_trace(log_trace);
        self
    }

    /// Returns a clone of the explicitly injected event handler.
    pub fn get_log_trace(&self) -> product_os_log_trace::LogTrace {
        self.log_trace.clone()
    }

    /// Returns a reference to the internal node registry.
    ///
    /// The registry contains information about all known nodes in the cluster,
    /// including their capabilities, services, and features.
    pub fn get_registry(&self) -> &registry::Registry {
        &self.registry
    }

    /// Discovers remote nodes and adds their certificates to the trusted set.
    pub async fn discover_nodes(&mut self) {
        self.registry.discover_nodes().await;

        for cert in self.registry.get_nodes_raw_certificates(0, true) {
            self.requester.add_trusted_certificate_der(cert);
        }

        self.client.build(&self.requester);
    }

    /// Returns the maximum number of servers this controller manages.
    pub fn get_max_servers(&self) -> u8 {
        self.max_servers
    }

    /// Inserts or updates a node in the local registry.
    pub fn upsert_node_local(&mut self, identifier: String, node: Node) {
        self.registry.upsert_node_local(identifier, node);
    }

    /// Returns the TLS certificate chain as a vector of byte slices.
    pub fn get_certificates(&self) -> Vec<&[u8]> {
        self.certificates
            .certificates
            .iter()
            .map(|cert| cert.as_slice())
            .collect()
    }

    /// Returns the TLS private key as a byte slice.
    pub fn get_private_key(&self) -> &[u8] {
        self.certificates.private.as_slice()
    }

    /// Returns the full certificates and private key structure.
    pub fn get_certificates_and_private_key(
        &self,
    ) -> product_os_security::certificates::Certificates {
        self.certificates.to_owned()
    }

    /// Validates that the given certificate matches one of the controller's certificates.
    pub fn validate_certificate(&self, certificate: &[u8]) -> bool {
        for cert in self.get_certificates() {
            if cert.eq(certificate) {
                return true;
            }
        }

        false
    }

    /// Validates a verification tag against the stored key for the given identifier.
    pub fn validate_verify_tag<T>(
        &self,
        query: Option<&BTreeMap<String, String>>,
        payload: Option<T>,
        headers: Option<&BTreeMap<String, String>>,
        verify_identifier: &str,
        verify_tag: &str,
    ) -> bool
    where
        T: product_os_security::AsByteVector,
    {
        let key = self.registry.get_key(verify_identifier);

        let (allowed, reason) = match key {
            Some(verify_key) => {
                let allowed = product_os_security::verify_auth_request(
                    query,
                    false,
                    payload,
                    headers,
                    &[
                        "x-product-os-verify",
                        "x-product-os-command",
                        "x-product-os-control",
                    ],
                    verify_tag,
                    Some(verify_key.as_slice()),
                );
                (
                    allowed,
                    if allowed {
                        "signature_valid"
                    } else {
                        "signature_invalid"
                    },
                )
            }
            None => (false, "verification_key_missing"),
        };
        events::emit_authentication(&self.log_trace, allowed, reason);
        allowed
    }

    /// Authenticates a command and control request using the verify identifier and tag.
    ///
    /// Returns `Ok(true)` if authentication succeeds, or an error if the keys are invalid.
    pub fn authenticate_command_control<T>(
        &self,
        query: Option<&BTreeMap<String, String>>,
        payload: Option<T>,
        headers: Option<&BTreeMap<String, String>>,
        verify_identifier: Option<&str>,
        verify_tag: Option<&str>,
    ) -> Result<bool, authentication::CommandControlAuthenticateError>
    where
        T: product_os_security::AsByteVector,
    {
        if let (Some(identifier), Some(tag)) = (verify_identifier, verify_tag) {
            if self.validate_verify_tag(query, payload, headers, identifier, tag) {
                Ok(true)
            } else {
                Err(authentication::CommandControlAuthenticateError {
                    error: authentication::CommandControlAuthenticateErrorState::KeyError(
                        "One of the keys provided was not valid".to_string(),
                    ),
                })
            }
        } else {
            events::emit_authentication(&self.log_trace, false, "verification_credentials_missing");
            Err(authentication::CommandControlAuthenticateError {
                error: authentication::CommandControlAuthenticateErrorState::KeyError(
                    "One of the keys provided was not valid".to_string(),
                ),
            })
        }
    }

    /// Searches for a node matching the query and prepares a command to send to it.
    pub fn search_and_prepare_command(
        &self,
        query: BTreeMap<&str, &str>,
        module: String,
        instruction: String,
        data: Option<serde_json::Value>,
    ) -> Result<crate::commands::Command, product_os_request::ProductOSRequestError> {
        let matching_node = self.registry.pick_node(query);
        let client = &self.client;

        match matching_node {
            Some(node) => match self.registry.get_key(node.get_identifier().as_str()) {
                None => Err(product_os_request::ProductOSRequestError::Error(
                    "No key found for matching node".to_string(),
                )),
                Some(key) => Ok(commands::Command {
                    requester: client.clone(),
                    #[allow(deprecated)]
                    node_url: node.get_address().to_owned(),
                    verify_key: key,
                    module,
                    instruction,
                    data,
                }),
            },
            None => Err(product_os_request::ProductOSRequestError::Error(
                "No matching node found".to_string(),
            )),
        }
    }

    /// Finds a node with a matching manager key/kind and prepares a command.
    pub fn find_and_prepare_command(
        &self,
        key: &str,
        manager: &str,
        instruction: String,
        data: Option<serde_json::Value>,
    ) -> Result<commands::Command, product_os_request::ProductOSRequestError> {
        let query = BTreeMap::from([
            ("manager.key", key),
            ("manager.kind", manager),
            ("manager.enabled", ENABLED_STR),
        ]);

        self.search_and_prepare_command(query, manager.to_string(), instruction, data)
    }

    /// Finds a node with a matching capability and prepares a command.
    pub fn find_any_and_prepare_command(
        &self,
        capability: &str,
        manager: &str,
        instruction: &str,
        data: Option<serde_json::Value>,
    ) -> Result<commands::Command, product_os_request::ProductOSRequestError> {
        let query = BTreeMap::from([("capability", capability), ("manager.enabled", ENABLED_STR)]);

        self.search_and_prepare_command(query, manager.to_string(), instruction.to_string(), data)
    }

    /// Finds a node with a matching kind and prepares a command.
    ///
    /// Note: despite the `async` signature, this method performs no asynchronous work.
    /// A non-async version is available as `find_kind_and_prepare_command_sync`.
    #[deprecated(
        since = "0.0.28",
        note = "Use find_kind_and_prepare_command_sync instead; this method is not actually async"
    )]
    pub async fn find_kind_and_prepare_command(
        &self,
        kind: &str,
        manager: &str,
        instruction: &str,
        data: Option<serde_json::Value>,
    ) -> Result<commands::Command, product_os_request::ProductOSRequestError> {
        self.find_kind_and_prepare_command_sync(kind, manager, instruction, data)
    }

    /// Finds a node with a matching kind and prepares a command (non-async).
    pub fn find_kind_and_prepare_command_sync(
        &self,
        kind: &str,
        manager: &str,
        instruction: &str,
        data: Option<serde_json::Value>,
    ) -> Result<commands::Command, product_os_request::ProductOSRequestError> {
        let query = BTreeMap::from([("kind", kind), ("manager.enabled", ENABLED_STR)]);

        self.search_and_prepare_command(query, manager.to_string(), instruction.to_string(), data)
    }

    /// Searches for a node matching the query and prepares an HTTP request to send to it.
    pub fn search_and_prepare_ask(
        &self,
        query: BTreeMap<&str, &str>,
        path: &str,
        data: Option<serde_json::Value>,
        headers: BTreeMap<String, String>,
        params: BTreeMap<String, String>,
        method: Method,
    ) -> Result<commands::Ask, product_os_request::ProductOSRequestError> {
        let matching_node = self.registry.pick_node(query);
        let client = &self.client;
        match matching_node {
            Some(node) => match self.registry.get_key(node.get_identifier().as_str()) {
                None => Err(product_os_request::ProductOSRequestError::Error(
                    "No key found for matching node".to_string(),
                )),
                Some(key) => Ok(commands::Ask {
                    requester: client.clone(),
                    #[allow(deprecated)]
                    node_url: node.get_address().to_owned(),
                    verify_key: key,
                    path: path.to_string(),
                    data,
                    headers,
                    params,
                    method,
                }),
            },
            None => Err(product_os_request::ProductOSRequestError::Error(
                "No matching node found".to_string(),
            )),
        }
    }

    /// Finds a node with the specified feature and sends an HTTP request to it.
    pub async fn find_feature_and_ask(
        &self,
        feature: &str,
        path: &str,
        data: &Option<serde_json::Value>,
        headers: &BTreeMap<String, String>,
        params: &BTreeMap<String, String>,
        method: &Method,
    ) -> Result<
        ProductOSResponse<product_os_request::BodyBytes>,
        product_os_request::ProductOSRequestError,
    > {
        let matching_node = self.registry.pick_node_for_feature(feature);
        let client = &self.client;
        match matching_node {
            Some(node) => match self.registry.get_key(node.get_identifier().as_str()) {
                None => Err(product_os_request::ProductOSRequestError::Error(
                    "No key found for matching node".to_string(),
                )),
                Some(key) => {
                    commands::ask_node_with_log_trace(
                        client,
                        node,
                        key.as_slice(),
                        path,
                        data,
                        headers,
                        params,
                        method,
                        &self.log_trace,
                    )
                    .await
                }
            },
            None => Err(product_os_request::ProductOSRequestError::Error(
                "No matching node found".to_string(),
            )),
        }
    }

    /// Finds a node with the specified feature and prepares an HTTP request to send to it.
    pub fn find_feature_and_prepare_ask(
        &self,
        feature: &str,
        path: &str,
        data: Option<serde_json::Value>,
        headers: BTreeMap<String, String>,
        params: BTreeMap<String, String>,
        method: Method,
    ) -> Result<commands::Ask, product_os_request::ProductOSRequestError> {
        let matching_node = self.registry.pick_node_for_feature(feature);
        let client = &self.client;
        match matching_node {
            Some(node) => match self.registry.get_key(node.get_identifier().as_str()) {
                None => Err(product_os_request::ProductOSRequestError::Error(
                    "No key found for matching node".to_string(),
                )),
                Some(key) => Ok(commands::Ask {
                    requester: client.clone(),
                    #[allow(deprecated)]
                    node_url: node.get_address().to_owned(),
                    verify_key: key,
                    path: path.to_string(),
                    data,
                    headers,
                    params,
                    method,
                }),
            },
            None => Err(product_os_request::ProductOSRequestError::Error(
                "No matching node found".to_string(),
            )),
        }
    }

    /// Returns a clone of the command and control configuration.
    pub fn get_configuration(&self) -> crate::config::CommandControl {
        self.command_control.clone()
    }

    /// Returns the cryptographic key associated with the given node identifier.
    pub fn get_key(&self, identifier: &str) -> Option<Vec<u8>> {
        self.registry.get_key(identifier)
    }

    /// Creates an ML-KEM-768 session and returns its ID and encapsulation key.
    pub fn create_key_session(
        &mut self,
    ) -> Result<(String, Vec<u8>), product_os_security::KeyError> {
        self.registry.create_key_session()
    }

    /// Decapsulates an ML-KEM-768 response and stores the derived channel key.
    pub fn decapsulate_key(
        &mut self,
        session_identifier: &str,
        ciphertext: &[u8],
        association: String,
    ) -> Result<(), product_os_security::KeyError> {
        self.registry
            .decapsulate_key(session_identifier, ciphertext, association)
    }

    /// Encapsulates to an ML-KEM-768 peer and stores the derived channel key.
    pub fn encapsulate_key(
        &mut self,
        peer_public_key: &[u8],
        association: String,
    ) -> Result<Vec<u8>, product_os_security::KeyError> {
        self.registry.encapsulate_key(peer_public_key, association)
    }

    /// Returns the relational store (requires `relational_store` feature).
    #[cfg(feature = "relational_store")]
    pub fn get_relational_store(&mut self) -> Arc<product_os_store::ProductOSRelationalStore> {
        self.relational_store.clone()
    }

    /// Returns the key-value store.
    pub fn get_key_value_store(&mut self) -> Arc<product_os_store::ProductOSKeyValueStore> {
        self.key_value_store.clone()
    }

    /// Registers a feature on the local node and updates the router.
    pub async fn add_feature(
        &mut self,
        feature: Arc<dyn product_os_capabilities::Feature>,
        base_path: String,
        router: &mut product_os_router::backend::ProductOSRouter,
    ) {
        self.registry.add_feature(feature, base_path, router).await;
    }

    /// Registers a mutable feature on the local node and updates the router.
    pub async fn add_feature_mut(
        &mut self,
        feature: Arc<Mutex<dyn product_os_capabilities::Feature>>,
        base_path: String,
        router: &mut product_os_router::backend::ProductOSRouter,
    ) {
        self.registry
            .add_feature_mut(feature, base_path, router)
            .await;
    }

    /// Removes a feature from the local node.
    pub async fn remove_feature(&mut self, identifier: &str) {
        self.registry.remove_feature(identifier).await;
    }

    /// Registers a service on the local node.
    pub async fn add_service(&mut self, service: Arc<dyn product_os_capabilities::Service>) {
        self.registry.add_service(service).await;
    }

    /// Registers a mutable service on the local node.
    pub async fn add_service_mut(
        &mut self,
        service: Arc<Mutex<dyn product_os_capabilities::Service>>,
    ) {
        self.registry.add_service_mut(service).await;
    }

    /// Sets the active status of a service on the local node.
    pub async fn set_service_active(&mut self, identifier: String, status: bool) {
        self.registry.set_service_active(identifier, status).await;
    }

    /// Removes a service from the local node.
    pub async fn remove_service(&mut self, identifier: &str) {
        self.registry.remove_service(identifier).await;
    }

    /// Removes all inactive services matching the query.
    pub async fn remove_inactive_services(&mut self, query: BTreeMap<&str, &str>) {
        self.registry.remove_inactive_services(query).await;
    }

    /// Starts all registered services on the local node.
    pub async fn start_services(&mut self) -> Result<(), ()> {
        self.registry.start_services().await
    }

    /// Starts the service with the given identifier.
    pub async fn start_service(&mut self, identifier: &str) -> Result<(), ()> {
        self.registry.start_service(identifier).await
    }

    /// Stops the service with the given identifier.
    pub async fn stop_service(&mut self, identifier: &str) -> Result<(), ()> {
        self.registry.stop_service(identifier).await
    }
}

/// Runs a single pulse check cycle, verifying node health and connectivity.
///
/// Acquires a lock on the controller, checks the local node's
/// presence on the remote registry (when `distributed` feature is enabled),
/// pings remote nodes, and handles failures.
///
/// If the node loses presence and no `on_presence_lost` callback is set,
/// `std::process::exit(8)` is called.
#[allow(clippy::await_holding_lock)]
pub async fn pulse_run(controller_unlocked: Arc<Mutex<ProductOSController>>) {
    pulse_run_with_log_trace(controller_unlocked, product_os_log_trace::LogTrace::noop()).await;
}

/// Runs a pulse check cycle using an explicitly supplied consumer event hook.
#[allow(clippy::await_holding_lock)]
pub async fn pulse_run_with_log_trace(
    controller_unlocked: Arc<Mutex<ProductOSController>>,
    log_trace: product_os_log_trace::LogTrace,
) {
    let cycle_started = std::time::Instant::now();
    let controller_locked = controller_unlocked.try_lock_for(core::time::Duration::new(10, 0));
    #[allow(unused_mut)]
    let Some(mut controller) = controller_locked
    else {
        events::emit_failed_with_duration(
            &log_trace,
            "pulse_check",
            "controller_lock_timeout",
            None,
            cycle_started.elapsed(),
        );
        return;
    };

    #[cfg(feature = "distributed")]
    controller.discover_nodes().await;

    #[cfg(feature = "distributed")]
    let self_identifier = controller.registry.get_me().get_identifier();
    #[cfg(feature = "distributed")]
    #[allow(deprecated)]
    let control_url = controller.registry.get_me().get_address();
    #[cfg(feature = "distributed")]
    let nodes = controller.registry.get_nodes_endpoints(0, true);

    #[cfg(feature = "distributed")]
    {
        match controller.registry.check_me_remote().await {
            Some(_) => {
                controller.registry.update_me_status(true);
            }
            None => {
                let alive = controller.registry.update_me_status(false);
                if !alive {
                    events::emit_failed(&log_trace, "pulse_check", "local_presence_lost", None);
                    match &controller.on_presence_lost {
                        Some(callback) => callback(),
                        None => std::process::exit(8),
                    }
                }
            }
        }
    }

    let services = controller.get_registry().get_me().get_services().list();
    for (_, service) in services {
        let started = std::time::Instant::now();
        match service.status().await {
            Ok(_) => events::emit_completed_with_duration(
                &log_trace,
                "service_health_check",
                started.elapsed(),
            ),
            Err(_) => events::emit_failed_with_duration(
                &log_trace,
                "service_health_check",
                "service_status_failed",
                None,
                started.elapsed(),
            ),
        }
    }

    #[cfg(feature = "distributed")]
    let client = controller.client.clone();
    drop(controller);

    #[cfg(feature = "distributed")]
    for (identifier, (url, key)) in nodes {
        if url == control_url {
            if self_identifier != identifier {
                let controller_locked =
                    controller_unlocked.try_lock_for(core::time::Duration::new(10, 0));
                match controller_locked {
                    Some(mut controller) => {
                        controller.registry.remove_node(identifier.as_str()).await;
                    }
                    None => events::emit_failed(
                        &log_trace,
                        "pulse_check",
                        "controller_lock_timeout",
                        None,
                    ),
                }
            }
            continue;
        }

        let Some(verify_key) = key else { continue };
        let pulse_started = std::time::Instant::now();
        match commands::command_with_log_trace(
            &client, url, verify_key, "status", "ping", None, &log_trace,
        )
        .await
        {
            Ok(response) => {
                let Some(status) = response.try_status() else {
                    events::emit_failed_with_duration(
                        &log_trace,
                        "pulse_check",
                        "response_status_missing",
                        None,
                        pulse_started.elapsed(),
                    );
                    continue;
                };
                match status {
                    product_os_request::StatusCode::OK => {
                        events::emit_completed_with_duration(
                            &log_trace,
                            "pulse_check",
                            pulse_started.elapsed(),
                        );
                    }
                    product_os_request::StatusCode::UNAUTHORIZED => {
                        events::emit_rejected_with_duration(
                            &log_trace,
                            "pulse_check",
                            "remote_authentication_rejected",
                            Some(status.as_u16()),
                            pulse_started.elapsed(),
                        );
                        let auth = events::decode_response_with_duration::<
                            authentication::CommandControlAuthenticateError,
                        >(
                            &log_trace,
                            "pulse_check",
                            client.text(response).await,
                            Some(pulse_started.elapsed()),
                        );
                        if matches!(
                            auth.map(|value| value.error),
                            Some(authentication::CommandControlAuthenticateErrorState::KeyError(_))
                        ) {
                            events::emit_rejected_with_duration(
                                &log_trace,
                                "pulse_check",
                                "remote_key_mismatch",
                                None,
                                pulse_started.elapsed(),
                            );
                            match controller_unlocked.try_lock_for(core::time::Duration::new(10, 0))
                            {
                                Some(mut controller) => {
                                    controller.registry.remove_node(identifier.as_str()).await;
                                }
                                None => events::emit_failed(
                                    &log_trace,
                                    "pulse_check",
                                    "controller_lock_timeout",
                                    None,
                                ),
                            }
                        }
                    }
                    _ => {
                        if status.as_u16() < 500 {
                            events::emit_rejected_with_duration(
                                &log_trace,
                                "pulse_check",
                                "remote_status_unhealthy",
                                Some(status.as_u16()),
                                pulse_started.elapsed(),
                            );
                        } else {
                            events::emit_failed_with_duration(
                                &log_trace,
                                "pulse_check",
                                "remote_status_unhealthy",
                                Some(status.as_u16()),
                                pulse_started.elapsed(),
                            );
                        }
                        match controller_unlocked.try_lock_for(core::time::Duration::new(10, 0)) {
                            Some(mut controller) => {
                                controller
                                    .registry
                                    .update_pulse_status(identifier.as_str(), false)
                                    .await;
                            }
                            None => events::emit_failed(
                                &log_trace,
                                "pulse_check",
                                "controller_lock_timeout",
                                None,
                            ),
                        }
                    }
                }
            }
            Err(error) => {
                events::emit_request_failed_with_duration(
                    &log_trace,
                    "pulse_check",
                    &error,
                    Some(pulse_started.elapsed()),
                );
                match controller_unlocked.try_lock_for(core::time::Duration::new(10, 0)) {
                    Some(mut controller) => {
                        controller
                            .registry
                            .update_pulse_status(identifier.as_str(), false)
                            .await;
                    }
                    None => events::emit_failed(
                        &log_trace,
                        "pulse_check",
                        "controller_lock_timeout",
                        None,
                    ),
                }
            }
        }
    }

    events::emit_completed_with_duration(&log_trace, "pulse_cycle", cycle_started.elapsed());
}

/// Runs the controller lifecycle: self-trust, discovery, announcements, and periodic tasks.
///
/// Sets up pulse check and monitoring timers using the provided async executor.
#[allow(clippy::await_holding_lock)]
pub async fn run_controller<X, E>(
    controller_mutex: Arc<Mutex<ProductOSController>>,
    executor: Arc<E>,
) where
    E: product_os_async_executor::Executor<X>
        + product_os_async_executor::ExecutorPerform<X>
        + product_os_async_executor::Timer,
{
    let controller_unlocked = controller_mutex.clone();
    let controller_locked = controller_unlocked.try_lock_for(core::time::Duration::new(10, 0));
    let Some(mut controller) = controller_locked else {
        return;
    };
    let log_trace = controller.log_trace.clone();

    #[cfg(feature = "distributed")]
    {
        authentication::perform_self_trust(&mut controller);
        controller
            .registry
            .update_me_with_operation("self_registration")
            .await;
        controller.discover_nodes().await;
        perform_announce(&mut controller).await;
    }

    if controller.command_control.auto_start_services {
        let started = std::time::Instant::now();
        match controller.start_services().await {
            Ok(_) => events::emit_completed_with_duration(
                &log_trace,
                "service_startup",
                started.elapsed(),
            ),
            Err(_) => events::emit_failed_with_duration(
                &log_trace,
                "service_startup",
                "service_start_failed",
                None,
                started.elapsed(),
            ),
        }
    }

    let pulse_check = controller.pulse_check;
    let pulse_check_cron = match cron::Schedule::from_str(controller.pulse_check_cron.as_str()) {
        Ok(schedule) => schedule,
        Err(_) => {
            events::emit_failed(&log_trace, "pulse_schedule", "invalid_schedule", None);
            return;
        }
    };
    let Some(pulse_check_next) = pulse_check_cron.upcoming(chrono::Utc).next() else {
        events::emit_failed(&log_trace, "pulse_schedule", "no_next_run", None);
        return;
    };
    let Some(pulse_check_following) = pulse_check_cron.upcoming(chrono::Utc).nth(1) else {
        events::emit_failed(&log_trace, "pulse_schedule", "no_following_run", None);
        return;
    };

    #[cfg(feature = "monitor")]
    let monitor = controller.monitor;
    #[cfg(feature = "monitor")]
    let monitor_health_policy = controller.monitor_health_policy;
    #[cfg(feature = "monitor")]
    let monitor_cron = match cron::Schedule::from_str(controller.monitor_cron.as_str()) {
        Ok(schedule) => Some(schedule),
        Err(_) => {
            events::emit_failed(&log_trace, "monitor_schedule", "invalid_schedule", None);
            None
        }
    };

    drop(controller);

    if pulse_check {
        let pulse_log_trace = log_trace.clone();
        drop(E::spawn_from_executor(executor.as_ref(), async move {
            let start_duration = match u32::try_from(
                pulse_check_next
                    .signed_duration_since(chrono::Utc::now())
                    .to_std()
                    .unwrap_or(Duration::new(1, 0))
                    .as_millis(),
            ) {
                Ok(value) => value,
                Err(_) => {
                    events::emit_failed(
                        &pulse_log_trace,
                        "pulse_schedule",
                        "timer_range_exceeded",
                        None,
                    );
                    return;
                }
            };
            let interval_duration = match u32::try_from(
                pulse_check_following
                    .signed_duration_since(pulse_check_next)
                    .to_std()
                    .unwrap_or(Duration::new(1, 0))
                    .as_millis(),
            ) {
                Ok(value) => value,
                Err(_) => {
                    events::emit_failed(
                        &pulse_log_trace,
                        "pulse_schedule",
                        "timer_range_exceeded",
                        None,
                    );
                    return;
                }
            };
            let mut delay = E::once(start_duration).await;
            let mut interval = E::interval(interval_duration).await;
            delay.tick().await;
            loop {
                interval.tick().await;
                pulse_run_with_log_trace(controller_mutex.clone(), pulse_log_trace.clone()).await;
            }
        }));
    }

    #[cfg(feature = "monitor")]
    if monitor {
        if let Some(monitor_schedule) = monitor_cron {
            let Some(monitor_next) = monitor_schedule.upcoming(chrono::Utc).next() else {
                events::emit_failed(&log_trace, "monitor_schedule", "no_next_run", None);
                return;
            };
            let Some(monitor_following) = monitor_schedule.upcoming(chrono::Utc).nth(1) else {
                events::emit_failed(&log_trace, "monitor_schedule", "no_following_run", None);
                return;
            };
            let monitor_log_trace = log_trace.clone();
            drop(E::spawn_from_executor(executor.as_ref(), async move {
                let start_duration = match u32::try_from(
                    monitor_next
                        .signed_duration_since(chrono::Utc::now())
                        .to_std()
                        .unwrap_or(Duration::new(1, 0))
                        .as_millis(),
                ) {
                    Ok(value) => value,
                    Err(_) => {
                        events::emit_failed(
                            &monitor_log_trace,
                            "monitor_schedule",
                            "timer_range_exceeded",
                            None,
                        );
                        return;
                    }
                };
                let interval_duration = match u32::try_from(
                    monitor_following
                        .signed_duration_since(monitor_next)
                        .to_std()
                        .unwrap_or(Duration::new(1, 0))
                        .as_millis(),
                ) {
                    Ok(value) => value,
                    Err(_) => {
                        events::emit_failed(
                            &monitor_log_trace,
                            "monitor_schedule",
                            "timer_range_exceeded",
                            None,
                        );
                        return;
                    }
                };
                let mut delay = E::once(start_duration).await;
                let mut interval = E::interval(interval_duration).await;
                delay.tick().await;
                let policy = monitor_health_policy.unwrap_or_else(|| {
                    monitor_health::MonitorHealthPolicy::freshness_only(Duration::from_millis(
                        u64::from(interval_duration) * 2,
                    ))
                });
                let mut health =
                    monitor_health::MonitorHealth::new(policy, std::time::Instant::now());
                loop {
                    interval.tick().await;
                    let sample = product_os_monitoring::process_statistics_info_with_log_trace(
                        None,
                        &monitor_log_trace,
                    );
                    health.observe(
                        std::time::Instant::now(),
                        sample.as_ref().ok(),
                        &monitor_log_trace,
                    );
                }
            }));
        }
    }
}

/// Announces the local node to all other nodes in the cluster.
///
/// Performs key exchange and sends the local node's information to each
/// remote node in the registry.
#[cfg(feature = "distributed")]
pub async fn perform_announce(controller: &mut MutexGuard<'_, ProductOSController>) {
    authentication::perform_key_exchange(controller).await;

    let self_identifier = controller.registry.get_me().get_identifier();
    #[allow(deprecated)]
    let control_url = controller.registry.get_me().get_address();
    let nodes = controller.registry.get_nodes_endpoints(0, true);
    let log_trace = controller.log_trace.clone();

    for (identifier, (url, key)) in nodes {
        let announce_started = std::time::Instant::now();
        if url == control_url {
            if identifier != self_identifier {
                controller.registry.remove_node(identifier.as_str()).await;
                events::emit_rejected_with_duration(
                    &log_trace,
                    "announce",
                    "duplicate_local_identity",
                    None,
                    announce_started.elapsed(),
                );
            }
            continue;
        }

        let Some(verify_key) = key else { continue };
        let local_node = serde_json::value::to_value(controller.get_registry().get_me());
        let data = match local_node {
            Ok(data) => data,
            Err(_) => {
                events::emit_failed_with_duration(
                    &log_trace,
                    "announce",
                    "local_node_encode_failed",
                    None,
                    announce_started.elapsed(),
                );
                continue;
            }
        };
        match commands::command_with_log_trace(
            &controller.client,
            url,
            verify_key,
            "status",
            "announce",
            Some(data),
            &log_trace,
        )
        .await
        {
            Ok(response) => match response.try_status() {
                Some(status) if status == product_os_request::StatusCode::OK => {
                    events::emit_completed_with_duration(
                        &log_trace,
                        "announce",
                        announce_started.elapsed(),
                    );
                }
                Some(status) if status == product_os_request::StatusCode::UNAUTHORIZED => {
                    events::emit_rejected_with_duration(
                        &log_trace,
                        "announce",
                        "remote_authentication_rejected",
                        Some(status.as_u16()),
                        announce_started.elapsed(),
                    );
                    if let Some(auth) = events::decode_response_with_duration::<
                        authentication::CommandControlAuthenticateError,
                    >(
                        &log_trace,
                        "announce",
                        controller.client.text(response).await,
                        Some(announce_started.elapsed()),
                    ) {
                        if matches!(
                            auth.error,
                            authentication::CommandControlAuthenticateErrorState::KeyError(_)
                        ) {
                            events::emit_rejected_with_duration(
                                &log_trace,
                                "announce",
                                "remote_key_mismatch",
                                None,
                                announce_started.elapsed(),
                            );
                        }
                    }
                }
                Some(status) => {
                    if status.as_u16() < 500 {
                        events::emit_rejected_with_duration(
                            &log_trace,
                            "announce",
                            "remote_status_unhealthy",
                            Some(status.as_u16()),
                            announce_started.elapsed(),
                        );
                    } else {
                        events::emit_failed_with_duration(
                            &log_trace,
                            "announce",
                            "remote_status_unhealthy",
                            Some(status.as_u16()),
                            announce_started.elapsed(),
                        );
                    }
                }
                None => events::emit_failed_with_duration(
                    &log_trace,
                    "announce",
                    "response_status_missing",
                    None,
                    announce_started.elapsed(),
                ),
            },
            Err(error) => events::emit_request_failed_with_duration(
                &log_trace,
                "announce",
                &error,
                Some(announce_started.elapsed()),
            ),
        }
    }
}
