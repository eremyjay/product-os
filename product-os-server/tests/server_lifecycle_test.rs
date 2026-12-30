//! Server Lifecycle Tests
//!
//! Tests for server initialization, configuration, and lifecycle management.

#![cfg(feature = "executor_tokio")]

use product_os_async_executor::TokioExecutor;
#[cfg(feature = "security_certificates")]
use product_os_server::backend::Certificate;
use product_os_server::backend::ProductOSServer;
#[cfg(feature = "tls")]
use product_os_server::backend::ServerShutdown;
use product_os_server::backend::{Network, ServerConfig};

/// Test server creation with minimal configuration
#[tokio::test]
async fn test_minimal_server_creation() {
    let config = ServerConfig::new();
    let _server: ProductOSServer<(), TokioExecutor, _> = ProductOSServer::new_with_config(config);
}

/// Test server creation with custom network configuration
#[tokio::test]
async fn test_custom_network_config() {
    let mut config = ServerConfig::new();
    config.network = Network {
        protocol: "http".to_string(),
        secure: false,
        host: "test-host".to_string(),
        port: 8080,
        insecure_port: 8080,
        allow_insecure: true,
        insecure_use_different_port: true,
        insecure_force_secure: false,
        listen_all_interfaces: false,
        connect_info: false,
    };

    let _server: ProductOSServer<(), TokioExecutor, _> = ProductOSServer::new_with_config(config);
}

/// Test server with security disabled
#[tokio::test]
async fn test_server_without_security() {
    let mut config = ServerConfig::new();
    config.security = None;

    let _server: ProductOSServer<(), TokioExecutor, _> = ProductOSServer::new_with_config(config);
}

/// Test server with compression disabled
#[tokio::test]
async fn test_server_without_compression() {
    let mut config = ServerConfig::new();
    config.compression = None;

    let _server: ProductOSServer<(), TokioExecutor, _> = ProductOSServer::new_with_config(config);
}

/// Test router can be replaced
#[tokio::test]
async fn test_router_replacement() {
    let config = ServerConfig::new();
    let mut server: ProductOSServer<(), TokioExecutor, _> =
        ProductOSServer::new_with_config(config);

    server.set_router(product_os_server::backend::ProductOSRouter::new());
}

/// Test multiple handlers can be added
#[tokio::test]
async fn test_multiple_handlers() {
    use product_os_server::backend::{Body, Response, StatusCode};

    let config = ServerConfig::new();
    let mut server: ProductOSServer<(), TokioExecutor, _> =
        ProductOSServer::new_with_config(config);

    async fn handler1() -> Result<Response<Body>, StatusCode> {
        Ok(Response::new(Body::empty()))
    }

    async fn handler2() -> Result<Response<Body>, StatusCode> {
        Ok(Response::new(Body::empty()))
    }

    async fn handler3() -> Result<Response<Body>, StatusCode> {
        Ok(Response::new(Body::empty()))
    }

    server
        .get_router()
        .add_backend_get("/api/v1/test1", handler1);
    server
        .get_router()
        .add_backend_get("/api/v1/test2", handler2);
    server
        .get_router()
        .add_backend_post("/api/v1/test3", handler3);
}

/// Test configuration can be updated after creation
#[tokio::test]
async fn test_config_update() {
    let config1 = ServerConfig::new();
    let mut server: ProductOSServer<(), TokioExecutor, _> =
        ProductOSServer::new_with_config(config1);

    let mut config2 = ServerConfig::new();
    config2.network.port = 9090;

    server.update_config(config2.clone());

    let retrieved_config = server.get_config();
    assert_eq!(retrieved_config.network.port, 9090);
}

/// Test logging level can be changed
#[tokio::test]
async fn test_logging_level_changes() {
    let config = ServerConfig::new();
    let mut server: ProductOSServer<(), TokioExecutor, _> =
        ProductOSServer::new_with_config(config);

    server.set_log_trace(product_os_log_trace::LogTrace::noop());
}

