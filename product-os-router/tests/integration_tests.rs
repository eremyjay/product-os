#![cfg(feature = "legacy-api")]
//! Integration tests for HTTP request/response flows

use product_os_router::{Body, IntoResponse, Json, ProductOSRouter, Request, StatusCode};
use serde::{Deserialize, Serialize};
#[cfg(feature = "framework-axum")]
use std::collections::HashMap;

#[cfg(feature = "framework-axum")]
fn into_service<S: Clone + Send + Sync + 'static>(
    router: ProductOSRouter<S>,
) -> product_os_router::Router {
    router.into_axum_router()
}

#[cfg(all(feature = "framework-flow", not(feature = "framework-axum")))]
fn into_service<S: Clone + Send + Sync + 'static>(
    router: ProductOSRouter<S>,
) -> ProductOSRouter<S> {
    router
}

#[derive(Serialize, Deserialize)]
struct User {
    id: u32,
    name: String,
}

#[tokio::test]
async fn test_basic_get_handler() {
    async fn handler() -> &'static str {
        "Hello, World!"
    }

    let mut router = ProductOSRouter::new();
    router.add_backend_get_no_state("/", handler);

    let app = into_service(router.get_router());

    // Test the handler
    let request = Request::builder().uri("/").body(Body::from("")).unwrap();

    let response = tower::ServiceExt::oneshot(app, request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
}

#[tokio::test]
async fn test_post_with_json() {
    async fn create_user(Json(user): Json<User>) -> impl IntoResponse {
        Json(user)
    }

    let mut router = ProductOSRouter::new();
    router.add_backend_post_no_state("/users", create_user);

    let app = into_service(router.get_router());

    let user = User {
        id: 1,
        name: "Alice".to_string(),
    };

    let request = Request::builder()
        .method("POST")
        .uri("/users")
        .header("content-type", "application/json")
        .body(Body::from(serde_json::to_string(&user).unwrap()))
        .unwrap();

    let response = tower::ServiceExt::oneshot(app, request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
}

#[cfg(feature = "framework-axum")]
#[tokio::test]
async fn test_path_parameters() {
    use product_os_router::Path;
    async fn get_user(Path(id): Path<u32>) -> String {
        format!("User ID: {}", id)
    }

    let mut router = ProductOSRouter::new();
    router.add_backend_get_no_state("/users/:id", get_user);

    let app = into_service(router.get_router());

    let request = Request::builder()
        .uri("/users/42")
        .body(Body::from(""))
        .unwrap();

    let response = tower::ServiceExt::oneshot(app, request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
}

#[cfg(feature = "framework-axum")]
#[tokio::test]
async fn test_query_parameters() {
    use product_os_router::Query;
    async fn search(Query(params): Query<HashMap<String, String>>) -> String {
        format!("Search: {:?}", params.get("q"))
    }

    let mut router = ProductOSRouter::new();
    router.add_backend_get_no_state("/search", search);

    let app = into_service(router.get_router());

    let request = Request::builder()
        .uri("/search?q=test")
        .body(Body::from(""))
        .unwrap();

    let response = tower::ServiceExt::oneshot(app, request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
}

#[tokio::test]
async fn test_multiple_http_methods() {
    async fn get_handler() -> &'static str {
        "GET"
    }

    async fn post_handler() -> &'static str {
        "POST"
    }

    async fn put_handler() -> &'static str {
        "PUT"
    }

    // Test GET
    {
        let mut router = ProductOSRouter::new();
        router.add_backend_get_no_state("/resource", get_handler);
        let app = into_service(router.get_router());

        let request = Request::builder()
            .method("GET")
            .uri("/resource")
            .body(Body::from(""))
            .unwrap();
        let response = tower::ServiceExt::oneshot(app, request).await.unwrap();
        assert_eq!(response.status(), StatusCode::OK);
    }

    // Test POST
    {
        let mut router = ProductOSRouter::new();
        router.add_backend_post_no_state("/resource", post_handler);
        let app = into_service(router.get_router());

        let request = Request::builder()
            .method("POST")
            .uri("/resource")
            .body(Body::from(""))
            .unwrap();
        let response = tower::ServiceExt::oneshot(app, request).await.unwrap();
        assert_eq!(response.status(), StatusCode::OK);
    }

    // Test PUT
    {
        let mut router = ProductOSRouter::new();
        router.add_backend_handler_no_state(
            "/resource",
            product_os_router::Method::PUT,
            put_handler,
        );
        let app = into_service(router.get_router());

        let request = Request::builder()
            .method("PUT")
            .uri("/resource")
            .body(Body::from(""))
            .unwrap();
        let response = tower::ServiceExt::oneshot(app, request).await.unwrap();
        assert_eq!(response.status(), StatusCode::OK);
    }
}

