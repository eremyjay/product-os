use product_os_flow::flow_impl::router::Router;
use product_os_flow::{Body, Method, Request, StatusCode};
use tower::ServiceExt;

async fn hello_handler(_req: Request<Body>) -> &'static str {
    "Hello, World!"
}

async fn get_handler(_req: Request<Body>) -> &'static str {
    "GET response"
}

async fn post_handler(_req: Request<Body>) -> &'static str {
    "POST response"
}

async fn found_handler(_req: Request<Body>) -> &'static str {
    "found"
}

async fn fallback_handler(_req: Request<Body>) -> &'static str {
    "custom 404"
}

async fn ok_handler(_req: Request<Body>) -> &'static str {
    "ok"
}

async fn cloned_handler(_req: Request<Body>) -> &'static str {
    "cloned"
}

async fn put_handler(_req: Request<Body>) -> &'static str {
    "put response"
}

async fn get_only_handler(_req: Request<Body>) -> &'static str {
    "get only"
}

#[cfg(feature = "cors")]
async fn cors_handler(_req: Request<Body>) -> &'static str {
    "created"
}

#[test]
fn test_basic_get_handler() {
    futures::executor::block_on(async {
        let mut router = Router::new();
        router.add_get("/hello", hello_handler);

        let req = Request::builder()
            .uri("/hello")
            .method("GET")
            .body(Body::empty())
            .unwrap();

        let response = router.oneshot(req).await.unwrap();
        assert_eq!(response.status(), StatusCode::OK);
    });
}

#[test]
fn test_method_routing_get_vs_post() {
    futures::executor::block_on(async {
        let mut router = Router::new();
        router.add_get("/resource", get_handler);
        router.add_post("/resource", post_handler);

        let get_req = Request::builder()
            .uri("/resource")
            .method("GET")
            .body(Body::empty())
            .unwrap();
        let resp = router.clone().oneshot(get_req).await.unwrap();
        assert_eq!(resp.status(), StatusCode::OK);

        let post_req = Request::builder()
            .uri("/resource")
            .method("POST")
            .body(Body::empty())
            .unwrap();
        let resp = router.oneshot(post_req).await.unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
    });
}

#[test]
fn test_404_for_unmatched_route() {
    futures::executor::block_on(async {
        let mut router = Router::new();
        router.add_get("/exists", found_handler);

        let req = Request::builder()
            .uri("/does-not-exist")
            .method("GET")
            .body(Body::empty())
            .unwrap();

        let response = router.oneshot(req).await.unwrap();
        assert_eq!(response.status(), StatusCode::NOT_FOUND);
    });
}

#[test]
fn test_fallback_handler() {
    futures::executor::block_on(async {
        let mut router = Router::new();
        router.add_get("/exists", found_handler);
        router.set_fallback_handler(fallback_handler);

        let req = Request::builder()
            .uri("/nope")
            .method("GET")
            .body(Body::empty())
            .unwrap();

        let response = router.oneshot(req).await.unwrap();
        assert_eq!(response.status(), StatusCode::OK);
    });
}

#[test]
fn test_default_headers_applied() {
    futures::executor::block_on(async {
        let mut router = Router::new();
        router.add_default_header("x-custom", "flow-framework");
        router.add_get("/check", ok_handler);

        let req = Request::builder()
            .uri("/check")
            .method("GET")
            .body(Body::empty())
            .unwrap();

        let response = router.oneshot(req).await.unwrap();
        assert_eq!(
            response
                .headers()
                .get("x-custom")
                .unwrap()
                .to_str()
                .unwrap(),
            "flow-framework"
        );
    });
}

#[test]
fn test_clone_preserves_routes() {
    futures::executor::block_on(async {
        let mut router = Router::new();
        router.add_get("/test", cloned_handler);

        let cloned = router.clone();

        let req = Request::builder()
            .uri("/test")
            .method("GET")
            .body(Body::empty())
            .unwrap();

        let response = cloned.oneshot(req).await.unwrap();
        assert_eq!(response.status(), StatusCode::OK);
    });
}

#[test]
fn test_add_handler_with_method() {
    futures::executor::block_on(async {
        let mut router = Router::new();
        router.add_handler("/items", Method::PUT, put_handler);

        let req = Request::builder()
            .uri("/items")
            .method("PUT")
            .body(Body::empty())
            .unwrap();

        let response = router.oneshot(req).await.unwrap();
        assert_eq!(response.status(), StatusCode::OK);
    });
}

#[test]
fn test_method_not_found_returns_405() {
    futures::executor::block_on(async {
        let mut router = Router::new();
        router.add_get("/only-get", get_only_handler);

        let req = Request::builder()
            .uri("/only-get")
            .method("DELETE")
            .body(Body::empty())
            .unwrap();

        let response = router.oneshot(req).await.unwrap();
        assert_eq!(response.status(), StatusCode::METHOD_NOT_ALLOWED);
        assert_eq!(response.headers()["allow"], "GET, HEAD");
    });
}

#[test]
fn test_param_to_field_conversion() {
    futures::executor::block_on(async {
        assert_eq!(Router::<()>::param_to_field("/users/:id"), "/users/{id}");
        assert_eq!(
            Router::<()>::param_to_field("/files/*path"),
            "/files/{*path}"
        );
        assert_eq!(
            Router::<()>::param_to_field("/api/:version/users/:id"),
            "/api/{version}/users/{id}"
        );
    });
}

#[cfg(feature = "cors")]
#[test]
fn test_cors_handler_adds_options() {
    futures::executor::block_on(async {
        let mut router = Router::new();
        router.add_cors_handler("/api/data", Method::POST, cors_handler);

        let req = Request::builder()
            .uri("/api/data")
            .method("OPTIONS")
            .header("origin", "https://example.com")
            .header("access-control-request-method", "POST")
            .body(Body::empty())
            .unwrap();

        let response = router.oneshot(req).await.unwrap();
        assert!(response.status().is_success());
        assert!(response
            .headers()
            .contains_key("access-control-allow-origin"));
    });
}
