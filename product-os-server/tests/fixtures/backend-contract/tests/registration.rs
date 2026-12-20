use product_os_routing::backend::{
    Extension, Method, MethodRouter, ProductOSRouter, Request, StatusCode,
};
use std::collections::BTreeMap;
use tower::ServiceExt;

async fn hello() -> &'static str {
    "hello"
}
async fn extension(Extension(value): Extension<String>) -> String {
    value
}

#[tokio::test]
async fn registration_helpers_share_the_same_contract() {
    let mut router = ProductOSRouter::new();
    router.add_backend_get_no_state("/get", hello);
    router.add_backend_post_no_state("/post", hello);
    router.add_backend_handler_no_state("/handler", Method::PUT, hello);
    router.add_backend_handlers_no_state(
        "/methods",
        BTreeMap::from([(Method::GET, hello), (Method::POST, hello)]),
    );
    router.add_backend_cors_handler_no_state("/cors", Method::GET, hello);
    router.add_backend_cors_handlers_no_state(
        "/cors-methods",
        BTreeMap::from([(Method::GET, hello)]),
    );
    router.add_backend_route("/route", MethodRouter::new().get(hello));
    router.add_backend_get("/extension", extension);
    router.add_extension("value".to_owned());
    router.add_default_header("x-default", "yes");
    router.set_backend_fallback_handler_no_state(|| async { (StatusCode::NOT_FOUND, "fallback") });
    let router = router.backend_route("/chained", MethodRouter::new().get(hello));
    let service = router.get_router().into_service();
    for (method, path, status) in [
        ("GET", "/get", StatusCode::OK),
        ("POST", "/post", StatusCode::OK),
        ("PUT", "/handler", StatusCode::OK),
        ("GET", "/methods", StatusCode::OK),
        ("POST", "/methods", StatusCode::OK),
        ("GET", "/cors", StatusCode::OK),
        ("GET", "/cors-methods", StatusCode::OK),
        ("GET", "/route", StatusCode::OK),
        ("GET", "/extension", StatusCode::OK),
        ("GET", "/chained", StatusCode::OK),
        ("GET", "/unknown", StatusCode::NOT_FOUND),
    ] {
        let response = service
            .clone()
            .oneshot(
                Request::builder()
                    .method(method)
                    .uri(path)
                    .body(product_os_routing::shared::Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), status, "{method} {path}");
        assert_eq!(response.headers()["x-default"], "yes", "{method} {path}");
    }
}