/// Test base URL matches configuration
#[tokio::test]
#[allow(deprecated)]
async fn test_base_url_correctness() {
    let mut config = ServerConfig::new();
    config.network.protocol = "http".to_string();
    config.network.host = "localhost".to_string();
    config.network.port = 3000;

    let server: ProductOSServer<(), TokioExecutor, _> = ProductOSServer::new_with_config(config);
    let base_url = server.get_base_url();

    assert!(base_url.to_string().contains("localhost"));
}

#[cfg(any(feature = "compression", feature = "tower-compression"))]
#[tokio::test]
async fn test_compression_configuration() {
    use product_os_server::backend::Compression;

    let config = ServerConfig::new();
    let mut server: ProductOSServer<(), TokioExecutor, _> =
        ProductOSServer::new_with_config(config);

    // Enable all compression types
    let compression = Compression {
        enable: true,
        gzip: true,
        deflate: true,
        brotli: true,
    };
    server.set_compression(Some(compression));

    // Enable only gzip
    let compression = Compression {
        enable: true,
        gzip: true,
        deflate: false,
        brotli: false,
    };
    server.set_compression(Some(compression));

    // Disable compression
    server.set_compression(None);
}

/// Test server with custom state maintains state
#[tokio::test]
async fn test_stateful_server() {
    use parking_lot::Mutex;
    use std::sync::Arc;

    #[derive(Clone)]
    struct AppState {
        counter: Arc<Mutex<i32>>,
    }

    let state = AppState {
        counter: Arc::new(Mutex::new(0)),
    };

    let config = ServerConfig::new();
    let _server: ProductOSServer<AppState, TokioExecutor, _> =
        ProductOSServer::new_with_state_with_config(config, state.clone());

    // State should remain accessible
    *state.counter.lock() += 1;
    assert_eq!(*state.counter.lock(), 1);
}

/// Test certificate configuration updates
#[cfg(feature = "security_certificates")]
#[tokio::test]
async fn test_certificate_updates() {
    let config = ServerConfig::new();
    let mut server: ProductOSServer<(), TokioExecutor, _> =
        ProductOSServer::new_with_config(config);

    // Set to None
    server.set_certificate(&None);

    // Set to Some configuration
    let cert_config = Certificate {
        file_kind: None,
        files: None,
        entries: None,
        names: Some(vec!["localhost".to_string()]),
        serial: None,
        valid_for: None,
    };
    server.set_certificate(&Some(cert_config));
}

#[cfg(feature = "controller")]
#[tokio::test]
async fn test_controller_lifecycle() {
    let mut config = ServerConfig::new();

    // Enable command control
    config.command_control = Some(
        serde_json::to_value(product_os_command_control::CommandControl {
            enable: false,
            ..Default::default()
        })
        .unwrap(),
    );

    let _server: ProductOSServer<(), TokioExecutor, _> = ProductOSServer::new_with_config(config);
}

/// Test security headers can be configured
#[tokio::test]
async fn test_security_configuration() {
    use product_os_security::Security;

    let config = ServerConfig::new();
    let mut server: ProductOSServer<(), TokioExecutor, _> =
        ProductOSServer::new_with_config(config);

    let security = Security {
        enable: true,
        csrf: false,
        csp: None,
    };

    server.set_security(Some(security));
}

#[cfg(feature = "tls")]
#[tokio::test]
async fn background_https_start_waits_for_bind_and_reports_bind_error() {
    use std::net::TcpListener;
    use std::time::Duration;

    let occupied = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = occupied.local_addr().unwrap().port();
    let mut config = ServerConfig::new();
    config.network.host = "127.0.0.1".into();
    let mut server: ProductOSServer<(), TokioExecutor, _> =
        ProductOSServer::new_with_config(config);

    let error = tokio::time::timeout(
        Duration::from_secs(10),
        server.create_https_server(false, false, Some(port), None, false),
    )
    .await
    .expect("background HTTPS startup must report bind readiness")
    .expect_err("the occupied HTTPS port must be returned to the caller");
    let io_error = error
        .downcast_ref::<std::io::Error>()
        .expect("bind failure should preserve the I/O error");
    assert_eq!(io_error.kind(), std::io::ErrorKind::AddrInUse);
}

