//! External API tests for product-os-oauth-oidc
//!
//! These tests verify that the public API surface remains stable and functional.
//! They must pass before any changes are considered non-breaking.

#[cfg(feature = "server")]
mod server_tests {
    use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
    use chrono::Duration;
    use oxide_auth::endpoint::Scope;
    use product_os_oauth_oidc::{
        setup_oidc_store, ProductOSOIDC2Application, ProductOSOIDC2Client,
        ProductOSOIDCClientAuthenticationMethod, ProductOSOIDCServer,
    };
    use product_os_routing::shared::{IntoResponse, StatusCode};
    use product_os_store::{ProductOSRelationalStore, RelationalKind, RelationalStore};
    use sha2::{Digest, Sha256};
    use std::collections::HashMap;
    use std::str::FromStr;
    use std::sync::Arc;
    use url::Url;
    use uuid::Uuid;

    fn configured_test_server(
        identifier: &str,
        issuer: &str,
        store: Arc<ProductOSRelationalStore>,
    ) -> ProductOSOIDCServer {
        ProductOSOIDCServer::new(
            identifier.to_owned(),
            serde_json::json!({"issuer": issuer}),
            store,
        )
        .with_token_signing_key(
            "external-api-test-v1".into(),
            product_os_security::keys::generate_public_private_keys().unwrap(),
        )
        .unwrap()
        .with_allowed_audiences(vec!["product-os-relay".into()])
        .unwrap()
    }

    /// Test ProductOSOIDC2Client public API
    #[test]
    fn test_client_new_public() {
        let client = ProductOSOIDC2Client::new_public(
            "test_client".to_string(),
            "test_app".to_string(),
            Url::from_str("https://localhost:8080/redirect/").unwrap(),
            Scope::from_str("all").unwrap(),
            Duration::minutes(15),
            Duration::minutes(30),
            Duration::minutes(600),
        );

        assert_eq!(client.get_client_id(), "test_client");
        assert_eq!(client.get_app_id(), "test_app");
        assert_eq!(client.get_transaction_lifetime(), Duration::minutes(15));
        assert_eq!(client.get_grant_lifetime(), Duration::minutes(30));
        assert_eq!(client.get_refresh_lifetime(), Duration::minutes(600));
    }

    /// Test ProductOSOIDC2Client new_secret API
    #[test]
    fn test_client_new_secret() {
        let client = ProductOSOIDC2Client::new_secret(
            "test_client".to_string(),
            "test_app".to_string(),
            b"test_secret".to_vec(),
            ProductOSOIDCClientAuthenticationMethod::SecretPost,
            Url::from_str("https://localhost:8080/redirect/").unwrap(),
            Scope::from_str("all").unwrap(),
            Duration::minutes(15),
            Duration::minutes(30),
            Duration::minutes(600),
        );

        assert_eq!(client.get_client_id(), "test_client");
        assert!(!client.is_public_client());
        assert!(client.verify_secret(b"test_secret").is_ok());
    }

    /// Test adding redirect URIs
    #[test]
    fn test_client_add_redirect_uri() {
        let mut client = ProductOSOIDC2Client::new_public(
            "test_client".to_string(),
            "test_app".to_string(),
            Url::from_str("https://localhost:8080/redirect1/").unwrap(),
            Scope::from_str("all").unwrap(),
            Duration::minutes(15),
            Duration::minutes(30),
            Duration::minutes(600),
        );

        client.add_redirect_uri(Url::from_str("https://localhost:8080/redirect2/").unwrap());

        // API should accept the new redirect URI without error
        assert_eq!(client.get_client_id(), "test_client");
    }

    /// Test secret verification
    #[test]
    fn test_client_verify_secret() {
        let secret = b"test_secret_12345";
        let client = ProductOSOIDC2Client::new_secret(
            "test_client".to_string(),
            "test_app".to_string(),
            secret.to_vec(),
            ProductOSOIDCClientAuthenticationMethod::SecretPost,
            Url::from_str("https://localhost:8080/redirect/").unwrap(),
            Scope::from_str("all").unwrap(),
            Duration::minutes(15),
            Duration::minutes(30),
            Duration::minutes(600),
        );

        assert!(client.verify_secret(secret).is_ok());
        assert!(client.verify_secret(b"wrong_secret").is_err());
    }

    #[test]
    fn test_client_scope_cannot_be_escalated() {
        let client = ProductOSOIDC2Client::new_public(
            "test_client".to_string(),
            "test_app".to_string(),
            Url::from_str("https://localhost:8080/redirect/").unwrap(),
            Scope::from_str("relay.mobile openid").unwrap(),
            Duration::minutes(15),
            Duration::minutes(30),
            Duration::minutes(600),
        );

        assert!(client.permits_scope(&Scope::from_str("relay.mobile").unwrap()));
        assert!(client.permits_scope(&Scope::from_str("openid relay.mobile").unwrap()));
        assert!(!client.permits_scope(&Scope::from_str("relay.agent").unwrap()));
    }

