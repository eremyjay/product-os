//! Module Tests
//!
//! Unit tests for internal server modules including certificates, configuration,
//! and server setup verification.

#![cfg(feature = "executor_tokio")]

use product_os_async_executor::TokioExecutor;
use product_os_security::Security;
use product_os_server::backend::{Body, ProductOSServer};
use product_os_server::backend::{Certificate, CertificateFilesKind, ServerConfig};

// =============================================================================
// Certificate Configuration Tests
// =============================================================================

/// Test server creation with no certificate configuration (self-signed)
#[tokio::test]
async fn test_certificate_none_generates_self_signed() {
    let mut config = ServerConfig::new();
    config.certificate = None;

    let _server: ProductOSServer<(), TokioExecutor, _> = ProductOSServer::new_with_config(config);
    // Server should initialize with auto-generated self-signed certificate
}

/// Test server creation with explicit self-signed certificate type
#[tokio::test]
async fn test_certificate_self_signed_explicit() {
    let mut config = ServerConfig::new();
    config.certificate = Some(Certificate {
        file_kind: Some(CertificateFilesKind::SelfSigned),
        files: None,
        entries: None,
        names: Some(vec!["localhost".to_string(), "127.0.0.1".to_string()]),
        serial: None,
        valid_for: None,
    });

    let _server: ProductOSServer<(), TokioExecutor, _> = ProductOSServer::new_with_config(config);
}

/// Test certificate with custom subject entries
#[tokio::test]
async fn test_certificate_with_entries() {
    use serde_json::json;

    let mut config = ServerConfig::new();

    let entries = vec![
        serde_json::from_value(json!({"CN": "Test Server"})).unwrap(),
        serde_json::from_value(json!({"O": "Test Organization"})).unwrap(),
    ];

    config.certificate = Some(Certificate {
        file_kind: Some(CertificateFilesKind::SelfSigned),
        files: None,
        entries: Some(entries),
        names: Some(vec!["test.local".to_string()]),
        serial: Some(12345),
        valid_for: Some(365),
    });

    let _server: ProductOSServer<(), TokioExecutor, _> = ProductOSServer::new_with_config(config);
}

/// Test certificate configuration can be updated after server creation
#[cfg(feature = "security_certificates")]
#[tokio::test]
async fn test_certificate_update_after_creation() {
    let config = ServerConfig::new();
    let mut server: ProductOSServer<(), TokioExecutor, _> =
        ProductOSServer::new_with_config(config);

    // Update to a new certificate configuration
    let new_cert = Certificate {
        file_kind: Some(CertificateFilesKind::SelfSigned),
        files: None,
        entries: None,
        names: Some(vec!["updated.local".to_string()]),
        serial: None,
        valid_for: Some(30),
    };

    server.set_certificate(&Some(new_cert));
}

/// Test CA certificate fallback when files not provided
#[tokio::test]
async fn test_certificate_ca_without_files_fallback() {
    let mut config = ServerConfig::new();
    config.certificate = Some(Certificate {
        file_kind: Some(CertificateFilesKind::CA),
        files: None, // No files provided, should fall back to self-signed
        entries: None,
        names: Some(vec!["ca-fallback.local".to_string()]),
        serial: None,
        valid_for: None,
    });

    let _server: ProductOSServer<(), TokioExecutor, _> = ProductOSServer::new_with_config(config);
    // Should succeed by falling back to self-signed
}

// =============================================================================
// Security Configuration Tests
// =============================================================================

/// Test server with security enabled
#[tokio::test]
async fn test_security_enabled() {
    let mut config = ServerConfig::new();
    config.security = Some(
        serde_json::to_value(Security {
            enable: true,
            csrf: false,
            csp: None,
        })
        .unwrap(),
    );

    let _server: ProductOSServer<(), TokioExecutor, _> = ProductOSServer::new_with_config(config);
}

/// Test server with security disabled
#[tokio::test]
async fn test_security_disabled() {
    let mut config = ServerConfig::new();
    config.security = Some(
        serde_json::to_value(Security {
            enable: false,
            csrf: false,
            csp: None,
        })
        .unwrap(),
    );

    let _server: ProductOSServer<(), TokioExecutor, _> = ProductOSServer::new_with_config(config);
}