#[tokio::test]
async fn test_with_state() {
    #[derive(Clone)]
    struct AppState {
        message: String,
    }

    async fn handler(
        product_os_router::State(state): product_os_router::State<AppState>,
    ) -> String {
        state.message
    }

    let state = AppState {
        message: "Hello from state!".to_string(),
    };

    let mut router = ProductOSRouter::new_with_state(state);
    router.add_backend_get("/", handler);

    let app = into_service(router.get_router());

    let request = Request::builder().uri("/").body(Body::from("")).unwrap();

    let response = tower::ServiceExt::oneshot(app, request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
}

#[tokio::test]
async fn test_fallback_handler() {
    async fn main_handler() -> &'static str {
        "Main"
    }

    async fn fallback() -> (StatusCode, &'static str) {
        (StatusCode::NOT_FOUND, "Not Found")
    }

    // Test valid route
    {
        let mut router = ProductOSRouter::new();
        router.add_backend_get_no_state("/", main_handler);
        router.set_backend_fallback_handler_no_state(fallback);
        let app = into_service(router.get_router());

        let request = Request::builder().uri("/").body(Body::from("")).unwrap();
        let response = tower::ServiceExt::oneshot(app, request).await.unwrap();
        assert_eq!(response.status(), StatusCode::OK);
    }

    // Test fallback
    {
        let mut router = ProductOSRouter::new();
        router.add_backend_get_no_state("/", main_handler);
        router.set_backend_fallback_handler_no_state(fallback);
        let app = into_service(router.get_router());

        let request = Request::builder()
            .uri("/nonexistent")
            .body(Body::from(""))
            .unwrap();
        let response = tower::ServiceExt::oneshot(app, request).await.unwrap();
        assert_eq!(response.status(), StatusCode::NOT_FOUND);
    }
}

#[tokio::test]
async fn test_default_headers() {
    async fn handler() -> &'static str {
        "OK"
    }

    let mut router = ProductOSRouter::new();
    router.add_backend_get_no_state("/", handler);
    router.add_default_header_no_state("X-Custom-Header", "custom-value");

    let app = into_service(router.get_router());

    let request = Request::builder().uri("/").body(Body::from("")).unwrap();

    let response = tower::ServiceExt::oneshot(app, request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);

    let header_value = response.headers().get("x-custom-header");
    assert!(
        header_value.is_some(),
        "default header must be present on the response"
    );
    assert_eq!(header_value.unwrap(), "custom-value");
}

#[tokio::test]
async fn test_options_handler() {
    async fn handler() -> &'static str {
        "OPTIONS"
    }

    let mut router = ProductOSRouter::new();
    router.add_backend_handler_no_state("/resource", product_os_router::Method::OPTIONS, handler);
    let app = into_service(router.get_router());

    let request = Request::builder()
        .method("OPTIONS")
        .uri("/resource")
        .body(Body::from(""))
        .unwrap();
    let response = tower::ServiceExt::oneshot(app, request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
}

