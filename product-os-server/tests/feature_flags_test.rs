//! Feature Flag Tests
//!
//! Tests to ensure various feature combinations work correctly.

#![cfg(feature = "executor_tokio")]

use product_os_async_executor::TokioExecutor;
use product_os_server::backend::ProductOSServer;
use product_os_server::backend::ServerConfig;

/// Test core feature is available
#[cfg(feature = "core")]
#[tokio::test]
async fn test_core_feature() {
    let config = ServerConfig::new();
    let _server: ProductOSServer<(), TokioExecutor, _> = ProductOSServer::new_with_config(config);
}

/// Test TLS feature compilation
#[cfg(feature = "tls")]
#[tokio::test]
async fn test_tls_feature() {
    // TLS feature should compile successfully
    let config = ServerConfig::new();
    let _server: ProductOSServer<(), TokioExecutor, _> = ProductOSServer::new_with_config(config);
}

/// Test CORS feature
#[cfg(feature = "tower-cors")]
#[tokio::test]
async fn test_cors_feature() {
    use product_os_server::backend::{Body, Method, Response, StatusCode};

    let config = ServerConfig::new();
    let mut server: ProductOSServer<(), TokioExecutor, _> =
        ProductOSServer::new_with_config(config);

    async fn cors_handler() -> Result<Response<Body>, StatusCode> {
        Ok(Response::new(Body::empty()))
    }

    server
        .get_router()
        .add_backend_cors_handler("/cors", Method::GET, cors_handler);
}

/// Test WebSocket feature
#[cfg(feature = "ws")]
#[tokio::test]
async fn test_ws_feature() {
    use product_os_server::backend::{Body, Response, StatusCode};

    let config = ServerConfig::new();
    let mut server: ProductOSServer<(), TokioExecutor, _> =
        ProductOSServer::new_with_config(config);

    async fn ws_handler() -> Result<Response<Body>, StatusCode> {
        Ok(Response::new(Body::empty()))
    }

    server
        .get_router()
        .add_backend_ws_handler("/websocket", ws_handler);
}

/// Test SSE feature
#[cfg(feature = "sse")]
#[tokio::test]
async fn test_sse_feature() {
    use product_os_server::backend::{Body, Response, StatusCode};

    let config = ServerConfig::new();
    let mut server: ProductOSServer<(), TokioExecutor, _> =
        ProductOSServer::new_with_config(config);

    async fn sse_handler() -> Result<Response<Body>, StatusCode> {
        Ok(Response::new(Body::empty()))
    }

    server
        .get_router()
        .add_backend_sse_handler("/events", sse_handler);
}

/// Test compression feature
#[cfg(any(feature = "compression", feature = "tower-compression"))]
#[tokio::test]
async fn test_compression_feature() {
    use product_os_server::backend::Compression;

    let config = ServerConfig::new();
    let mut server: ProductOSServer<(), TokioExecutor, _> =
        ProductOSServer::new_with_config(config);

    let compression = Compression {
        enable: true,
        gzip: true,
        deflate: true,
        brotli: true,
    };

    server.set_compression(Some(compression));
}

/// Test CSP feature
#[cfg(feature = "cspolicy")]
#[tokio::test]
async fn test_cspolicy_feature() {
    // CSP feature should be available during server configuration
    let config = ServerConfig::new();
    let _server: ProductOSServer<(), TokioExecutor, _> = ProductOSServer::new_with_config(config);
}

/// Test CSRF feature
#[cfg(any(feature = "csrf", feature = "tower-csrf"))]
#[tokio::test]
async fn test_csrf_feature() {
    use product_os_security::Security;

    let config = ServerConfig::new();
    let mut server: ProductOSServer<(), TokioExecutor, _> =
        ProductOSServer::new_with_config(config);

    let security = Security {
        enable: true,
        csrf: true,
        csp: None,
    };

    server.set_security(Some(security));
}

/// Test controller feature
#[cfg(feature = "controller")]
#[tokio::test]
async fn test_controller_feature() {
    let config = ServerConfig::new();
    let _server: ProductOSServer<(), TokioExecutor, _> = ProductOSServer::new_with_config(config);
}

/// Test middleware feature
#[cfg(feature = "tower-middleware")]
#[tokio::test]
async fn test_middleware_feature() {
    // Middleware feature expands available middleware types
    let config = ServerConfig::new();
    let _server: ProductOSServer<(), TokioExecutor, _> = ProductOSServer::new_with_config(config);
}

/// Test dual server feature
#[cfg(feature = "dual_server")]
#[tokio::test]
async fn test_dual_server_feature() {
    // Dual server feature should be available
    let config = ServerConfig::new();
    let _server: ProductOSServer<(), TokioExecutor, _> = ProductOSServer::new_with_config(config);
}

/// Test extract headers feature
#[cfg(feature = "extract_headers")]
#[test]
fn test_extract_headers_feature() {
    let _ = std::any::TypeId::of::<product_os_server::shared::TypedHeader<()>>;
}

/// Test executor tokio feature
#[cfg(feature = "executor_tokio")]
#[tokio::test]
async fn test_executor_tokio_feature() {
    let config = ServerConfig::new();
    let _server: ProductOSServer<(), TokioExecutor, _> = ProductOSServer::new_with_config(config);
}

/// Test combined features: TLS + CORS
#[cfg(all(feature = "tls", feature = "tower-cors"))]
#[tokio::test]
async fn test_tls_and_cors() {
    use product_os_server::backend::{Body, Method, Response, StatusCode};

    let config = ServerConfig::new();
    let mut server: ProductOSServer<(), TokioExecutor, _> =
        ProductOSServer::new_with_config(config);

    async fn handler() -> Result<Response<Body>, StatusCode> {
        Ok(Response::new(Body::empty()))
    }

    server
        .get_router()
        .add_backend_cors_handler("/api/secure", Method::GET, handler);
}

/// Test combined features: Compression + WS
#[cfg(all(
    any(feature = "compression", feature = "tower-compression"),
    feature = "ws"
))]
#[tokio::test]
async fn test_compression_and_ws() {
    use product_os_server::backend::Compression;
    use product_os_server::backend::{Body, Response, StatusCode};

    let config = ServerConfig::new();
    let mut server: ProductOSServer<(), TokioExecutor, _> =
        ProductOSServer::new_with_config(config);

    let compression = Compression {
        enable: true,
        gzip: true,
        deflate: false,
        brotli: false,
    };
    server.set_compression(Some(compression));

    async fn ws_handler() -> Result<Response<Body>, StatusCode> {
        Ok(Response::new(Body::empty()))
    }

    server
        .get_router()
        .add_backend_ws_handler("/ws", ws_handler);
}

/// Test all security features together
#[cfg(all(feature = "cspolicy", any(feature = "csrf", feature = "tower-csrf")))]
#[tokio::test]
async fn test_all_security_features() {
    use product_os_security::Security;

    let config = ServerConfig::new();
    let mut server: ProductOSServer<(), TokioExecutor, _> =
        ProductOSServer::new_with_config(config);

    let security = Security {
        enable: true,
        csrf: true,
        csp: None,
    };

    server.set_security(Some(security));
}
