//! # Product OS : Capabilities
//!
//! Product OS : Capabilities provides a modular system for implementing server features and services.
//!
//! ## Features
//!
//! - **Feature Registry**: Register and route HTTP features with path-based matching
//! - **Service Registry**: Manage lifecycle of background services
//! - **Trait-based Architecture**: Define features and services through traits
//! - **Mutable & Immutable Patterns**: Support both shared and exclusive access patterns
//! - **Error Handling**: Typed service and feature errors
//!
//! ## Cargo Features
//!
//! | Feature | Default | Description |
//! |---------|---------|-------------|
//! | `std_base` | Yes | Std support; enables the `Feature` trait and feature registry |
//! | `framework_axum` | No | Axum HTTP framework (forwarded to `product-os-router`) |
//! | `framework_flow` | Yes | Flow HTTP framework (forwarded to `product-os-router`) |
//! | `pathway-service` | Yes | Pathway service execution for Flow |
//! | `tower-service` | No | Tower service execution for Flow |
//! | `feature_service` | No | Combined `FeatureService` trait |
//!
//! ## Example
//!
//! ```rust,no_run
//! use product_os_capabilities::{Feature, Service, Features, Services};
//! # use std::sync::Arc;
//! # use product_os_router::ProductOSRouter;
//!
//! // Create registries
//! let mut features = Features::new();
//! let mut services = Services::new();
//! let mut router = ProductOSRouter::new();
//!
//! // Register features and services (implementations not shown)
//! // features.add(my_feature, "/api".to_string(), &mut router).await?;
//! // services.add(my_service).await;
//! ```

#![no_std]
#![warn(missing_docs)]
#![warn(clippy::all)]
#![allow(clippy::module_name_repetitions)]
#![allow(clippy::missing_errors_doc)]
#![allow(clippy::missing_panics_doc)]
#![allow(clippy::struct_field_names)]
#![allow(clippy::must_use_candidate)]
#![allow(clippy::return_self_not_must_use)]
#![allow(clippy::needless_pass_by_value)]
#![allow(clippy::option_if_let_else)]
#![allow(clippy::implicit_clone)]
#![allow(clippy::manual_string_new)]
#![allow(clippy::uninlined_format_args)]

extern crate no_std_compat as std;

use std::prelude::v1::*;

pub use async_trait::async_trait;

use parking_lot::Mutex;
use std::fmt::{Debug, Formatter};
use std::sync::Arc;

use serde::{Deserialize, Serialize};

#[cfg(feature = "std_base")]
mod features;
#[cfg(feature = "observability")]
mod observability;
mod services;

#[cfg(feature = "std_base")]
pub use features::Features;
#[cfg(feature = "std_base")]
use product_os_router::{shared::Response, ProductOSRouter};
#[cfg(feature = "std_base")]
use serde_json::Value;
pub use services::Services;

/// Returns the current time as milliseconds since the Unix epoch.
///
/// When the `std_base` feature (which enables `no-std-compat/std`) is active,
/// this uses `SystemTime` for a real clock value. In pure `no_std` mode, returns 0.
#[cfg(feature = "std_base")]
pub fn now_millis() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::SystemTime::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// Returns 0 in pure no_std mode (no system clock available).
#[cfg(not(feature = "std_base"))]
pub fn now_millis() -> i64 {
    0
}

/// A feature registered in the feature registry
///
/// Contains the feature identifier, registered paths, and either an immutable
/// or mutable reference to the feature implementation.
#[cfg(feature = "std_base")]
#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RegistryFeature {
    /// The unique identifier for this feature
    pub identifier: String,
    /// The paths this feature is registered to handle
    pub paths: Vec<String>,
    /// Immutable reference to the feature implementation
    #[serde(skip, default = "default_feature")]
    pub feature: Option<Arc<dyn Feature>>,
    /// Mutable reference to the feature implementation
    #[serde(skip, default = "default_feature_mut")]
    pub feature_mut: Option<Arc<Mutex<dyn Feature>>>,
}