/// Test security can be set after server creation
#[tokio::test]
async fn test_security_set_after_creation() {
    let config = ServerConfig::new();
    let mut server: ProductOSServer<(), TokioExecutor, _> =
        ProductOSServer::new_with_config(config);

    server.set_security(Some(Security {
        enable: true,
        csrf: false,
        csp: None,
    }));

    server.set_security(None);
}

// =============================================================================
// CSRF Feature Tests
// =============================================================================

#[cfg(any(feature = "csrf", feature = "tower-csrf"))]
mod csrf_tests {
    use super::*;

    /// Test CSRF protection can be enabled
    #[tokio::test]
    async fn test_csrf_enabled() {
        let mut config = ServerConfig::new();
        config.security = Some(
            serde_json::to_value(Security {
                enable: true,
                csrf: true,
                csp: None,
            })
            .unwrap(),
        );

        let _server: ProductOSServer<(), TokioExecutor, _> =
            ProductOSServer::new_with_config(config);
    }

    /// Test CSRF can be toggled via set_security
    #[tokio::test]
    async fn test_csrf_toggle() {
        let config = ServerConfig::new();
        let mut server: ProductOSServer<(), TokioExecutor, _> =
            ProductOSServer::new_with_config(config);

        // Enable CSRF
        server.set_security(Some(Security {
            enable: true,
            csrf: true,
            csp: None,
        }));

        // Disable CSRF but keep security
        server.set_security(Some(Security {
            enable: true,
            csrf: false,
            csp: None,
        }));
    }
}

// =============================================================================
// CSP Feature Tests
// =============================================================================

#[cfg(feature = "cspolicy")]
mod csp_tests {
    use super::*;
    use product_os_security::CSPConfig;

    /// Test server with CSP configuration
    #[tokio::test]
    async fn test_csp_configuration() {
        let mut config = ServerConfig::new();
        config.security = Some(
            serde_json::to_value(Security {
                enable: true,
                csrf: false,
                csp: None,
            })
            .unwrap(),
        );

        // CSP is automatically applied when security is enabled
        let _server: ProductOSServer<(), TokioExecutor, _> =
            ProductOSServer::new_with_config(config);
    }

    /// Test server with custom CSP directives
    #[tokio::test]
    async fn test_csp_with_custom_directives() {
        let mut config = ServerConfig::new();

        // Set custom CSP configuration
        let mut csp = CSPConfig::default();
        csp.default_src = Some(vec!["self".to_string()]);
        csp.script_src = Some(vec!["self".to_string(), "https://trusted.com".to_string()]);
        csp.style_src = Some(vec!["self".to_string()]);
        csp.img_src = Some(vec!["self".to_string(), "data:".to_string()]);

        config.security = Some(
            serde_json::to_value(Security {
                enable: true,
                csrf: false,
                csp: Some(csp),
            })
            .unwrap(),
        );

        let _server: ProductOSServer<(), TokioExecutor, _> =
            ProductOSServer::new_with_config(config);
    }
}

// =============================================================================
// Compression Feature Tests
// =============================================================================

#[cfg(any(feature = "compression", feature = "tower-compression"))]
mod compression_tests {
    use super::*;
    use product_os_server::backend::Compression;

    /// Test gzip-only compression
    #[tokio::test]
    async fn test_compression_gzip_only() {
        let config = ServerConfig::new();
        let mut server: ProductOSServer<(), TokioExecutor, _> =
            ProductOSServer::new_with_config(config);

        server.set_compression(Some(Compression {
            enable: true,
            gzip: true,
            deflate: false,
            brotli: false,
        }));
    }

    /// Test deflate-only compression
    #[tokio::test]
    async fn test_compression_deflate_only() {
        let config = ServerConfig::new();
        let mut server: ProductOSServer<(), TokioExecutor, _> =
            ProductOSServer::new_with_config(config);

        server.set_compression(Some(Compression {
            enable: true,
            gzip: false,
            deflate: true,
            brotli: false,
        }));
    }

    /// Test brotli-only compression
    #[tokio::test]
    async fn test_compression_brotli_only() {
        let config = ServerConfig::new();
        let mut server: ProductOSServer<(), TokioExecutor, _> =
            ProductOSServer::new_with_config(config);

        server.set_compression(Some(Compression {
            enable: true,
            gzip: false,
            deflate: false,
            brotli: true,
        }));
    }

