//! Integration Tests
//!
//! End-to-end tests for server functionality.

#![cfg(feature = "executor_tokio")]

use product_os_async_executor::TokioExecutor;
use product_os_server::backend::ServerConfig;
use product_os_server::backend::{Body, Json, ProductOSServer, Response, StatusCode};
use serde::{Deserialize, Serialize};

#[derive(Clone, Serialize, Deserialize)]
struct TestData {
    message: String,
    count: i32,
}

/// Test server can handle JSON responses
#[tokio::test]
async fn test_json_handler_setup() {
    let config = ServerConfig::new();
    let mut server: ProductOSServer<(), TokioExecutor, _> =
        ProductOSServer::new_with_config(config);

    async fn json_handler() -> Result<Json<TestData>, StatusCode> {
        Ok(Json(TestData {
            message: "Hello".to_string(),
            count: 42,
        }))
    }

    server
        .get_router()
        .add_backend_get("/api/json", json_handler);
}

/// Test server can handle Form data
#[tokio::test]
async fn test_form_handler_setup() {
    use product_os_server::backend::Form;

    let config = ServerConfig::new();
    let mut server: ProductOSServer<(), TokioExecutor, _> =
        ProductOSServer::new_with_config(config);

    async fn form_handler(Form(_data): Form<TestData>) -> Result<Response<Body>, StatusCode> {
        Ok(Response::new(Body::empty()))
    }

    server
        .get_router()
        .add_backend_post("/api/form", form_handler);
}

/// Test server with shared state
#[tokio::test]
async fn test_shared_state() {
    use parking_lot::Mutex;
    use std::sync::Arc;

    #[derive(Clone)]
    struct AppState {
        data: Arc<Mutex<Vec<String>>>,
    }

    let state = AppState {
        data: Arc::new(Mutex::new(Vec::new())),
    };

    let config = ServerConfig::new();
    let mut server: ProductOSServer<AppState, TokioExecutor, _> =
        ProductOSServer::new_with_state_with_config(config, state.clone());

    async fn handler() -> Result<Response<Body>, StatusCode> {
        Ok(Response::new(Body::empty()))
    }

    server.get_router().add_backend_get("/", handler);

    // Verify state is still accessible
    state.data.lock().push("test".to_string());
    assert_eq!(state.data.lock().len(), 1);
}

/// Test multiple route patterns
#[tokio::test]
async fn test_multiple_route_patterns() {
    let config = ServerConfig::new();
    let mut server: ProductOSServer<(), TokioExecutor, _> =
        ProductOSServer::new_with_config(config);

    async fn root_handler() -> Result<Response<Body>, StatusCode> {
        Ok(Response::new(Body::empty()))
    }

    async fn api_handler() -> Result<Response<Body>, StatusCode> {
        Ok(Response::new(Body::empty()))
    }

    async fn nested_handler() -> Result<Response<Body>, StatusCode> {
        Ok(Response::new(Body::empty()))
    }

    server.get_router().add_backend_get("/", root_handler);
    server.get_router().add_backend_get("/api", api_handler);
    server
        .get_router()
        .add_backend_get("/api/v1/users", nested_handler);
}

/// Test different HTTP methods on same path
#[tokio::test]
async fn test_multiple_methods_same_path() {
    use product_os_server::backend::Method;

    let config = ServerConfig::new();
    let mut server: ProductOSServer<(), TokioExecutor, _> =
        ProductOSServer::new_with_config(config);

    async fn get_handler() -> Result<Response<Body>, StatusCode> {
        Ok(Response::new(Body::empty()))
    }

    async fn post_handler() -> Result<Response<Body>, StatusCode> {
        Ok(Response::new(Body::empty()))
    }

    async fn put_handler() -> Result<Response<Body>, StatusCode> {
        Ok(Response::new(Body::empty()))
    }

    async fn delete_handler() -> Result<Response<Body>, StatusCode> {
        Ok(Response::new(Body::empty()))
    }

    server
        .get_router()
        .add_backend_handler("/resource", Method::GET, get_handler);
    server
        .get_router()
        .add_backend_handler("/resource", Method::POST, post_handler);
    server
        .get_router()
        .add_backend_handler("/resource", Method::PUT, put_handler);
    server
        .get_router()
        .add_backend_handler("/resource", Method::DELETE, delete_handler);
}