#[cfg(feature = "std_base")]
impl Debug for RegistryFeature {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "Identifier: {}\nPaths: {:?}\n",
            self.identifier, self.paths
        )
    }
}

#[cfg(feature = "std_base")]
fn default_feature() -> Option<Arc<dyn Feature>> {
    Some(Arc::new(DefaultFeature {}))
}

#[cfg(feature = "std_base")]
fn default_feature_mut() -> Option<Arc<Mutex<dyn Feature>>> {
    Some(Arc::new(Mutex::new(DefaultFeature {})))
}

/// Represents a characteristic or ID-based action selector for service calls
pub enum What {
    /// A named characteristic/action
    Characteristic(String),
    /// A numeric ID
    Id(u8),
}

/// A service registered in the service registry
///
/// Contains service metadata, state information, and either an immutable
/// or mutable reference to the service implementation.
#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RegistryService {
    /// The unique identifier for this service
    pub identifier: String,
    /// The lookup key for this service
    pub key: String,
    /// The type/kind of service
    #[serde(rename = "type")]
    pub kind: String,
    /// Whether the service is currently active
    pub active: bool,
    /// Whether the service is enabled
    pub enabled: bool,
    /// When the service was created (milliseconds since Unix epoch)
    pub created_at: i64,
    /// When the service was last updated (milliseconds since Unix epoch)
    pub updated_at: i64,
    /// Immutable reference to the service implementation
    #[serde(skip, default = "default_service")]
    pub service: Option<Arc<dyn Service>>,
    /// Mutable reference to the service implementation
    #[serde(skip, default = "default_service_mut")]
    pub service_mut: Option<Arc<Mutex<dyn Service>>>,
}

impl Debug for RegistryService {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "Identifier: {}\nKey: {}\nEnabled: {}\nActive:{:?}",
            self.identifier, self.key, self.enabled, self.active
        )
    }
}

const LOCK_TIMEOUT: core::time::Duration = core::time::Duration::new(10, 0);

macro_rules! delegate_lifecycle {
    ($self:ident, $immutable_method:ident) => {{
        if let Some(service) = &$self.service {
            return service.$immutable_method().await;
        }
        if let Some(service_arc) = &$self.service_mut {
            let service_clone = service_arc.clone();
            let locked = service_clone.try_lock_for(LOCK_TIMEOUT);
            if let Some(guard) = locked {
                return guard.$immutable_method().await;
            }
        }
        Err(())
    }};
    ($self:ident, $immutable_method:ident, $mutable_method:ident) => {{
        if let Some(service) = &$self.service {
            return service.$immutable_method().await;
        }
        if let Some(service_arc) = &$self.service_mut {
            let service_clone = service_arc.clone();
            let locked = service_clone.try_lock_for(LOCK_TIMEOUT);
            if let Some(mut guard) = locked {
                return guard.$mutable_method().await;
            }
        }
        Err(())
    }};
}

impl RegistryService {
    /// Get the service identifier as a string slice
    pub fn identifier(&self) -> &str {
        &self.identifier
    }

    /// Get the service lookup key as a string slice
    pub fn key(&self) -> &str {
        &self.key
    }

