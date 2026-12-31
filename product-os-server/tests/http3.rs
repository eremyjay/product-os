//! Real TCP and QUIC integration tests for the coordinated listener.

#![cfg(all(
    feature = "http3",
    feature = "core",
    not(feature = "controller"),
    any(feature = "framework-axum", feature = "framework-flow")
))]

use http_body_util::{BodyExt, Empty};
use hyper::body::{Buf, Bytes};
use product_os_async_executor::TokioExecutor;
use product_os_log_trace::{EmitError, Event, EventHook, FieldValue, LogTrace};
use product_os_server::backend::{ProductOSServer, ServerConfig, TlsMode};
use rustls::pki_types::{pem::PemObject, CertificateDer};
use std::sync::Mutex;
use std::{sync::Arc, time::Duration};

struct Capture(Mutex<Vec<(String, String, bool)>>);
#[derive(Clone)]
struct MiddlewareMarker;
impl EventHook for Capture {
    fn emit(&self, event: &Event<'_>) -> Result<(), EmitError> {
        let protocol = event
            .fields
            .iter()
            .find_map(|field| match (field.key, field.value) {
                ("protocol", FieldValue::Code(value)) => Some(value.to_owned()),
                _ => None,
            });
        let code = event.descriptor.code.as_str();
        let correlated = !code.ends_with("request_handler.returned")
            || event
                .fields
                .iter()
                .any(|field| field.key == "connection_id");
        let safe = event.validate().is_ok()
            && !format!("{event:?}").contains("PRIVATE_MARKER")
            && correlated;
        self.0
            .lock()
            .unwrap()
            .push((code.into(), protocol.unwrap_or_default(), safe));
        Ok(())
    }
}

#[test]
fn panicking_diagnostic_hook_does_not_break_server_operations() {
    struct Panics;
    impl EventHook for Panics {
        fn emit(&self, _: &Event<'_>) -> Result<(), EmitError> {
            panic!("diagnostic hook failed");
        }
    }
    static HOOK: Panics = Panics;
    product_os_server::backend::events::emit_server_starting(&LogTrace::from_static(&HOOK));
}

type Server = ProductOSServer<(), TokioExecutor, tokio::runtime::Handle>;

fn config(port: u16) -> ServerConfig {
    let mut config = ServerConfig::new();
    config.network.host = "127.0.0.1".into();
    config.network.port = port;
    config.network.secure = true;
    config.network.protocol = "https".into();
    config.network.connect_info = true;
    config.http3.enabled = true;
    config.http3.shutdown_grace_secs = 2;
    config.tls_mode = TlsMode::Classical;
    config
}

fn port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

fn client_tls(chain: &[Vec<u8>], alpn: &[u8], mode: TlsMode) -> rustls::ClientConfig {
    let mut roots = rustls::RootCertStore::empty();
    for pem in chain {
        for cert in CertificateDer::pem_slice_iter(pem) {
            roots.add(cert.unwrap()).unwrap();
        }
    }
    let mut tls = rustls::ClientConfig::builder_with_provider(Arc::new(match mode {
        TlsMode::Classical => product_os_security::classical_tls::classical_tls_provider(),
        TlsMode::Quantum => product_os_security::quantum_tls_provider(),
    }))
    .with_protocol_versions(&[&rustls::version::TLS13])
    .unwrap()
    .with_root_certificates(roots)
    .with_no_client_auth();
    tls.alpn_protocols = vec![alpn.to_vec()];
    tls
}

