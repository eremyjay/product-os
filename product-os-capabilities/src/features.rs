use std::prelude::v1::*;

use crate::{FeatureError, RegistryFeature};
use matchit::Router;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fmt::{Debug, Formatter};
use std::sync::Arc;

/// Feature registry for managing HTTP route-based features
///
/// The `Features` struct maintains a collection of registered features with
/// path-based routing capabilities using the matchit router.
#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Features {
    /// Map of feature identifiers to registry entries
    feature_map: BTreeMap<String, crate::RegistryFeature>,
    /// Router for path matching
    #[serde(skip)]
    feature_router: Router<String>,
    /// Optional fallback feature identifier for catch-all routes
    feature_fallback: Option<String>,
}

impl Features {
    /// Create a new empty feature registry
    pub fn new() -> Self {
        Self {
            feature_map: BTreeMap::new(),
            feature_router: Router::new(),
            feature_fallback: None,
        }
    }

    /// Register an immutable feature
    ///
    /// # Errors
    ///
    /// Returns `FeatureError` if router setup fails
    pub async fn add(
        &mut self,
        feature_arc: Arc<dyn crate::Feature>,
        base_path: String,
        router: &mut product_os_router::ProductOSRouter,
    ) -> Result<(), FeatureError> {
        let registry_feature = feature_arc
            .register(feature_arc.clone(), base_path, router)
            .await;
        let identifier = registry_feature.identifier.clone();
        self.feature_map
            .insert(identifier.clone(), registry_feature);

        let _ = feature_arc.init_feature().await;

        self.setup_router()?;
        Ok(())
    }

    /// Register a feature with optional lifecycle observations.
    #[cfg(feature = "observability")]
    pub async fn add_with_log_trace(
        &mut self,
        feature: Arc<dyn crate::Feature>,
        base_path: String,
        router: &mut product_os_router::ProductOSRouter,
        trace: &product_os_log_trace::LogTrace,
    ) -> Result<(), FeatureError> {
        use crate::observability::{Registration, COMPLETED, DEGRADED, FAILED};
        let mut observation = Registration::new(trace, "feature");
        let registered = feature.register(feature.clone(), base_path, router).await;
        self.feature_map
            .insert(registered.identifier.clone(), registered);
        observation.stage = "initialize";
        let initialized = feature.init_feature().await.is_ok();
        observation.stage = "router";
        let result = self.setup_router();
        if result.is_err() {
            observation.finish(
                &FAILED,
                "The feature was registered but router setup returned an error.",
            );
        } else if !initialized {
            observation.stage = "initialize";
            observation.finish(
                &DEGRADED,
                "The feature was registered but initialization returned an error.",
            );
        } else {
            observation.finish(
                &COMPLETED,
                "Feature registration and router setup returned successfully.",
            );
        }
        result
    }

    /// Register a mutable feature
    ///
    /// # Errors
    ///
    /// Returns `FeatureError::LockTimeout` if the lock cannot be acquired, or other `FeatureError` variants if router setup fails
    #[allow(clippy::await_holding_lock)]
    pub async fn add_mut(
        &mut self,
        feature_arc_mut: Arc<Mutex<dyn crate::Feature>>,
        base_path: String,
        router: &mut product_os_router::ProductOSRouter,
    ) -> Result<(), FeatureError> {
        let feature_locked = feature_arc_mut.try_lock_for(core::time::Duration::new(10, 0));

        match feature_locked {
            Some(mut feature_mut) => {
                let registry_feature = feature_mut
                    .register_mut(feature_arc_mut.clone(), base_path, router)
                    .await;
                let identifier = registry_feature.identifier.clone();
                self.feature_map
                    .insert(identifier.clone(), registry_feature);

                let _ = feature_mut.init_feature_mut().await;

                self.setup_router()?;
                Ok(())
            }
            None => Err(FeatureError::LockTimeout),
        }
    }

