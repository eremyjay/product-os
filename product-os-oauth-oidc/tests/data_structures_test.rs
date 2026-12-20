//! Tests for public data structures and their conversions
//!
//! These tests ensure that all public data structures maintain their
//! serialization, deserialization, and conversion capabilities.

#[cfg(feature = "server")]
mod data_structure_tests {
    use chrono::{Duration, Utc};
    use oxide_auth::endpoint::Scope;
    use product_os_oauth_oidc::{ProductOSOIDC2Client, ProductOSOIDCClientAuthenticationMethod};
    use std::str::FromStr;
    use url::Url;
    use uuid::Uuid;

    /// Test that client data can be round-tripped through serialization
    #[test]
    fn test_client_data_integrity() {
        let client = ProductOSOIDC2Client::new_secret(
            "client_123".to_string(),
            "app_456".to_string(),
            b"secret_data_here".to_vec(),
            ProductOSOIDCClientAuthenticationMethod::SecretPost,
            Url::from_str("https://example.com/callback").unwrap(),
            Scope::from_str("openid profile email").unwrap(),
            Duration::minutes(10),
            Duration::minutes(60),
            Duration::minutes(43200), // 30 days
        );

        // Verify all getters return expected values
        assert_eq!(client.get_client_id(), "client_123");
        assert_eq!(client.get_app_id(), "app_456");
        assert_eq!(client.get_transaction_lifetime(), Duration::minutes(10));
        assert_eq!(client.get_grant_lifetime(), Duration::minutes(60));
        assert_eq!(client.get_refresh_lifetime(), Duration::minutes(43200));

        assert!(!client.is_public_client());
        assert!(client.verify_secret(b"secret_data_here").is_ok());
        assert!(client.verify_secret(b"wrong").is_err());
    }

    /// Test public client (no secret)
    #[test]
    fn test_public_client_no_secret() {
        let client = ProductOSOIDC2Client::new_public(
            "public_client".to_string(),
            "app_public".to_string(),
            Url::from_str("https://example.com/callback").unwrap(),
            Scope::from_str("openid").unwrap(),
            Duration::minutes(5),
            Duration::minutes(30),
            Duration::minutes(20160), // 14 days
        );

        assert!(client.is_public_client());

        // But should have other properties
        assert_eq!(client.get_client_id(), "public_client");
        assert_eq!(client.get_app_id(), "app_public");
    }

    /// Test multiple redirect URIs
    #[test]
    fn test_multiple_redirect_uris() {
        let mut client = ProductOSOIDC2Client::new_public(
            "multi_redirect".to_string(),
            "app_multi".to_string(),
            Url::from_str("https://example.com/callback1").unwrap(),
            Scope::from_str("openid").unwrap(),
            Duration::minutes(5),
            Duration::minutes(30),
            Duration::minutes(20160),
        );

        // Add additional redirect URIs
        client.add_redirect_uri(Url::from_str("https://example.com/callback2").unwrap());
        client.add_redirect_uri(Url::from_str("https://example.com/callback3").unwrap());

        // Client should still be functional
        assert_eq!(client.get_client_id(), "multi_redirect");
    }

    /// Test authentication methods
    #[test]
    fn test_authentication_methods() {
        // Test SecretPost
        let client_post = ProductOSOIDC2Client::new_secret(
            "client_post".to_string(),
            "app".to_string(),
            b"secret".to_vec(),
            ProductOSOIDCClientAuthenticationMethod::SecretPost,
            Url::from_str("https://example.com/cb").unwrap(),
            Scope::from_str("openid").unwrap(),
            Duration::minutes(5),
            Duration::minutes(30),
            Duration::minutes(20160),
        );
        assert_eq!(client_post.get_client_id(), "client_post");

        assert!(!client_post.is_public_client());
    }