async fn tcp_request(port: u16, chain: &[Vec<u8>], h2: bool, mode: TlsMode) {
    let socket = tokio::net::TcpStream::connect(("127.0.0.1", port))
        .await
        .unwrap();
    let tls = tokio_rustls::TlsConnector::from(Arc::new(client_tls(
        chain,
        if h2 { b"h2" } else { b"http/1.1" },
        mode,
    )))
    .connect(
        rustls::pki_types::ServerName::try_from("localhost").unwrap(),
        socket,
    )
    .await
    .unwrap();
    let io = hyper_util::rt::TokioIo::new(tls);
    let request = hyper::Request::builder()
        .uri(if h2 {
            format!("https://localhost:{port}/hello?PRIVATE_MARKER")
        } else {
            "/hello?PRIVATE_MARKER".into()
        })
        .header("host", format!("localhost:{port}"))
        .header("x-private", "PRIVATE_MARKER")
        .header("x-request-id", "11111111111111111111111111111111")
        .body(Empty::<Bytes>::new())
        .unwrap();
    let response = if h2 {
        let (mut sender, connection) =
            hyper::client::conn::http2::handshake(hyper_util::rt::TokioExecutor::new(), io)
                .await
                .unwrap();
        tokio::spawn(async move {
            let _ = connection.await;
        });
        sender.send_request(request).await.unwrap()
    } else {
        let (mut sender, connection) = hyper::client::conn::http1::handshake(io).await.unwrap();
        tokio::spawn(async move {
            let _ = connection.await;
        });
        sender.send_request(request).await.unwrap()
    };
    assert_eq!(
        response.version(),
        if h2 {
            hyper::Version::HTTP_2
        } else {
            hyper::Version::HTTP_11
        }
    );
    assert_eq!(
        response.headers()["alt-svc"],
        format!("h3=\":{port}\"; ma=86400")
    );
    assert_eq!(
        response.into_body().collect().await.unwrap().to_bytes(),
        "hello"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn coordinated_http3_tcp_fallback_and_shutdown() {
    tokio::time::timeout(Duration::from_secs(20), async {
        let port = port();
        let mut server: Server = ProductOSServer::new_with_config(config(port));
        static CAPTURE: Capture = Capture(Mutex::new(Vec::new()));
        server.set_log_trace(LogTrace::from_static(&CAPTURE));
        server.get_router().add_backend_get("/hello", || async { "hello" });
        server.get_router().set_backend_fallback_handler(
            |request: hyper::Request<product_os_router::backend::Body>| async move {
                if request.uri().path().starts_with("/semantics/") {
                    #[cfg(any(feature = "framework-axum", any()))]
                    let peer = request
                        .extensions()
                        .get::<axum::extract::ConnectInfo<std::net::SocketAddr>>()
                        .is_some();
                    #[cfg(all(feature = "framework-flow", not(any())))]
                    let peer = request
                        .extensions()
                        .get::<product_os_router::ConnectInfo<std::net::SocketAddr>>()
                        .is_some();
                    let context = peer
                        && request.extensions().get::<MiddlewareMarker>().is_some()
                        && request
                            .extensions()
                            .get::<product_os_server::backend::ConnectionId>()
                            .is_some()
                        && request.version() == hyper::Version::HTTP_3;
                    let status = match request.uri().path() {
                        "/semantics/204" => 204,
                        "/semantics/304" => 304,
                        "/semantics/500" => 500,
                        _ => 200,
                    };
                    return hyper::Response::builder()
                        .status(status)
                        .header("x-method", request.method().as_str())
                        .header("x-context", if context { "present" } else { "missing" })
                        .header("x-repeat", "one")
                        .header("x-repeat", "two")
                        .body(product_os_router::backend::Body::from("payload"))
                        .unwrap();
                }
                if request.method() == hyper::Method::CONNECT {
                    let target = request.uri().authority().unwrap().as_str().to_owned();
                    hyper::Response::builder()
                        .header("x-target", target)
                        .body(request.into_body())
                        .unwrap()
                } else {
                    hyper::Response::builder()
                        .status(404)
                        .body(product_os_router::backend::Body::empty())
                        .unwrap()
                }
            },
        );
        #[cfg(feature = "tower-compat")]
        server
            .get_router()
            .add_backend_middleware(product_os_router::backend::extension_layer(MiddlewareMarker));
        #[cfg(not(feature = "tower-compat"))]
        server.get_router().add_pathway_wrapper(
            product_os_router::pathway::map_request(|mut request: product_os_flow::Request<product_os_flow::Body>| {
                request.extensions_mut().insert(MiddlewareMarker);
                request
            }),
            |_: &product_os_flow::Request<product_os_flow::Body>| product_os_router::pathway::RequestContext::new(),
        );
        server.get_router().add_backend_post(
            "/stream",
            |request: hyper::Request<product_os_router::backend::Body>| async move {
                let hints = request
                    .extensions()
                    .get::<product_os_server::backend::Http3InformationalResponses>()
                    .unwrap();
                hints
                    .send(
                        hyper::Response::builder()
                            .status(103)
                            .header("link", "</style.css>; rel=preload")
                            .body(())
                            .unwrap(),
                    )
                    .await
                    .unwrap();
                hyper::Response::new(request.into_body())
            },
        );
        #[cfg(all(
            feature = "ws",
            any(feature = "framework-axum", any())
        ))]
        server.get_router().add_backend_handler(
            "/socket",
            product_os_server::backend::Method::CONNECT,
            |upgrade: product_os_server::backend::Http3WebSocketUpgrade| async move {
                use futures::{SinkExt, StreamExt};
                upgrade.on_upgrade(|mut socket| async move {
                    if let Some(Ok(message)) = socket.next().await {
                        let _ = socket.send(message).await;
                    }
                    if let Some(Ok(_)) = socket.next().await {
                        let _ = socket.flush().await;
                    }
                })
            },
        );
        #[cfg(all(
            feature = "ws",
            feature = "framework-flow",
            not(feature = "framework-axum"),
            not(any())
        ))]
        server.add_ws_callback("/socket", |mut socket| async move {
            if let Some(Ok(message)) = socket.recv().await {
                let _ = socket.send(message).await;
            }
            if let Some(Ok(_)) = socket.recv().await {
                let _ = socket.close().await;
            }
        });
        #[cfg(feature = "ws")]
        server.add_shared_ws_handler("/shared-socket", |mut socket, ()| async move {
            if let Some(Ok(message)) = socket.recv().await {
                let _ = socket.send(message).await;
            }
            if let Some(Ok(_)) = socket.recv().await {
                let _ = socket.close().await;
            }
        });
        let chain = server.tls_certificate_chain().to_vec();
        let shutdown = server.shutdown_handle().unwrap();
        server.start(false).await.unwrap();
        tcp_request(port, &chain, false, TlsMode::Classical).await;
        tcp_request(port, &chain, true, TlsMode::Classical).await;

        // Exercise the public client against the actual coordinated listener.
        let mut builder = product_os_request::http_client::HttpClient::builder()
            .tls_profile(product_os_request::TlsProfile::Classical)
            .custom_roots_only()
            .transport_policy(product_os_request::HttpTransportPolicy::Http3Preferred);
        for pem in &chain {
            for cert in CertificateDer::pem_slice_iter(pem) {
                builder = builder.add_root_certificate(cert.unwrap().to_vec());
            }
        }
        let client = builder.build().unwrap();
        let url = format!("https://localhost:{port}/hello");
        let first = client.get(&url).send().await.unwrap();
        assert_ne!(first.version(), Some(hyper::Version::HTTP_3));
        assert_eq!(first.text().await.unwrap(), "hello");
        let discovered = client.get(&url).send().await.unwrap();
        assert_eq!(discovered.version(), Some(hyper::Version::HTTP_3));
        assert_eq!(discovered.text().await.unwrap(), "hello");

        #[cfg(feature = "ws")]
        {
            use product_os_request::websocket::{connect_websocket, Message, WebSocketOptions};
            let mut requester = product_os_request::ProductOSRequester::new();
            requester.set_tls_profile(product_os_request::TlsProfile::Classical);
            requester.set_transport_policy(product_os_request::HttpTransportPolicy::Http3Required);
            for pem in &chain {
                for cert in CertificateDer::pem_slice_iter(pem) {
                    requester.add_trusted_certificate_der(cert.unwrap().to_vec());
                }
            }
            requester
                .set_http3_endpoint(
                    &format!("https://localhost:{port}/"),
                    ([127, 0, 0, 1], port).into(),
                )
                .unwrap();
            let (mut socket, metadata) = connect_websocket(
                &format!("wss://localhost:{port}/socket"),
                &requester,
                WebSocketOptions::default(),
            )
            .await
            .unwrap();
            assert_eq!(metadata.http_version, hyper::Version::HTTP_3);
            socket.send(Message::text("client")).await.unwrap();
            assert_eq!(socket.recv().await.unwrap(), Some(Message::text("client")));
            socket.close(None).await.unwrap();

            let (mut socket, metadata) = connect_websocket(
                &format!("wss://localhost:{port}/shared-socket"),
                &requester,
                WebSocketOptions::default(),
            )
            .await
            .unwrap();
            assert_eq!(metadata.http_version, hyper::Version::HTTP_3);
            socket.send(Message::text("shared")).await.unwrap();
            assert_eq!(socket.recv().await.unwrap(), Some(Message::text("shared")));
            socket.close(None).await.unwrap();
        }

        let mut endpoint = quinn::Endpoint::client("127.0.0.1:0".parse().unwrap()).unwrap();
        let crypto = quinn::crypto::rustls::QuicClientConfig::try_from(client_tls(
            &chain,
            b"h3",
            TlsMode::Classical,
        ))
        .unwrap();
        endpoint.set_default_client_config(quinn::ClientConfig::new(Arc::new(crypto)));
        let connection = endpoint
            .connect(format!("127.0.0.1:{port}").parse().unwrap(), "localhost")
            .unwrap()
            .await
            .unwrap();
        let (mut driver, mut sender) = h3::client::new(h3_quinn::Connection::new(connection))
            .await
            .unwrap();
        let driver_task = tokio::spawn(async move {
            let _ = driver.wait_idle().await;
        });
        let mut stream = sender
            .send_request(
                hyper::Request::get(format!("https://localhost:{port}/hello?PRIVATE_MARKER"))
                    .header("x-private", "PRIVATE_MARKER")
                    .header("x-request-id", "11111111111111111111111111111111")
                    .body(())
                    .unwrap(),
            )
            .await
            .unwrap();
        stream.finish().await.unwrap();
        let response = stream.recv_response().await.unwrap();
        assert_eq!(response.status(), 200);
        assert_eq!(
            response.headers()["alt-svc"],
            format!("h3=\":{port}\"; ma=86400")
        );
        let mut data = Vec::new();
        while let Some(mut chunk) = stream.recv_data().await.unwrap() {
            let len = chunk.remaining();
            data.extend_from_slice(&chunk.copy_to_bytes(len));
        }
        assert_eq!(data, b"hello");
        drop(stream);
        for (method, path, status) in [
            ("GET", "/semantics/200", 200),
            ("HEAD", "/semantics/200", 200),
            ("PUT", "/semantics/200", 200),
            ("PATCH", "/semantics/200", 200),
            ("DELETE", "/semantics/200", 200),
            ("OPTIONS", "/semantics/200", 200),
            ("GET", "/semantics/204", 204),
            ("GET", "/semantics/304", 304),
            ("GET", "/semantics/500", 500),
        ] {
            let mut stream = sender
                .send_request(
                    hyper::Request::builder()
                        .method(method)
                        .uri(format!("https://localhost:{port}{path}"))
                        .body(())
                        .unwrap(),
                )
                .await
                .unwrap();
            stream.finish().await.unwrap();
            let response = stream.recv_response().await.unwrap();
            assert_eq!(response.status().as_u16(), status);
            assert_eq!(response.headers()["x-method"], method);
            assert_eq!(response.headers()["x-context"], "present");
            assert_eq!(response.headers().get_all("x-repeat").iter().count(), 2);
            let mut body = Vec::new();
            while let Some(mut data) = stream.recv_data().await.unwrap() {
                let len = data.remaining();
                body.extend_from_slice(&data.copy_to_bytes(len));
            }
            assert_eq!(
                body,
                if method == "HEAD" || status == 204 || status == 304 {
                    &b""[..]
                } else {
                    &b"payload"[..]
                }
            );
        }
        let mut upload = sender
            .send_request(
                hyper::Request::post(format!("https://localhost:{port}/stream"))
                    .body(())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(upload.recv_response().await.unwrap().status(), 103);
        assert_eq!(upload.recv_response().await.unwrap().status(), 200);
        upload
            .send_data(Bytes::from_static(b"first"))
            .await
            .unwrap();
        let mut first = upload.recv_data().await.unwrap().unwrap();
        let len = first.remaining();
        assert_eq!(first.copy_to_bytes(len), "first");
        upload
            .send_data(Bytes::from_static(b"second"))
            .await
            .unwrap();
        let mut trailers = hyper::HeaderMap::new();
        trailers.insert("x-check", "done".parse().unwrap());
        upload.send_trailers(trailers).await.unwrap();
        upload.finish().await.unwrap();
        let mut rest = Vec::new();
        while let Some(mut chunk) = upload.recv_data().await.unwrap() {
            let len = chunk.remaining();
            rest.extend_from_slice(&chunk.copy_to_bytes(len));
        }
        assert_eq!(rest, b"second");
        assert_eq!(
            upload.recv_trailers().await.unwrap().unwrap()["x-check"],
            "done"
        );
        drop(upload);
        let mut cancelled = sender
            .send_request(
                hyper::Request::post(format!("https://localhost:{port}/stream"))
                    .body(())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(cancelled.recv_response().await.unwrap().status(), 103);
        assert_eq!(cancelled.recv_response().await.unwrap().status(), 200);
        cancelled
            .send_data(Bytes::from_static(b"partial"))
            .await
            .unwrap();
        assert!(cancelled.recv_data().await.unwrap().is_some());
        cancelled.stop_sending(h3::error::Code::H3_REQUEST_CANCELLED);
        cancelled.stop_stream(h3::error::Code::H3_REQUEST_CANCELLED);
        drop(cancelled);
        let authority = hyper::Uri::builder()
            .authority("target.example:443")
            .build()
            .unwrap();
        let mut tunnel = sender
            .send_request(hyper::Request::connect(authority).body(()).unwrap())
            .await
            .unwrap();
        let established = tunnel.recv_response().await.unwrap();
        assert_eq!(established.status(), 200);
        assert_eq!(established.headers()["x-target"], "target.example:443");
        assert!(!established.headers().contains_key("content-length"));
        tunnel
            .send_data(Bytes::from_static(b"tunnel"))
            .await
            .unwrap();
        let mut data = tunnel.recv_data().await.unwrap().unwrap();
        let len = data.remaining();
        assert_eq!(data.copy_to_bytes(len), "tunnel");
        tunnel.finish().await.unwrap();
        while tunnel.recv_data().await.unwrap().is_some() {}
        drop(tunnel);
        #[cfg(feature = "ws")]
        {
            let mut request = hyper::Request::connect(format!("https://localhost:{port}/socket"))
                .header("sec-websocket-version", "13")
                .body(())
                .unwrap();
            request
                .extensions_mut()
                .insert(h3::ext::Protocol::WEBSOCKET);
            let mut socket = sender.send_request(request).await.unwrap();
            let handshake = socket.recv_response().await.unwrap();
            assert_eq!(handshake.status(), 200);
            socket
                .send_data(Bytes::from_static(b"\x81\x85\x01\x02\x03\x04igohn"))
                .await
                .unwrap();
            let mut frame = socket.recv_data().await.unwrap().unwrap();
            let len = frame.remaining();
            assert_eq!(frame.copy_to_bytes(len), &b"\x81\x05hello"[..]);
            socket
                .send_data(Bytes::from_static(b"\x88\x80\x01\x02\x03\x04"))
                .await
                .unwrap();
            let mut close = socket.recv_data().await.unwrap().unwrap();
            let len = close.remaining();
            assert_eq!(close.copy_to_bytes(len), &b"\x88\x00"[..]);
            socket.finish().await.unwrap();
        }
        {
            let records = CAPTURE.0.lock().unwrap();
            for protocol in ["http_1_1", "http_2", "http_3"] {
                assert!(
                    records
                        .iter()
                        .any(|(code, p, safe)| code.ends_with("request_handler.returned")
                            && p == protocol
                            && *safe),
                    "missing {protocol}: {records:?}"
                );
            }
            assert!(records.iter().all(|(_, _, safe)| *safe));
        }
        if let Some(python) = std::env::var_os("PRODUCT_OS_HTTP3_AIOQUIC_PYTHON") {
            let pem = String::from_utf8(chain.concat()).unwrap();
            let fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/aioquic_http3.py");
            let result = tokio::task::spawn_blocking(move || {
                std::process::Command::new(python)
                    .arg(fixture)
                    .arg(port.to_string())
                    .env("PRODUCT_OS_TEST_CERT_PEM", pem)
                    .env(
                        "PRODUCT_OS_TEST_WS",
                        if cfg!(feature = "ws") { "1" } else { "0" },
                    )
                    .status()
                    .unwrap()
            })
            .await
            .unwrap();
            assert!(result.success(), "independent aioquic client failed");
        }
        // A response already in flight must finish after shutdown begins.
        let mut draining = sender
            .send_request(
                hyper::Request::post(format!("https://localhost:{port}/stream"))
                    .body(())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(draining.recv_response().await.unwrap().status(), 103);
        assert_eq!(draining.recv_response().await.unwrap().status(), 200);
        shutdown.request();
        draining
            .send_data(Bytes::from_static(b"after shutdown"))
            .await
            .unwrap();
        draining.finish().await.unwrap();
        let mut received = Vec::new();
        while let Some(mut chunk) = draining.recv_data().await.unwrap() {
            let len = chunk.remaining();
            received.extend_from_slice(&chunk.copy_to_bytes(len));
        }
        assert_eq!(received, b"after shutdown");
        drop(draining);
        endpoint.close(0u32.into(), b"done");
        driver_task.abort();
        // Both sockets must be released after the graceful deadline.
        loop {
            if let (Ok(tcp), Ok(udp)) = (
                std::net::TcpListener::bind(("127.0.0.1", port)),
                std::net::UdpSocket::bind(("127.0.0.1", port)),
            ) {
                drop((tcp, udp));
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("HTTP/3 integration test timed out");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn occupied_udp_port_fails_startup_and_releases_tcp() {
    let port = port();
    let udp = std::net::UdpSocket::bind(("127.0.0.1", port)).unwrap();
    let mut server: Server = ProductOSServer::new_with_config(config(port));
    for foreground in [false, true] {
        assert!(server.start(foreground).await.is_err());
        assert!(std::net::TcpListener::bind(("127.0.0.1", port)).is_ok());
    }
    drop(udp);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn quantum_provider_works_on_tcp_and_quic() {
    tokio::time::timeout(Duration::from_secs(20), async {
        let port = port();
        let mut config = config(port);
        config.tls_mode = TlsMode::Quantum;
        let mut server: Server = ProductOSServer::new_with_config(config);
        server
            .get_router()
            .add_backend_get("/hello", || async { "hello" });
        let chain = server.tls_certificate_chain().to_vec();
        let shutdown = server.shutdown_handle().unwrap();
        server.start(false).await.unwrap();
        tcp_request(port, &chain, false, TlsMode::Quantum).await;
        tcp_request(port, &chain, true, TlsMode::Quantum).await;
        let mut endpoint = quinn::Endpoint::client("127.0.0.1:0".parse().unwrap()).unwrap();
        let crypto = quinn::crypto::rustls::QuicClientConfig::try_from(client_tls(
            &chain,
            b"h3",
            TlsMode::Quantum,
        ))
        .unwrap();
        endpoint.set_default_client_config(quinn::ClientConfig::new(Arc::new(crypto)));
        let connection = endpoint
            .connect(format!("127.0.0.1:{port}").parse().unwrap(), "localhost")
            .unwrap()
            .await
            .unwrap();
        let (mut driver, mut sender) = h3::client::new(h3_quinn::Connection::new(connection))
            .await
            .unwrap();
        let driver = tokio::spawn(async move {
            let _ = driver.wait_idle().await;
        });
        let mut stream = sender
            .send_request(
                hyper::Request::get(format!("https://localhost:{port}/hello"))
                    .body(())
                    .unwrap(),
            )
            .await
            .unwrap();
        stream.finish().await.unwrap();
        assert_eq!(stream.recv_response().await.unwrap().status(), 200);
        let mut body = Vec::new();
        while let Some(mut chunk) = stream.recv_data().await.unwrap() {
            let len = chunk.remaining();
            body.extend_from_slice(&chunk.copy_to_bytes(len));
        }
        assert_eq!(body, b"hello");
        drop(stream);
        shutdown.request();
        endpoint.close(0u32.into(), b"done");
        driver.abort();
    })
    .await
    .expect("quantum HTTP/3 test timed out");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn tcp_streams_drain_with_and_without_http3() {
    tokio::time::timeout(Duration::from_secs(30), async {
        for enabled in [false, true] {
            for h2 in [false, true] {
                let port = port();
                let mut config = config(port);
                config.http3.enabled = enabled;
                config.http3.idle_timeout_secs = 1;
                let mut server: Server = ProductOSServer::new_with_config(config);
                server.get_router().add_backend_post(
                    "/echo",
                    |request: hyper::Request<product_os_router::backend::Body>| async move {
                        hyper::Response::new(request.into_body())
                    },
                );
                let chain = server.tls_certificate_chain().to_vec();
                let shutdown = server.shutdown_handle().unwrap();
                server.start(false).await.unwrap();
                let socket = loop {
                    match tokio::net::TcpStream::connect(("127.0.0.1", port)).await {
                        Ok(socket) => break socket,
                        Err(_) => tokio::time::sleep(Duration::from_millis(10)).await,
                    }
                };
                let tls = tokio_rustls::TlsConnector::from(Arc::new(client_tls(
                    &chain,
                    if h2 { b"h2" } else { b"http/1.1" },
                    TlsMode::Classical,
                )))
                .connect(
                    rustls::pki_types::ServerName::try_from("localhost").unwrap(),
                    socket,
                )
                .await
                .unwrap();
                let io = hyper_util::rt::TokioIo::new(tls);
                let (tx, rx) = tokio::sync::mpsc::channel::<Bytes>(2);
                let frames = futures::stream::unfold(rx, |mut rx| async move {
                    rx.recv().await.map(|bytes| {
                        (
                            Ok::<_, std::convert::Infallible>(hyper::body::Frame::data(bytes)),
                            rx,
                        )
                    })
                });
                let request = hyper::Request::post(if h2 {
                    format!("https://localhost:{port}/echo")
                } else {
                    "/echo".into()
                })
                .header("host", format!("localhost:{port}"))
                .body(Box::pin(http_body_util::StreamBody::new(frames)))
                .unwrap();
                tx.send(Bytes::from_static(b"before")).await.unwrap();
                let response = if h2 {
                    let (mut sender, connection) = hyper::client::conn::http2::handshake(
                        hyper_util::rt::TokioExecutor::new(),
                        io,
                    )
                    .await
                    .unwrap();
                    tokio::spawn(async move {
                        let _ = connection.await;
                    });
                    sender.send_request(request).await.unwrap()
                } else {
                    let (mut sender, connection) =
                        hyper::client::conn::http1::handshake(io).await.unwrap();
                    tokio::spawn(async move {
                        let _ = connection.await;
                    });
                    sender.send_request(request).await.unwrap()
                };
                let mut body = response.into_body();
                assert_eq!(
                    body.frame().await.unwrap().unwrap().into_data().unwrap(),
                    "before"
                );
                // Active streams must survive the idle timeout.
                if enabled {
                    tokio::time::sleep(Duration::from_millis(1100)).await;
                }
                shutdown.request();
                tx.send(Bytes::from_static(b"after")).await.unwrap();
                drop(tx);
                assert_eq!(body.collect().await.unwrap().to_bytes(), "after");
            }
        }
    })
    .await
    .expect("TCP drain test timed out");
}

#[cfg(all(feature = "framework-axum", feature = "ws"))]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn native_axum_websocket_is_closed_at_shutdown_deadline() {
    tokio::time::timeout(Duration::from_secs(15), async {
        for enabled in [false, true] {
            let port = port();
            let mut config = config(port);
            config.http3.enabled = enabled;
            config.http3.shutdown_grace_secs = 1;
            let mut server: Server = ProductOSServer::new_with_config(config);
            server.get_router().add_backend_handler(
                "/socket",
                product_os_server::backend::Method::GET,
                |upgrade: axum::extract::ws::WebSocketUpgrade| async move {
                    upgrade.on_upgrade(|mut socket| async move {
                        use futures::StreamExt;
                        while socket.next().await.is_some() {}
                    })
                },
            );
            let chain = server.tls_certificate_chain().to_vec();
            let shutdown = server.shutdown_handle().unwrap();
            server.start(false).await.unwrap();
            let socket = loop {
                match tokio::net::TcpStream::connect(("127.0.0.1", port)).await {
                    Ok(socket) => break socket,
                    Err(_) => tokio::time::sleep(Duration::from_millis(10)).await,
                }
            };
            let tls = tokio_rustls::TlsConnector::from(Arc::new(client_tls(
                &chain,
                b"http/1.1",
                TlsMode::Classical,
            )))
            .connect(
                rustls::pki_types::ServerName::try_from("localhost").unwrap(),
                socket,
            )
            .await
            .unwrap();
            let (mut socket, _) =
                tokio_tungstenite::client_async(format!("wss://localhost:{port}/socket"), tls)
                    .await
                    .unwrap();
            shutdown.request();
            use futures::StreamExt;
            let closed = tokio::time::timeout(Duration::from_secs(4), socket.next())
                .await
                .unwrap();
            assert!(closed.is_none() || closed.unwrap().is_err());
        }
    })
    .await
    .expect("upgraded TCP shutdown test timed out");
}

#[cfg(all(feature = "framework-flow", feature = "ws"))]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn native_flow_websocket_is_closed_at_shutdown_deadline() {
    use futures::StreamExt;

    tokio::time::timeout(Duration::from_secs(15), async {
        for enabled in [false, true] {
            let port = port();
            let mut config = config(port);
            config.http3.enabled = enabled;
            config.http3.shutdown_grace_secs = 1;
            let mut server: Server = ProductOSServer::new_with_config(config);
            server.add_ws_callback("/socket", |mut socket| async move {
                while socket.next().await.is_some() {}
            });
            let chain = server.tls_certificate_chain().to_vec();
            let shutdown = server.shutdown_handle().unwrap();
            server.start(false).await.unwrap();
            let socket = loop {
                match tokio::net::TcpStream::connect(("127.0.0.1", port)).await {
                    Ok(socket) => break socket,
                    Err(_) => tokio::time::sleep(Duration::from_millis(10)).await,
                }
            };
            let tls = tokio_rustls::TlsConnector::from(Arc::new(client_tls(
                &chain,
                b"http/1.1",
                TlsMode::Classical,
            )))
            .connect(
                rustls::pki_types::ServerName::try_from("localhost").unwrap(),
                socket,
            )
            .await
            .unwrap();
            let (mut socket, _) =
                tokio_tungstenite::client_async(format!("wss://localhost:{port}/socket"), tls)
                    .await
                    .unwrap();
            shutdown.request();
            let closed = tokio::time::timeout(Duration::from_secs(4), socket.next())
                .await
                .unwrap();
            assert!(closed.is_none() || closed.unwrap().is_err());
        }
    })
    .await
    .expect("Flow upgraded TCP shutdown test timed out");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn optional_body_limits_apply_to_tcp_and_quic() {
    tokio::time::timeout(Duration::from_secs(25), async {
        let port = port();
        let mut config = config(port);
        config.http3.max_request_body_bytes = Some(4);
        config.http3.max_response_body_secs = Some(1);
        let mut server: Server = ProductOSServer::new_with_config(config);
        server.get_router().add_backend_post(
            "/echo",
            |request: hyper::Request<product_os_router::backend::Body>| async move {
                hyper::Response::new(request.into_body())
            },
        );
        let chain = server.tls_certificate_chain().to_vec();
        let shutdown = server.shutdown_handle().unwrap();
        server.start(false).await.unwrap();

        for h2 in [false, true] {
            let socket = loop {
                match tokio::net::TcpStream::connect(("127.0.0.1", port)).await {
                    Ok(socket) => break socket,
                    Err(_) => tokio::time::sleep(Duration::from_millis(10)).await,
                }
            };
            let tls = tokio_rustls::TlsConnector::from(Arc::new(client_tls(
                &chain,
                if h2 { b"h2" } else { b"http/1.1" },
                TlsMode::Classical,
            )))
            .connect(
                rustls::pki_types::ServerName::try_from("localhost").unwrap(),
                socket,
            )
            .await
            .unwrap();
            let io = hyper_util::rt::TokioIo::new(tls);
            let (tx, rx) = tokio::sync::mpsc::channel::<Bytes>(2);
            let frames = futures::stream::unfold(rx, |mut rx| async move {
                rx.recv().await.map(|bytes| {
                    (
                        Ok::<_, std::convert::Infallible>(hyper::body::Frame::data(bytes)),
                        rx,
                    )
                })
            });
            let request = hyper::Request::post(if h2 {
                format!("https://localhost:{port}/echo")
            } else {
                "/echo".into()
            })
            .header("host", format!("localhost:{port}"))
            .body(Box::pin(http_body_util::StreamBody::new(frames)))
            .unwrap();
            tx.send(Bytes::from_static(b"ab")).await.unwrap();
            let response = if h2 {
                let (mut sender, connection) =
                    hyper::client::conn::http2::handshake(hyper_util::rt::TokioExecutor::new(), io)
                        .await
                        .unwrap();
                tokio::spawn(async move {
                    let _ = connection.await;
                });
                sender.send_request(request).await.unwrap()
            } else {
                let (mut sender, connection) =
                    hyper::client::conn::http1::handshake(io).await.unwrap();
                tokio::spawn(async move {
                    let _ = connection.await;
                });
                sender.send_request(request).await.unwrap()
            };
            let mut body = response.into_body();
            assert_eq!(
                body.frame().await.unwrap().unwrap().into_data().unwrap(),
                "ab"
            );
            assert!(body.frame().await.is_none_or(|frame| frame.is_err()));
            drop(tx);
        }

        let mut endpoint = quinn::Endpoint::client("127.0.0.1:0".parse().unwrap()).unwrap();
        let crypto = quinn::crypto::rustls::QuicClientConfig::try_from(client_tls(
            &chain,
            b"h3",
            TlsMode::Classical,
        ))
        .unwrap();
        endpoint.set_default_client_config(quinn::ClientConfig::new(Arc::new(crypto)));
        let connection = endpoint
            .connect(format!("127.0.0.1:{port}").parse().unwrap(), "localhost")
            .unwrap()
            .await
            .unwrap();
        let (mut driver, mut sender) = h3::client::new(h3_quinn::Connection::new(connection))
            .await
            .unwrap();
        let driver = tokio::spawn(async move {
            let _ = driver.wait_idle().await;
        });
        let mut oversized = sender
            .send_request(
                hyper::Request::post(format!("https://localhost:{port}/echo"))
                    .header("content-length", "5")
                    .body(())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(oversized.recv_response().await.unwrap().status(), 413);
        drop(oversized);
        let mut stream = sender
            .send_request(
                hyper::Request::post(format!("https://localhost:{port}/echo"))
                    .body(())
                    .unwrap(),
            )
            .await
            .unwrap();
        stream.send_data(Bytes::from_static(b"ab")).await.unwrap();
        assert_eq!(stream.recv_response().await.unwrap().status(), 200);
        assert!(stream.recv_data().await.unwrap().is_some());
        assert!(stream.recv_data().await.is_err());
        shutdown.request();
        endpoint.close(0u32.into(), b"done");
        driver.abort();
    })
    .await
    .expect("body limit test timed out");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn stalled_tls_and_oversized_headers_do_not_block_other_connections() {
    tokio::time::timeout(Duration::from_secs(15), async {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let port = port();
        let mut config = config(port);
        config.http3.handshake_timeout_secs = 1;
        config.http3.max_header_bytes = 8192;
        let mut server: Server = ProductOSServer::new_with_config(config);
        server
            .get_router()
            .add_backend_get("/hello", || async { "hello" });
        let chain = server.tls_certificate_chain().to_vec();
        let shutdown = server.shutdown_handle().unwrap();
        server.start(false).await.unwrap();
        let mut stalled = loop {
            match tokio::net::TcpStream::connect(("127.0.0.1", port)).await {
                Ok(socket) => break socket,
                Err(_) => tokio::time::sleep(Duration::from_millis(10)).await,
            }
        };
        let mut byte = [0];
        assert_eq!(
            tokio::time::timeout(Duration::from_secs(4), stalled.read(&mut byte))
                .await
                .unwrap()
                .unwrap(),
            0
        );
        let socket = tokio::net::TcpStream::connect(("127.0.0.1", port))
            .await
            .unwrap();
        let mut tls = tokio_rustls::TlsConnector::from(Arc::new(client_tls(
            &chain,
            b"http/1.1",
            TlsMode::Classical,
        )))
        .connect(
            rustls::pki_types::ServerName::try_from("localhost").unwrap(),
            socket,
        )
        .await
        .unwrap();
        let request = format!(
            "GET /hello HTTP/1.1\r\nHost: localhost\r\nX-Large: {}\r\nConnection: close\r\n\r\n",
            "a".repeat(9000)
        );
        tls.write_all(request.as_bytes()).await.unwrap();
        let mut response = Vec::new();
        let _ = tls.read_to_end(&mut response).await;
        assert!(
            response.starts_with(b"HTTP/1.1 431"),
            "unexpected response: {}",
            String::from_utf8_lossy(&response)
        );
        tcp_request(port, &chain, false, TlsMode::Classical).await;
        shutdown.request();
    })
    .await
    .expect("timeout and header limit test timed out");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn unreachable_advertised_udp_endpoint_allows_tcp_fallback() {
    tokio::time::timeout(Duration::from_secs(15), async {
        let port = port();
        let udp_port = loop {
            let unavailable = std::net::UdpSocket::bind(("127.0.0.1", 0)).unwrap();
            let candidate = unavailable.local_addr().unwrap().port();
            if candidate != port {
                break candidate;
            }
        };
        let mut config = config(port);
        config.http3.advertised_port = Some(udp_port);
        let mut server: Server = ProductOSServer::new_with_config(config);
        server
            .get_router()
            .add_backend_get("/hello", || async { "hello" });
        let chain = server.tls_certificate_chain().to_vec();
        let shutdown = server.shutdown_handle().unwrap();
        server.start(false).await.unwrap();
        let socket = tokio::net::TcpStream::connect(("127.0.0.1", port))
            .await
            .unwrap();
        let tls = tokio_rustls::TlsConnector::from(Arc::new(client_tls(
            &chain,
            b"h2",
            TlsMode::Classical,
        )))
        .connect(
            rustls::pki_types::ServerName::try_from("localhost").unwrap(),
            socket,
        )
        .await
        .unwrap();
        let (mut sender, connection) = hyper::client::conn::http2::handshake(
            hyper_util::rt::TokioExecutor::new(),
            hyper_util::rt::TokioIo::new(tls),
        )
        .await
        .unwrap();
        tokio::spawn(async move {
            let _ = connection.await;
        });
        let request = || {
            hyper::Request::get(format!("https://localhost:{port}/hello"))
                .body(Empty::<Bytes>::new())
                .unwrap()
        };
        let response = sender.send_request(request()).await.unwrap();
        assert_eq!(
            response.headers()["alt-svc"],
            format!("h3=\":{udp_port}\"; ma=86400")
        );
        response.into_body().collect().await.unwrap();
        let mut endpoint = quinn::Endpoint::client("127.0.0.1:0".parse().unwrap()).unwrap();
        let crypto = quinn::crypto::rustls::QuicClientConfig::try_from(client_tls(
            &chain,
            b"h3",
            TlsMode::Classical,
        ))
        .unwrap();
        endpoint.set_default_client_config(quinn::ClientConfig::new(Arc::new(crypto)));
        let attempt = endpoint
            .connect(
                format!("127.0.0.1:{udp_port}").parse().unwrap(),
                "localhost",
            )
            .unwrap();
        assert!(!matches!(
            tokio::time::timeout(Duration::from_millis(500), attempt).await,
            Ok(Ok(_))
        ));
        endpoint.close(0u32.into(), b"fallback");
        let response = sender.send_request(request()).await.unwrap();
        assert_eq!(response.version(), hyper::Version::HTTP_2);
        assert_eq!(
            response.into_body().collect().await.unwrap().to_bytes(),
            "hello"
        );
        shutdown.request();
    })
    .await
    .expect("fallback test timed out");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "local throughput probe; run explicitly in release mode"]
async fn http3_local_load_probe() {
    tokio::time::timeout(Duration::from_secs(60), async {
        let port = port();
        let mut server: Server = ProductOSServer::new_with_config(config(port));
        server.get_router().add_backend_get("/load", || async { "x".repeat(1024) });
        let chain = server.tls_certificate_chain().to_vec();
        let shutdown = server.shutdown_handle().unwrap();
        server.start(false).await.unwrap();
        let mut endpoint = quinn::Endpoint::client("127.0.0.1:0".parse().unwrap()).unwrap();
        let crypto = quinn::crypto::rustls::QuicClientConfig::try_from(client_tls(
            &chain, b"h3", TlsMode::Classical,
        )).unwrap();
        endpoint.set_default_client_config(quinn::ClientConfig::new(Arc::new(crypto)));
        let connection = endpoint.connect(format!("127.0.0.1:{port}").parse().unwrap(), "localhost").unwrap().await.unwrap();
        let (mut driver, sender) = h3::client::new(h3_quinn::Connection::new(connection)).await.unwrap();
        let driver = tokio::spawn(async move { let _ = driver.wait_idle().await; });
        let started = std::time::Instant::now();
        let duration = std::env::var("P09_HTTP3_LOAD_SECONDS")
            .ok()
            .and_then(|value| value.parse::<u64>().ok())
            .filter(|seconds| *seconds > 0)
            .map(Duration::from_secs);
        let deadline = duration.map(|duration| started + duration);
        let completed = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let mut tasks = tokio::task::JoinSet::new();
        for _ in 0..32 {
            let mut sender = sender.clone();
            let completed = completed.clone();
            let deadline = deadline;
            tasks.spawn(async move {
                let mut requests = 0;
                while deadline.is_some_and(|deadline| std::time::Instant::now() < deadline)
                    || (deadline.is_none() && requests < 32)
                {
                    let mut stream = sender.send_request(hyper::Request::get(format!("https://localhost:{port}/load")).body(()).unwrap()).await.unwrap();
                    stream.finish().await.unwrap();
                    assert_eq!(stream.recv_response().await.unwrap().status(), 200);
                    let mut bytes = 0;
                    while let Some(data) = stream.recv_data().await.unwrap() { bytes += data.remaining(); }
                    assert_eq!(bytes, 1024);
                    requests += 1;
                }
                completed.fetch_add(requests, std::sync::atomic::Ordering::Relaxed);
            });
        }
        while let Some(result) = tasks.join_next().await { result.unwrap(); }
        let elapsed = started.elapsed();
        let requests = completed.load(std::sync::atomic::Ordering::Relaxed);
        eprintln!("HTTP/3 local probe: {requests} requests, 32 concurrent, 1 KiB responses, {:.2}s, {:.0} requests/s", elapsed.as_secs_f64(), requests as f64 / elapsed.as_secs_f64());
        shutdown.request();
        endpoint.close(0u32.into(), b"done");
        driver.abort();
    }).await.expect("load probe timed out");
}

#[cfg(feature = "dual_server")]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn dual_listener_uses_configured_tls_and_tcp_lifecycle() {
    tokio::time::timeout(Duration::from_secs(15), async {
        let port = port();
        let mut config = config(port);
        config.http3.enabled = false;
        let mut server: Server = ProductOSServer::new_with_config(config);
        #[cfg(all(feature = "framework-flow", feature = "pathway-service"))]
        {
            use product_os_flow::{Body, Protocol, Request, Response};
            use product_os_router::pathway::{service_fn_with_context, RequestContext};
            use std::convert::Infallible;

            let service = service_fn_with_context(
                |request: Request<Body>, context: RequestContext| async move {
                    assert_eq!(request.extensions().get::<Protocol>(), Some(&Protocol::Tls));
                    assert!(context.deadline().is_none());
                    assert!(!context
                        .cancellation()
                        .expect("dual listener supplies a cancellation scope")
                        .is_cancelled());
                    Ok::<_, Infallible>(Response::new(Body::from("dual")))
                },
            );
            server
                .get_router()
                .add_pathway_service("/dual", service, |_: &Request<Body>| {
                    panic!("native dual listener must supply Pathway context")
                });
        }
        #[cfg(not(all(feature = "framework-flow", feature = "pathway-service")))]
        server.get_router().add_backend_get(
            "/dual",
            |request: hyper::Request<product_os_router::backend::Body>| async move {
                assert!(matches!(
                    request
                        .extensions()
                        .get::<product_os_router::backend::Protocol>(),
                    Some(product_os_router::backend::Protocol::Tls)
                ));
                "dual"
            },
        );
        let chain = server.tls_certificate_chain().to_vec();
        let shutdown = server.shutdown_handle().unwrap();
        server
            .create_dual_service_server(false, false, None, None, true, false)
            .await
            .unwrap();
        for h2 in [false, true] {
            let socket = loop {
                match tokio::net::TcpStream::connect(("127.0.0.1", port)).await {
                    Ok(socket) => break socket,
                    Err(_) => tokio::time::sleep(Duration::from_millis(10)).await,
                }
            };
            let tls = tokio_rustls::TlsConnector::from(Arc::new(client_tls(
                &chain,
                if h2 { b"h2" } else { b"http/1.1" },
                TlsMode::Classical,
            )))
            .connect(
                rustls::pki_types::ServerName::try_from("localhost").unwrap(),
                socket,
            )
            .await
            .unwrap();
            let io = hyper_util::rt::TokioIo::new(tls);
            let request = hyper::Request::get(if h2 {
                format!("https://localhost:{port}/dual")
            } else {
                "/dual".into()
            })
            .header("host", "localhost")
            .body(Empty::<Bytes>::new())
            .unwrap();
            let response = if h2 {
                let (mut sender, connection) =
                    hyper::client::conn::http2::handshake(hyper_util::rt::TokioExecutor::new(), io)
                        .await
                        .unwrap();
                tokio::spawn(async move {
                    let _ = connection.await;
                });
                sender.send_request(request).await.unwrap()
            } else {
                let (mut sender, connection) =
                    hyper::client::conn::http1::handshake(io).await.unwrap();
                tokio::spawn(async move {
                    let _ = connection.await;
                });
                sender.send_request(request).await.unwrap()
            };
            assert_eq!(
                response.into_body().collect().await.unwrap().to_bytes(),
                "dual"
            );
        }
        shutdown.request();
    })
    .await
    .expect("dual listener test timed out");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn active_http3_stream_shares_request_limit_with_tcp() {
    tokio::time::timeout(Duration::from_secs(20), async {
        let port = port();
        let mut config = config(port);
        config.http3.max_requests = 1;
        let mut server: Server = ProductOSServer::new_with_config(config);
        server.get_router().add_backend_post(
            "/echo",
            |request: hyper::Request<product_os_router::backend::Body>| async move {
                hyper::Response::new(request.into_body())
            },
        );
        server
            .get_router()
            .add_backend_get("/hello", || async { "hello" });
        let chain = server.tls_certificate_chain().to_vec();
        let shutdown = server.shutdown_handle().unwrap();
        server.start(false).await.unwrap();
        let mut endpoint = quinn::Endpoint::client("127.0.0.1:0".parse().unwrap()).unwrap();
        let crypto = quinn::crypto::rustls::QuicClientConfig::try_from(client_tls(
            &chain,
            b"h3",
            TlsMode::Classical,
        ))
        .unwrap();
        endpoint.set_default_client_config(quinn::ClientConfig::new(Arc::new(crypto)));
        let connection = endpoint
            .connect(format!("127.0.0.1:{port}").parse().unwrap(), "localhost")
            .unwrap()
            .await
            .unwrap();
        let (mut driver, mut sender) = h3::client::new(h3_quinn::Connection::new(connection))
            .await
            .unwrap();
        let driver = tokio::spawn(async move {
            let _ = driver.wait_idle().await;
        });
        let mut held = sender
            .send_request(
                hyper::Request::post(format!("https://localhost:{port}/echo"))
                    .body(())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(held.recv_response().await.unwrap().status(), 200);
        let mut other = sender
            .send_request(
                hyper::Request::get(format!("https://localhost:{port}/hello"))
                    .body(())
                    .unwrap(),
            )
            .await
            .unwrap();
        other.finish().await.unwrap();
        assert_eq!(other.recv_response().await.unwrap().status(), 503);
        let socket = tokio::net::TcpStream::connect(("127.0.0.1", port))
            .await
            .unwrap();
        let tls = tokio_rustls::TlsConnector::from(Arc::new(client_tls(
            &chain,
            b"http/1.1",
            TlsMode::Classical,
        )))
        .connect(
            rustls::pki_types::ServerName::try_from("localhost").unwrap(),
            socket,
        )
        .await
        .unwrap();
        let (mut tcp, connection) =
            hyper::client::conn::http1::handshake(hyper_util::rt::TokioIo::new(tls))
                .await
                .unwrap();
        tokio::spawn(async move {
            let _ = connection.await;
        });
        let response = tcp
            .send_request(
                hyper::Request::get("/hello")
                    .header("host", "localhost")
                    .body(Empty::<Bytes>::new())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), 503);
        held.finish().await.unwrap();
        while held.recv_data().await.unwrap().is_some() {}
        drop(held);
        shutdown.request();
        endpoint.close(0u32.into(), b"done");
        driver.abort();
    })
    .await
    .expect("request limit test timed out");
}

async fn h3_client(
    port: u16,
    chain: &[Vec<u8>],
) -> (
    quinn::Endpoint,
    h3::client::SendRequest<h3_quinn::OpenStreams, Bytes>,
) {
    let mut endpoint = quinn::Endpoint::client("127.0.0.1:0".parse().unwrap()).unwrap();
    let crypto = quinn::crypto::rustls::QuicClientConfig::try_from(client_tls(
        chain,
        b"h3",
        TlsMode::Classical,
    ))
    .unwrap();
    endpoint.set_default_client_config(quinn::ClientConfig::new(Arc::new(crypto)));
    let connection = endpoint
        .connect(format!("127.0.0.1:{port}").parse().unwrap(), "localhost")
        .unwrap()
        .await
        .unwrap();
    let (mut driver, sender) = h3::client::new(h3_quinn::Connection::new(connection))
        .await
        .unwrap();
    tokio::spawn(async move {
        let _ = driver.wait_idle().await;
    });
    (endpoint, sender)
}

#[cfg(all(feature = "framework-flow", feature = "pathway-service", feature = "sse"))]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn cancelled_http3_response_drops_stream_and_releases_capacity() {
    use product_os_flow::{Body, Request, Response};
    use product_os_router::pathway::{service_fn, RequestContext};
    struct Guard(Arc<tokio::sync::Notify>);
    impl Drop for Guard {
        fn drop(&mut self) {
            self.0.notify_one();
        }
    }
    tokio::time::timeout(Duration::from_secs(15), async {
        let port = port();
        let mut config = config(port);
        config.http3.max_requests = 1;
        let mut server: Server = ProductOSServer::new_with_config(config);
        let dropped = Arc::new(tokio::sync::Notify::new());
        let service = service_fn({
            let dropped = dropped.clone();
            move |_: Request<Body>| {
                let guard = Guard(dropped.clone());
                async move {
                    let stream = futures::stream::unfold((0, guard), |(state, guard)| async move {
                        if state == 0 {
                            Some((
                                Ok::<_, std::io::Error>(Bytes::from_static(b"first")),
                                (1, guard),
                            ))
                        } else {
                            std::future::pending().await
                        }
                    });
                    Ok::<_, std::convert::Infallible>(Response::new(Body::from_stream(stream)))
                }
            }
        });
        server
            .get_router()
            .add_pathway_service("/stream", service, |_: &Request<Body>| {
                RequestContext::new()
            });
        server.get_router().add_get("/fast", || async { "ok" });
        let chain = server.tls_certificate_chain().to_vec();
        let shutdown = server.shutdown_handle().unwrap();
        server.start(false).await.unwrap();
        let (_endpoint, mut sender) = h3_client(port, &chain).await;
        let mut stream = sender
            .send_request(
                hyper::Request::get(format!("https://localhost:{port}/stream"))
                    .body(())
                    .unwrap(),
            )
            .await
            .unwrap();
        stream.finish().await.unwrap();
        assert_eq!(stream.recv_response().await.unwrap().status(), 200);
        assert_eq!(stream.recv_data().await.unwrap().unwrap().chunk(), b"first");
        stream.stop_sending(h3::error::Code::H3_REQUEST_CANCELLED);
        drop(stream);
        tokio::time::timeout(Duration::from_secs(3), dropped.notified())
            .await
            .expect("cancelled response must drop producer");
        let mut next = sender
            .send_request(
                hyper::Request::get(format!("https://localhost:{port}/fast"))
                    .body(())
                    .unwrap(),
            )
            .await
            .unwrap();
        next.finish().await.unwrap();
        assert_eq!(next.recv_response().await.unwrap().status(), 200);
        shutdown.request();
    })
    .await
    .expect("HTTP/3 response cancellation test timed out");
}

#[cfg(all(
    feature = "pathway",
    feature = "framework-flow",
    not(feature = "framework-axum")
))]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn http3_dispatches_with_native_pathway_context() {
    use product_os_flow::{Body, Request, Response};
    use product_os_router::pathway::{service_fn_with_context, RequestContext};
    use std::convert::Infallible;

    tokio::time::timeout(Duration::from_secs(15), async {
        let port = port();
        let mut server: Server = ProductOSServer::new_with_config(config(port));
        let service = service_fn_with_context(
            |request: Request<Body>, context: RequestContext| async move {
                assert_eq!(request.version(), hyper::Version::HTTP_3);
                assert!(context.deadline().is_none());
                assert!(!context
                    .cancellation()
                    .expect("server cancellation scope")
                    .is_cancelled());
                Ok::<_, Infallible>(Response::new(Body::from("native http3")))
            },
        );
        server
            .get_router()
            .add_pathway_service("/pathway", service, |_: &Request<Body>| {
                panic!("server must supply the native context")
            });
        let chain = server.tls_certificate_chain().to_vec();
        let shutdown = server.shutdown_handle().unwrap();
        server.start(false).await.unwrap();
        let (_endpoint, mut sender) = h3_client(port, &chain).await;
        let mut stream = sender
            .send_request(
                hyper::Request::get(format!("https://localhost:{port}/pathway"))
                    .body(())
                    .unwrap(),
            )
            .await
            .unwrap();
        stream.finish().await.unwrap();
        assert_eq!(stream.recv_response().await.unwrap().status(), 200);
        let body = stream.recv_data().await.unwrap().unwrap();
        assert_eq!(body.chunk(), b"native http3");
        shutdown.request();
    })
    .await
    .expect("native HTTP/3 dispatch test timed out");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn cancelled_http3_request_releases_handler_and_capacity() {
    struct Guard(Arc<tokio::sync::Notify>);
    impl Drop for Guard {
        fn drop(&mut self) {
            self.0.notify_one();
        }
    }
    tokio::time::timeout(Duration::from_secs(15), async {
        let port = port();
        let mut config = config(port);
        config.http3.max_requests = 1;
        let mut server: Server = ProductOSServer::new_with_config(config);
        let started = Arc::new(tokio::sync::Notify::new());
        let dropped = Arc::new(tokio::sync::Notify::new());
        let handler_started = started.clone();
        let handler_dropped = dropped.clone();
        #[cfg(all(
            feature = "pathway",
            feature = "framework-flow",
            not(feature = "framework-axum")
        ))]
        let (token_sender, mut token_receiver) = tokio::sync::mpsc::unbounded_channel();
        #[cfg(all(
            feature = "pathway",
            feature = "framework-flow",
            not(feature = "framework-axum")
        ))]
        server.get_router().add_pathway_service(
            "/pending",
            product_os_router::pathway::service_fn_with_context(
                move |_: product_os_flow::Request<product_os_flow::Body>,
                      context: product_os_router::pathway::RequestContext| {
                    let started = handler_started.clone();
                    let dropped = handler_dropped.clone();
                    token_sender
                        .send(context.cancellation().unwrap().clone())
                        .unwrap();
                    async move {
                        let _guard = Guard(dropped);
                        started.notify_one();
                        std::future::pending::<
                            Result<
                                product_os_flow::Response<product_os_flow::Body>,
                                std::convert::Infallible,
                            >,
                        >()
                        .await
                    }
                },
            ),
            |_: &product_os_flow::Request<product_os_flow::Body>| panic!("server context expected"),
        );
        #[cfg(not(all(
            feature = "pathway",
            feature = "framework-flow",
            not(feature = "framework-axum")
        )))]
        server.get_router().add_backend_get("/pending", move || {
            let started = handler_started.clone();
            let dropped = handler_dropped.clone();
            async move {
                let _guard = Guard(dropped);
                started.notify_one();
                std::future::pending::<&'static str>().await
            }
        });
        server
            .get_router()
            .add_backend_get("/hello", || async { "hello" });
        let chain = server.tls_certificate_chain().to_vec();
        let shutdown = server.shutdown_handle().unwrap();
        server.start(false).await.unwrap();
        let (_endpoint, mut sender) = h3_client(port, &chain).await;
        let mut stream = sender
            .send_request(
                hyper::Request::get(format!("https://localhost:{port}/pending"))
                    .body(())
                    .unwrap(),
            )
            .await
            .unwrap();
        stream.finish().await.unwrap();
        started.notified().await;
        #[cfg(all(
            feature = "pathway",
            feature = "framework-flow",
            not(feature = "framework-axum")
        ))]
        let token = token_receiver.recv().await.unwrap();
        stream.stop_sending(h3::error::Code::H3_REQUEST_CANCELLED);
        drop(stream);
        #[cfg(all(
            feature = "pathway",
            feature = "framework-flow",
            not(feature = "framework-axum")
        ))]
        tokio::time::timeout(Duration::from_secs(3), token.cancelled())
            .await
            .expect("cancelled HTTP/3 request must cancel its scope");
        tokio::time::timeout(Duration::from_secs(3), dropped.notified())
            .await
            .expect("cancelled handler must be dropped");
        let mut stream = sender
            .send_request(
                hyper::Request::get(format!("https://localhost:{port}/hello"))
                    .body(())
                    .unwrap(),
            )
            .await
            .unwrap();
        stream.finish().await.unwrap();
        assert_eq!(stream.recv_response().await.unwrap().status(), 200);
        shutdown.request();
    })
    .await
    .expect("HTTP/3 cancellation test timed out");
}

