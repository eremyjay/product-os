//! End-to-end integration tests for Flow with the Pathway service.
//!
//! Run with:
//!   cargo test --release --test pathway_service_e2e --no-default-features --features "framework-flow,pathway-service,core,executor_tokio,tls,ws,sse,cors,csrf,compression"

#![cfg(all(
    feature = "framework-flow",
    feature = "pathway-service",
    not(feature = "framework-axum"),
    feature = "core",
    feature = "executor_tokio",
    feature = "ws",
    feature = "sse",
    feature = "tls"
))]

mod common;

use common::{
    build_server, build_server_https, free_port, install_crypto_provider, run_extended_test_suite,
    run_https_test_suite, run_sse_test_suite, run_test_suite, run_ws_test_suite, start_http_server,
    start_https_server,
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
async fn https_dispatches_with_pathway_context() {
    use product_os_flow::{Body, Request, Response};
    use product_os_router::pathway::{service_fn_with_context, RequestContext};
    use rustls::pki_types::{pem::PemObject, CertificateDer};
    use std::convert::Infallible;

    install_crypto_provider();
    let port = free_port();
    let mut server = build_server_https(port, FW);
    let service = service_fn_with_context(
        |request: Request<Body>, context: RequestContext| async move {
            assert!(context.deadline().is_none());
            assert!(!context
                .cancellation()
                .expect("server cancellation scope")
                .is_cancelled());
            assert_eq!(
                request.extensions().get::<product_os_flow::Protocol>(),
                Some(&product_os_flow::Protocol::Tls)
            );
            Ok::<_, Infallible>(Response::new(Body::from("pathway https")))
        },
    );
    server
        .get_router()
        .add_pathway_service("/pathway", service, |_: &Request<Body>| {
            panic!("server must supply the Pathway context")
        });
    let certificate = server.tls_certificate_chain()[0].clone();
    let root = CertificateDer::pem_slice_iter(&certificate)
        .next()
        .unwrap()
        .unwrap()
        .to_vec();
    start_https_server(&mut server).await;
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    let client = product_os_request::http_client::HttpClient::builder()
        .add_root_certificate(root)
        .build()
        .unwrap();
    let response = client
        .get(format!("https://localhost:{port}/pathway"))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    assert_eq!(response.text().await.unwrap(), "pathway https");
}

#[tokio::test]
async fn connect_info() {
    install_crypto_provider();
    let port = free_port();
    let mut config = common::test_config(port);
    config.network.connect_info = true;
    let mut server: common::TestServer =
        product_os_server::backend::ProductOSServer::new_with_config(config);
    server.get_router().add_get(
        "/connect-info",
        |product_os_server::shared::ClientAddr(addr): product_os_server::shared::ClientAddr| async move {
            addr.to_string()
        },
    );

    start_http_server(&mut server).await;
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    let response = product_os_request::http_client::HttpClient::new()
        .get(format!("http://127.0.0.1:{port}/connect-info"))
        .send()
        .await
        .expect("GET /connect-info failed");
    assert_eq!(response.status(), 200);
    let body = response.text().await.expect("read response body");
    assert!(
        body.starts_with("127.0.0.1:"),
        "ConnectInfo should contain client address, got: {body}"
    );
}