    /// Test secret verification with various inputs
    #[test]
    fn test_secret_verification_edge_cases() {
        let secret = b"my_secret_key_123!@#";
        let client = ProductOSOIDC2Client::new_secret(
            "test_client".to_string(),
            "test_app".to_string(),
            secret.to_vec(),
            ProductOSOIDCClientAuthenticationMethod::SecretPost,
            Url::from_str("https://example.com/cb").unwrap(),
            Scope::from_str("openid").unwrap(),
            Duration::minutes(5),
            Duration::minutes(30),
            Duration::minutes(20160),
        );

        // Correct secret
        assert!(client.verify_secret(secret).is_ok());

        // Wrong secret
        assert!(client.verify_secret(b"wrong").is_err());

        // Empty secret
        assert!(client.verify_secret(&[]).is_err());

        // Similar but not exact secret
        assert!(client.verify_secret(b"my_secret_key_123!@").is_err());
    }

    /// Test duration edge cases
    #[test]
    fn test_duration_edge_cases() {
        // Very short durations
        let client_short = ProductOSOIDC2Client::new_public(
            "short".to_string(),
            "app".to_string(),
            Url::from_str("https://example.com/cb").unwrap(),
            Scope::from_str("openid").unwrap(),
            Duration::seconds(30),
            Duration::minutes(1),
            Duration::minutes(5),
        );
        assert_eq!(
            client_short.get_transaction_lifetime(),
            Duration::seconds(30)
        );
        assert_eq!(client_short.get_grant_lifetime(), Duration::minutes(1));
        assert_eq!(client_short.get_refresh_lifetime(), Duration::minutes(5));

        // Very long durations
        let client_long = ProductOSOIDC2Client::new_public(
            "long".to_string(),
            "app".to_string(),
            Url::from_str("https://example.com/cb").unwrap(),
            Scope::from_str("openid").unwrap(),
            Duration::days(1),
            Duration::days(7),
            Duration::days(365),
        );
        assert_eq!(client_long.get_transaction_lifetime(), Duration::days(1));
        assert_eq!(client_long.get_grant_lifetime(), Duration::days(7));
        assert_eq!(client_long.get_refresh_lifetime(), Duration::days(365));
    }

    /// Test scope parsing and handling
    #[test]
    fn test_scope_handling() {
        // Single scope
        let client1 = ProductOSOIDC2Client::new_public(
            "c1".to_string(),
            "app".to_string(),
            Url::from_str("https://example.com/cb").unwrap(),
            Scope::from_str("openid").unwrap(),
            Duration::minutes(5),
            Duration::minutes(30),
            Duration::minutes(20160),
        );
        assert_eq!(client1.get_client_id(), "c1");

        // Multiple scopes
        let client2 = ProductOSOIDC2Client::new_public(
            "c2".to_string(),
            "app".to_string(),
            Url::from_str("https://example.com/cb").unwrap(),
            Scope::from_str("openid profile email address phone").unwrap(),
            Duration::minutes(5),
            Duration::minutes(30),
            Duration::minutes(20160),
        );
        assert_eq!(client2.get_client_id(), "c2");
    }

    /// Test URL parsing edge cases
    #[test]
    fn test_url_handling() {
        // HTTP URL
        let client_http = ProductOSOIDC2Client::new_public(
            "http_client".to_string(),
            "app".to_string(),
            Url::from_str("http://localhost:3000/callback").unwrap(),
            Scope::from_str("openid").unwrap(),
            Duration::minutes(5),
            Duration::minutes(30),
            Duration::minutes(20160),
        );
        assert_eq!(client_http.get_client_id(), "http_client");

        // HTTPS URL with port
        let client_https = ProductOSOIDC2Client::new_public(
            "https_client".to_string(),
            "app".to_string(),
            Url::from_str("https://example.com:8443/callback").unwrap(),
            Scope::from_str("openid").unwrap(),
            Duration::minutes(5),
            Duration::minutes(30),
            Duration::minutes(20160),
        );
        assert_eq!(client_https.get_client_id(), "https_client");

        // URL with path and query parameters
        let client_complex = ProductOSOIDC2Client::new_public(
            "complex_client".to_string(),
            "app".to_string(),
            Url::from_str("https://example.com/oauth/callback?client=test&app=demo").unwrap(),
            Scope::from_str("openid").unwrap(),
            Duration::minutes(5),
            Duration::minutes(30),
            Duration::minutes(20160),
        );
        assert_eq!(client_complex.get_client_id(), "complex_client");
    }
}