#[cfg(all(feature = "ws", feature = "pathway-service"))]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn rejected_http3_websocket_never_runs_callback() {
    use std::sync::atomic::{AtomicBool, Ordering};
    struct CaptureFailure(std::sync::atomic::AtomicBool);
    impl EventHook for CaptureFailure {
        fn emit(&self, event: &Event<'_>) -> Result<(), EmitError> {
            if event.descriptor.code.as_str().ends_with("upgrade.failed")
                && event.fields.iter().any(|field| {
                    matches!(
                        (field.key, field.value),
                        ("transport", FieldValue::Code("http3"))
                    )
                })
            {
                self.0.store(true, Ordering::SeqCst);
            }
            Ok(())
        }
    }
    static CAPTURE: CaptureFailure = CaptureFailure(std::sync::atomic::AtomicBool::new(false));
    tokio::time::timeout(Duration::from_secs(15), async {
        let port = port();
        let mut server: Server = ProductOSServer::new_with_config(config(port));
        server.set_log_trace(LogTrace::from_static(&CAPTURE));
        let called = Arc::new(AtomicBool::new(false));
        let callback_called = called.clone();
        server.get_router().add_backend_handler(
            "/socket",
            product_os_server::backend::Method::CONNECT,
            move |upgrade: product_os_server::backend::Http3WebSocketUpgrade| {
                let called = callback_called.clone();
                async move {
                    upgrade.on_upgrade(move |_| async move {
                        called.store(true, Ordering::SeqCst);
                    })
                }
            },
        );
        server.get_router().add_pathway_wrapper(
            product_os_server::backend::from_fn(
                |request: product_os_server::backend::Request<product_os_server::backend::Body>,
                 next: product_os_server::backend::Next| async move {
                    let _ = next.run(request).await;
                    hyper::StatusCode::FORBIDDEN
                },
            ),
            |_: &product_os_server::backend::Request<product_os_server::backend::Body>| {
                product_os_pathway::RequestContext::new()
            },
        );
        let chain = server.tls_certificate_chain().to_vec();
        let shutdown = server.shutdown_handle().unwrap();
        server.start(false).await.unwrap();
        let (_endpoint, mut sender) = h3_client(port, &chain).await;
        let mut request = hyper::Request::connect(format!("https://localhost:{port}/socket"))
            .header("sec-websocket-version", "13")
            .body(())
            .unwrap();
        request
            .extensions_mut()
            .insert(h3::ext::Protocol::WEBSOCKET);
        let mut stream = sender.send_request(request).await.unwrap();
        assert_eq!(stream.recv_response().await.unwrap().status(), 403);
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert!(!called.load(Ordering::SeqCst));
        assert!(CAPTURE.0.load(Ordering::SeqCst));
        shutdown.request();
    })
    .await
    .expect("rejected upgrade test timed out");
}

