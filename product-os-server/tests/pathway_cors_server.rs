#![cfg(all(
    feature = "cors",
    feature = "framework-flow",
    not(feature = "framework-axum"),
    feature = "core",
    feature = "executor_tokio"
))]

use product_os_async_executor::TokioExecutor;
use product_os_flow::{Body, Request, Response};
use product_os_router::pathway::{service_fn, RequestContext};
use product_os_server::backend::{ProductOSServer, ServerConfig};
use std::{
    convert::Infallible,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
    time::Duration,
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

#[tokio::test]
async fn pathway_cors_runs_through_http_server() {
    tokio::time::timeout(Duration::from_secs(10), async {
        let socket = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = socket.local_addr().unwrap().port();
        drop(socket);
        let mut config = ServerConfig::new();
        config.network.host = "127.0.0.1".into();
        config.network.port = port;
        config.network.secure = false;
        config.network.protocol = "http".into();
        config.security = Some(serde_json::json!({"enable": true, "csrf": false}));
        let mut server: ProductOSServer<(), TokioExecutor, tokio::runtime::Handle> = ProductOSServer::new_with_config(config);
        let calls = Arc::new(AtomicUsize::new(0));
        server.get_router().add_pathway_service("/resource", service_fn({
            let calls = calls.clone();
            move |_: Request<Body>| {
                calls.fetch_add(1, Ordering::SeqCst);
                async { Ok::<_, Infallible>(Response::new(Body::from("pathway cors"))) }
            }
        }), |_: &Request<Body>| RequestContext::new());
        server
            .get_router()
            .add_cors_wrapper(product_os_router::CorsConfig::default());
        let shutdown = server.shutdown_handle().unwrap();
        server.start(false).await.unwrap();
        for method in ["OPTIONS", "GET"] {
            let mut stream = tokio::net::TcpStream::connect(("127.0.0.1", port)).await.unwrap();
            let request = format!("{method} /resource HTTP/1.1\r\nHost: localhost\r\nOrigin: https://example.com\r\nAccess-Control-Request-Method: POST\r\nAccess-Control-Request-Headers: content-type\r\nConnection: close\r\n\r\n");
            stream.write_all(request.as_bytes()).await.unwrap();
            let mut response = String::new();
            stream.read_to_string(&mut response).await.unwrap();
            if method == "OPTIONS" {
                assert!(response.starts_with("HTTP/1.1 204"));
            } else {
                assert!(response.starts_with("HTTP/1.1 200"));
            }
            assert!(response.to_ascii_lowercase().contains("access-control-allow-origin: *"));
            assert!(response.to_ascii_lowercase().contains("x-content-type-options: nosniff"));
            if method == "GET" { assert!(response.ends_with("pathway cors")); }
        }
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        shutdown.request();
    }).await.expect("Pathway CORS server test timed out");
}