    /// Get the service identifier as an owned String
    #[deprecated(
        since = "0.0.28",
        note = "use identifier() which now returns &str; call .to_owned() if you need a String"
    )]
    pub fn identifier_owned(&self) -> String {
        self.identifier.to_owned()
    }

    /// Get the service lookup key as an owned String
    #[deprecated(
        since = "0.0.28",
        note = "use key() which now returns &str; call .to_owned() if you need a String"
    )]
    pub fn key_owned(&self) -> String {
        self.key.to_owned()
    }

    /// Check if the service is enabled
    pub fn is_enabled(&self) -> bool {
        self.enabled
    }

    /// Check if the service is active
    pub fn is_active(&self) -> bool {
        self.active
    }

    /// Get the status of the service
    ///
    /// For mutable services, this temporarily locks the service with a 10-second timeout.
    #[allow(clippy::await_holding_lock)]
    pub async fn status(&self) -> Result<(), ()> {
        delegate_lifecycle!(self, status)
    }

    /// Initialize the service
    ///
    /// For mutable services, this temporarily locks the service with a 10-second timeout.
    #[allow(clippy::await_holding_lock)]
    pub async fn init(&mut self) -> Result<(), ()> {
        delegate_lifecycle!(self, init_service, init_service_mut)
    }

    /// Start the service
    ///
    /// For mutable services, this temporarily locks the service with a 10-second timeout.
    #[allow(clippy::await_holding_lock)]
    pub async fn start(&mut self) -> Result<(), ()> {
        delegate_lifecycle!(self, start, start_mut)
    }

    /// Stop the service
    ///
    /// For mutable services, this temporarily locks the service with a 10-second timeout.
    #[allow(clippy::await_holding_lock)]
    pub async fn stop(&mut self) -> Result<(), ()> {
        delegate_lifecycle!(self, stop, stop_mut)
    }

    /// Restart the service
    ///
    /// For mutable services, this temporarily locks the service with a 10-second timeout.
    #[allow(clippy::await_holding_lock)]
    pub async fn restart(&mut self) -> Result<(), ()> {
        delegate_lifecycle!(self, restart, restart_mut)
    }

    /// Call a service action
    ///
    /// For mutable services, this temporarily locks the service with a 10-second timeout.
    #[allow(clippy::await_holding_lock)]
    pub async fn call(
        &mut self,
        action: &What,
        input: &Option<serde_json::Value>,
    ) -> Result<Option<serde_json::Value>, ServiceError> {
        if let Some(service) = &self.service {
            return service.call(action, input).await;
        }
        if let Some(service_arc) = &self.service_mut {
            let service_clone = service_arc.clone();
            let locked = service_clone.try_lock_for(LOCK_TIMEOUT);
            if let Some(mut guard) = locked {
                return guard.call_mut(action, input).await;
            }
            return Err(ServiceError::LockTimeout);
        }
        Err(ServiceError::GenericError("No service set".to_string()))
    }
}

fn default_service() -> Option<Arc<dyn Service>> {
    Some(Arc::new(DefaultService {}))
}

fn default_service_mut() -> Option<Arc<Mutex<dyn Service>>> {
    Some(Arc::new(Mutex::new(DefaultService {})))
}

/// Trait for implementing server features
///
/// Features are modular components that handle specific HTTP routes and functionality.
/// They can be registered with the feature registry and will be invoked when their
/// registered paths are matched.
///
/// Only available when the `default` feature is enabled (requires `product-os-router/std`
/// for `Body`, `ProductOSRouter`, and `Response` types).
#[cfg(feature = "std_base")]
#[async_trait]
pub trait Feature: Send + Sync {
    /// Register an immutable feature instance
    async fn register(
        &self,
        feature: Arc<dyn Feature>,
        base_path: String,
        router: &mut ProductOSRouter,
    ) -> RegistryFeature;
    /// Register a mutable feature instance
    async fn register_mut(
        &self,
        feature: Arc<Mutex<dyn Feature>>,
        base_path: String,
        router: &mut ProductOSRouter,
    ) -> RegistryFeature;
    /// Get the feature identifier
    fn identifier(&self) -> String;
    /// Handle a request (immutable)
    async fn request(
        &self,
        action: &What,
        input: &Option<serde_json::Value>,
        semver: &str,
    ) -> product_os_router::shared::Response;
    /// Handle a request (mutable)
    async fn request_mut(
        &mut self,
        action: &What,
        input: &Option<serde_json::Value>,
        semver: &str,
    ) -> product_os_router::shared::Response;
    /// Initialize the feature (immutable)
    async fn init_feature(&self) -> Result<(), ()> {
        Ok(())
    }
    /// Initialize the feature (mutable)
    async fn init_feature_mut(&mut self) -> Result<(), ()> {
        Ok(())
    }
}

/// Default feature implementation
///
/// Used as a placeholder when no feature is provided.
#[cfg(feature = "std_base")]
pub struct DefaultFeature {}