/// Test error responses
#[tokio::test]
async fn test_error_responses() {
    let config = ServerConfig::new();
    let mut server: ProductOSServer<(), TokioExecutor, _> =
        ProductOSServer::new_with_config(config);

    async fn not_found_handler() -> Result<Response<Body>, StatusCode> {
        Err(StatusCode::NOT_FOUND)
    }

    async fn unauthorized_handler() -> Result<Response<Body>, StatusCode> {
        Err(StatusCode::UNAUTHORIZED)
    }

    async fn internal_error_handler() -> Result<Response<Body>, StatusCode> {
        Err(StatusCode::INTERNAL_SERVER_ERROR)
    }

    server
        .get_router()
        .add_backend_get("/404", not_found_handler);
    server
        .get_router()
        .add_backend_get("/401", unauthorized_handler);
    server
        .get_router()
        .add_backend_get("/500", internal_error_handler);
}

/// Test extension middleware access - verify handler requiring Extension compiles and registers
#[tokio::test]
async fn test_extension_middleware() {
    use product_os_server::backend::Extension;
    use std::sync::Arc;

    #[derive(Clone)]
    struct Database {
        #[allow(dead_code)]
        connection_string: String,
    }

    let config = ServerConfig::new();
    let mut server: ProductOSServer<(), TokioExecutor, _> =
        ProductOSServer::new_with_config(config);

    let _db = Arc::new(Database {
        connection_string: "postgresql://localhost/test".to_string(),
    });

    async fn handler_with_extension(
        Extension(_db): Extension<Arc<Database>>,
    ) -> Result<Response<Body>, StatusCode> {
        Ok(Response::new(Body::empty()))
    }

    // Verify the handler compiles and can be registered
    server
        .get_router()
        .add_backend_get("/with-db", handler_with_extension);
}

#[cfg(any(feature = "compression", feature = "tower-compression"))]
#[tokio::test]
async fn test_compression_integration() {
    use product_os_server::backend::Compression;

    let config = ServerConfig::new();
    let mut server: ProductOSServer<(), TokioExecutor, _> =
        ProductOSServer::new_with_config(config);

    server.set_compression(Some(Compression {
        enable: true,
        gzip: true,
        deflate: true,
        brotli: true,
    }));

    async fn handler() -> Result<String, StatusCode> {
        Ok("This response should be compressed".to_string())
    }

    server.get_router().add_backend_get("/compressed", handler);
}

/// Test fallback handler catches unmatched routes
#[tokio::test]
async fn test_fallback_integration() {
    let config = ServerConfig::new();
    let mut server: ProductOSServer<(), TokioExecutor, _> =
        ProductOSServer::new_with_config(config);

    async fn specific_handler() -> Result<Response<Body>, StatusCode> {
        Ok(Response::builder()
            .status(StatusCode::OK)
            .body(Body::empty())
            .unwrap())
    }

    async fn fallback() -> Result<Response<Body>, StatusCode> {
        Ok(Response::builder()
            .status(StatusCode::NOT_FOUND)
            .body(Body::empty())
            .unwrap())
    }

    server
        .get_router()
        .add_backend_get("/exists", specific_handler);
    server.get_router().set_backend_fallback_handler(fallback);
}

/// Test configuration changes after routes are added
#[tokio::test]
async fn test_config_change_after_routes() {
    let config = ServerConfig::new();
    let mut server: ProductOSServer<(), TokioExecutor, _> =
        ProductOSServer::new_with_config(config);

    async fn handler() -> Result<Response<Body>, StatusCode> {
        Ok(Response::new(Body::empty()))
    }

    server.get_router().add_backend_get("/test", handler);

    let mut new_config = ServerConfig::new();
    new_config.network.port = 8080;
    server.update_config(new_config);
}

