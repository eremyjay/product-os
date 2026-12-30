#![cfg(all(
    feature = "server",
    any(
        feature = "pathway-service",
        feature = "framework_flow",
        feature = "framework_axum"
    )
))]

use product_os_oauth_oidc::{register_oidc_routes, ProductOSOIDCServer};
use product_os_router::{
    shared::{Body, ConnectInfo, Request, RequestBuilder, Response},
    ProductOSRouter,
};
use product_os_store::{ProductOSRelationalStore, RelationalKind, RelationalStore};
use std::{net::SocketAddr, sync::Arc};

async fn dispatch(router: &ProductOSRouter, request: Request) -> Response {
    #[cfg(all(
        feature = "pathway-service",
        feature = "framework_flow",
        not(feature = "framework_axum")
    ))]
    {
        use product_os_router::pathway::{RequestContext, Service};
        router
            .execute(request, &RequestContext::new())
            .await
            .unwrap()
    }
    #[cfg(not(all(
        feature = "pathway-service",
        feature = "framework_flow",
        not(feature = "framework_axum")
    )))]
    {
        use product_os_router::ServiceExt;
        router
            .clone()
            .into_service()
            .oneshot(request)
            .await
            .unwrap()
    }
}

#[tokio::test]
async fn oidc_routes_preserve_source_limit_and_unprotected_discovery() {
    let store = Arc::new(
        ProductOSRelationalStore::try_new(&RelationalStore {
            enabled: true,
            kind: RelationalKind::Sink,
            ..Default::default()
        })
        .unwrap(),
    );
    let oidc = Arc::new(ProductOSOIDCServer::new(
        "test".into(),
        serde_json::json!({"issuer": "https://example.com"}),
        store,
    ));
    let mut router = ProductOSRouter::new();
    register_oidc_routes("/oidc", &mut router, oidc);
    let clone = router.clone();
    let peer: SocketAddr = "192.0.2.10:1234".parse().unwrap();
    for index in 0..121 {
        let mut request = RequestBuilder::new()
            .method("POST")
            .uri("/oidc/token")
            .header("content-type", "application/x-www-form-urlencoded")
            .header("x-forwarded-for", format!("198.51.100.{}", index % 250))
            .body(Body::from("bad=%ZZ"))
            .unwrap();
        request.extensions_mut().insert(ConnectInfo(peer));
        let target = if index % 2 == 0 { &router } else { &clone };
        let response = dispatch(target, request).await;
        assert_eq!(
            response.status().as_u16(),
            if index < 120 { 400 } else { 429 }
        );
        if index == 120 {
            assert_eq!(response.headers()["retry-after"], "60");
        }
    }
    let discovery = dispatch(
        &clone,
        RequestBuilder::new()
            .uri("/oidc/.well-known/openid-configuration")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_ne!(discovery.status().as_u16(), 429);
}
