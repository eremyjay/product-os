#![cfg(all(feature = "framework_flow", feature = "executor_tokio"))]

use product_os_flow::Router;
use product_os_log_trace::LogTrace;
use product_os_server::ServerShutdown;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

#[tokio::test]
async fn standalone_http_listener_starts_and_drains() {
    let reserved = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = reserved.local_addr().unwrap();
    drop(reserved);

    let mut router = Router::new();
    router.add_get("/", || async { "hello from Flow" });
    let shutdown = ServerShutdown::new(Duration::from_secs(2));
    let (ready_tx, ready_rx) = tokio::sync::oneshot::channel();
    let task = tokio::spawn(product_os_server::serve_flow_http_with_policy_readiness(
        address,
        router,
        false,
        LogTrace::noop(),
        Some(shutdown.clone()),
        None,
        Some(ready_tx),
    ));
    tokio::time::timeout(Duration::from_secs(5), ready_rx)
        .await
        .unwrap()
        .unwrap()
        .unwrap();

    let mut stream = tokio::net::TcpStream::connect(address).await.unwrap();
    stream
        .write_all(b"GET / HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")
        .await
        .unwrap();
    let mut response = String::new();
    tokio::time::timeout(Duration::from_secs(5), stream.read_to_string(&mut response))
        .await
        .unwrap()
        .unwrap();
    assert!(response.starts_with("HTTP/1.1 200"));
    assert!(response.ends_with("hello from Flow"));

    shutdown.request();
    tokio::time::timeout(Duration::from_secs(5), task)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
}

#[cfg(all(feature = "flow_compiled_routes", feature = "flow_borrowed_captures"))]
#[tokio::test]
async fn configured_server_serves_prepared_parameter_routes() {
    use product_os_async_executor::TokioExecutor;
    use product_os_server::{shared::Path, ProductOSServer, ServerConfig};

    let reserved = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = reserved.local_addr().unwrap();
    drop(reserved);
    let mut config = ServerConfig::new();
    config.network.host = "127.0.0.1".into();
    config.network.port = address.port();
    let mut server: ProductOSServer<(), TokioExecutor, _> =
        ProductOSServer::new_with_config(config);
    server.add_get("/items/{id}", |Path(id): Path<u64>| async move {
        id.to_string()
    });
    server.start(false).await.unwrap();
    let mut stream = tokio::net::TcpStream::connect(address).await.unwrap();
    stream
        .write_all(b"GET /items/42 HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")
        .await
        .unwrap();
    let mut response = String::new();
    tokio::time::timeout(Duration::from_secs(5), stream.read_to_string(&mut response))
        .await
        .unwrap()
        .unwrap();
    assert!(response.starts_with("HTTP/1.1 200"));
    assert!(response.ends_with("42"));
    server.shutdown_handle().unwrap().request();
}
