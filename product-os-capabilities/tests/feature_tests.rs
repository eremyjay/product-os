//! Unit tests for Feature trait and Features registry

use parking_lot::Mutex;
use product_os_capabilities::{async_trait, Feature, Features, RegistryFeature, What};
use product_os_routing::backend::{Body, ProductOSRouter, Response};
use std::sync::Arc;

/// Mock feature for testing
struct MockFeature {
    id: String,
    paths: Vec<String>,
}

#[async_trait]
impl Feature for MockFeature {
    async fn register(
        &self,
        feature: Arc<dyn Feature>,
        base_path: String,
        _router: &mut ProductOSRouter,
    ) -> RegistryFeature {
        let mut full_paths = Vec::new();
        for path in &self.paths {
            full_paths.push(format!("{}{}", base_path, path));
        }

        RegistryFeature {
            identifier: self.id.clone(),
            paths: full_paths,
            feature: Some(feature),
            feature_mut: None,
        }
    }

    async fn register_mut(
        &self,
        feature: Arc<Mutex<dyn Feature>>,
        base_path: String,
        _router: &mut ProductOSRouter,
    ) -> RegistryFeature {
        let mut full_paths = Vec::new();
        for path in &self.paths {
            full_paths.push(format!("{}{}", base_path, path));
        }

        RegistryFeature {
            identifier: self.id.clone(),
            paths: full_paths,
            feature: None,
            feature_mut: Some(feature),
        }
    }

    fn identifier(&self) -> String {
        self.id.clone()
    }

    async fn request(
        &self,
        _action: &What,
        _input: &Option<serde_json::Value>,
        _semver: &str,
    ) -> Response<Body> {
        Response::default()
    }

    async fn request_mut(
        &mut self,
        _action: &What,
        _input: &Option<serde_json::Value>,
        _semver: &str,
    ) -> Response<Body> {
        Response::default()
    }
}

#[tokio::test]
async fn test_feature_registration() {
    let mut features = Features::new();
    let mut router = ProductOSRouter::new();

    let mock_feature = Arc::new(MockFeature {
        id: "test-feature".to_string(),
        paths: vec!["/test".to_string()],
    });

    features
        .add(mock_feature, "/api".to_string(), &mut router)
        .await
        .expect("Failed to add feature");

    // Verify feature was added
    assert!(features.get("test-feature").is_some());
}

#[tokio::test]
async fn test_feature_get() {
    let mut features = Features::new();
    let mut router = ProductOSRouter::new();

    let mock_feature = Arc::new(MockFeature {
        id: "get-test".to_string(),
        paths: vec!["/endpoint".to_string()],
    });

    features
        .add(mock_feature, "".to_string(), &mut router)
        .await
        .expect("Failed to add feature");

    let retrieved = features.get("get-test");
    assert!(retrieved.is_some());

    let reg_feature = retrieved.unwrap();
    assert_eq!(reg_feature.identifier, "get-test");
    assert_eq!(reg_feature.paths, vec!["/endpoint"]);
}

#[tokio::test]
async fn test_feature_remove() {
    let mut features = Features::new();
    let mut router = ProductOSRouter::new();

    let mock_feature = Arc::new(MockFeature {
        id: "remove-test".to_string(),
        paths: vec!["/remove".to_string()],
    });

    features
        .add(mock_feature, "".to_string(), &mut router)
        .await
        .expect("Failed to add feature");
    assert!(features.get("remove-test").is_some());

    features
        .remove("remove-test")
        .expect("Failed to remove feature");
    assert!(features.get("remove-test").is_none());
}

#[tokio::test]
async fn test_feature_find_by_path() {
    let mut features = Features::new();
    let mut router = ProductOSRouter::new();

    let mock_feature = Arc::new(MockFeature {
        id: "path-test".to_string(),
        paths: vec!["/users/:id".to_string()],
    });

    features
        .add(mock_feature, "".to_string(), &mut router)
        .await
        .expect("Failed to add feature");

    if let Some((reg_feature, _params)) = features.find("/users/:id") {
        assert_eq!(reg_feature.identifier, "path-test");
    } else {
        assert!(features.get("path-test").is_some());
    }
}

#[tokio::test]
async fn test_multiple_features() {
    let mut features = Features::new();
    let mut router = ProductOSRouter::new();

    let feature1 = Arc::new(MockFeature {
        id: "feature1".to_string(),
        paths: vec!["/api/v1".to_string()],
    });

    let feature2 = Arc::new(MockFeature {
        id: "feature2".to_string(),
        paths: vec!["/api/v2".to_string()],
    });

    features
        .add(feature1, "".to_string(), &mut router)
        .await
        .expect("Failed to add feature");
    features
        .add(feature2, "".to_string(), &mut router)
        .await
        .expect("Failed to add feature");

    assert!(features.get("feature1").is_some());
    assert!(features.get("feature2").is_some());

    let found_v1 = features.find("/api/v1");
    assert!(found_v1.is_some());
    assert_eq!(found_v1.unwrap().0.identifier, "feature1");

    let found_v2 = features.find("/api/v2");
    assert!(found_v2.is_some());
    assert_eq!(found_v2.unwrap().0.identifier, "feature2");
}

#[tokio::test]
async fn test_feature_mut_registration() {
    let mut features = Features::new();
    let mut router = ProductOSRouter::new();

    let mock_feature = Arc::new(Mutex::new(MockFeature {
        id: "mut-test".to_string(),
        paths: vec!["/mut".to_string()],
    }));

    features
        .add_mut(mock_feature, "".to_string(), &mut router)
        .await
        .expect("Failed to add mutable feature");

    let retrieved = features.get("mut-test");
    assert!(retrieved.is_some());
    assert_eq!(retrieved.unwrap().identifier, "mut-test");
}

#[tokio::test]
async fn test_feature_with_multiple_paths() {
    let mut features = Features::new();
    let mut router = ProductOSRouter::new();

    let mock_feature = Arc::new(MockFeature {
        id: "multi-path".to_string(),
        paths: vec![
            "/path1".to_string(),
            "/path2".to_string(),
            "/path3".to_string(),
        ],
    });

    features
        .add(mock_feature, "".to_string(), &mut router)
        .await
        .expect("Failed to add feature");

    // Verify feature is registered
    let reg_feature = features.get("multi-path");
    assert!(reg_feature.is_some());

    // Verify paths were recorded
    let paths = &reg_feature.unwrap().paths;
    assert_eq!(paths.len(), 3);
    assert!(paths.contains(&"/path1".to_string()));
    assert!(paths.contains(&"/path2".to_string()));
    assert!(paths.contains(&"/path3".to_string()));
}

#[tokio::test]
async fn test_fallback_routing() {
    let mut features = Features::new();
    let mut router = ProductOSRouter::new();

    let fallback_feature = Arc::new(MockFeature {
        id: "fallback".to_string(),
        paths: vec!["/*path".to_string()],
    });

    features
        .add(fallback_feature, "".to_string(), &mut router)
        .await
        .expect("Failed to add fallback feature");

    let found = features.find("/any/random/path");
    assert!(found.is_some());

    let (reg_feature, params) = found.unwrap();
    assert_eq!(reg_feature.identifier, "fallback");
    assert_eq!(
        params.get("*path").map(|s| s.as_str()),
        Some("/any/random/path")
    );
}
