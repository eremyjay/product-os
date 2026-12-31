//! Verify registered CRUD services use the server's diagnostic hook.

#![cfg(all(
    feature = "service_handler",
    feature = "sqlite_store",
    any(feature = "framework-axum", feature = "framework-flow"),
    feature = "executor_tokio"
))]

use product_os_log_trace::{EmitError, Event, EventHook, FieldValue, LogTrace};
use product_os_router::shared::{Body, RequestBuilder};
use product_os_security::certificates::{Certificates, CertificatesFormat};
use product_os_server::{ProductOSServer, ServerConfig};
use std::sync::{Arc, Mutex};
#[cfg(not(feature = "pathway-service"))]
use tower::ServiceExt;

#[derive(Default)]
struct Capture(Mutex<Vec<(String, Option<u64>)>>);

impl EventHook for Capture {
    fn emit(&self, event: &Event<'_>) -> Result<(), EmitError> {
        event.validate().unwrap();
        if event
            .descriptor
            .code
            .as_str()
            .starts_with("product_os.service_handler.")
        {
            let fetched = event
                .fields
                .iter()
                .find_map(|field| match (field.key, field.value) {
                    ("fetched_count", FieldValue::Count(count)) => Some(count),
                    _ => None,
                });
            self.0
                .lock()
                .unwrap()
                .push((event.descriptor.code.as_str().into(), fetched));
        }
        Ok(())
    }
}

#[tokio::test]
async fn registered_crud_service_uses_server_hook() {
    static CAPTURE: Capture = Capture(Mutex::new(Vec::new()));
    let store_config = product_os_store::RelationalStore {
        enabled: true,
        kind: product_os_store::RelationalKind::Sqlite,
        db_name: ":memory:".into(),
        pool_size: 1,
        ..Default::default()
    };
    let mut store = product_os_store::ProductOSRelationalStore::try_new(&store_config).unwrap();
    store.connect().await.unwrap();
    store
        .execute_raw("CREATE TABLE items (id INTEGER PRIMARY KEY, name TEXT NOT NULL)")
        .await
        .unwrap();
    store
        .execute_raw("INSERT INTO items (id, name) VALUES (1, 'private')")
        .await
        .unwrap();
    let mut server: ProductOSServer<(), product_os_async_executor::TokioExecutor, _> =
        ProductOSServer::new_with_state_with_config_and_log_trace(
            ServerConfig::new(),
            (),
            LogTrace::from_static(&CAPTURE),
        );
    // Certificate metadata is unused by this in-process HTTP fixture.
    let controller = product_os_command_control::ProductOSController::new(
        Default::default(),
        Certificates {
            certificates: vec![vec![1]],
            private: vec![],
            format: CertificatesFormat::Raw,
        },
        None,
        Some(Arc::new(store)),
    )
    .with_log_trace(LogTrace::from_static(&CAPTURE));
    server.set_controller(Some(Arc::new(parking_lot::Mutex::new(controller))));
    server
        .try_add_handler_service("items".into(), "/items".into(), "items".into(), "id".into())
        .await
        .unwrap();
    let request = RequestBuilder::new()
        .uri("/items")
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
        events
            .iter()
            .any(|(code, _)| code == "product_os.service_handler.service.registered"),
        "{events:?}"
    );
    assert!(
        events.iter().any(
            |(code, count)| code == "product_os.service_handler.operation.completed"
                && *count == Some(1)
        ),
        "{events:?}"
    );
}