#[cfg(feature = "ws")]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn tcp_websocket_holds_connection_permit_until_closed() {
    tokio::time::timeout(Duration::from_secs(15), async {
        let port = port();
        let mut config = config(port);
        config.http3.max_connections = 1;
        let mut server: Server = ProductOSServer::new_with_config(config);
        server.get_router().add_backend_handler(
            "/socket",
            product_os_server::backend::Method::GET,
            |upgrade: product_os_server::backend::WebSocketUpgrade| async move {
                upgrade.on_upgrade(|mut socket| async move {
                    use futures::StreamExt;
                    while socket.next().await.is_some() {}
                })
            },
        );
        let chain = server.tls_certificate_chain().to_vec();
        let shutdown = server.shutdown_handle().unwrap();
        server.start(false).await.unwrap();
        let connect = || {
            let tls = tokio_rustls::TlsConnector::from(Arc::new(client_tls(
                &chain,
                b"http/1.1",
                TlsMode::Classical,
            )));
            async move {
                let socket = tokio::net::TcpStream::connect(("127.0.0.1", port)).await?;
                tls.connect(
                    rustls::pki_types::ServerName::try_from("localhost").unwrap(),
                    socket,
                )
                .await
                .map_err(std::io::Error::other)
            }
        };
        let tls = loop {
            match connect().await {
                Ok(tls) => break tls,
                Err(_) => tokio::time::sleep(Duration::from_millis(10)).await,
            }
        };
        let (socket, _) =
            tokio_tungstenite::client_async(format!("wss://localhost:{port}/socket"), tls)
                .await
                .unwrap();
        let second = tokio::time::timeout(Duration::from_millis(500), connect()).await;
        assert!(
            !matches!(second, Ok(Ok(_))),
            "second TLS connection bypassed limit"
        );
        drop(socket);
        loop {
            match connect().await {
                Ok(_) => break,
                Err(_) => tokio::time::sleep(Duration::from_millis(10)).await,
            }
        }
        shutdown.request();
    })
    .await
    .expect("TCP upgrade limit test timed out");
}

