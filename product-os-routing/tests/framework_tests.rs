#![cfg(feature = "legacy-api")]
//! Tests for the Axum and Flow router implementations.
//!
//! These tests ensure that both frameworks are interchangeable and provide
//! the same API surface.

use product_os_routing::ProductOSRouter;

// Test that we can create a router with the active framework
#[test]
fn test_router_creation() {
    let router = ProductOSRouter::new();
    // If this compiles and runs, the active framework is working
    drop(router);
}

#[test]
fn test_router_with_state() {
    #[derive(Clone)]
    struct AppState {
        _counter: std::sync::Arc<std::sync::atomic::AtomicU32>,
    }

    let state = AppState {
        _counter: std::sync::Arc::new(std::sync::atomic::AtomicU32::new(0)),
    };

    let router = ProductOSRouter::new_with_state(state);
    drop(router);
}

#[cfg(test)]
mod handler_tests {
    use super::*;

    async fn simple_handler() -> &'static str {
        "Hello, World!"
    }

    async fn handler_with_path(
        product_os_routing::Path(id): product_os_routing::Path<String>,
    ) -> String {
        format!("ID: {}", id)
    }

    #[derive(serde::Deserialize)]
    struct QueryParams {
        name: String,
    }

    async fn handler_with_query(
        product_os_routing::Query(params): product_os_routing::Query<QueryParams>,
    ) -> String {
        format!("Name: {}", params.name)
    }

    #[test]
    fn test_add_routes() {
        let mut router = ProductOSRouter::new();

        // Test that we can add routes with different HTTP methods
        router.add_backend_get("/", simple_handler);
        router.add_backend_post("/submit", simple_handler);

        // Test routes with path parameters
        router.add_backend_get("/users/:id", handler_with_path);

        // Test routes with query parameters
        router.add_backend_get("/search", handler_with_query);
    }

    #[test]
    fn test_stateless_routes() {
        let mut router = ProductOSRouter::new();

        router.add_backend_get_no_state("/hello", simple_handler);
        router.add_backend_post_no_state("/submit", simple_handler);
    }
}

#[cfg(feature = "framework_flow")]
#[cfg(test)]
mod flow_specific_tests {
    use super::*;
    use product_os_routing::flow_impl::extractors::*;

    #[test]
    fn test_flow_extractors_available() {
        // Test that Flow-specific extractors are available
        // This is a compile-time test
        fn _check_path<T: serde::de::DeserializeOwned>(_: Path<T>) {}
        fn _check_query<T: serde::de::DeserializeOwned>(_: Query<T>) {}
        #[cfg(feature = "validation")]
        fn _check_validated<T: serde::de::DeserializeOwned>(_: Validated<T>) {}
        fn _check_streaming_json<T: serde::de::DeserializeOwned>(_: StreamingJson<T>) {}
        fn _check_streaming_form<T: serde::de::DeserializeOwned>(_: StreamingForm<T>) {}
    }

    #[test]
    fn test_flow_performance_modules() {
        // Test that performance modules are available
        use product_os_routing::flow_impl::performance::*;

        let buf = buffer_pool::get_buffer(1024);
        assert!(buf.capacity() >= 1024);
        buffer_pool::return_buffer(buf);

        let s = buffer_pool::get_string(512);
        assert!(s.capacity() >= 512);
        buffer_pool::return_string(s);
    }

    #[test]
    fn test_simd_operations() {
        use product_os_routing::flow_impl::performance::simd;

        let data = b"hello/world";
        assert_eq!(simd::find_byte(data, b'/'), Some(5));
        assert_eq!(simd::find_byte(data, b'x'), None);

        let path = b"/api/users/123";
        let positions = simd::find_path_separators(path);
        assert_eq!(positions, vec![0, 4, 10]);
    }
}

#[cfg(feature = "framework_axum")]
#[cfg(test)]
mod axum_specific_tests {
    use super::*;

    #[test]
    fn test_axum_features_available() {
        // Test that Axum-specific features work
        let mut router = ProductOSRouter::new();

        async fn handler() -> &'static str {
            "test"
        }

        router.add_backend_get("/test", handler);
    }
}

// Integration tests that should work with both frameworks
#[cfg(test)]
mod integration_tests {
    use super::*;

    #[derive(Clone)]
    struct TestState {
        value: std::sync::Arc<std::sync::RwLock<String>>,
    }

    async fn get_state(
        product_os_routing::State(state): product_os_routing::State<TestState>,
    ) -> String {
        state.value.read().unwrap().clone()
    }

    async fn set_state(
        product_os_routing::State(state): product_os_routing::State<TestState>,
        product_os_routing::Json(new_value): product_os_routing::Json<String>,
    ) -> &'static str {
        *state.value.write().unwrap() = new_value;
        "OK"
    }

    #[test]
    fn test_stateful_routing() {
        let state = TestState {
            value: std::sync::Arc::new(std::sync::RwLock::new("initial".to_string())),
        };

        let mut router = ProductOSRouter::new_with_state(state);
        router.add_backend_get("/state", get_state);
        router.add_backend_post("/state", set_state);
    }

    #[test]
    fn test_param_to_field() {
        let field = ProductOSRouter::<()>::param_to_field(":id");
        // Both frameworks produce {id}
        assert_eq!(field, "{id}");

        let wildcard = ProductOSRouter::<()>::param_to_field("*path");
        // Axum: {path}, Flow: {*path}
        assert!(wildcard == "{path}" || wildcard == "{*path}");

        let normal = ProductOSRouter::<()>::param_to_field("static");
        assert_eq!(normal, "static");
    }
}

#[cfg(test)]
mod error_handling_tests {
    use product_os_routing::ProductOSRouterError;

    #[test]
    fn test_error_types() {
        // Test that error types are available and work correctly
        let _headers = ProductOSRouterError::Headers("test".to_string());
        let _query = ProductOSRouterError::Query("test".to_string());
        let _body = ProductOSRouterError::Body("test".to_string());
        let _auth = ProductOSRouterError::Authentication("test".to_string());
    }
}
