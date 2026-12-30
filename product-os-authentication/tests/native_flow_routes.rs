#![cfg(all(
    feature = "pathway-service",
    feature = "capabilities_integration",
    feature = "sqlite_relational_store",
    not(feature = "framework_flow"),
    not(feature = "framework_axum")
))]

use product_os_authentication::{setup_auth_store, Authentication, ProductOSAuthentication};
use product_os_capabilities::Feature;
use product_os_router::{
    pathway::{RequestContext, Service},
    shared::{Body, ConnectInfo, RequestBuilder},
    ProductOSRouter,
};
use product_os_store::{ProductOSRelationalStore, RelationalKind, RelationalStore};
use std::{net::SocketAddr, sync::Arc};

#[tokio::test]
async fn native_auth_routes_enforce_source_limit_without_tower_registration() {
    let mut store = ProductOSRelationalStore::try_new(&RelationalStore {
        enabled: true,
        kind: RelationalKind::Sqlite,
        db_name: ":memory:".into(),
        ..Default::default()
    })
    .unwrap();
    store.connect().await.unwrap();
    let store = Arc::new(store);
    let service = Arc::new(ProductOSAuthentication::new(
        &Authentication::default(),
        store.clone(),
        #[cfg(any(feature = "issue_token", feature = "authentication_layer"))]
        None,
        #[cfg(feature = "issue_token")]
        String::new(),
    ));
    setup_auth_store(store, Default::default(), service.clone())
        .await
        .unwrap();
    let mut router = ProductOSRouter::new();
    service
        .register(service.clone(), "/auth".into(), &mut router)
        .await;
    let clone = router.clone();
    let peer: SocketAddr = "192.0.2.10:1234".parse().unwrap();
    let context = RequestContext::new();
    for index in 0..121 {
        let mut request = RequestBuilder::new()
            .method("POST")
            .uri("/auth/user/authenticate")
            .header("content-type", "application/json")
            .header("x-forwarded-for", format!("192.0.2.{}", index % 250))
            .body(Body::from("invalid"))
            .unwrap();
        request.extensions_mut().insert(ConnectInfo(peer));
        let response = clone.execute(request, &context).await.unwrap();
        assert_eq!(
            response.status().as_u16(),
            if index < 120 { 400 } else { 429 }
        );
    }
}