#[tokio::test]
async fn test_any_handler() {
    async fn handler() -> &'static str {
        "ANY"
    }

    let mut router = ProductOSRouter::new();
    router.add_backend_handler_no_state("/resource", product_os_router::Method::ANY, handler);

    // ANY should match GET
    {
        let app = into_service(router.get_router());
        let request = Request::builder()
            .method("GET")
            .uri("/resource")
            .body(Body::from(""))
            .unwrap();
        let response = tower::ServiceExt::oneshot(app, request).await.unwrap();
        assert_eq!(response.status(), StatusCode::OK);
    }

    // ANY should match POST
    {
        let app = into_service(router.get_router());
        let request = Request::builder()
            .method("POST")
            .uri("/resource")
            .body(Body::from(""))
            .unwrap();
        let response = tower::ServiceExt::oneshot(app, request).await.unwrap();
        assert_eq!(response.status(), StatusCode::OK);
    }

    // ANY should match PUT
    {
        let app = into_service(router.get_router());
        let request = Request::builder()
            .method("PUT")
            .uri("/resource")
            .body(Body::from(""))
            .unwrap();
        let response = tower::ServiceExt::oneshot(app, request).await.unwrap();
        assert_eq!(response.status(), StatusCode::OK);
    }
}

#[tokio::test]
async fn test_delete_handler() {
    async fn handler() -> &'static str {
        "DELETED"
    }

    let mut router = ProductOSRouter::new();
    router.add_backend_handler_no_state("/resource", product_os_router::Method::DELETE, handler);
    let app = into_service(router.get_router());

    let request = Request::builder()
        .method("DELETE")
        .uri("/resource")
        .body(Body::from(""))
        .unwrap();
    let response = tower::ServiceExt::oneshot(app, request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
}

#[tokio::test]
async fn test_patch_handler() {
    async fn handler() -> &'static str {
        "PATCHED"
    }

    let mut router = ProductOSRouter::new();
    router.add_backend_handler_no_state("/resource", product_os_router::Method::PATCH, handler);
    let app = into_service(router.get_router());

    let request = Request::builder()
        .method("PATCH")
        .uri("/resource")
        .body(Body::from(""))
        .unwrap();
    let response = tower::ServiceExt::oneshot(app, request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
}

#[tokio::test]
async fn test_not_implemented_returns_501() {
    let response = ProductOSRouter::not_implemented();
    assert_eq!(response.status(), StatusCode::NOT_IMPLEMENTED);
    assert_eq!(
        response.headers().get("content-type").unwrap(),
        "application/json"
    );
}

#[tokio::test]
async fn test_error_handling() {
    use product_os_router::ProductOSRouterError;

    let error = ProductOSRouterError::Authentication("Not authenticated".to_string());
    let response = ProductOSRouterError::handle_error(&error);

    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
}

#[cfg(feature = "tower-cors")]
#[tokio::test]
async fn test_cors_handler() {
    async fn handler() -> &'static str {
        "CORS enabled"
    }

    let mut router = ProductOSRouter::new();
    router.add_backend_cors_handler_no_state("/api", product_os_router::Method::GET, handler);
    router.add_backend_get_no_state("/plain", handler);

    let app = into_service(router.get_router());

    let request = Request::builder()
        .method("GET")
        .uri("/api")
        .header("origin", "http://example.com")
        .body(Body::from(""))
        .unwrap();

    let response = tower::ServiceExt::oneshot(app.clone(), request)
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    // CORS headers should be present
    assert!(response
        .headers()
        .contains_key("access-control-allow-origin"));

    let preflight = Request::builder()
        .method("OPTIONS")
        .uri("/api")
        .header("origin", "http://example.com")
        .header("access-control-request-method", "GET")
        .body(Body::from(""))
        .unwrap();
    let response = tower::ServiceExt::oneshot(app.clone(), preflight)
        .await
        .unwrap();
    assert!(response.status().is_success());
    assert!(response
        .headers()
        .contains_key("access-control-allow-origin"));

    let plain = Request::builder()
        .uri("/plain")
        .header("origin", "http://example.com")
        .body(Body::from(""))
        .unwrap();
    let response = tower::ServiceExt::oneshot(app, plain).await.unwrap();
    assert!(!response
        .headers()
        .contains_key("access-control-allow-origin"));
}
