//! Exercise content route registration through the shared router contract.
#![cfg(all(
    feature = "content",
    feature = "sqlite_store",
    feature = "executor_tokio"
))]

use product_os_capabilities::Feature;
use product_os_content::ProductOSContentPlatform;
use product_os_routing::shared::{Body, RequestBuilder};
use product_os_routing::{ProductOSRouter, ServiceExt, StatusCode};
use std::sync::Arc;

#[tokio::test]
async fn registered_content_route_rejects_missing_host_and_wrong_method() {
    let mut store =
        product_os_store::ProductOSRelationalStore::try_new(&product_os_store::RelationalStore {
            enabled: true,
            kind: product_os_store::RelationalKind::Sqlite,
            db_name: ":memory:".into(),
            ..Default::default()
        })
        .unwrap();
    store.connect().await.unwrap();
    let platform = Arc::new(ProductOSContentPlatform::new(
        Arc::new(store),
        None,
        None,
        "/auth".into(),
    ));
    let mut router = ProductOSRouter::new();
    let feature: Arc<dyn Feature> = platform.clone();
    platform
        .register(feature, "/content".into(), &mut router)
        .await;
    let service = router.into_service();
    for (method, status) in [
        ("GET", StatusCode::INTERNAL_SERVER_ERROR),
        ("POST", StatusCode::METHOD_NOT_ALLOWED),
    ] {
        let request = RequestBuilder::new()
            .method(method)
            .uri("/content")
            .body(Body::empty())
            .unwrap();
        assert_eq!(
            service.clone().oneshot(request).await.unwrap().status(),
            status
        );
    }
}
