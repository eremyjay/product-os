#![cfg(feature = "legacy-api")]
//! Tests to ensure feature flags work correctly and frameworks are truly interchangeable

#[cfg(all(feature = "framework_axum", not(feature = "framework_flow")))]
#[test]
fn test_only_axum_enabled() {
    // This test only runs when ONLY Axum is enabled
    use product_os_routing::ProductOSRouter;
    let router = ProductOSRouter::new();

    // Verify it's using Axum backend
    match router {
        ProductOSRouter::Axum(_) => { /* Expected */ }
        #[allow(unreachable_patterns)]
        _ => panic!("Expected Axum backend"),
    }
}

#[cfg(all(feature = "framework_flow", not(feature = "framework_axum")))]
#[test]
fn test_only_flow_enabled() {
    // This test only runs when ONLY Flow is enabled
    use product_os_routing::ProductOSRouter;
    let router = ProductOSRouter::new();

    // Verify it's using Flow backend
    match router {
        ProductOSRouter::Flow(_) => { /* Expected */ }
        #[allow(unreachable_patterns)]
        _ => panic!("Expected Flow backend"),
    }
}

// Compile-time tests
#[test]
fn test_api_compatibility() {
    // This test verifies that both frameworks expose the same API
    use product_os_routing::ProductOSRouter;

    let mut router = ProductOSRouter::new();

    async fn handler() -> &'static str {
        "test"
    }

    // All these methods should be available regardless of framework
    router.add_backend_get("/", handler);
    router.add_backend_post("/", handler);
    router.add_backend_handler_no_state("/options", product_os_routing::Method::OPTIONS, handler);

    // Stateless versions
    router.add_backend_get_no_state("/stateless", handler);
    router.add_backend_post_no_state("/stateless", handler);
}