    /// Test compression disabled flag
    #[tokio::test]
    async fn test_compression_disabled_with_flag() {
        let config = ServerConfig::new();
        let mut server: ProductOSServer<(), TokioExecutor, _> =
            ProductOSServer::new_with_config(config);

        server.set_compression(Some(Compression {
            enable: false,
            gzip: true,
            deflate: true,
            brotli: true,
        }));
        // Even though algorithms are set to true, enable: false should skip compression
    }
}

// =============================================================================
// TLS Feature Tests
// =============================================================================

#[cfg(feature = "tls")]
mod tls_tests {
    use super::*;

    /// Test TLS server can be created
    #[tokio::test]
    async fn test_tls_server_creation() {
        let mut config = ServerConfig::new();
        config.network.port = 8443;
        config.network.secure = true;

        let _server: ProductOSServer<(), TokioExecutor, _> =
            ProductOSServer::new_with_config(config);
    }

    /// Test TLS with custom certificate names
    #[tokio::test]
    async fn test_tls_custom_certificate_names() {
        let mut config = ServerConfig::new();
        config.certificate = Some(Certificate {
            file_kind: Some(CertificateFilesKind::SelfSigned),
            files: None,
            entries: None,
            names: Some(vec![
                "localhost".to_string(),
                "127.0.0.1".to_string(),
                "::1".to_string(),
                "my-app.local".to_string(),
            ]),
            serial: None,
            valid_for: Some(90),
        });

        let _server: ProductOSServer<(), TokioExecutor, _> =
            ProductOSServer::new_with_config(config);
    }
}

// =============================================================================
// Dual Server Feature Tests
// =============================================================================

#[cfg(feature = "dual_server")]
mod dual_server_tests {
    use super::*;

    /// Test dual server feature compiles correctly
    #[tokio::test]
    async fn test_dual_server_feature_available() {
        let config = ServerConfig::new();
        let _server: ProductOSServer<(), TokioExecutor, _> =
            ProductOSServer::new_with_config(config);
    }
}

// =============================================================================
// Network Configuration Tests
// =============================================================================

/// Test insecure port configuration
#[tokio::test]
async fn test_network_insecure_port_config() {
    let mut config = ServerConfig::new();
    config.network.allow_insecure = true;
    config.network.insecure_port = 8080;
    config.network.insecure_use_different_port = true;
    config.network.insecure_force_secure = false;

    let _server: ProductOSServer<(), TokioExecutor, _> = ProductOSServer::new_with_config(config);
}

/// Test force secure redirect configuration
#[tokio::test]
async fn test_network_force_secure_config() {
    let mut config = ServerConfig::new();
    config.network.allow_insecure = true;
    config.network.insecure_force_secure = true;

    let _server: ProductOSServer<(), TokioExecutor, _> = ProductOSServer::new_with_config(config);
}

/// Test listen all interfaces configuration
#[tokio::test]
async fn test_network_listen_all_interfaces() {
    let mut config = ServerConfig::new();
    config.network.listen_all_interfaces = true;
    config.network.host = "0.0.0.0".to_string();

    let _server: ProductOSServer<(), TokioExecutor, _> = ProductOSServer::new_with_config(config);
}

/// Test custom host and port configuration
#[tokio::test]
async fn test_network_custom_host_port() {
    let mut config = ServerConfig::new();
    config.network.host = "localhost".to_string();
    config.network.port = 9000;
    config.network.protocol = "http".to_string();

    let server: ProductOSServer<(), TokioExecutor, _> =
        ProductOSServer::new_with_config(config.clone());

    // Verify the config was applied
    let retrieved_config = server.get_config();
    assert_eq!(retrieved_config.network.host, "localhost");
    assert_eq!(retrieved_config.network.port, 9000);
}

// =============================================================================
// Router and Handler Tests
// =============================================================================

/// Test adding multiple routes with different paths
#[tokio::test]
async fn test_router_multiple_paths() {
    use product_os_server::backend::{Response, StatusCode};

    let config = ServerConfig::new();
    let mut server: ProductOSServer<(), TokioExecutor, _> =
        ProductOSServer::new_with_config(config);

    async fn handler() -> Result<Response<Body>, StatusCode> {
        Ok(Response::new(Body::empty()))
    }

    server.get_router().add_backend_get("/", handler);
    server.get_router().add_backend_get("/api", handler);
    server.get_router().add_backend_get("/api/v1", handler);
    server
        .get_router()
        .add_backend_get("/api/v1/users", handler);
    server
        .get_router()
        .add_backend_get("/api/v1/users/:id", handler);
}

