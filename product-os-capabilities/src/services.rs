use std::prelude::v1::*;

use crate::{RegistryService, Service, ServiceError};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::collections::btree_map::{Iter, IterMut};
use std::collections::BTreeMap;
use std::fmt::Debug;
use std::sync::Arc;

/// Service registry for managing background services
///
/// The `Services` struct maintains a collection of registered services with
/// both identifier-based and key-based lookup capabilities.
#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Services {
    /// Map of service identifiers to registry entries
    service_map: BTreeMap<String, crate::RegistryService>,
    /// Map of service keys to identifiers for lookup
    key_map: BTreeMap<String, String>,
}

impl Services {
    /// Create a new empty service registry
    pub fn new() -> Self {
        Self {
            service_map: BTreeMap::new(),
            key_map: BTreeMap::new(),
        }
    }

    /// Register an immutable service
    pub async fn add(&mut self, service_arc: Arc<dyn Service>) {
        let identifier = service_arc.identifier();

        let key = service_arc.key();
        let registry_service = service_arc.register(service_arc.clone()).await;

        self.service_map
            .insert(identifier.clone(), registry_service);
        self.key_map.insert(key.clone(), identifier.clone());

        let _ = service_arc.init_service().await;
    }

    /// Register a service with optional, payload-free lifecycle observations.
    #[cfg(feature = "observability")]
    pub async fn add_with_log_trace(
        &mut self,
        service_arc: Arc<dyn Service>,
        trace: &product_os_log_trace::LogTrace,
    ) {
        use crate::observability::{Registration, COMPLETED, DEGRADED};
        let mut observation = Registration::new(trace, "service");
        let identifier = service_arc.identifier();
        let key = service_arc.key();
        let registered = service_arc.register(service_arc.clone()).await;
        self.service_map.insert(identifier.clone(), registered);
        self.key_map.insert(key, identifier);
        observation.stage = "initialize";
        if service_arc.init_service().await.is_ok() {
            observation.finish(
                &COMPLETED,
                "Service registration and initialization returned successfully.",
            );
        } else {
            observation.finish(
                &DEGRADED,
                "The service was registered but initialization returned an error.",
            );
        }
    }

    /// Register a mutable service
    ///
    /// # Errors
    ///
    /// Returns `ServiceError::LockTimeout` if the lock cannot be acquired
    #[allow(clippy::await_holding_lock)]
    pub async fn add_mut(
        &mut self,
        service_arc_mut: Arc<Mutex<dyn Service>>,
    ) -> Result<(), ServiceError> {
        let service_locked = service_arc_mut.try_lock_for(core::time::Duration::new(10, 0));

        match service_locked {
            Some(mut service_mut) => {
                let identifier = service_mut.identifier();

                let key = service_mut.key();
                let registry_service = service_mut.register_mut(service_arc_mut.clone()).await;

                self.service_map
                    .insert(identifier.clone(), registry_service);
                self.key_map.insert(key.clone(), identifier.clone());

                let _ = service_mut.init_service_mut().await;
                Ok(())
            }
            None => Err(ServiceError::LockTimeout),
        }
    }

    /// Register a mutable service with lifecycle observations.
    #[cfg(feature = "observability")]
    #[allow(clippy::await_holding_lock)]
    pub async fn add_mut_with_log_trace(
        &mut self,
        service: Arc<Mutex<dyn Service>>,
        trace: &product_os_log_trace::LogTrace,
    ) -> Result<(), ServiceError> {
        use crate::observability::{Registration, COMPLETED, DEGRADED, FAILED};
        let mut observation = Registration::new(trace, "service");
        observation.stage = "lock";
        let Some(mut locked) = service.try_lock_for(core::time::Duration::from_secs(10)) else {
            observation.finish(&FAILED, "The service lock timed out before registration.");
            return Err(ServiceError::LockTimeout);
        };
        observation.stage = "register";
        let identifier = locked.identifier();
        let key = locked.key();
        let registered = locked.register_mut(service.clone()).await;
        self.service_map.insert(identifier.clone(), registered);
        self.key_map.insert(key, identifier);
        observation.stage = "initialize";
        if locked.init_service_mut().await.is_ok() {
            observation.finish(
                &COMPLETED,
                "Service registration and initialization returned successfully.",
            );
        } else {
            observation.finish(
                &DEGRADED,
                "The service was registered but initialization returned an error.",
            );
        }
        Ok(())
    }

    /// Remove a service by identifier
    pub fn remove(&mut self, identifier: &str) {
        let service = self.service_map.remove(identifier);
        match service {
            None => (),
            Some(s) => {
                self.key_map.remove(s.key.as_str());
            }
        };
    }

    /// Get an immutable reference to a service by identifier
    pub fn get(&self, identifier: &str) -> Option<&RegistryService> {
        self.service_map.get(identifier)
    }

    /// Get a mutable reference to a service by identifier
    pub fn get_mut(&mut self, identifier: &str) -> Option<&mut RegistryService> {
        self.service_map.get_mut(identifier)
    }

    /// Find a service by its lookup key
    pub fn find(&self, key: &str) -> Option<&RegistryService> {
        match self.key_map.get(key) {
            Some(result) => self.get(result.as_str()),
            None => None,
        }
    }

    /// Iterate over all services (immutable)
    pub fn list(&self) -> Iter<'_, String, RegistryService> {
        self.service_map.iter()
    }

    /// Iterate over all services (mutable)
    pub fn list_mut(&mut self) -> IterMut<'_, String, RegistryService> {
        self.service_map.iter_mut()
    }
}

impl Default for Services {
    fn default() -> Self {
        Self::new()
    }
}
