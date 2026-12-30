//! End-to-end integration tests for the `framework-axum` feature.
//!
//! Run with:
//!   cargo test --release --test framework_axum_e2e --no-default-features --features "framework-axum,core,executor_tokio,tls,ws,sse,tower-cors,tower-compression,extract_headers"

#![cfg(all(
    feature = "framework-axum",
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

const FW: &str = "framework-axum";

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

    use std::net::SocketAddr;

    server.get_router().add_get(
        "/connect-info",
        |product_os_server::shared::ConnectInfo(addr): product_os_server::shared::ConnectInfo<
            SocketAddr,
        >| async move { addr.to_string() },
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
    let peer: SocketAddr = body
        .parse()
        .expect("ConnectInfo should contain a socket address");
    assert_eq!(peer.ip().to_string(), "127.0.0.1");
    assert_ne!(
        peer.port(),
        port,
        "ConnectInfo must contain the accepted peer, not the listener address"
    );
}
