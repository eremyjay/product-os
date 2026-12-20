#![cfg(feature = "core_authentication")]

//! Integration tests for authentication workflows

#[cfg(all(test, feature = "core_authentication"))]
mod integration {
    /// Test full user registration and activation flow
    #[test]
    #[ignore = "requires database setup"]
    fn test_user_registration_flow() {}
}

/// API compatibility tests
#[cfg(test)]
mod api_compatibility {
    use product_os_authentication::*;

    #[test]
    fn test_public_structs_accessible() {
        let _ = ProductOSUserStatus::default();
        let _ = ProductOSUser::default();
    }

    #[test]
    fn test_public_enums_accessible() {
        let _ = ProductOSUserStatusType::Provisioned;
        let _ = ProductOSUserStatusType::Active;
        let _ = ProductOSLockedReason::Suspended;
        let _ = ProductOSAuthError::StorageError("".to_string());
        let _ = ProductOSAuthError::ConfigError("".to_string());
    }

    #[test]
    fn test_product_os_user_public_methods() {
        let user = ProductOSUser::new(
            "test@example.com".to_string(),
            "token".to_string(),
            serde_json::json!({}),
        );

        let _ = user.get_user_id();
        let _ = user.get_email();
        let _ = user.get_profile();
        let _ = user.get_status();
        let _ = user.can_login();
        let _ = user.get_identity(PROVIDER_PASSWORD);

        let _ = ProductOSUser::new_with_password(
            "test@example.com".to_string(),
            "token".to_string(),
            serde_json::json!({}),
            "password".to_string(),
        );
    }

    #[test]
    fn test_setup_auth_store_accessible() {
        use product_os_authentication::setup_auth_store;
        let _: fn(_, _, _) -> _ = setup_auth_store;
    }
}
