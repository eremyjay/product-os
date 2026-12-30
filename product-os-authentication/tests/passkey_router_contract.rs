#![cfg(all(
    feature = "passkeys",
    any(
        feature = "pathway-service",
        feature = "framework_flow",
        feature = "framework_axum"
    )
))]

use product_os_authentication::{PasskeyAuth, PasskeyConfig};
use product_os_router::{
    shared::{Body, ConnectInfo, Request, RequestBuilder, Response},
    ProductOSRouter,
};
use product_os_store::{ProductOSRelationalStore, RelationalKind, RelationalStore};
use std::{net::SocketAddr, path::PathBuf, sync::Arc};

struct TempDirectory(PathBuf);
impl Drop for TempDirectory {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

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
async fn passkey_routes_preserve_prefix_source_limit_and_security_headers() {
    let temp = TempDirectory(std::env::temp_dir().join(format!(
            "pathway-passkey-router-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        )));
    std::fs::create_dir(&temp.0).unwrap();
    let mut store = ProductOSRelationalStore::try_new(&RelationalStore {
        enabled: true,
        kind: RelationalKind::Sqlite,
        db_name: ":memory:".into(),
        ..Default::default()
    })
    .unwrap();
    store.connect().await.unwrap();
    let config = PasskeyConfig::new(
        "example.com",
        "Example",
        vec!["https://example.com".into()],
        vec!["user@example.com".into()],
    )
    .unwrap()
    .with_base_path("/app")
    .unwrap();
    let auth = Arc::new(
        PasskeyAuth::open(temp.0.join("passkeys.sqlite"), config, Arc::new(store))
            .await
            .unwrap(),
    );
    let mut router = ProductOSRouter::new();
    auth.register_routes(&mut router);
    let clone = router.clone();
    let page = dispatch(
        &clone,
        RequestBuilder::new()
            .uri("/app/auth/login")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(page.status(), 200);
    assert_eq!(page.headers()["cache-control"], "no-store");
    assert_eq!(page.headers()["x-frame-options"], "DENY");
    let missing = dispatch(
        &clone,
        RequestBuilder::new()
            .uri("/auth/login")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(missing.status(), 404);
    let peer: SocketAddr = "192.0.2.10:1234".parse().unwrap();
    for index in 0..121 {
        let mut request = RequestBuilder::new()
            .method("POST")
            .uri("/app/api/auth/passkey/login/complete")
            .header("content-type", "application/json")
            .header("x-forwarded-for", format!("198.51.100.{}", index % 250))
            .body(Body::from("invalid"))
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
}