/// Test adding handlers for all HTTP methods (using different paths to avoid collision)
#[tokio::test]
async fn test_router_all_methods() {
    use product_os_server::backend::{Method, Response, StatusCode};

    let config = ServerConfig::new();
    let mut server: ProductOSServer<(), TokioExecutor, _> =
        ProductOSServer::new_with_config(config);

    async fn handler() -> Result<Response<Body>, StatusCode> {
        Ok(Response::new(Body::empty()))
    }

    // Use different paths for each method to avoid route collision
    server
        .get_router()
        .add_backend_handler("/resource/get", Method::GET, handler);
    server
        .get_router()
        .add_backend_handler("/resource/post", Method::POST, handler);
    server
        .get_router()
        .add_backend_handler("/resource/put", Method::PUT, handler);
    server
        .get_router()
        .add_backend_handler("/resource/patch", Method::PATCH, handler);
    server
        .get_router()
        .add_backend_handler("/resource/delete", Method::DELETE, handler);
    server
        .get_router()
        .add_backend_handler("/resource/head", Method::HEAD, handler);
    server
        .get_router()
        .add_backend_handler("/resource/options", Method::OPTIONS, handler);
    server
        .get_router()
        .add_backend_handler("/resource/trace", Method::TRACE, handler);
}

/// Test router replacement
#[tokio::test]
async fn test_router_replace() {
    use product_os_server::backend::ProductOSRouter;

    let config = ServerConfig::new();
    let mut server: ProductOSServer<(), TokioExecutor, _> =
        ProductOSServer::new_with_config(config);

    let new_router = ProductOSRouter::new();
    server.set_router(new_router);
}

// =============================================================================
// Stateful Server Tests
// =============================================================================

/// Test server with complex shared state
#[tokio::test]
async fn test_stateful_server_complex_state() {
    use parking_lot::Mutex;
    use std::collections::HashMap;
    use std::sync::Arc;

    #[derive(Clone)]
    #[allow(dead_code)]
    struct ComplexState {
        counter: Arc<Mutex<i32>>,
        cache: Arc<Mutex<HashMap<String, String>>>,
        name: String,
    }

    let state = ComplexState {
        counter: Arc::new(Mutex::new(0)),
        cache: Arc::new(Mutex::new(HashMap::new())),
        name: "TestServer".to_string(),
    };

    let config = ServerConfig::new();
    let _server: ProductOSServer<ComplexState, TokioExecutor, _> =
        ProductOSServer::new_with_state_with_config(config, state.clone());

    // Verify state is still accessible and mutable
    *state.counter.lock() += 10;
    state
        .cache
        .lock()
        .insert("key".to_string(), "value".to_string());

    assert_eq!(*state.counter.lock(), 10);
    assert_eq!(state.cache.lock().get("key"), Some(&"value".to_string()));
}

/// Test server with state using new_with_state constructor
#[tokio::test]
async fn test_stateful_server_simple_constructor() {
    #[derive(Clone)]
    #[allow(dead_code)]
    struct SimpleState {
        value: i32,
    }

    let state = SimpleState { value: 42 };
    let _server: ProductOSServer<SimpleState, TokioExecutor, _> =
        ProductOSServer::new_with_state(state);
}

// =============================================================================
// Error Type Tests
// =============================================================================

/// Test error type variants are accessible
#[test]
fn test_error_types() {
    use product_os_server::backend::ProductOSServerError;

    let generic = ProductOSServerError::GenericError("test".to_string());
    let init = ProductOSServerError::InitializationError {
        reason: "test reason".to_string(),
    };
    let config = ProductOSServerError::ConfigurationError {
        component: "network".to_string(),
        message: "invalid port".to_string(),
    };
    let cert = ProductOSServerError::CertificateError {
        message: "invalid cert".to_string(),
    };
    let exec = ProductOSServerError::ExecutorError {
        message: "spawn failed".to_string(),
    };
    let timeout = ProductOSServerError::Timeout {
        operation: "lock acquisition".to_string(),
    };
    let lock = ProductOSServerError::LockError {
        resource: "controller".to_string(),
    };

    // Verify Display trait works
    assert!(!format!("{}", generic).is_empty());
    assert!(!format!("{}", init).is_empty());
    assert!(!format!("{}", config).is_empty());
    assert!(!format!("{}", cert).is_empty());
    assert!(!format!("{}", exec).is_empty());
    assert!(!format!("{}", timeout).is_empty());
    assert!(!format!("{}", lock).is_empty());
}