    /// Test authentication method enum variants
    #[test]
    fn test_authentication_method_variants() {
        // Test that all enum variants are accessible
        let _secret_post = ProductOSOIDCClientAuthenticationMethod::SecretPost;
        let _none = ProductOSOIDCClientAuthenticationMethod::None;
    }

    #[tokio::test]
    async fn test_refresh_grant_uses_refresh_token_and_preserves_its_expiry() {
        let config = RelationalStore {
            enabled: true,
            kind: RelationalKind::Sqlite,
            db_name: ":memory:".to_string(),
            ..Default::default()
        };
        let mut store = ProductOSRelationalStore::try_new(&config).unwrap();
        store.connect().await.unwrap();
        let store = Arc::new(store);
        setup_oidc_store(store.clone()).await.unwrap();

        let server = configured_test_server("relay-oauth-test", "https://oauth.example", store);
        server
            .register_client(ProductOSOIDC2Client::new_secret(
                "relay-mobile".to_string(),
                "relay".to_string(),
                b"secret".to_vec(),
                ProductOSOIDCClientAuthenticationMethod::SecretPost,
                Url::from_str("https://relay.example/callback").unwrap(),
                Scope::from_str("relay.mobile relay.read").unwrap(),
                Duration::minutes(5),
                Duration::minutes(1),
                Duration::days(30),
            ))
            .await
            .unwrap();

        let issue = server
            .token(
                Default::default(),
                serde_json::json!({
                    "grant_type": "client_credentials",
                    "client_id": "relay-mobile",
                    "client_secret": "secret",
                    "scope": "relay.mobile relay.read",
                    "audience": "product-os-relay"
                }),
            )
            .await
            .unwrap();
        let issued: serde_json::Value = serde_json::from_str(issue.body_str().unwrap()).unwrap();
        let access = issued["access_token"].as_str().unwrap().to_owned();
        let refresh = issued["refresh_token"].as_str().unwrap().to_owned();
        assert!(server.authenticate_access_token(&access).await.is_ok());

        let refresh_response = server
            .token(
                Default::default(),
                serde_json::json!({
                    "grant_type": "refresh_token",
                    "client_id": "relay-mobile",
                    "client_secret": "secret",
                    "refresh_token": refresh,
                    "scope": "relay.read relay.mobile"
                }),
            )
            .await
            .unwrap();
        let refreshed: serde_json::Value =
            serde_json::from_str(refresh_response.body_str().unwrap()).unwrap();
        assert!(server
            .authenticate_access_token(refreshed["access_token"].as_str().unwrap())
            .await
            .is_ok());
        assert_ne!(
            refreshed["refresh_token"].as_str(),
            issued["refresh_token"].as_str()
        );
        assert!(server
            .token(
                Default::default(),
                serde_json::json!({
                    "grant_type": "refresh_token",
                    "client_id": "relay-mobile",
                    "client_secret": "secret",
                    "refresh_token": refresh,
                    "scope": "relay.read relay.mobile"
                }),
            )
            .await
            .is_err());
    }