    /// Register a mutable feature with lifecycle observations.
    #[cfg(feature = "observability")]
    #[allow(clippy::await_holding_lock)]
    pub async fn add_mut_with_log_trace(
        &mut self,
        feature: Arc<Mutex<dyn crate::Feature>>,
        base_path: String,
        router: &mut product_os_router::ProductOSRouter,
        trace: &product_os_log_trace::LogTrace,
    ) -> Result<(), FeatureError> {
        use crate::observability::{Registration, COMPLETED, DEGRADED, FAILED};
        let mut observation = Registration::new(trace, "feature");
        observation.stage = "lock";
        let Some(mut locked) = feature.try_lock_for(core::time::Duration::from_secs(10)) else {
            observation.finish(&FAILED, "The feature lock timed out before registration.");
            return Err(FeatureError::LockTimeout);
        };
        observation.stage = "register";
        let registered = locked
            .register_mut(feature.clone(), base_path, router)
            .await;
        self.feature_map
            .insert(registered.identifier.clone(), registered);
        observation.stage = "initialize";
        let initialized = locked.init_feature_mut().await.is_ok();
        observation.stage = "router";
        let result = self.setup_router();
        if result.is_err() {
            observation.finish(
                &FAILED,
                "The feature was registered but router setup returned an error.",
            );
        } else if !initialized {
            observation.stage = "initialize";
            observation.finish(
                &DEGRADED,
                "The feature was registered but initialization returned an error.",
            );
        } else {
            observation.finish(
                &COMPLETED,
                "Feature registration and router setup returned successfully.",
            );
        }
        result
    }

    /// Remove a feature by identifier
    ///
    /// # Errors
    ///
    /// Returns `FeatureError` if router setup fails after removal
    pub fn remove(&mut self, identifier: &str) -> Result<(), FeatureError> {
        self.feature_map.remove(identifier);

        self.setup_router()?;
        Ok(())
    }

    /// Get a feature by identifier
    pub fn get(&self, identifier: &str) -> Option<&RegistryFeature> {
        self.feature_map.get(identifier)
    }

    /// Find a feature by path, returning the feature and extracted path parameters
    pub fn find(&self, path: &str) -> Option<(&RegistryFeature, BTreeMap<String, String>)> {
        match self.feature_router.at(path) {
            Ok(result) => match self.get(result.value.as_str()) {
                None => None,
                Some(registry_feature) => {
                    let mut parameters = BTreeMap::new();

                    for (key, value) in result.params.iter() {
                        parameters.insert(key.to_string(), value.to_string());
                    }

                    Some((registry_feature, parameters))
                }
            },
            Err(_) => match &self.feature_fallback {
                None => None,
                Some(id) => {
                    let mut parameters = BTreeMap::new();

                    parameters.insert("*path".to_string(), path.to_string());

                    Some((self.feature_map.get(id.as_str()).unwrap(), parameters))
                }
            },
        }
    }

    /// Set up the internal router based on registered features
    ///
    /// # Errors
    ///
    /// Returns `FeatureError` if multiple fallback routes are defined or if path insertion fails
    pub fn setup_router(&mut self) -> Result<(), FeatureError> {
        self.feature_router = Router::new();
        self.feature_fallback = None;

        for (identifier, registry_feature) in self.feature_map.iter() {
            for path in &registry_feature.paths {
                if path.starts_with("/*") {
                    if self.feature_fallback.is_none() {
                        self.feature_fallback = Some(identifier.to_owned())
                    } else {
                        return Err(FeatureError::MultipleFallbacks {
                            identifier: identifier.clone(),
                        });
                    }
                } else {
                    self.feature_router
                        .insert(path, identifier.to_owned())
                        .map_err(|e| FeatureError::RouterInsertError {
                            identifier: identifier.clone(),
                            path: path.clone(),
                            details: e.to_string(),
                        })?;
                }
            }
        }
        Ok(())
    }
}

impl Default for Features {
    fn default() -> Self {
        Self::new()
    }
}

impl Debug for Features {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:?}", self.feature_map)
    }
}
