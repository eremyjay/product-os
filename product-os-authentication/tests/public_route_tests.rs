#![cfg(all(
    feature = "capabilities_integration",
    feature = "sqlite_relational_store"
))]
use http_body_util::BodyExt;
use product_os_authentication::{setup_auth_store, Authentication, ProductOSAuthentication};
use product_os_capabilities::Feature;
use product_os_router::shared::{Body, ConnectInfo, RequestBuilder};
use product_os_router::ProductOSRouter;
#[cfg(not(feature = "pathway-service"))]
use product_os_router::ServiceExt;
use product_os_store::{ProductOSRelationalStore, RelationalKind, RelationalStore};
use std::{net::SocketAddr, sync::Arc};


macro_rules! send_request {
    ($router:expr, $request:expr) => {{
        #[cfg(feature = "pathway-service")]
        {
            product_os_router::pathway::Service::execute(
                &$router,
                $request,
                &product_os_router::pathway::RequestContext::new(),
            )
            .await
            .unwrap()
        }
        #[cfg(not(feature = "pathway-service"))]
        {
            $router.clone().oneshot($request).await.unwrap()
        }
    }};
}

#[tokio::test]
async fn public_routes_preserve_shapes_hide_membership_and_limit_sources() {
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
    service
        .create("known@example.test".into(), serde_json::json!({}), None)
        .await
        .unwrap();
    let mut router = ProductOSRouter::new();
    service
        .register(service.clone(), "/auth".into(), &mut router)
        .await;
    #[cfg(not(feature = "pathway-service"))]
    let router = router.into_service();
    for email in ["known@example.test", "missing@example.test"] {
        let body = serde_json::json!({"method":"one_time_code", "email":email});
        let response = send_request!(router, 
                RequestBuilder::new()
                    .method("POST")
                    .uri("/auth/user/authenticate/init")
                    .header("content-type", "application/json")
                    .body(Body::from(body.to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), 200);
        assert_eq!(response.headers()["cache-control"], "no-store");
        let body: serde_json::Value =
            serde_json::from_slice(&response.into_body().collect().await.unwrap().to_bytes())
                .unwrap();
        assert_eq!(body["code_sent"], "true");
        assert_eq!(body["user_created"], "false");
        assert!(body["expires_at"].is_string());
        assert!(body.get("code").is_none());
    }
    for email in ["known@example.test", "new@example.test"] {
        let response = send_request!(router, 
                RequestBuilder::new()
                    .method("POST")
                    .uri("/auth/user/create")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        serde_json::json!({"email":email,"profile":{}}).to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), 200);
        let body: serde_json::Value =
            serde_json::from_slice(&response.into_body().collect().await.unwrap().to_bytes())
                .unwrap();
        assert!(uuid::Uuid::parse_str(body["user_id"].as_str().unwrap()).is_ok());
        assert_eq!(body["email"], email);
    }
    let code = service
        .init_one_time_code("known@example.test", None)
        .await
        .unwrap()
        .code;
    service
        .complete_one_time_code("known@example.test", &code)
        .await
        .unwrap();
    let mut activation_failures = Vec::new();
    for email in ["known@example.test", "absent@example.test"] {
        let response = send_request!(router, 
                RequestBuilder::new()
                    .method("POST")
                    .uri("/auth/user/activate")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        serde_json::json!({"email":email,"code":"invalid"}).to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert!(!response.status().is_success());
        activation_failures.push((
            response.status(),
            response.into_body().collect().await.unwrap().to_bytes(),
        ));
    }
    assert_eq!(activation_failures[0], activation_failures[1]);
    let peer: SocketAddr = "192.0.2.10:1234".parse().unwrap();
    for index in 0..121 {
        // Invalid JSON is cheap to reject; the source limiter must run even
        // before decoding it, and forwarding-header changes cannot reset it.
        let mut request = RequestBuilder::new()
            .method("POST")
            .uri("/auth/user/authenticate")
            .header("content-type", "application/json")
            .header("x-forwarded-for", format!("192.0.2.{}", index % 250))
            .body(Body::from("invalid"))
            .unwrap();
        request.extensions_mut().insert(ConnectInfo(peer));
        let response = send_request!(router, request).await.unwrap();
        assert_eq!(
            response.status().as_u16(),
            if index < 120 { 400 } else { 429 }
        );
    }
    let response = router
        .oneshot(
            RequestBuilder::new()
                .method("GET")
                .uri("/auth/user/create")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), 405);
}
