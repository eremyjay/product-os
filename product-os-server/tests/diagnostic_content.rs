//! Exercise content route registration through the shared router contract.
#![cfg(all(
    feature = "content",
    feature = "sqlite_store",
    feature = "executor_tokio"
))]

use product_os_capabilities::Feature;
use product_os_content::ProductOSContentPlatform;
use product_os_router::shared::{Body, RequestBuilder};
use product_os_router::{ProductOSRouter, StatusCode};
#[cfg(not(feature = "pathway-service"))]
use product_os_router::ServiceExt;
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
    for (method, status) in [
        ("GET", StatusCode::INTERNAL_SERVER_ERROR),
        ("POST", StatusCode::METHOD_NOT_ALLOWED),
    ] {
        let request = RequestBuilder::new()
            .method(method)
            .uri("/content")
            .body(Body::empty())
            .unwrap();
        #[cfg(feature = "pathway-service")]
        let response = {
            let product_os_router::ProductOSRouter::Flow(service) = router.clone();
            product_os_pathway::Service::execute(
                &service,
                request,
                &product_os_pathway::RequestContext::new(),
            )
            .await
            .unwrap()
        };
        #[cfg(not(feature = "pathway-service"))]
        let response = router.clone().into_service().oneshot(request).await.unwrap();
        assert_eq!(response.status(), status);
    }
}