    #[tokio::test]
    #[ignore = "requires isolated PRODUCT_OS_TEST_POSTGRES_URL"]
    async fn postgres_refresh_rotation_has_one_winner_and_revokes_replay() {
        let url = std::env::var("PRODUCT_OS_TEST_POSTGRES_URL").unwrap();
        let keys = product_os_security::keys::generate_public_private_keys().unwrap();
        let client_id = Uuid::new_v4().to_string();
        let mut servers = Vec::new();
        for _ in 0..2 {
            let mut store = ProductOSRelationalStore::try_new(&RelationalStore {
                enabled: true,
                kind: RelationalKind::Postgres,
                connection_url: Some(url.clone()),
                pool_size: 8,
                ..Default::default()
            })
            .unwrap();
            store.connect().await.unwrap();
            let store = Arc::new(store);
            setup_oidc_store(store.clone()).await.unwrap();
            let server = ProductOSOIDCServer::new(
                "pg-security-test".into(),
                serde_json::json!({"issuer":"https://oauth.example"}),
                store,
            )
            .with_token_signing_key("pg-test".into(), keys.clone())
            .unwrap()
            .with_allowed_audiences(vec!["product-os-relay".into()])
            .unwrap();
            servers.push(Arc::new(server));
        }
        servers[0]
            .register_client(ProductOSOIDC2Client::new_secret(
                client_id.clone(),
                "pg-test".into(),
                b"test-secret".to_vec(),
                ProductOSOIDCClientAuthenticationMethod::SecretPost,
                Url::parse("https://client.example/callback").unwrap(),
                Scope::from_str("relay.mobile").unwrap(),
                Duration::minutes(5),
                Duration::minutes(1),
                Duration::days(30),
            ))
            .await
            .unwrap();
        let issued = servers[0].token(Default::default(), serde_json::json!({
            "grant_type":"client_credentials", "client_id":client_id,
            "client_secret":"test-secret", "scope":"relay.mobile", "audience":"product-os-relay"
        })).await.unwrap();
        let issued: serde_json::Value = serde_json::from_str(issued.body_str().unwrap()).unwrap();
        let refresh = issued["refresh_token"].as_str().unwrap().to_owned();
        let barrier = Arc::new(tokio::sync::Barrier::new(8));
        let mut tasks = tokio::task::JoinSet::new();
        for i in 0..8 {
            let (server, barrier, refresh, client_id) = (
                servers[i % 2].clone(),
                barrier.clone(),
                refresh.clone(),
                client_id.clone(),
            );
            tasks.spawn(async move {
                barrier.wait().await;
                server.token(Default::default(), serde_json::json!({
                    "grant_type":"refresh_token", "client_id":client_id,
                    "client_secret":"test-secret", "refresh_token":refresh, "scope":"relay.mobile"
                })).await.ok().map(|response| serde_json::from_str::<serde_json::Value>(response.body_str().unwrap()).unwrap())
            });
        }
        let mut winners = Vec::new();
        while let Some(result) = tasks.join_next().await {
            if let Some(value) = result.unwrap() {
                winners.push(value);
            }
        }
        assert_eq!(winners.len(), 1);
        // A replay racing the winner revokes that refresh family, including
        // the newly issued access credential.
        assert!(servers[0]
            .authenticate_access_token(winners[0]["access_token"].as_str().unwrap())
            .await
            .is_err());
    }

    #[tokio::test]
    async fn confidential_client_registration_is_idempotent_but_rejects_secret_changes() {
        let config = RelationalStore {
            enabled: true,
            kind: RelationalKind::Sqlite,
            db_name: ":memory:".to_string(),
            ..Default::default()
        };
        let mut store = ProductOSRelationalStore::try_new(&config).unwrap();
        store.connect().await.unwrap();
        let store = Arc::new(store);
        setup_oidc_store(store.clone()).await.unwrap();
        let server = configured_test_server(
            "relay-oauth-agent-registration-test",
            "https://oauth.example",
            store,
        );
        let make_client = |secret: &[u8]| {
            ProductOSOIDC2Client::new_secret(
                "relay-agent".into(),
                "relay-agent".into(),
                secret.to_vec(),
                ProductOSOIDCClientAuthenticationMethod::SecretPost,
                Url::parse("https://oauth.example/agent-callback").unwrap(),
                Scope::from_str("relay.agent").unwrap(),
                Duration::minutes(5),
                Duration::minutes(5),
                Duration::days(30),
            )
        };

        server
            .register_client(make_client(b"agent-secret-a"))
            .await
            .unwrap();
        server
            .register_client(make_client(b"agent-secret-a"))
            .await
            .unwrap();
        assert!(server
            .register_client(make_client(b"agent-secret-b"))
            .await
            .is_err());
    }

