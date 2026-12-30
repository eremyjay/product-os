#![cfg(all(
    feature = "pathway-service",
    feature = "platform",
    not(feature = "framework_flow"),
    not(feature = "framework_axum")
))]

use product_os_capabilities::Feature;
use product_os_content::ProductOSContentPlatform;
use product_os_router::{
    pathway::{RequestContext, Service},
    shared::{Body, RequestBuilder},
    ProductOSRouter,
};
use product_os_store::{ProductOSRelationalStore, RelationalKind, RelationalStore};
use std::sync::Arc;

#[tokio::test]
async fn content_feature_registers_native_method_route() {
    let store = Arc::new(
        ProductOSRelationalStore::try_new(&RelationalStore {
            enabled: true,
            kind: RelationalKind::Sink,
            ..Default::default()
        })
        .unwrap(),
    );
    let content = Arc::new(ProductOSContentPlatform::new(
        store,
        None,
        None,
        "/auth".into(),
    ));
    let mut router = ProductOSRouter::new();
    content
        .register(content.clone(), "/content".into(), &mut router)
        .await;
    let context = RequestContext::new();
    let response = router
        .execute(
            RequestBuilder::new()
                .method("POST")
                .uri("/content")
                .body(Body::empty())
                .unwrap(),
            &context,
        )
        .await
        .unwrap();
    assert_eq!(response.status().as_u16(), 405);
    let missing = router
        .execute(
            RequestBuilder::new()
                .uri("/missing")
                .body(Body::empty())
                .unwrap(),
            &context,
        )
        .await
        .unwrap();
    assert_eq!(missing.status().as_u16(), 404);
}
