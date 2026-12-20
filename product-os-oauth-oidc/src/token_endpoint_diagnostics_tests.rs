use super::*;
use oxide_auth::primitives::grant::Grant;
use product_os_log_trace::{EmitError, Event, EventHook, FieldValue, LogTrace};
use std::sync::Mutex;

#[derive(Default)]
struct Capture(Mutex<Vec<Vec<(String, String)>>>);

impl EventHook for Capture {
    fn emit(&self, event: &Event<'_>) -> Result<(), EmitError> {
        event.validate().unwrap();
        if event
            .descriptor
            .code
            .as_str()
            .starts_with("product_os.oauth.token_lifecycle.")
        {
            self.0.lock().unwrap().push(
                event
                    .fields
                    .iter()
                    .map(|field| {
                        let value = match field.value {
                            FieldValue::Code(value) => value.to_owned(),
                            FieldValue::Explanation(value) => value.as_str().to_owned(),
                            FieldValue::DurationMs(value) => value.to_string(),
                            FieldValue::Count(value) => value.to_string(),
                            _ => panic!("unexpected lifecycle field"),
                        };
                        (field.key.to_owned(), value)
                    })
                    .collect(),
            );
        }
        Ok(())
    }
}

#[tokio::test]
async fn refresh_and_revocation_boundaries_report_validation_and_storage_causes() {
    let capture = Box::leak(Box::new(Capture::default()));
    let config = product_os_store::RelationalStore {
        enabled: true,
        kind: product_os_store::RelationalKind::Sqlite,
        db_name: ":memory:".into(),
        ..Default::default()
    };
    let mut store = ProductOSRelationalStore::try_new(&config).unwrap();
    store.connect().await.unwrap();
    let store = Arc::new(store);
    setup_oidc_store(store.clone()).await.unwrap();
    let mut server = ProductOSOIDCServer::new(
        "PRIVATE_AUTHORITY".into(),
        serde_json::json!({"issuer": "PRIVATE_ISSUER"}),
        store.clone(),
    )
    .with_log_trace(LogTrace::from_static(capture));
    server.issuer = server
        .issuer
        .clone()
        .with_signing_key(
            "test-key".into(),
            product_os_security::keys::generate_public_private_keys().unwrap(),
        )
        .unwrap();
    for id in ["PRIVATE_CLIENT", "PRIVATE_OTHER"] {
        server
            .register_client(ProductOSOIDC2Client::new_public(
                id.into(),
                "PRIVATE_APP".into(),
                Url::parse("https://private.example/callback").unwrap(),
                OAuthScope::from_str("read").unwrap(),
                Duration::minutes(5),
                Duration::minutes(10),
                Duration::minutes(20),
            ))
            .await
            .unwrap();
    }
    let grant = ApprovedGrant::new(
        Grant {
            owner_id: "PRIVATE_OWNER".into(),
            client_id: "PRIVATE_CLIENT".into(),
            scope: OAuthScope::from_str("read").unwrap(),
            redirect_uri: Url::parse("https://private.example/callback").unwrap(),
            until: Utc::now() + Duration::minutes(10),
            extensions: Default::default(),
        },
        None,
        "PRIVATE_AUDIENCE".into(),
        None,
        None,
        None,
    );
    let client = server
        .registrar
        .get_client("PRIVATE_CLIENT")
        .await
        .unwrap()
        .unwrap();
    let issued = server.issuer.issue(grant, client, None).await.unwrap();
    let refresh_token = issued.issued.refresh.as_deref().unwrap();
    server.mcp_oauth_resources = Some(vec!["PRIVATE_AUDIENCE".into()]);
    let refresh = |client: &str, secret: &str, resource: &str, scope: &str| {
        serde_json::json!({
            "grant_type": "refresh_token", "refresh_token": refresh_token,
            "client_id": client, "client_secret": secret, "resource": resource, "scope": scope
        })
    };
    for body in [
        serde_json::json!({"grant_type": "refresh_token"}),
        serde_json::json!({"grant_type": "refresh_token", "refresh_token": "PRIVATE_UNKNOWN_TOKEN",
            "client_id": "PRIVATE_CLIENT"}),
        refresh("PRIVATE_UNKNOWN", "", "PRIVATE_AUDIENCE", "read"),
        refresh(
            "PRIVATE_CLIENT",
            "PRIVATE_SECRET",
            "PRIVATE_AUDIENCE",
            "read",
        ),
        refresh("PRIVATE_OTHER", "", "PRIVATE_AUDIENCE", "read"),
        refresh("PRIVATE_CLIENT", "", "PRIVATE_WRONG_RESOURCE", "read"),
        refresh("PRIVATE_CLIENT", "", "PRIVATE_AUDIENCE", "write"),
    ] {
        assert!(server.token(HashMap::new(), body).await.is_err());
    }
    let rotated = server
        .token(
            HashMap::new(),
            refresh("PRIVATE_CLIENT", "", "PRIVATE_AUDIENCE", "read"),
        )
        .await
        .unwrap();
    let rotated: serde_json::Value = serde_json::from_str(rotated.body_str().unwrap()).unwrap();
    let rotated_refresh = rotated["refresh_token"].as_str().unwrap();
    assert!(server
        .revoke(
            HashMap::new(),
            serde_json::json!({
                "token": rotated_refresh, "client_id": "PRIVATE_CLIENT"
            })
        )
        .await
        .is_ok());
    assert!(server
        .issuer
        .recover_refresh(rotated_refresh)
        .await
        .is_err());
    assert!(server
        .revoke(HashMap::new(), serde_json::json!({}))
        .await
        .is_err());
    assert!(server
        .revoke(
            HashMap::new(),
            serde_json::json!({
                "token": "PRIVATE_UNKNOWN", "client_id": "PRIVATE_UNKNOWN"
            })
        )
        .await
        .is_err());
    assert!(server.revoke(HashMap::new(), serde_json::json!({
        "token": "PRIVATE_UNKNOWN", "client_id": "PRIVATE_CLIENT", "client_secret": "PRIVATE_SECRET"
    })).await.is_err());
    assert!(server
        .revoke(
            HashMap::new(),
            serde_json::json!({
                "token": "PRIVATE_UNKNOWN", "client_id": "PRIVATE_CLIENT"
            })
        )
        .await
        .is_ok());
    store
        .execute_raw("DROP TABLE ProductOSOIDCClientStore")
        .await
        .unwrap();
    assert!(server
        .token(
            HashMap::new(),
            refresh("PRIVATE_CLIENT", "", "PRIVATE_AUDIENCE", "read")
        )
        .await
        .is_err());
    assert!(server
        .revoke(
            HashMap::new(),
            serde_json::json!({
                "token": "PRIVATE_UNKNOWN", "client_id": "PRIVATE_CLIENT"
            })
        )
        .await
        .is_err());

    let records = capture.0.lock().unwrap();
    for (operation, stage, reason) in [
        (
            "refresh_grant",
            "request_validation",
            "invalid_request_shape",
        ),
        ("refresh_grant", "client_lookup", "client_unknown"),
        (
            "refresh_grant",
            "client_authentication",
            "client_authentication_failed",
        ),
        ("refresh_grant", "client_binding", "client_mismatch"),
        ("refresh_grant", "grant_recovery", "grant_recovery_failed"),
        ("refresh_grant", "resource_binding", "resource_mismatch"),
        ("refresh_grant", "scope_validation", "scope_mismatch"),
        ("refresh_grant", "rotation", "rotation_returned"),
        (
            "revoke_endpoint",
            "request_validation",
            "invalid_request_shape",
        ),
        ("revoke_endpoint", "client_lookup", "client_unknown"),
        (
            "revoke_endpoint",
            "client_authentication",
            "client_authentication_failed",
        ),
        ("revoke_endpoint", "revocation", "revocation_returned"),
        ("refresh_grant", "client_lookup", "storage_failed"),
        ("revoke_endpoint", "client_lookup", "storage_failed"),
    ] {
        assert!(
            records.iter().any(|fields| {
                fields.contains(&("operation".into(), operation.into()))
                    && fields.contains(&("stage".into(), stage.into()))
                    && fields.contains(&("reason".into(), reason.into()))
            }),
            "missing {operation} {stage} {reason}"
        );
    }
    assert!(records
        .iter()
        .filter(|fields| fields.contains(&("reason".into(), "storage_failed".into())))
        .all(|fields| fields.iter().any(|(key, _)| key == "cause_reason")));
    assert!(!format!("{records:?}").contains("PRIVATE_"));
    assert!(!format!("{records:?}").contains("private.example"));
}