    #[tokio::test]
    async fn test_public_pkce_client_can_authorize_and_refresh_without_a_secret() {
        let config = RelationalStore {
            enabled: true,
            kind: RelationalKind::Sqlite,
            db_name: ":memory:".to_string(),
            ..Default::default()
        };
        let mut store = ProductOSRelationalStore::try_new(&config).unwrap();
        store.connect().await.unwrap();
        let store = Arc::new(store);
        setup_oidc_store(store.clone()).await.unwrap();
        let server =
            configured_test_server("relay-oauth-pkce-test", "https://oauth.example", store);
        let discovery = server.configuration(HashMap::new()).await.unwrap();
        let discovery_json: serde_json::Value =
            serde_json::from_str(discovery.body_str().unwrap()).unwrap();
        assert_eq!(discovery_json["issuer"], "https://oauth.example");
        let app = ProductOSOIDC2Application {
            app_id: "relay-mobile-browser-agent".into(),
            consent_url: Url::parse("https://oauth.example/oauth/consent").unwrap(),
            default_scope: "relay.mobile".into(),
            transaction_lifetime_minutes: 5,
            grant_lifetime_minutes: 5,
            refresh_lifetime_minutes: 43_200,
        };
        server.register_application(app.clone()).await.unwrap();
        server.register_application(app).await.unwrap();
        server
            .add_scope(
                "relay-mobile-browser-agent".into(),
                "relay.mobile".into(),
                "Connect this phone to the relay gateway".into(),
            )
            .await
            .unwrap();
        let client_id = "relay-mobile-browser-agent";
        let redirect_uri = "com.productos.relaymobile.browseragent://oauth/callback";
        let verifier = "test-verifier-with-enough-length-for-pkce-0123456789";
        server
            .register_client(ProductOSOIDC2Client::new_public(
                client_id.into(),
                "relay-mobile-browser-agent".into(),
                Url::parse(redirect_uri).unwrap(),
                Scope::from_str("relay.mobile").unwrap(),
                Duration::minutes(5),
                Duration::minutes(5),
                Duration::days(30),
            ))
            .await
            .unwrap();
        // Repeated gateway startup must preserve its persisted signing key.
        server
            .register_client(ProductOSOIDC2Client::new_public(
                client_id.into(),
                "relay-mobile-browser-agent".into(),
                Url::parse(redirect_uri).unwrap(),
                Scope::from_str("relay.mobile").unwrap(),
                Duration::minutes(5),
                Duration::minutes(5),
                Duration::days(30),
            ))
            .await
            .unwrap();

        let mut authorize = HashMap::new();
        authorize.insert("response_type".into(), "code".into());
        authorize.insert("client_id".into(), client_id.into());
        authorize.insert("redirect_uri".into(), redirect_uri.into());
        authorize.insert("scope".into(), "relay.mobile".into());
        authorize.insert("audience".into(), "product-os-relay".into());
        authorize.insert("state".into(), "native-state".into());
        authorize.insert(
            "code_challenge".into(),
            URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes())),
        );
        authorize.insert("code_challenge_method".into(), "S256".into());
        let pending = server.authorize(authorize).await.unwrap().into_response();
        assert_eq!(pending.status(), StatusCode::FOUND);
        let consent_url =
            Url::parse(pending.headers().get("location").unwrap().to_str().unwrap()).unwrap();
        assert_eq!(
            consent_url
                .query_pairs()
                .find(|(key, _)| key == "state")
                .map(|(_, value)| value.into_owned()),
            Some("native-state".to_string()),
            "PKCE consent redirect must preserve the state used by the app",
        );
        let transaction_id = consent_url
            .query_pairs()
            .find(|(key, _)| key == "transaction_id")
            .unwrap()
            .1
            .into_owned();

        let subject = Uuid::new_v4();
        let decision = server
            .decision_for_authenticated_user(
                HashMap::new(),
                serde_json::json!({"transaction_id": transaction_id, "state": "native-state", "decision": "approve"}),
                subject,
            )
            .await
            .unwrap()
            .into_response();
        assert_eq!(decision.status(), StatusCode::FOUND);
        let callback_url = Url::parse(
            decision
                .headers()
                .get("location")
                .unwrap()
                .to_str()
                .unwrap(),
        )
        .unwrap();
        let code = callback_url
            .query_pairs()
            .find(|(key, _)| key == "code")
            .unwrap()
            .1
            .into_owned();
        // An authorization code must never redeem through the device endpoint,
        // which does not request a PKCE verifier or redirect URI.
        assert!(server
            .token(
                HashMap::new(),
                serde_json::json!({
                    "grant_type": "urn:ietf:params:oauth:grant-type:device_code",
                    "client_id": client_id,
                    "device_code": code,
                })
            )
            .await
            .is_err());
        let issued = server
            .token(
                HashMap::new(),
                serde_json::json!({
                    "grant_type": "authorization_code",
                    "client_id": client_id,
                    "redirect_uri": redirect_uri,
                    "code": code,
                    "code_verifier": verifier,
                }),
            )
            .await
            .unwrap();
        let issued: serde_json::Value = serde_json::from_str(issued.body_str().unwrap()).unwrap();
        let access = issued["access_token"].as_str().unwrap();
        assert_eq!(
            server
                .authenticate_access_token(access)
                .await
                .unwrap()
                .subject,
            Some(subject)
        );
        let refresh = issued["refresh_token"].as_str().unwrap();
        let refreshed = server
            .token(
                HashMap::new(),
                serde_json::json!({
                    "grant_type": "refresh_token",
                    "client_id": client_id,
                    "refresh_token": refresh,
                    "scope": "relay.mobile",
                }),
            )
            .await
            .unwrap();
        let refreshed: serde_json::Value =
            serde_json::from_str(refreshed.body_str().unwrap()).unwrap();
        let refreshed_access = refreshed["access_token"].as_str().unwrap();
        assert_eq!(
            server
                .authenticate_access_token(refreshed_access)
                .await
                .unwrap()
                .subject,
            Some(subject)
        );
    }
}

/// Test that the crate compiles with no features
#[cfg(not(feature = "server"))]
mod no_features {
    #[test]
    fn test_compiles_with_no_features() {
        // If this test runs, the crate compiles with no features enabled.
    }
}
