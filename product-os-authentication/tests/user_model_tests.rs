#![cfg(feature = "core_authentication")]

//! Unit tests for ProductOSUser model and related types

use product_os_authentication::{
    ProductOSAuthError, ProductOSLockedReason, ProductOSUser, ProductOSUserStatus,
    ProductOSUserStatusType, PROVIDER_EMAIL, PROVIDER_PASSWORD,
};

#[test]
fn test_user_new() {
    let email = "test@example.com".to_string();
    let activation_token = "test_token".to_string();
    let profile = serde_json::json!({"name": "Test User"});

    let user = ProductOSUser::new(email.clone(), activation_token.clone(), profile.clone());

    assert_eq!(user.get_profile(), profile);
    assert!(!user.can_login());

    let status = user.get_status();
    match &status.status {
        ProductOSUserStatusType::Created(token) => {
            assert_eq!(token, &activation_token);
        }
        _ => panic!("Expected Created status"),
    }
}

#[test]
fn test_user_new_with_password() {
    let email = "test@example.com".to_string();
    let activation_token = "test_token".to_string();
    let profile = serde_json::json!({"name": "Test User"});
    let password = "secure_password_123".to_string();

    let result = ProductOSUser::new_with_password(
        email.clone(),
        activation_token.clone(),
        profile.clone(),
        password.clone(),
    );

    assert!(result.is_ok());
    let user = result.unwrap();

    assert!(user.get_identity(PROVIDER_PASSWORD).is_ok());
    assert_eq!(user.get_identity(PROVIDER_PASSWORD).unwrap(), email);
    assert!(user.check_password(&password).is_ok());
    assert!(user.check_password("wrong_password").is_err());
}

#[test]
fn test_link_federated_identity() {
    let email = "test@example.com".to_string();
    let mut user = ProductOSUser::new(email, "token".to_string(), serde_json::json!({}));

    user.link_federated_identity(
        "google",
        "google_user_id_123".to_string(),
        Some(b"token".to_vec()),
    );

    assert_eq!(user.get_identity("google").unwrap(), "google_user_id_123");
    assert!(user.get_identity_secret("google").is_ok());
}

#[test]
fn test_user_check_password() {
    let email = "test@example.com".to_string();
    let password = "my_secure_password".to_string();

    let user = ProductOSUser::new_with_password(
        email,
        "token".to_string(),
        serde_json::json!({}),
        password.clone(),
    )
    .unwrap();

    assert!(user.check_password(&password).is_ok());
    assert!(user.check_password("wrong_password").is_err());
}

#[test]
fn test_user_check_password_no_password() {
    let user = ProductOSUser::new(
        "test@example.com".to_string(),
        "token".to_string(),
        serde_json::json!({}),
    );

    let result = user.check_password("any_password");
    assert!(result.is_err());
    match result {
        Err(ProductOSAuthError::PasswordError(msg)) => {
            assert!(msg.contains("not a valid login method"));
        }
        _ => panic!("Expected PasswordError"),
    }
}

#[test]
fn test_user_can_login_statuses() {
    let mut user = ProductOSUser::new(
        "test@example.com".to_string(),
        "token".to_string(),
        serde_json::json!({}),
    );

    assert!(!user.can_login());

    user.update_status(ProductOSUserStatus {
        status: ProductOSUserStatusType::Provisioned,
    });
    assert!(user.can_login());

    user.update_status(ProductOSUserStatus {
        status: ProductOSUserStatusType::Active,
    });
    assert!(user.can_login());

    user.update_status(ProductOSUserStatus {
        status: ProductOSUserStatusType::Locked(ProductOSLockedReason::Suspended),
    });
    assert!(!user.can_login());
}

#[test]
fn test_user_getters() {
    let email = "test@example.com".to_string();
    let profile = serde_json::json!({"name": "Test", "age": 30});

    let user = ProductOSUser::new(email.clone(), "token".to_string(), profile.clone());

    assert_ne!(user.get_user_id().to_string(), "");
    assert_eq!(user.get_profile(), profile);
    assert_eq!(user.get_email(), email);
}

#[test]
fn test_user_get_identity() {
    let email = "test@example.com".to_string();
    let user = ProductOSUser::new_with_password(
        email.clone(),
        "token".to_string(),
        serde_json::json!({}),
        "password".to_string(),
    )
    .unwrap();

    assert_eq!(user.get_identity(PROVIDER_PASSWORD).unwrap(), email);
    assert!(user.get_identity("google").is_err());
}

#[test]
fn test_user_get_identity_secret() {
    let user = ProductOSUser::new_with_password(
        "test@example.com".to_string(),
        "token".to_string(),
        serde_json::json!({}),
        "password".to_string(),
    )
    .unwrap();

    assert!(!user
        .get_identity_secret(PROVIDER_PASSWORD)
        .unwrap()
        .is_empty());
    assert!(user.get_identity_secret(PROVIDER_EMAIL).is_err());
}

#[test]
fn test_user_update_status() {
    let mut user = ProductOSUser::new(
        "test@example.com".to_string(),
        "token".to_string(),
        serde_json::json!({}),
    );

    user.update_status(ProductOSUserStatus {
        status: ProductOSUserStatusType::Provisioned,
    });
    assert!(matches!(
        user.get_status().status,
        ProductOSUserStatusType::Provisioned
    ));
}

#[test]
fn test_user_status_serde() {
    let status = ProductOSUserStatus {
        status: ProductOSUserStatusType::Active,
    };

    let json = serde_json::to_string(&status).unwrap();
    let deserialized: ProductOSUserStatus = serde_json::from_str(&json).unwrap();
    assert!(matches!(
        deserialized.status,
        ProductOSUserStatusType::Active
    ));
}

#[test]
fn test_provider_constants() {
    assert_eq!(PROVIDER_PASSWORD, "password");
    assert_eq!(PROVIDER_EMAIL, "email");
}

#[test]
fn test_locked_reason_variants() {
    let _suspended = ProductOSLockedReason::Suspended;
    let _password_expired = ProductOSLockedReason::PasswordExpired;
    let _password_retries = ProductOSLockedReason::PasswordRetries;
}

#[test]
fn test_defaults() {
    let user = ProductOSUser::default();
    assert!(user.get_profile().is_object());

    let status = ProductOSUserStatus::default();
    assert!(matches!(status.status, ProductOSUserStatusType::Created(_)));
}
