//! End-to-end integration tests for Flow with the Tower service.
//!
//! Run with:
//!   cargo test --release --test tower_service_e2e --no-default-features --features "framework-flow,tower-service,core,executor_tokio,tls,ws,sse,tower-cors,tower-compression"

#![cfg(all(
    feature = "framework-flow",
    feature = "tower-service",
    not(feature = "framework-axum"),
    feature = "core",
    feature = "executor_tokio",
    feature = "ws",
    feature = "sse",
    feature = "tower-cors",
    feature = "tower-compression",
))]

mod common;

use common::{
    build_server, build_server_https, free_port, install_crypto_provider, run_cors_test_suite,
    run_extended_test_suite, run_https_test_suite, run_sse_test_suite, run_test_suite,
    run_ws_test_suite, start_http_server, start_https_server,
};

const FW: &str = "framework-flow";

#[tokio::test]
async fn http_basic() {
    install_crypto_provider();
    let port = free_port();
    let mut server = build_server(port, FW);
    start_http_server(&mut server).await;
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    run_test_suite(port, FW).await;
}

#[tokio::test]
async fn http_extended() {
    install_crypto_provider();
    let port = free_port();
    let mut server = build_server(port, FW);
    start_http_server(&mut server).await;
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    run_extended_test_suite(port, FW).await;
}

#[tokio::test]
async fn http_cors() {
    install_crypto_provider();
    let port = free_port();
    let mut server = build_server(port, FW);
    start_http_server(&mut server).await;
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    run_cors_test_suite(port, FW, "http", None).await;
}

#[tokio::test]
async fn http_sse() {
    install_crypto_provider();
    let port = free_port();
    let mut server = build_server(port, FW);
    start_http_server(&mut server).await;
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    run_sse_test_suite(port, FW).await;
}

#[tokio::test]
async fn http_websocket() {
    install_crypto_provider();
    let port = free_port();
    let mut server = build_server(port, FW);
    start_http_server(&mut server).await;
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    run_ws_test_suite(port, FW).await;
}

#[tokio::test]
async fn https_suite() {
    install_crypto_provider();
    let port = free_port();
    let mut server = build_server_https(port, FW);
    let root_certificate_pem = server.tls_certificate_chain()[0].clone();
    start_https_server(&mut server).await;
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    run_https_test_suite(port, FW, &root_certificate_pem).await;
}

#[tokio::test]
async fn connect_info() {
    install_crypto_provider();
    let port = free_port();
    let mut config = common::test_config(port);
    config.network.connect_info = true;

    let mut server: common::TestServer =
        product_os_server::backend::ProductOSServer::new_with_config(config);

    server
        .get_router()
        .add_get(
            "/connect-info",
            |product_os_server::shared::ClientAddr(addr): product_os_server::shared::ClientAddr| async move {
                addr.to_string()
            },
        );

    start_http_server(&mut server).await;
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;

    let resp = product_os_request::http_client::HttpClient::new()
        .get(format!("http://127.0.0.1:{}/connect-info", port))
        .send()
        .await
        .expect("GET /connect-info failed");
    assert_eq!(resp.status(), 200);
    let body = resp.text().await.expect("read body");
    assert!(
        body.starts_with("127.0.0.1:"),
        "ConnectInfo should contain client addr, got: {}",
        body
    );
}

#[tokio::test]
async fn websocket_upgrade_obeys_middleware() {
    use product_os_server::backend::{Body, Response, StatusCode};
    use std::sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    };
    let port = free_port();
    let mut server = build_server(port, FW);
    let called = Arc::new(AtomicBool::new(false));
    let handler_called = called.clone();
    server.add_ws_callback("/protected", move |_| {
        let called = handler_called.clone();
        async move {
            called.store(true, Ordering::SeqCst);
        }
    });
    server
        .get_router()
        .add_backend_middleware(tower::layer::layer_fn(|_inner| {
            tower::service_fn(|_: product_os_server::backend::Request<Body>| async {
                let mut response = Response::new(Body::empty());
                *response.status_mut() = StatusCode::UNAUTHORIZED;
                Ok::<_, std::convert::Infallible>(response)
            })
        }));
    start_http_server(&mut server).await;
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    use product_os_request::{
        websocket::{connect_websocket, WebSocketError},
        ProductOSRequester,
    };
    let mut requester = ProductOSRequester::new();
    requester.force_secure(false);
    let result = connect_websocket(
        &format!("ws://127.0.0.1:{port}/protected"),
        &requester,
        Default::default(),
    )
    .await;
    assert!(matches!(result, Err(WebSocketError::HandshakeStatus(401))));
    assert!(!called.load(Ordering::SeqCst));
}