#[cfg(feature = "ws")]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn http3_websocket_reports_upgrade_lifecycle() {
    struct UpgradeCapture(Mutex<Vec<(String, bool)>>);
    impl EventHook for UpgradeCapture {
        fn emit(&self, event: &Event<'_>) -> Result<(), EmitError> {
            let code = event.descriptor.code.as_str();
            if code.starts_with("product_os.server.upgrade.") {
                let transport = event.fields.iter().any(|field| {
                    matches!(
                        (field.key, field.value),
                        ("transport", FieldValue::Code("http3"))
                    )
                });
                self.0
                    .lock()
                    .unwrap()
                    .push((code.to_owned(), transport && event.validate().is_ok()));
            }
            Ok(())
        }
    }
    static CAPTURE: UpgradeCapture = UpgradeCapture(Mutex::new(Vec::new()));
    tokio::time::timeout(Duration::from_secs(15), async {
        let port = port();
        let mut server: Server = ProductOSServer::new_with_config(config(port));
        server.set_log_trace(LogTrace::from_static(&CAPTURE));
        server.get_router().add_backend_handler(
            "/socket",
            product_os_server::backend::Method::CONNECT,
            |upgrade: product_os_server::backend::Http3WebSocketUpgrade| async move {
                upgrade.on_upgrade(|_| async {})
            },
        );
        let chain = server.tls_certificate_chain().to_vec();
        let shutdown = server.shutdown_handle().unwrap();
        server.start(false).await.unwrap();
        let (_endpoint, mut sender) = h3_client(port, &chain).await;
        let mut request = hyper::Request::connect(format!("https://localhost:{port}/socket"))
            .header("sec-websocket-version", "13")
            .body(())
            .unwrap();
        request
            .extensions_mut()
            .insert(h3::ext::Protocol::WEBSOCKET);
        let mut stream = sender.send_request(request).await.unwrap();
        assert_eq!(stream.recv_response().await.unwrap().status(), 200);
        loop {
            let events = CAPTURE.0.lock().unwrap().clone();
            if events.iter().any(|(code, _)| code.ends_with("returned")) {
                assert!(
                    events
                        .iter()
                        .any(|(code, valid)| code.ends_with("established") && *valid),
                    "{events:?}"
                );
                assert!(
                    events
                        .iter()
                        .any(|(code, valid)| code.ends_with("returned") && *valid),
                    "{events:?}"
                );
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        shutdown.request();
    })
    .await
    .expect("upgrade logging test timed out");
}
#[cfg(all(
    feature = "pathway",
    feature = "compression",
    feature = "sse",
    feature = "framework-flow",
    not(feature = "framework-axum")
))]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn compressed_http3_reset_releases_capacity_on_same_connection() {
    use product_os_flow::{Body, Request, Response};
    use product_os_router::pathway::{service_fn_with_context, RequestContext};
    use std::io::Read;
    struct Guard(Arc<tokio::sync::Notify>);
    impl Drop for Guard {
        fn drop(&mut self) {
            self.0.notify_one();
        }
    }
    tokio::time::timeout(Duration::from_secs(15), async {
        let port = port();
        let mut config = config(port);
        config.http3.max_requests = 1;
        config.compression = Some(product_os_server::Compression {
            enable: true,
            gzip: true,
            deflate: false,
            brotli: false,
        });
        let mut server: Server = ProductOSServer::new_with_config(config);
        let dropped = Arc::new(tokio::sync::Notify::new());
        let tokens = Arc::new(Mutex::new(Vec::new()));
        let service = service_fn_with_context({
            let dropped = dropped.clone();
            let tokens = tokens.clone();
            move |request: Request<Body>, context: RequestContext| {
                tokens
                    .lock()
                    .unwrap()
                    .push(context.cancellation().unwrap().clone());
                let dropped = dropped.clone();
                async move {
                    let body = if request.uri().path() == "/stream" {
                        let guard = Guard(dropped);
                        let stream =
                            futures::stream::unfold((false, guard), |(sent, guard)| async move {
                                if sent {
                                    std::future::pending().await
                                } else {
                                    let mut state = 0x7ab3_5c91u32;
                                    let data: Vec<u8> = (0..65536)
                                        .map(|_| {
                                            state ^= state << 13;
                                            state ^= state >> 17;
                                            state ^= state << 5;
                                            state as u8
                                        })
                                        .collect();
                                    Some((
                                        Ok::<_, std::io::Error>(Bytes::from(data)),
                                        (true, guard),
                                    ))
                                }
                            });
                        Body::from_stream(stream)
                    } else {
                        Body::from(vec![b'x'; 4096])
                    };
                    Ok::<_, std::convert::Infallible>(Response::new(body))
                }
            }
        });
        for path in ["/stream", "/fast"] {
            server
                .get_router()
                .add_pathway_service(path, service.clone(), |_: &Request<Body>| {
                    panic!("server context expected")
                });
        }
        let chain = server.tls_certificate_chain().to_vec();
        let shutdown = server.shutdown_handle().unwrap();
        server.start(false).await.unwrap();
        let (_endpoint, mut sender) = h3_client(port, &chain).await;
        let request = |path: &str| {
            hyper::Request::get(format!("https://localhost:{port}{path}"))
                .header("accept-encoding", "gzip")
                .body(())
                .unwrap()
        };
        let mut stream = sender.send_request(request("/stream")).await.unwrap();
        stream.finish().await.unwrap();
        let headers = stream.recv_response().await.unwrap();
        assert_eq!(headers.status(), 200);
        assert_eq!(headers.headers()["content-encoding"], "gzip");
        let data = tokio::time::timeout(Duration::from_secs(3), stream.recv_data())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        assert!(data.has_remaining());
        let mut limited = sender.send_request(request("/fast")).await.unwrap();
        limited.finish().await.unwrap();
        assert_eq!(limited.recv_response().await.unwrap().status(), 503);
        while limited.recv_data().await.unwrap().is_some() {}
        stream.stop_sending(h3::error::Code::H3_REQUEST_CANCELLED);
        drop(stream);
        tokio::time::timeout(Duration::from_secs(3), dropped.notified())
            .await
            .expect("cancelled compressed producer must drop");
        let mut next = sender.send_request(request("/fast")).await.unwrap();
        next.finish().await.unwrap();
        let response = next.recv_response().await.unwrap();
        assert_eq!(response.status(), 200);
        assert_eq!(response.headers()["content-encoding"], "gzip");
        let mut compressed = Vec::new();
        while let Some(mut data) = next.recv_data().await.unwrap() {
            while data.has_remaining() {
                let chunk = data.chunk();
                compressed.extend_from_slice(chunk);
                let len = chunk.len();
                data.advance(len);
            }
        }
        let mut decoded = Vec::new();
        flate2::read::GzDecoder::new(compressed.as_slice())
            .read_to_end(&mut decoded)
            .unwrap();
        assert_eq!(decoded, vec![b'x'; 4096]);
        let tokens = tokens.lock().unwrap();
        assert_eq!(tokens.len(), 2);
        assert!(tokens.iter().all(|token| token.is_cancelled()));
        drop(tokens);
        shutdown.request();
    })
    .await
    .expect("HTTP/3 compression reset test timed out");
}