#[cfg(feature = "tls")]
#[tokio::test]
async fn secure_start_binds_redirect_and_https_listeners_before_returning() {
    use std::{net::TcpListener, time::Duration};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let reserve_port = || {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.local_addr().unwrap().port()
    };
    let https_port = reserve_port();
    let http_port = reserve_port();
    let mut config = ServerConfig::new();
    config.network.host = "127.0.0.1".into();
    config.network.port = https_port;
    config.network.secure = true;
    config.network.allow_insecure = true;
    config.network.insecure_port = http_port;
    config.network.insecure_use_different_port = true;
    config.network.insecure_force_secure = true;
    let mut server: ProductOSServer<(), TokioExecutor, _> =
        ProductOSServer::new_with_config(config);
    let shutdown = ServerShutdown::new(Duration::from_secs(2));
    server.set_listener_shutdown(Some(shutdown.clone()));

    tokio::time::timeout(Duration::from_secs(10), server.start(false))
        .await
        .expect("secure background startup should wait only for listener readiness")
        .expect("both configured listeners should start");

    let mut http = tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            if let Ok(stream) = tokio::net::TcpStream::connect(("127.0.0.1", http_port)).await {
                break stream;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("insecure listener readiness");
    let https = tokio::net::TcpStream::connect(("127.0.0.1", https_port))
        .await
        .expect("HTTPS listener should be accepting TCP connections");

    http.write_all(b"GET /health?ready=1 HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")
        .await
        .unwrap();
    let mut response = Vec::new();
    tokio::time::timeout(Duration::from_secs(3), http.read_to_end(&mut response))
        .await
        .expect("redirect response timeout")
        .unwrap();
    let response = String::from_utf8(response).unwrap();
    assert!(response.starts_with("HTTP/1.1 301"), "{response}");
    assert!(
        response.to_ascii_lowercase().contains(&format!(
            "location: https://127.0.0.1:{https_port}/health?ready=1"
        )),
        "{response}"
    );
    drop(https);
    shutdown.request();
}

#[cfg(feature = "tls")]
#[tokio::test]
async fn secure_start_stops_insecure_listener_when_https_bind_fails() {
    use std::{net::TcpListener, time::Duration};
    use tokio::net::TcpStream;

    let reserve_port = || {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.local_addr().unwrap().port()
    };
    let https_reservation = TcpListener::bind("127.0.0.1:0").unwrap();
    let https_port = https_reservation.local_addr().unwrap().port();
    let http_port = reserve_port();
    let mut config = ServerConfig::new();
    config.network.host = "127.0.0.1".into();
    config.network.port = https_port;
    config.network.secure = true;
    config.network.allow_insecure = true;
    config.network.insecure_port = http_port;
    config.network.insecure_use_different_port = true;
    let mut server: ProductOSServer<(), TokioExecutor, _> =
        ProductOSServer::new_with_config(config);
    let shutdown = ServerShutdown::new(Duration::from_secs(1));
    server.set_listener_shutdown(Some(shutdown.clone()));

    let error = tokio::time::timeout(Duration::from_secs(10), server.start(false))
        .await
        .expect("startup failure should be reported promptly")
        .expect_err("the occupied HTTPS port should fail startup");
    let io_error = error
        .downcast_ref::<std::io::Error>()
        .expect("HTTPS bind failure should preserve its I/O error");
    assert_eq!(io_error.kind(), std::io::ErrorKind::AddrInUse);
    assert!(shutdown.is_requested());
    drop(https_reservation);

    tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            if TcpStream::connect(("127.0.0.1", http_port)).await.is_err() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("partial insecure listener should stop after secure startup fails");
}

#[cfg(all(feature = "tls", not(feature = "dual_server")))]
#[tokio::test]
async fn secure_start_rejects_dual_listener_without_opt_in_feature() {
    use std::time::Duration;

    let mut config = ServerConfig::new();
    config.network.secure = true;
    config.network.allow_insecure = true;
    config.network.insecure_use_different_port = false;
    let mut server: ProductOSServer<(), TokioExecutor, _> =
        ProductOSServer::new_with_config(config);

    let error = tokio::time::timeout(Duration::from_secs(3), server.start(false))
        .await
        .expect("unsupported configuration should fail before binding")
        .expect_err("dual listener mode requires its opt-in Cargo feature");
    assert!(error.to_string().contains("dual_server Cargo feature"));
}