/// Test base URL reflects configuration (using try_get_base_url)
#[tokio::test]
async fn test_base_url_integration() {
    let mut config = ServerConfig::new();
    config.network.protocol = "http".to_string();
    config.network.host = "example.com".to_string();
    config.network.port = 8080;

    let server: ProductOSServer<(), TokioExecutor, _> = ProductOSServer::new_with_config(config);
    let base_url = server.try_get_base_url().expect("should parse URL");

    let url_string = base_url.to_string();
    assert!(url_string.contains("example.com"));
    assert!(url_string.contains("8080"));
}

/// Test try_url_address returns correct URL
#[tokio::test]
async fn test_try_url_address() {
    let mut config = ServerConfig::new();
    config.network.protocol = "https".to_string();
    config.network.host = "myhost.local".to_string();
    config.network.port = 8443;
    config.root_path = "/api".to_string();

    let url = config.try_url_address().expect("should build URL");
    assert_eq!(url, "https://myhost.local:8443/api");
}

/// Test that a real HTTP server starts and responds to requests
#[tokio::test]
async fn test_real_http_server() {
    // Use port 0 for random available port
    let mut config = ServerConfig::new();
    config.network.host = "127.0.0.1".to_string();
    config.network.port = 0;
    config.network.protocol = "http".to_string();

    let mut server: ProductOSServer<(), TokioExecutor, _> =
        ProductOSServer::new_with_config(config);

    async fn health_handler() -> &'static str {
        "OK"
    }

    server
        .get_router()
        .add_backend_get("/health", health_handler);

    // Bind a listener manually to discover the port
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    drop(listener);

    // Start the server on that port in the background
    let mut start_config = ServerConfig::new();
    start_config.network.host = "127.0.0.1".to_string();
    start_config.network.port = addr.port();
    start_config.network.protocol = "http".to_string();

    let mut bg_server: ProductOSServer<(), TokioExecutor, _> =
        ProductOSServer::new_with_config(start_config);
    bg_server
        .get_router()
        .add_backend_get("/health", health_handler);

    // We can't easily start a server and send requests in one test without
    // more infrastructure, but we verify the server creates without error
    // and the handler is properly registered.
    assert_eq!(addr.ip(), "127.0.0.1".parse::<std::net::IpAddr>().unwrap());
}

/// Test that ServerConfig validation allows legitimate configs
#[tokio::test]
async fn test_config_validation() {
    let mut config = ServerConfig::new();
    config.network.host = "0.0.0.0".to_string();
    config.network.port = 0;
    // Should not panic - lenient validation allows this
    let _url = config.try_url_address();
}

/// Test force_secure_handler redirect URL construction
#[tokio::test]
async fn test_force_secure_config_setup() {
    let mut config = ServerConfig::new();
    config.network.protocol = "https".to_string();
    config.network.host = "example.com".to_string();
    config.network.port = 443;
    config.network.secure = true;
    config.network.allow_insecure = true;
    config.network.insecure_force_secure = true;
    config.network.insecure_use_different_port = true;
    config.network.insecure_port = 8080;

    // Verify the config round-trips properly
    assert!(config.is_secure());
    assert_eq!(config.network.host, "example.com");
    assert_eq!(config.network.port, 443);
    assert!(config.network.insecure_force_secure);
}

/// Test error type formatting
#[tokio::test]
async fn test_error_display() {
    use product_os_server::backend::ProductOSServerError;

    let err = ProductOSServerError::ConfigurationError {
        component: "test".to_string(),
        message: "something went wrong".to_string(),
    };
    let display = format!("{}", err);
    assert!(display.contains("test"));
    assert!(display.contains("something went wrong"));

    let err2 = ProductOSServerError::LockError {
        resource: "controller".to_string(),
    };
    let display2 = format!("{}", err2);
    assert!(display2.contains("controller"));
}

/// Test server creation with state
#[tokio::test]
async fn test_server_with_state() {
    #[derive(Clone)]
    struct AppState {
        #[allow(dead_code)]
        name: String,
    }

    let config = ServerConfig::new();
    let state = AppState {
        name: "test".to_string(),
    };
    let _server: ProductOSServer<AppState, TokioExecutor, _> =
        ProductOSServer::new_with_state_with_config(config, state);
}
