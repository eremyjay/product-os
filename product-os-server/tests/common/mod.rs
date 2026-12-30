#![allow(dead_code)]

use std::net::TcpListener;

use product_os_async_executor::TokioExecutor;
use product_os_server::backend::{
    Certificate, Json, Method, Path, ProductOSServer, ServerConfig, StatusCode,
};
use serde::{Deserialize, Serialize};

#[cfg(feature = "sse")]
use product_os_server::backend::{Event, Sse};

#[cfg(feature = "sse")]
use futures::stream;

#[cfg(feature = "ws")]
use product_os_server::backend::{Message, WebSocket, WebSocketUpgrade};

pub type TestServer = ProductOSServer<(), TokioExecutor, tokio::runtime::Handle>;

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct HealthResponse {
    pub status: String,
    pub framework: String,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct EchoRequest {
    pub message: String,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct EchoResponse {
    pub echo: String,
    pub method: String,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct SearchParams {
    pub q: String,
    pub limit: Option<u32>,
}

pub fn install_crypto_provider() {
    let _ = product_os_security::install_quantum_tls_provider();
}

pub fn free_port() -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").expect("failed to bind ephemeral port");
    listener.local_addr().unwrap().port()
}

pub fn test_config(port: u16) -> ServerConfig {
    let mut config = ServerConfig::new();
    config.network.port = port;
    config.network.host = "127.0.0.1".to_string();
    config.network.secure = false;
    config.network.protocol = "http".to_string();
    config.network.connect_info = true;
    #[cfg(any(feature = "compression", feature = "tower-compression"))]
    {
        config.compression = Some(product_os_server::backend::config::Compression {
            enable: true,
            gzip: true,
            deflate: false,
            brotli: true,
        });
    }
    config
}

pub fn test_config_https(port: u16) -> ServerConfig {
    let mut config = ServerConfig::new();
    config.network.port = port;
    config.network.host = "localhost".to_string();
    config.network.secure = true;
    config.network.protocol = "https".to_string();
    config.network.connect_info = true;
    config.certificate = Some(Certificate {
        file_kind: None,
        files: None,
        entries: None,
        names: Some(vec!["localhost".to_string()]),
        serial: None,
        valid_for: None,
    });
    config
}

pub fn build_server(port: u16, framework_name: &'static str) -> TestServer {
    let config = test_config(port);
    let mut server: TestServer = ProductOSServer::new_with_config(config);

    server
        .get_router()
        .add_backend_get("/health", move || async move {
            Json(HealthResponse {
                status: "ok".to_string(),
                framework: framework_name.to_string(),
            })
        });

    server
        .get_router()
        .add_backend_post("/echo", |Json(body): Json<EchoRequest>| async move {
            Json(EchoResponse {
                echo: body.message,
                method: "POST".to_string(),
            })
        });

    server.get_router().add_backend_handler(
        "/echo",
        Method::PUT,
        |Json(body): Json<EchoRequest>| async move {
            Json(EchoResponse {
                echo: body.message,
                method: "PUT".to_string(),
            })
        },
    );

    server
        .get_router()
        .add_backend_handler("/echo", Method::DELETE, || async { StatusCode::NO_CONTENT });

    server
        .get_router()
        .add_backend_get("/greet/:name", |Path(name): Path<String>| async move {
            format!("Hello, {}!", name)
        });

    server.get_router().add_backend_get(
        "/search",
        |product_os_server::backend::Query(params): product_os_server::backend::Query<
            SearchParams,
        >| async move {
            let limit = params.limit.unwrap_or(10);
            Json(serde_json::json!({
                "query": params.q,
                "limit": limit,
            }))
        },
    );

    #[cfg(feature = "core")]
    {
        use product_os_server::backend::{RequestId, TraceContext};

        server
            .get_router()
            .add_backend_get("/trace", |trace: TraceContext| async move {
                Json(serde_json::json!({
                    "trace_id": trace.trace_id,
                    "parent_id": trace.parent_id,
                    "version": trace.version,
                    "trace_flags": trace.trace_flags,
                }))
            });

        server
            .get_router()
            .add_backend_get("/request-id", |RequestId(id): RequestId| async move { id });
    }

    server
        .get_router()
        .add_backend_get("/large", || async { "x".repeat(1024) });

    server
        .get_router()
        .add_default_header("x-server", "product-os");

    #[cfg(feature = "sse")]
    server
        .get_router()
        .add_backend_sse_handler("/sse", || async {
            let events = stream::iter(vec![
                Ok::<_, std::convert::Infallible>(
                    Event::default().id("1").event("update").data("event-1"),
                ),
                Ok(Event::default().data("event-2")),
                Ok(Event::default().data("event-3")),
            ]);
            Sse::new(events)
        });

    #[cfg(feature = "ws")]
    server
        .get_router()
        .add_backend_ws_handler("/ws", |ws: WebSocketUpgrade| async {
            ws.on_upgrade(handle_ws_socket)
        });

    #[cfg(feature = "tower-cors")]
    server.add_cors_middleware();

    server
}

#[cfg(feature = "ws")]
async fn handle_ws_socket(mut socket: WebSocket) {
    while let Some(Ok(msg)) = socket.recv().await {
        match msg {
            Message::Text(text) => {
                let echo = format!("echo: {}", text);
                if socket.send(Message::Text(echo.into())).await.is_err() {
                    break;
                }
            }
            Message::Close(_) => {
                // Flush the protocol-generated close reply before dropping the socket.
                use futures::SinkExt;
                let _ = socket.flush().await;
                break;
            }
            _ => {}
        }
    }
}

pub fn build_server_https(port: u16, framework_name: &'static str) -> TestServer {
    let config = test_config_https(port);
    let mut server: TestServer = ProductOSServer::new_with_config(config);

    server
        .get_router()
        .add_backend_get("/health", move || async move {
            Json(HealthResponse {
                status: "ok".to_string(),
                framework: framework_name.to_string(),
            })
        });

    server
        .get_router()
        .add_backend_get("/greet/:name", |Path(name): Path<String>| async move {
            format!("Hello, {}!", name)
        });

    #[cfg(feature = "tower-cors")]
    server.add_cors_middleware();

    server
}

// --------------- Test suites ---------------

pub async fn run_test_suite(port: u16, framework_name: &str) {
    let base = format!("http://127.0.0.1:{}", port);
    let client = product_os_request::http_client::HttpClient::new();

    let resp = client
        .get(format!("{}/health", base))
        .send()
        .await
        .expect("GET /health failed");
    assert_eq!(resp.status(), 200, "GET /health status");
    let health: HealthResponse = resp.json().await.expect("parse health json");
    assert_eq!(health.status, "ok");
    assert_eq!(health.framework, framework_name);

    let resp = client
        .post(format!("{}/echo", base))
        .json(&EchoRequest {
            message: "hello world".into(),
        })
        .send()
        .await
        .expect("POST /echo failed");
    assert_eq!(resp.status(), 200, "POST /echo status");
    let echo: EchoResponse = resp.json().await.expect("parse echo json");
    assert_eq!(echo.echo, "hello world");
    assert_eq!(echo.method, "POST");

    let resp = client
        .put(format!("{}/echo", base))
        .json(&EchoRequest {
            message: "updated".into(),
        })
        .send()
        .await
        .expect("PUT /echo failed");
    assert_eq!(resp.status(), 200, "PUT /echo status");
    let echo: EchoResponse = resp.json().await.expect("parse echo json");
    assert_eq!(echo.echo, "updated");
    assert_eq!(echo.method, "PUT");

    let resp = client
        .delete(format!("{}/echo", base))
        .send()
        .await
        .expect("DELETE /echo failed");
    assert_eq!(resp.status(), 204, "DELETE /echo status");

    let resp = client
        .get(format!("{}/greet/World", base))
        .send()
        .await
        .expect("GET /greet failed");
    assert_eq!(resp.status(), 200, "GET /greet status");
    let body = resp.text().await.expect("read greet body");
    assert_eq!(body, "Hello, World!");

    let resp = client
        .get(format!("{}/nonexistent", base))
        .send()
        .await
        .expect("GET /nonexistent failed");
    assert_eq!(resp.status(), 404, "GET /nonexistent status");
}

pub async fn run_extended_test_suite(port: u16, _framework_name: &str) {
    let base = format!("http://127.0.0.1:{}", port);
    let client = product_os_request::http_client::HttpClient::new();

    let resp = client
        .get(format!("{}/search?q=hello&limit=5", base))
        .send()
        .await
        .expect("GET /search failed");
    assert_eq!(resp.status(), 200);
    let body: serde_json::Value = resp.json().await.expect("parse search json");
    assert_eq!(body["query"], "hello");
    assert_eq!(body["limit"], 5);

    let resp = client
        .get(format!("{}/trace", base))
        .header(
            "traceparent",
            "00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-01",
        )
        .send()
        .await
        .expect("GET /trace failed");
    assert_eq!(resp.status(), 200);
    let trace: serde_json::Value = resp.json().await.expect("parse trace json");
    assert_eq!(trace["trace_id"], "4bf92f3577b34da6a3ce929d0e0e4736");
    assert_eq!(trace["parent_id"], "00f067aa0ba902b7");

    let resp = client
        .get(format!("{}/request-id", base))
        .header("x-request-id", "test-req-123")
        .send()
        .await
        .expect("GET /request-id failed");
    assert_eq!(resp.status(), 200);
    let body = resp.text().await.expect("read request-id body");
    assert_eq!(body, "test-req-123");

    let resp = client
        .get(format!("{}/request-id", base))
        .send()
        .await
        .expect("GET /request-id failed");
    assert_eq!(resp.status(), 200);
    let body = resp.text().await.expect("read request-id body");
    assert!(
        body.starts_with("flow-"),
        "Auto-generated request ID should start with 'flow-', got: {}",
        body
    );

    let resp = client
        .get(format!("{}/health", base))
        .send()
        .await
        .expect("GET /health failed");
    let x_server = resp
        .headers()
        .get("x-server")
        .map(|v| v.to_str().unwrap_or("").to_string());
    assert_eq!(
        x_server.as_deref(),
        Some("product-os"),
        "x-server header mismatch"
    );

    #[cfg(any(feature = "compression", feature = "tower-compression"))]
    {
        let resp = client
            .get(format!("{}/large", base))
            .header("accept-encoding", "gzip")
            .send()
            .await
            .expect("GET /large failed");
        assert_eq!(resp.status(), 200);
        let ce = resp
            .headers()
            .get("content-encoding")
            .map(|v| v.to_str().unwrap_or("").to_string());
        assert_eq!(
            ce.as_deref(),
            Some("gzip"),
            "[{}] Expected gzip content-encoding",
            _framework_name
        );

        let resp = client
            .get(format!("{}/large", base))
            .header("accept-encoding", "br")
            .send()
            .await
            .expect("GET /large (br) failed");
        assert_eq!(resp.status(), 200);
        let ce_br = resp
            .headers()
            .get("content-encoding")
            .map(|v| v.to_str().unwrap_or("").to_string());
        assert_eq!(
            ce_br.as_deref(),
            Some("br"),
            "[{}] Expected brotli content-encoding",
            _framework_name
        );
    }
}

#[cfg(feature = "tower-cors")]
pub async fn run_cors_test_suite(
    port: u16,
    _framework_name: &str,
    scheme: &str,
    root_certificate_pem: Option<&[u8]>,
) {
    let host = if scheme == "https" {
        "localhost"
    } else {
        "127.0.0.1"
    };
    let base = format!("{}://{}:{}", scheme, host, port);
    let client = match root_certificate_pem {
        Some(root_certificate_pem) => {
            let root = test_root_der(root_certificate_pem);
            product_os_request::http_client::HttpClient::builder()
                .add_root_certificate(root)
                .build()
                .expect("build trusted test client")
        }
        None => product_os_request::http_client::HttpClient::new(),
    };

    let resp = client
        .request(
            product_os_request::http_client::Method::OPTIONS,
            format!("{}/health", base),
        )
        .header("Origin", "http://example.com")
        .header("Access-Control-Request-Method", "GET")
        .header("Access-Control-Request-Headers", "Content-Type")
        .send()
        .await
        .expect("OPTIONS /health failed");

    let status = resp.status().as_u16();
    assert!(
        status == 200 || status == 204,
        "CORS preflight should return 200 or 204, got {}",
        status
    );

    let acao = resp
        .headers()
        .get("access-control-allow-origin")
        .map(|v| v.to_str().unwrap_or("").to_string());
    assert!(
        acao.is_some(),
        "CORS: missing Access-Control-Allow-Origin header"
    );
    assert_eq!(acao.unwrap(), "*", "CORS: expected wildcard origin");

    let acam = resp
        .headers()
        .get("access-control-allow-methods")
        .map(|v| v.to_str().unwrap_or("").to_string());
    assert!(
        acam.is_some(),
        "CORS: missing Access-Control-Allow-Methods header"
    );

    let resp = client
        .get(format!("{}/health", base))
        .header("Origin", "http://example.com")
        .send()
        .await
        .expect("GET /health with origin failed");
    assert_eq!(resp.status(), 200);
    let acao = resp
        .headers()
        .get("access-control-allow-origin")
        .map(|v| v.to_str().unwrap_or("").to_string());
    assert!(acao.is_some(), "CORS: GET should have ACAO header");
}

fn test_root_der(pem: &[u8]) -> Vec<u8> {
    use rustls::pki_types::{pem::PemObject, CertificateDer};

    CertificateDer::pem_slice_iter(pem)
        .next()
        .expect("test root certificate missing")
        .expect("parse test root certificate")
        .to_vec()
}

pub async fn run_https_test_suite(port: u16, framework_name: &str, root_certificate_pem: &[u8]) {
    let base = format!("https://localhost:{}", port);
    let client = product_os_request::http_client::HttpClient::builder()
        .add_root_certificate(test_root_der(root_certificate_pem))
        .build()
        .expect("build trusted test client");

    let resp = client
        .get(format!("{}/health", base))
        .send()
        .await
        .expect("HTTPS GET /health failed");
    assert_eq!(resp.status(), 200, "HTTPS GET /health status");
    let health: HealthResponse = resp.json().await.expect("parse health json");
    assert_eq!(health.status, "ok");
    assert_eq!(health.framework, framework_name);

    let resp = client
        .get(format!("{}/greet/Secure", base))
        .send()
        .await
        .expect("HTTPS GET /greet failed");
    assert_eq!(resp.status(), 200);
    let body = resp.text().await.expect("read body");
    assert_eq!(body, "Hello, Secure!");

    #[cfg(feature = "tower-cors")]
    run_cors_test_suite(port, framework_name, "https", Some(root_certificate_pem)).await;
}

#[cfg(feature = "sse")]
pub async fn run_sse_test_suite(port: u16, _framework_name: &str) {
    let base = format!("http://127.0.0.1:{}", port);
    let client = product_os_request::http_client::HttpClient::new();

    use futures::StreamExt;
    use product_os_request::sse::{SseOptions, SseStream};

    let response = client
        .get(format!("{base}/sse"))
        .send()
        .await
        .expect("GET /sse failed");
    let mut events =
        SseStream::from_response(response, SseOptions::default()).expect("valid SSE response");
    let first = events
        .next()
        .await
        .expect("first event")
        .expect("valid event");
    assert_eq!(first.event_type, "update");
    assert_eq!(first.last_event_id, "1");
    assert_eq!(first.data, "event-1");
    for expected in ["event-2", "event-3"] {
        let event = events.next().await.expect("event").expect("valid event");
        assert_eq!(event.event_type, "message");
        assert_eq!(event.last_event_id, "1");
        assert_eq!(event.data, expected);
    }
    assert!(events.next().await.is_none());
}

#[cfg(feature = "ws")]
pub async fn run_ws_test_suite(port: u16, _framework_name: &str) {
    use product_os_request::{
        websocket::{connect_websocket, Message, WebSocketOptions},
        ProductOSRequester,
    };

    let mut requester = ProductOSRequester::new();
    requester.force_secure(false);
    let (mut socket, _) = connect_websocket(
        &format!("ws://127.0.0.1:{port}/ws"),
        &requester,
        WebSocketOptions::default(),
    )
    .await
    .expect("WebSocket upgrade");
    let ping = Message::Ping(b"probe".to_vec().into());
    socket.send(ping).await.expect("send ping");
    let pong = tokio::time::timeout(std::time::Duration::from_secs(5), socket.recv())
        .await
        .expect("pong timeout")
        .expect("receive pong")
        .expect("pong message");
    assert_eq!(pong, Message::Pong(b"probe".to_vec().into()));
    for text in ["hello ws", "second"] {
        socket.send(Message::text(text)).await.expect("send");
        let response = tokio::time::timeout(std::time::Duration::from_secs(5), socket.recv())
            .await
            .expect("receive timeout")
            .expect("receive")
            .expect("message");
        assert_eq!(response, Message::text(format!("echo: {text}")));
    }
    socket.close(None).await.expect("close handshake");
}

/// Start the server in background depending on framework.
///
/// Returns the framework name and port for assertions.
pub async fn start_http_server(server: &mut TestServer) {
    #[cfg(feature = "framework-axum")]
    {
        let port = server.get_config().network.port;
        server
            .create_http_server(false, false, Some(port), None, true)
            .await
            .expect("failed to start HTTP server");
    }
    #[cfg(all(any(), not(feature = "framework-axum")))]
    {
        let port = server.get_config().network.port;
        server
            .create_http_server(false, false, Some(port), None, true)
            .await
            .expect("failed to start HTTP server");
    }
    #[cfg(all(
        feature = "framework-flow",
        not(feature = "framework-axum"),
        not(any())
    ))]
    {
        server.start(false).await.expect("failed to start server");
    }
}

pub async fn start_https_server(server: &mut TestServer) {
    #[cfg(feature = "framework-axum")]
    {
        let port = server.get_config().network.port;
        server
            .create_https_server(false, false, Some(port), None, true)
            .await
            .expect("failed to start HTTPS server");
    }
    #[cfg(all(any(), not(feature = "framework-axum")))]
    {
        let port = server.get_config().network.port;
        server
            .create_https_server(false, false, Some(port), None, true)
            .await
            .expect("failed to start HTTPS server");
    }
    #[cfg(all(
        feature = "framework-flow",
        not(feature = "framework-axum"),
        not(any())
    ))]
    {
        server
            .start(false)
            .await
            .expect("failed to start HTTPS server");
    }
}
