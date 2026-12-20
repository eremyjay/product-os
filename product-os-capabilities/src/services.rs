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
