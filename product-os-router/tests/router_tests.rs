#![cfg(feature = "legacy-api")]
//! Unit tests for ProductOSRouter core functionality

#[cfg(all(feature = "framework_axum", feature = "ws"))]
use product_os_router::IntoResponse;
use product_os_router::{ProductOSRouter, StatusCode};

#[test]
fn test_router_new() {
    let router = ProductOSRouter::new();
    let _inner_router = router.get_router();
    // Router should be created successfully
}

#[test]
fn test_router_new_with_state() {
    #[derive(Clone)]
    #[allow(dead_code)]
    struct AppState {
        counter: u32,
    }

    let state = AppState { counter: 42 };
    let router = ProductOSRouter::new_with_state(state);
    let _inner_router = router.get_router();
    // Stateful router should be created successfully
}

#[test]
fn test_param_to_field_simple() {
    let path = "/users/:id";
    let result = ProductOSRouter::param_to_field(path);
    assert_eq!(result, "/users/{id}");
}

#[test]
fn test_param_to_field_multiple_params() {
    let path = "/users/:user_id/posts/:post_id";
    let result = ProductOSRouter::param_to_field(path);
    assert_eq!(result, "/users/{user_id}/posts/{post_id}");
}

#[test]
fn test_param_to_field_wildcard() {
    let path = "/files/*path";
    let result = ProductOSRouter::param_to_field(path);
    // Axum produces {path}, Flow produces {*path}
    assert!(result == "/files/{path}" || result == "/files/{*path}");
}

#[test]
fn test_param_to_field_no_params() {
    let path = "/static/page";
    let result = ProductOSRouter::param_to_field(path);
    assert_eq!(result, "/static/page");
}

#[test]
fn test_param_to_field_mixed_params() {
    let path = "/api/:version/users/:id/posts/*rest";
    let result = ProductOSRouter::param_to_field(path);
    // Axum produces {rest}, Flow produces {*rest} for wildcards
    assert!(
        result == "/api/{version}/users/{id}/posts/{rest}"
            || result == "/api/{version}/users/{id}/posts/{*rest}"
    );
}

#[test]
fn test_not_implemented_response() {
    let response = ProductOSRouter::not_implemented();
    assert_eq!(response.status(), StatusCode::NOT_IMPLEMENTED);
}

#[test]
#[allow(deprecated)]
fn test_not_implemented_legacy_response() {
    let response = ProductOSRouter::not_implemented_legacy();
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
}

#[test]
fn test_add_get_no_state() {
    async fn handler() -> &'static str {
        "Hello, World!"
    }

    let mut router = ProductOSRouter::new();
    router.add_backend_get_no_state("/hello", handler);
    // Should not panic
}

#[test]
fn test_add_post_no_state() {
    async fn handler() -> &'static str {
        "Created"
    }

    let mut router = ProductOSRouter::new();
    router.add_backend_post_no_state("/create", handler);
    // Should not panic
}

#[test]
fn test_add_get_with_state() {
    #[derive(Clone)]
    #[allow(dead_code)]
    struct AppState {
        message: String,
    }

    async fn handler() -> &'static str {
        "Hello with state"
    }

    let state = AppState {
        message: "test".to_string(),
    };
    let mut router = ProductOSRouter::new_with_state(state);
    router.add_backend_get("/hello", handler);
    // Should not panic
}

#[test]
fn test_add_post_with_state() {
    #[derive(Clone)]
    #[allow(dead_code)]
    struct AppState {
        counter: u32,
    }

    async fn handler() -> &'static str {
        "Created with state"
    }

    let state = AppState { counter: 0 };
    let mut router = ProductOSRouter::new_with_state(state);
    router.add_backend_post("/create", handler);
    // Should not panic
}

#[test]
fn test_add_multiple_routes() {
    async fn get_handler() -> &'static str {
        "GET"
    }

    async fn post_handler() -> &'static str {
        "POST"
    }

    async fn put_handler() -> &'static str {
        "PUT"
    }

    let mut router = ProductOSRouter::new();
    router.add_backend_get_no_state("/resource", get_handler);
    router.add_backend_post_no_state("/resource", post_handler);
    router.add_backend_handler_no_state("/resource", product_os_router::Method::PUT, put_handler);
    // Should not panic
}

#[test]
fn test_set_fallback_no_state() {
    async fn fallback_handler() -> (StatusCode, &'static str) {
        (StatusCode::NOT_FOUND, "Not Found")
    }

    let mut router = ProductOSRouter::new();
    router.set_backend_fallback_handler_no_state(fallback_handler);
    // Should not panic
}

#[test]
fn test_add_default_header_no_state() {
    let mut router = ProductOSRouter::new();
    router.add_default_header_no_state("X-Custom-Header", "custom-value");
    // Should not panic
}