#[cfg(feature = "std_base")]
#[async_trait]
impl Feature for DefaultFeature {
    async fn register(
        &self,
        feature: Arc<dyn Feature>,
        _: String,
        _: &mut ProductOSRouter,
    ) -> RegistryFeature {
        RegistryFeature {
            identifier: "".to_string(),
            paths: vec![],
            feature: Some(feature),
            feature_mut: None,
        }
    }

    async fn register_mut(
        &self,
        feature: Arc<Mutex<dyn Feature>>,
        _: String,
        _: &mut ProductOSRouter,
    ) -> RegistryFeature {
        RegistryFeature {
            identifier: "".to_string(),
            paths: vec![],
            feature: None,
            feature_mut: Some(feature),
        }
    }

    fn identifier(&self) -> String {
        "default".to_string()
    }

    async fn request(&self, _action: &What, _input: &Option<Value>, _semver: &str) -> Response {
        Response::default()
    }

    async fn request_mut(
        &mut self,
        _action: &What,
        _input: &Option<Value>,
        _semver: &str,
    ) -> Response {
        Response::default()
    }
}

/// Errors that can occur when working with services
#[derive(Debug, Clone)]
pub enum ServiceError {
    /// A generic error with a descriptive message
    GenericError(String),
    /// Failed to acquire lock on a mutable service within the timeout period
    LockTimeout,
    /// The requested service was not found
    NotFound,
    /// The service is not in the correct state for the requested operation
    InvalidState(String),
}

impl std::fmt::Display for ServiceError {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        match self {
            ServiceError::GenericError(s) => write!(f, "{}", s),
            ServiceError::LockTimeout => write!(f, "Failed to acquire service lock within timeout"),
            ServiceError::NotFound => write!(f, "Service not found"),
            ServiceError::InvalidState(s) => write!(f, "Invalid service state: {}", s),
        }
    }
}

impl std::error::Error for ServiceError {}

/// Errors that can occur when working with features
#[derive(Debug, Clone)]
pub enum FeatureError {
    /// A generic error with a descriptive message
    GenericError(String),
    /// Failed to acquire lock on a mutable feature within the timeout period
    LockTimeout,
    /// The requested feature was not found
    NotFound,
    /// Failed to register a path in the router
    RouterInsertError {
        /// Feature identifier
        identifier: String,
        /// Path that failed to insert
        path: String,
        /// Error details
        details: String,
    },
    /// Multiple fallback routes defined (only one is allowed)
    MultipleFallbacks {
        /// Feature identifier attempting to register fallback
        identifier: String,
    },
}

impl std::fmt::Display for FeatureError {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        match self {
            FeatureError::GenericError(s) => write!(f, "{}", s),
            FeatureError::LockTimeout => write!(f, "Failed to acquire feature lock within timeout"),
            FeatureError::NotFound => write!(f, "Feature not found"),
            FeatureError::RouterInsertError {
                identifier,
                path,
                details,
            } => {
                write!(
                    f,
                    "Failed to insert path '{}' for feature '{}': {}",
                    path, identifier, details
                )
            }
            FeatureError::MultipleFallbacks { identifier } => {
                write!(
                    f,
                    "Cannot set fallback route for '{}': fallback already defined",
                    identifier
                )
            }
        }
    }
}

impl std::error::Error for FeatureError {}

