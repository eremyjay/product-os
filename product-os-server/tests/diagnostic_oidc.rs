//! Verify the server's injected hook reaches the registered OIDC HTTP service.

#![cfg(all(
    feature = "oidc",
    feature = "sqlite_store",
    any(feature = "framework-axum", feature = "framework-flow"),
    feature = "executor_tokio"
))]

use base64::{engine::general_purpose::STANDARD, Engine as _};
use product_os_log_trace::{EmitError, Event, EventHook, FieldValue, Identifier, LogTrace};
use product_os_router::shared::{Body, RequestBuilder};
use product_os_security::certificates::{Certificates, CertificatesFormat};
use product_os_server::{ProductOSServer, ServerConfig};
use std::sync::{Arc, Mutex};
#[cfg(not(feature = "pathway-service"))]
use tower::ServiceExt;

#[derive(Default)]
struct Capture(Mutex<Vec<(String, Option<Identifier>)>>);

impl EventHook for Capture {
    fn emit(&self, event: &Event<'_>) -> Result<(), EmitError> {
        event.validate().unwrap();
        if event
            .descriptor
            .code
            .as_str()
            .starts_with("product_os.oauth.endpoint.")
        {
            assert!(event.fields.iter().any(|field| {
                field.key == "operation" && field.value == FieldValue::Code("discovery")
            }));
            self.0.lock().unwrap().push((
                event.descriptor.code.as_str().into(),
                event.context.request_id,
            ));
        }
        Ok(())
    }
}

#[tokio::test]
async fn registered_oidc_uses_server_hook_and_request_context() {
    static CAPTURE: Capture = Capture(Mutex::new(Vec::new()));
    let store_config = product_os_store::RelationalStore {
        enabled: true,
        kind: product_os_store::RelationalKind::Sqlite,
        db_name: ":memory:".into(),
        ..Default::default()
    };
    let mut store = product_os_store::ProductOSRelationalStore::try_new(&store_config).unwrap();
    store.connect().await.unwrap();
    let store = Arc::new(store);
    let mut config = ServerConfig::new();
    let key = product_os_security::keys::generate_public_private_keys().unwrap();
    config.oidc = Some(serde_json::json!({
        "issuer": "https://auth.example",
        "token_signing_key_id": "test-key",
        "token_signing_private_key": STANDARD.encode(key),
        "allowed_audiences": ["https://api.example"]
    }));
    let mut server: ProductOSServer<(), product_os_async_executor::TokioExecutor, _> =
        ProductOSServer::new_with_state_with_config_and_log_trace(
            config,
            (),
            LogTrace::from_static(&CAPTURE),
        );
    // The controller stores this certificate metadata for its local node.
    // This fixture uses an in-process HTTP router and never starts TLS.
    let certificates = Certificates {
        certificates: vec![vec![1]],
        private: vec![],
        format: CertificatesFormat::Raw,
    };
    let controller = product_os_command_control::ProductOSController::new(
        Default::default(),
        certificates,
        None,
        Some(store),
    )
    .with_log_trace(LogTrace::from_static(&CAPTURE));
    server.set_controller(Some(Arc::new(parking_lot::Mutex::new(controller))));
    server
        .try_add_oidc("test".into(), Some("/oidc".into()))
        .await
        .unwrap();
    let request = RequestBuilder::new()
        .uri("/oidc/.well-known/openid-configuration")
        .header("x-request-id", "00000000-0000-0000-0000-000000000007")
        .body(Body::empty())
        .unwrap();
    #[cfg(feature = "pathway-service")]
    let response = {
        let product_os_router::ProductOSRouter::Flow(router) = server.get_router().clone();
        product_os_pathway::Service::execute(
            &router,
            request,
            &product_os_pathway::RequestContext::new(),
        )
        .await
        .unwrap()
    };
    #[cfg(not(feature = "pathway-service"))]
    let response = server
        .get_router()
        .clone()
        .into_service()
        .oneshot(request)
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let events = CAPTURE.0.lock().unwrap();
    assert!(
        events.iter().any(|(code, context)| {
            code == "product_os.oauth.endpoint.completed"
                && *context == Some(Identifier(7u128.to_be_bytes()))
        }),
        "missing correlated OAuth event: {events:?}"
    );
}

#[tokio::test]
async fn oidc_setup_preserves_store_failure_cause() {
    #[derive(Default)]
    struct FailureCapture(Mutex<Vec<(String, String)>>);
    impl EventHook for FailureCapture {
        fn emit(&self, event: &Event<'_>) -> Result<(), EmitError> {
            event.validate().unwrap();
            if event.descriptor.code.as_str() == "product_os.server.operation.failed" {
                let field = |key| {
                    event
                        .fields
                        .iter()
                        .find_map(|field| match (field.key, field.value) {
                            (name, FieldValue::Code(value)) if name == key => {
                                Some(value.to_owned())
                            }
                            (name, FieldValue::Explanation(value)) if name == key => {
                                Some(value.as_str().to_owned())
                            }
                            _ => None,
                        })
                        .unwrap_or_default()
                };
                self.0
                    .lock()
                    .unwrap()
                    .push((field("reason"), field("explanation")));
            }
            Ok(())
        }
    }

    static CAPTURE: FailureCapture = FailureCapture(Mutex::new(Vec::new()));
    let store_config = product_os_store::RelationalStore {
        enabled: true,
        kind: product_os_store::RelationalKind::Sqlite,
        db_name: ":memory:".into(),
        ..Default::default()
    };
    // Deliberately leave the store disconnected.
    let store = product_os_store::ProductOSRelationalStore::try_new(&store_config).unwrap();
    let expected = store
        .execute_raw("SELECT 1")
        .await
        .unwrap_err()
        .diagnostic_detail();
    let store = Arc::new(store);
    let mut config = ServerConfig::new();
    let key = product_os_security::keys::generate_public_private_keys().unwrap();
    config.oidc = Some(serde_json::json!({
        "issuer": "https://auth.example",
        "token_signing_key_id": "test-key",
        "token_signing_private_key": STANDARD.encode(key),
        "allowed_audiences": ["https://api.example"]
    }));
    let mut server: ProductOSServer<(), product_os_async_executor::TokioExecutor, _> =
        ProductOSServer::new_with_state_with_config_and_log_trace(
            config,
            (),
            LogTrace::from_static(&CAPTURE),
        );
    let controller = product_os_command_control::ProductOSController::new(
        Default::default(),
        Certificates {
            certificates: vec![vec![1]],
            private: vec![],
            format: CertificatesFormat::Raw,
        },
        None,
        Some(store),
    );
    server.set_controller(Some(Arc::new(parking_lot::Mutex::new(controller))));
    assert!(server.try_add_oidc("test".into(), None).await.is_err());
    let events = CAPTURE.0.lock().unwrap();
    assert!(
        events
            .iter()
            .any(|(reason, explanation)| { reason == expected.0 && explanation == expected.1 }),
        "missing typed setup failure: {events:?}"
    );
}