#[cfg(all(
    feature = "pathway-http-body",
    feature = "framework-flow",
    not(feature = "framework-axum")
))]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn body_scoped_http3_reset_releases_capacity_on_same_connection() {
    use product_os_flow::{Body, Request, Response, StatusCode};
    use product_os_router::pathway::{
        map_response, recover, service_fn, AdmissionPolicy, BodyConcurrencyWrapper,
        ConcurrencyLimit, ExecutionError, PermitBody, RequestContext, WrapperStack,
    };
    use std::{
        convert::Infallible,
        sync::atomic::{AtomicUsize, Ordering},
    };

    struct Guard(ConcurrencyLimit, Arc<tokio::sync::Notify>);
    impl Drop for Guard {
        fn drop(&mut self) {
            assert_eq!(self.0.available(), 0, "producer must drop before permit");
            self.1.notify_one();
        }
    }
    tokio::time::timeout(Duration::from_secs(20), async {
        let port = port();
        let mut server: Server = ProductOSServer::new_with_config(config(port));
        let limit = ConcurrencyLimit::new(1, 0).unwrap();
        let dropped = Arc::new(tokio::sync::Notify::new());
        let calls = Arc::new(AtomicUsize::new(0));
        let service = service_fn({
            let limit = limit.clone();
            let dropped = dropped.clone();
            let calls = calls.clone();
            move |_: Request<Body>| {
                calls.fetch_add(1, Ordering::SeqCst);
                let guard = Guard(limit.clone(), dropped.clone());
                async move {
                    let stream =
                        futures::stream::unfold((false, guard), |(sent, guard)| async move {
                            if sent {
                                std::future::pending().await
                            } else {
                                Some((
                                    Ok::<_, std::io::Error>(Bytes::from_static(b"first")),
                                    (true, guard),
                                ))
                            }
                        });
                    Ok::<_, Infallible>(Response::new(Body::from_stream(stream)))
                }
            }
        });
        server
            .get_router()
            .add_pathway_service("/stream", service, |_: &Request<Body>| {
                RequestContext::new()
            });
        server.get_router().add_get("/fast", || async { "ok" });
        let wrapper = WrapperStack::new(
            recover(|error: ExecutionError<Infallible>| match error {
                ExecutionError::Inner(never) => match never {},
                _ => Response::builder()
                    .status(StatusCode::SERVICE_UNAVAILABLE)
                    .body(Body::empty())
                    .unwrap(),
            }),
            WrapperStack::new(
                map_response(|response: Response<PermitBody<Body>>| response.map(Body::from_body)),
                BodyConcurrencyWrapper::new(limit.clone(), 1, AdmissionPolicy::Reject),
            ),
        );
        server
            .get_router()
            .add_pathway_wrapper(wrapper, |_: &Request<Body>| RequestContext::new());
        let chain = server.tls_certificate_chain().to_vec();
        let shutdown = server.shutdown_handle().unwrap();
        server.start(false).await.unwrap();
        let (_endpoint, mut sender) = h3_client(port, &chain).await;
        let request = |path: &str| {
            hyper::Request::get(format!("https://localhost:{port}{path}"))
                .body(())
                .unwrap()
        };
        let mut stream = sender.send_request(request("/stream")).await.unwrap();
        stream.finish().await.unwrap();
        assert_eq!(stream.recv_response().await.unwrap().status(), 200);
        assert_eq!(stream.recv_data().await.unwrap().unwrap().chunk(), b"first");
        assert_eq!(limit.available(), 0);
        let mut rejected = sender.send_request(request("/fast")).await.unwrap();
        rejected.finish().await.unwrap();
        assert_eq!(rejected.recv_response().await.unwrap().status(), 503);
        while rejected.recv_data().await.unwrap().is_some() {}
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        stream.stop_sending(h3::error::Code::H3_REQUEST_CANCELLED);
        drop(stream);
        tokio::time::timeout(Duration::from_secs(4), dropped.notified())
            .await
            .expect("stream reset must drop producer");
        tokio::time::timeout(Duration::from_secs(4), async {
            while limit.available() == 0 {
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("stream reset must release permit");
        let mut next = sender.send_request(request("/fast")).await.unwrap();
        next.finish().await.unwrap();
        assert_eq!(next.recv_response().await.unwrap().status(), 200);
        assert_eq!(next.recv_data().await.unwrap().unwrap().chunk(), b"ok");
        assert!(next.recv_data().await.unwrap().is_none());
        shutdown.request();
    })
    .await
    .expect("HTTP/3 body concurrency test timed out");
}