// =============================================================================
// Controller Feature Tests
// =============================================================================

#[cfg(feature = "controller")]
mod controller_tests {
    use super::*;
    use product_os_server::backend::ProductOSServerError;

    /// Test controller error variant
    #[tokio::test]
    async fn test_controller_error_type() {
        let controller_err = ProductOSServerError::ControllerError {
            operation: "add_feature".to_string(),
            message: "feature not found".to_string(),
        };

        assert!(!format!("{}", controller_err).is_empty());
    }

    /// Test store error variant
    #[tokio::test]
    async fn test_store_error_type() {
        let store_err = ProductOSServerError::StoreError {
            store_type: "key-value".to_string(),
            message: "connection failed".to_string(),
        };

        assert!(!format!("{}", store_err).is_empty());
    }

    /// Test controller can be set to None
    #[tokio::test]
    async fn test_controller_set_none() {
        let config = ServerConfig::new();
        let mut server: ProductOSServer<(), TokioExecutor, _> =
            ProductOSServer::new_with_config(config);

        server.set_controller(None);
    }
}

// =============================================================================
// Logging Tests
// =============================================================================

/// Test logging level can be changed multiple times
#[tokio::test]
async fn test_logging_level_changes_multiple() {
    let config = ServerConfig::new();
    let mut server: ProductOSServer<(), TokioExecutor, _> =
        ProductOSServer::new_with_config(config);

    // Test various log levels
    server.set_log_trace(product_os_log_trace::LogTrace::noop());
}

// =============================================================================
// WebSocket Feature Tests
// =============================================================================

#[cfg(feature = "ws")]
mod websocket_tests {
    use super::*;
    use product_os_server::backend::{Response, StatusCode};

    /// Test WebSocket handler can be added at multiple paths
    #[tokio::test]
    async fn test_ws_multiple_endpoints() {
        let config = ServerConfig::new();
        let mut server: ProductOSServer<(), TokioExecutor, _> =
            ProductOSServer::new_with_config(config);

        async fn ws_handler() -> Result<Response<Body>, StatusCode> {
            Ok(Response::new(Body::empty()))
        }

        server
            .get_router()
            .add_backend_ws_handler("/ws", ws_handler);
        server
            .get_router()
            .add_backend_ws_handler("/ws/chat", ws_handler);
        server
            .get_router()
            .add_backend_ws_handler("/ws/notifications", ws_handler);
    }
}

// =============================================================================
// SSE Feature Tests
// =============================================================================

#[cfg(feature = "sse")]
mod sse_tests {
    use super::*;
    use product_os_server::backend::{Response, StatusCode};

    /// Test SSE handler can be added at multiple paths
    #[tokio::test]
    async fn test_sse_multiple_endpoints() {
        let config = ServerConfig::new();
        let mut server: ProductOSServer<(), TokioExecutor, _> =
            ProductOSServer::new_with_config(config);

        async fn sse_handler() -> Result<Response<Body>, StatusCode> {
            Ok(Response::new(Body::empty()))
        }

        server
            .get_router()
            .add_backend_sse_handler("/events", sse_handler);
        server
            .get_router()
            .add_backend_sse_handler("/events/updates", sse_handler);
        server
            .get_router()
            .add_backend_sse_handler("/events/notifications", sse_handler);
    }
}

// =============================================================================
// CORS Feature Tests
// =============================================================================

#[cfg(feature = "tower-cors")]
mod cors_tests {
    use super::*;
    use product_os_server::backend::{Method, Response, StatusCode};

    /// Test CORS handler with multiple methods
    #[tokio::test]
    async fn test_cors_multiple_methods() {
        let config = ServerConfig::new();
        let mut server: ProductOSServer<(), TokioExecutor, _> =
            ProductOSServer::new_with_config(config);

        async fn cors_handler() -> Result<Response<Body>, StatusCode> {
            Ok(Response::new(Body::empty()))
        }

        server
            .get_router()
            .add_backend_cors_handler("/api/resource", Method::GET, cors_handler);
        server
            .get_router()
            .add_backend_cors_handler("/api/resource", Method::POST, cors_handler);
        server
            .get_router()
            .add_backend_cors_handler("/api/resource", Method::PUT, cors_handler);
        server
            .get_router()
            .add_backend_cors_handler("/api/resource", Method::DELETE, cors_handler);
    }
}
