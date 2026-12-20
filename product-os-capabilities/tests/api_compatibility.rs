//! API Compatibility Tests
//!
//! These tests verify that the public API surface remains stable and unchanged.
//! They serve as a contract to prevent accidental breaking changes.

use product_os_capabilities::{
    Features, RegistryFeature, RegistryService, ServiceError, Services, What,
};

/// Verify all public types are accessible
#[test]
fn test_public_types_accessible() {
    let _what_char = What::Characteristic("test".to_string());
    let _what_id = What::Id(42);

    let _features = Features::new();
    let _services = Services::new();
}

/// Verify trait bounds and Send + Sync requirements
#[test]
fn test_trait_bounds() {
    fn assert_send<T: Send>() {}
    fn assert_sync<T: Sync>() {}

    assert_send::<Features>();
    assert_sync::<Features>();
    assert_send::<Services>();
    assert_sync::<Services>();
}

/// Test ServiceError Display implementation
#[test]
fn test_service_error_display() {
    let error = ServiceError::GenericError("test error".to_string());
    let display_string = format!("{}", error);
    assert_eq!(display_string, "test error");
}

/// Verify What enum pattern matching
#[test]
fn test_what_enum_matching() {
    let char_what = What::Characteristic("action".to_string());
    match char_what {
        What::Characteristic(s) => assert_eq!(s, "action"),
        What::Id(_) => panic!("Wrong variant"),
    }

    let id_what = What::Id(5);
    match id_what {
        What::Id(n) => assert_eq!(n, 5),
        What::Characteristic(_) => panic!("Wrong variant"),
    }
}

/// Test that RegistryFeature can be created (via trait implementations)
#[test]
fn test_registry_feature_debug() {
    let reg_feature = RegistryFeature {
        identifier: "test-feature".to_string(),
        paths: vec!["/test".to_string(), "/api/v1".to_string()],
        feature: None,
        feature_mut: None,
    };

    let debug_output = format!("{:?}", reg_feature);
    assert!(debug_output.contains("test-feature"));
    assert!(debug_output.contains("/test"));
}

/// Test that RegistryService can be created and methods are accessible
#[test]
fn test_registry_service_methods() {
    let reg_service = RegistryService {
        identifier: "test-service".to_string(),
        key: "test-key".to_string(),
        kind: "worker".to_string(),
        active: true,
        enabled: true,
        created_at: 0,
        updated_at: 0,
        service: None,
        service_mut: None,
    };

    assert_eq!(reg_service.identifier(), "test-service");
    assert_eq!(reg_service.key(), "test-key");
    assert!(reg_service.is_enabled());
    assert!(reg_service.is_active());

    let debug_output = format!("{:?}", reg_service);
    assert!(debug_output.contains("test-service"));
}

/// Test Features registry basic operations
#[test]
fn test_features_new() {
    let features = Features::new();
    let debug_output = format!("{:?}", features);
    assert!(!debug_output.is_empty());
}

/// Test Services registry basic operations
#[test]
fn test_services_new() {
    let services = Services::new();
    let _debug = format!("{:?}", services);
}

/// Verify Features public methods exist
#[test]
fn test_features_public_methods() {
    let mut features = Features::new();

    assert!(features.get("non-existent").is_none());
    assert!(features.find("/non-existent").is_none());
    let _ = features.remove("non-existent");
}

/// Verify Services public methods exist
#[test]
fn test_services_public_methods() {
    let mut services = Services::new();

    assert!(services.get("non-existent").is_none());
    assert!(services.get_mut("non-existent").is_none());
    assert!(services.find("non-existent-key").is_none());
    assert_eq!(services.list().count(), 0);
    assert_eq!(services.list_mut().count(), 0);
    services.remove("non-existent");
}

/// Test now_millis helper function
#[test]
fn test_now_millis() {
    let ts = product_os_capabilities::now_millis();
    assert!(ts > 0);
}

#[cfg(feature = "feature_service")]
#[test]
fn test_feature_service_trait_exists() {
    use product_os_capabilities::FeatureService;

    fn _assert_feature_service<T: FeatureService>() {}
}