/// Trait for implementing background services
///
/// Services are long-running components that provide functionality independent of
/// HTTP requests. They have lifecycle methods (init, start, stop, restart) and can
/// be called with actions.
#[async_trait]
pub trait Service: Send + Sync {
    /// Register an immutable service instance
    async fn register(&self, service: Arc<dyn Service>) -> RegistryService;
    /// Register a mutable service instance
    async fn register_mut(&self, service: Arc<Mutex<dyn Service>>) -> RegistryService;
    /// Get the service identifier
    fn identifier(&self) -> String;
    /// Get the service lookup key
    fn key(&self) -> String;
    /// Check if the service is enabled
    fn is_enabled(&self) -> bool;
    /// Check if the service is active
    fn is_active(&self) -> bool;
    /// Check service status
    async fn status(&self) -> Result<(), ()>;
    /// Initialize the service (immutable)
    async fn init_service(&self) -> Result<(), ()> {
        Ok(())
    }
    /// Start the service (immutable)
    async fn start(&self) -> Result<(), ()>;
    /// Stop the service (immutable)
    async fn stop(&self) -> Result<(), ()>;
    /// Call a service action (immutable)
    async fn call(
        &self,
        _action: &What,
        _input: &Option<serde_json::Value>,
    ) -> Result<Option<serde_json::Value>, ServiceError> {
        Ok(None)
    }
    /// Restart the service (immutable)
    async fn restart(&self) -> Result<(), ()>;
    /// Initialize the service (mutable)
    async fn init_service_mut(&mut self) -> Result<(), ()> {
        Ok(())
    }
    /// Start the service (mutable)
    async fn start_mut(&mut self) -> Result<(), ()>;
    /// Stop the service (mutable)
    async fn stop_mut(&mut self) -> Result<(), ()>;
    /// Restart the service (mutable)
    async fn restart_mut(&mut self) -> Result<(), ()>;
    /// Call a service action (mutable)
    async fn call_mut(
        &mut self,
        _action: &What,
        _input: &Option<serde_json::Value>,
    ) -> Result<Option<serde_json::Value>, ServiceError> {
        Ok(None)
    }
}

/// Default service implementation
///
/// Used as a placeholder when no service is provided.
pub struct DefaultService {}

#[async_trait]
impl Service for DefaultService {
    async fn register(&self, service: Arc<dyn Service>) -> RegistryService {
        RegistryService {
            identifier: "".to_string(),
            key: "".to_string(),
            kind: "".to_string(),
            active: false,
            enabled: false,
            created_at: now_millis(),
            updated_at: now_millis(),
            service: Some(service),
            service_mut: None,
        }
    }

    async fn register_mut(&self, service: Arc<Mutex<dyn Service>>) -> RegistryService {
        RegistryService {
            identifier: "".to_string(),
            key: "".to_string(),
            kind: "".to_string(),
            active: false,
            enabled: false,
            created_at: now_millis(),
            updated_at: now_millis(),
            service: None,
            service_mut: Some(service),
        }
    }

    fn identifier(&self) -> String {
        "default".to_string()
    }

    fn key(&self) -> String {
        "key".to_string()
    }

    fn is_enabled(&self) -> bool {
        false
    }

    fn is_active(&self) -> bool {
        false
    }

    async fn status(&self) -> Result<(), ()> {
        Ok(())
    }

    async fn init_service(&self) -> Result<(), ()> {
        Ok(())
    }

    async fn start(&self) -> Result<(), ()> {
        Ok(())
    }

    async fn stop(&self) -> Result<(), ()> {
        Ok(())
    }

    async fn restart(&self) -> Result<(), ()> {
        Ok(())
    }

    async fn call(
        &self,
        _action: &What,
        _input: &Option<serde_json::Value>,
    ) -> Result<Option<serde_json::Value>, ServiceError> {
        Ok(None)
    }

    async fn init_service_mut(&mut self) -> Result<(), ()> {
        Ok(())
    }

    async fn start_mut(&mut self) -> Result<(), ()> {
        Ok(())
    }

    async fn stop_mut(&mut self) -> Result<(), ()> {
        Ok(())
    }

    async fn restart_mut(&mut self) -> Result<(), ()> {
        Ok(())
    }

    async fn call_mut(
        &mut self,
        _action: &What,
        _input: &Option<serde_json::Value>,
    ) -> Result<Option<serde_json::Value>, ServiceError> {
        Ok(None)
    }
}

/// Combined trait for components that are both features and services
///
/// Only available when both the `default` and `feature_service` features are enabled.
#[cfg(all(feature = "std_base", feature = "feature_service"))]
pub trait FeatureService: Feature + Service {}
