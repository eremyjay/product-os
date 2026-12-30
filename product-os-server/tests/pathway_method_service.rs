#![cfg(all(
    feature = "framework-flow",
    feature = "pathway-service",
    feature = "core",
    feature = "executor_tokio"
))]

use product_os_async_executor::TokioExecutor;
use product_os_flow::{Body, Request, Response};
use product_os_router::{
    pathway::{service_fn, RequestContext},
    Method,
};
use product_os_server::backend::{ProductOSServer, ServerConfig};
use std::{convert::Infallible, time::Duration};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

#[tokio::test]
async fn pathway_method_services_route_over_http() {
    tokio::time::timeout(Duration::from_secs(10), async {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        drop(listener);
        let mut config = ServerConfig::new();
        config.network.host = "127.0.0.1".into();
        config.network.port = port;
        config.network.secure = false;
        config.network.protocol = "http".into();
        let mut server: ProductOSServer<(), TokioExecutor, tokio::runtime::Handle> = ProductOSServer::new_with_config(config);
        for (method, body) in [(Method::GET, "get"), (Method::POST, "post")] {
            server.get_router().add_pathway_service_for_method(
                "/items/:id", method,
                service_fn(move |_: Request<Body>| async move { Ok::<_, Infallible>(Response::new(Body::from(body))) }),
                |_: &Request<Body>| -> RequestContext { panic!("server context expected") },
            );
        }
        let shutdown = server.shutdown_handle().unwrap();
        server.start(false).await.unwrap();
        for (method, status, body) in [("GET", "200", "get"), ("POST", "200", "post"), ("DELETE", "405", "")] {
            let mut stream = tokio::net::TcpStream::connect(("127.0.0.1", port)).await.unwrap();
            let request = format!("{method} /items/42 HTTP/1.1\r\nHost: localhost\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
            stream.write_all(request.as_bytes()).await.unwrap();
            let mut response = String::new();
            stream.read_to_string(&mut response).await.unwrap();
            assert!(response.starts_with(&format!("HTTP/1.1 {status}")), "{response}");
            if method == "DELETE" { assert!(response.to_ascii_lowercase().contains("allow: get, head, post")); }
            assert!(response.ends_with(body));
        }
        shutdown.request();
    }).await.expect("Pathway method registration test timed out");
}
