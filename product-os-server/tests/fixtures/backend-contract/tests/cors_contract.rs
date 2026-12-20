use product_os_routing::backend::{
    from_fn, Body, Method, Next, ProductOSRouter, Request, StatusCode,
};
use tower::ServiceExt;

fn request(method: &str, path: &str) -> product_os_routing::shared::Request {
    Request::builder()
        .method(method)
        .uri(path)
        .body(product_os_routing::shared::Body::empty())
        .unwrap()
}

#[tokio::test]
async fn global_cors_has_the_same_wildcard_policy_on_both_backends() {
    let mut router = ProductOSRouter::new();
    router.add_backend_middleware(from_fn(|request: Request<Body>, next: Next| async move {
        let mut response = next.run(request).await;
        response
            .headers_mut()
            .insert("x-global-middleware", "ran".parse().unwrap());
        response
    }));
    router.add_cors_middleware();
    router.add_backend_get("/resource", || async { "ok" });
    let service = router.into_service();

    let response = service
        .clone()
        .oneshot(
            Request::builder()
                .method("GET")
                .uri("/resource")
                .header("origin", "https://client.example")
                .body(product_os_routing::shared::Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()["access-control-allow-origin"], "*");
    assert_eq!(response.headers()["x-global-middleware"], "ran");
    assert!(!response
        .headers()
        .contains_key("access-control-allow-credentials"));
    assert!(!response
        .headers()
        .contains_key("access-control-allow-methods"));

    let response = service
        .clone()
        .oneshot(
            Request::builder()
                .method("OPTIONS")
                .uri("/resource")
                .header("origin", "https://client.example")
                .header("access-control-request-method", "PATCH")
                .header("access-control-request-headers", "x-custom, content-type")
                .body(product_os_routing::shared::Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert!(response.status().is_success());
    assert_eq!(response.headers()["access-control-allow-origin"], "*");
    assert_eq!(response.headers()["x-global-middleware"], "ran");
    assert!(response
        .headers()
        .contains_key("access-control-allow-methods"));
    assert!(response
        .headers()
        .contains_key("access-control-allow-headers"));
    assert!(!response
        .headers()
        .contains_key("access-control-allow-credentials"));

    // The wildcard policy applies consistently to OPTIONS responses. It does
    // not grant credentials, and it does not suppress the router response.
    let response = service
        .clone()
        .oneshot(request("OPTIONS", "/resource"))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()["access-control-allow-origin"], "*");
    assert_eq!(response.headers()["x-global-middleware"], "ran");
    assert!(!response
        .headers()
        .contains_key("access-control-allow-credentials"));

    let response = service
        .clone()
        .oneshot(
            Request::builder()
                .uri("/missing")
                .header("origin", "https://client.example")
                .body(product_os_routing::shared::Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
    assert_eq!(response.headers()["access-control-allow-origin"], "*");
    assert_eq!(response.headers()["x-global-middleware"], "ran");

    let response = service
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/resource")
                .header("origin", "https://client.example")
                .body(product_os_routing::shared::Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::METHOD_NOT_ALLOWED);
    assert_eq!(response.headers()["access-control-allow-origin"], "*");
    assert_eq!(response.headers()["x-global-middleware"], "ran");
}

#[tokio::test]
async fn route_cors_helpers_use_the_same_policy_as_global_cors() {
    let mut router = ProductOSRouter::new();
    router.add_backend_cors_handler("/resource", Method::POST, || async { "ok" });
    let service = router.into_service();

    let response = service
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/resource")
                .header("origin", "https://client.example")
                .body(product_os_routing::shared::Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()["access-control-allow-origin"], "*");
    assert!(!response
        .headers()
        .contains_key("access-control-allow-credentials"));

    let response = service
        .oneshot(
            Request::builder()
                .method("OPTIONS")
                .uri("/resource")
                .header("origin", "https://client.example")
                .header("access-control-request-method", "POST")
                .header("access-control-request-headers", "authorization")
                .body(product_os_routing::shared::Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert!(response.status().is_success());
    assert_eq!(response.headers()["access-control-allow-origin"], "*");
    assert!(response
        .headers()
        .contains_key("access-control-allow-methods"));
    assert!(response
        .headers()
        .contains_key("access-control-allow-headers"));
    assert!(!response
        .headers()
        .contains_key("access-control-allow-credentials"));
}