#[test]
fn test_add_default_header_with_state() {
    #[derive(Clone)]
    struct AppState {}

    let state = AppState {};
    let mut router = ProductOSRouter::new_with_state(state);
    router.add_default_header("X-Custom-Header", "custom-value");
    // Should not panic
}

// test_add_default_header_owned_deprecated removed: method was removed in a prior refactor

#[cfg(all(feature = "framework_axum", feature = "ws"))]
#[test]
fn test_add_ws_handler_no_state() {
    use product_os_router::WebSocketUpgrade;

    async fn ws_handler(ws: WebSocketUpgrade) -> impl IntoResponse {
        ws.on_upgrade(|_socket| async {})
    }

    let mut router = ProductOSRouter::new();
    router.add_backend_ws_handler_no_state("/ws", ws_handler);
    // Should not panic
}

#[cfg(all(
    feature = "framework_flow",
    feature = "ws",
    not(feature = "flow_axum_compat")
))]
#[test]
fn test_add_flow_ws_handler_no_state() {
    async fn ws_handler(_socket: product_os_router::WebSocket) {}

    let mut router = ProductOSRouter::new();
    router.add_ws_callback("/ws", ws_handler);
}

#[cfg(all(
    feature = "framework_flow",
    feature = "sse",
    not(feature = "flow_axum_compat")
))]
#[test]
fn test_add_flow_sse_handler_no_state() {
    async fn sse_handler() -> product_os_router::flow_impl::core::body::Response {
        product_os_http::Response::builder()
            .header("content-type", "text/event-stream")
            .header("cache-control", "no-cache")
            .body(product_os_router::flow_impl::core::body::Body::from(
                "data: test\n\n",
            ))
            .unwrap()
    }

    let mut router = ProductOSRouter::new();
    router.add_backend_sse_handler_no_state("/events", sse_handler);
}

#[cfg(all(feature = "framework_axum", feature = "sse"))]
#[test]
fn test_add_sse_handler_no_state() {
    use axum::response::sse::{Event, Sse};
    use futures::stream;

    async fn sse_handler(
    ) -> Sse<impl futures::Stream<Item = Result<Event, std::convert::Infallible>>> {
        let stream = stream::iter(vec![Ok(Event::default().data("test"))]);
        Sse::new(stream)
    }

    let mut router = ProductOSRouter::new();
    router.add_backend_sse_handler_no_state("/events", sse_handler);
    // Should not panic
}

#[cfg(feature = "cors")]
#[test]
fn test_add_cors_handler_no_state() {
    async fn handler() -> &'static str {
        "CORS enabled"
    }

    let mut router = ProductOSRouter::new();
    router.add_backend_cors_handler_no_state("/api", product_os_router::Method::GET, handler);
    // Should not panic
}

#[cfg(feature = "framework_flow")]
#[test]
fn test_add_handlers_no_state() {
    use product_os_router::Method;
    use std::collections::BTreeMap;

    async fn handler() -> &'static str {
        "Handler"
    }

    let mut handlers = BTreeMap::new();
    handlers.insert(Method::GET, handler);
    handlers.insert(Method::POST, handler);

    let mut router = ProductOSRouter::new();
    router.add_backend_handlers_no_state("/resource", handlers);
}

#[test]
fn test_add_handler_options() {
    async fn handler() -> &'static str {
        "OPTIONS"
    }

    let mut router = ProductOSRouter::new();
    router.add_backend_handler_no_state("/resource", product_os_router::Method::OPTIONS, handler);
    // Should not panic
}

#[test]
fn test_add_handler_any() {
    async fn handler() -> &'static str {
        "ANY"
    }

    let mut router = ProductOSRouter::new();
    router.add_backend_handler_no_state("/resource", product_os_router::Method::ANY, handler);
    // Should not panic
}

#[test]
fn test_add_handler_head() {
    async fn handler() -> &'static str {
        "HEAD"
    }

    let mut router = ProductOSRouter::new();
    router.add_backend_handler_no_state("/resource", product_os_router::Method::HEAD, handler);
    // Should not panic
}

#[test]
fn test_add_handler_trace() {
    async fn handler() -> &'static str {
        "TRACE"
    }

    let mut router = ProductOSRouter::new();
    router.add_backend_handler_no_state("/resource", product_os_router::Method::TRACE, handler);
    // Should not panic
}

#[test]
fn test_add_handler_delete() {
    async fn handler() -> &'static str {
        "DELETE"
    }

    let mut router = ProductOSRouter::new();
    router.add_backend_handler_no_state("/resource", product_os_router::Method::DELETE, handler);
    // Should not panic
}

#[test]
fn test_add_handler_patch() {
    async fn handler() -> &'static str {
        "PATCH"
    }

    let mut router = ProductOSRouter::new();
    router.add_backend_handler_no_state("/resource", product_os_router::Method::PATCH, handler);
    // Should not panic
}

// test_router_get_mut removed: get_router_mut is not delegated through ProductOSRouter enum
