#![cfg(all(feature = "csrf", feature = "core", feature = "executor_tokio"))]

use product_os_async_executor::TokioExecutor;
use product_os_flow::{Body, Request, Response};
use product_os_router::pathway::{service_fn, RequestContext};
use product_os_server::{CsrfToken, ProductOSServer, ServerConfig};
use std::{convert::Infallible, time::Duration};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

async fn exchange(port: u16, request: &str) -> String {
    let mut stream = tokio::net::TcpStream::connect(("127.0.0.1", port))
        .await
        .unwrap();
    stream.write_all(request.as_bytes()).await.unwrap();
    let mut response = String::new();
    stream.read_to_string(&mut response).await.unwrap();
    response
}

#[tokio::test]
async fn pathway_server_enforces_csrf_tokens() {
    tokio::time::timeout(Duration::from_secs(10), async {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        drop(listener);
        let mut config = ServerConfig::new();
        config.network.host = "127.0.0.1".into();
        config.network.port = port;
        config.network.secure = false;
        config.network.protocol = "http".into();
        config.security = Some(serde_json::json!({"enable": true, "csrf": true}));
        let mut server: ProductOSServer<(), TokioExecutor, tokio::runtime::Handle> = ProductOSServer::new_with_config(config);
        server.get_router().add_pathway_service(
            "/csrf",
            service_fn(|request: Request<Body>| async move {
                let token = request.extensions().get::<CsrfToken>().expect("server prepares token");
                let response = if request.method() == "GET" {
                    let mut response = Response::new(Body::from(token.authenticity_token().unwrap()));
                    token.append_cookie(response.headers_mut());
                    response
                } else {
                    let valid = request.headers().get("x-csrf-token").and_then(|v| v.to_str().ok()).is_some_and(|value| token.verify(value).is_ok());
                    Response::builder().status(if valid { 200 } else { 403 }).body(Body::empty()).unwrap()
                };
                Ok::<_, Infallible>(response)
            }),
            |_: &Request<Body>| -> RequestContext { panic!("server context expected") },
        );
        let shutdown = server.shutdown_handle().unwrap();
        server.start(false).await.unwrap();
        let first = exchange(port, "GET /csrf HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n").await;
        assert!(first.starts_with("HTTP/1.1 200"));
        let (headers, token) = first.split_once("\r\n\r\n").unwrap();
        let cookie = headers.lines().find_map(|line| {
            let (name, value) = line.split_once(':')?;
            name.eq_ignore_ascii_case("set-cookie").then(|| value.trim().split(';').next().unwrap())
        }).expect("CSRF cookie");
        for (submitted, status) in [(token, "200"), ("invalid", "403")] {
            let request = format!("POST /csrf HTTP/1.1\r\nHost: localhost\r\nCookie: {cookie}\r\nX-CSRF-Token: {submitted}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
            let response = exchange(port, &request).await;
            assert!(response.starts_with(&format!("HTTP/1.1 {status}")));
        }
        shutdown.request();
    }).await.expect("Pathway CSRF listener test timed out");
}
