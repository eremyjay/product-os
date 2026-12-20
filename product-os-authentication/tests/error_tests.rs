#![cfg(feature = "core_authentication")]

//! Tests for ProductOSAuthError enum
//!
//! Ensures error types maintain their API contract

use product_os_authentication::ProductOSAuthError;

/// Test that ProductOSAuthError variants exist and can be constructed
#[test]
fn test_auth_error_variants() {
    let storage_err = ProductOSAuthError::StorageError("test".to_string());
    let identity_err = ProductOSAuthError::IdentityError("test".to_string());
    let password_err = ProductOSAuthError::PasswordError("test".to_string());
    let provider_err = ProductOSAuthError::ProviderError("test".to_string());
    let config_err = ProductOSAuthError::ConfigError("test".to_string());

    assert!(format!("{:?}", storage_err).contains("StorageError"));
    assert!(format!("{:?}", identity_err).contains("IdentityError"));
    assert!(format!("{:?}", password_err).contains("PasswordError"));
    assert!(format!("{:?}", provider_err).contains("ProviderError"));
    assert!(format!("{:?}", config_err).contains("ConfigError"));
}

/// Test that error messages can be extracted
#[test]
fn test_auth_error_messages() {
    let storage_err = ProductOSAuthError::StorageError("storage failed".to_string());
    let identity_err = ProductOSAuthError::IdentityError("identity failed".to_string());
    let password_err = ProductOSAuthError::PasswordError("password failed".to_string());
    let provider_err = ProductOSAuthError::ProviderError("provider failed".to_string());
    let config_err = ProductOSAuthError::ConfigError("config failed".to_string());

    assert!(format!("{:?}", storage_err).contains("storage failed"));
    assert!(format!("{:?}", identity_err).contains("identity failed"));
    assert!(format!("{:?}", password_err).contains("password failed"));
    assert!(format!("{:?}", provider_err).contains("provider failed"));
    assert!(format!("{:?}", config_err).contains("config failed"));
}
