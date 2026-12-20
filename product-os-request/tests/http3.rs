#![cfg(all(feature = "http3", feature = "http_client"))]

use bytes::{Buf, Bytes};
use futures_util::StreamExt;
use product_os_request::{
    http_client::HttpClient, Http3Error, HttpTransportPolicy, ProductOSRequestError,
    ProductOSRequester,
};
use product_os_security::certificates::{Certificates, CertificatesFormat};
use std::{
    net::SocketAddr,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
    time::Duration,
};
use tokio::task::JoinHandle;

struct Fixture {
    address: SocketAddr,
    root: Vec<u8>,
    endpoint: quinn::Endpoint,
    task: JoinHandle<()>,
    tcp_task: JoinHandle<()>,
    requests: Arc<AtomicUsize>,
    tcp_requests: Arc<AtomicUsize>,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        self.endpoint.close(0u32.into(), b"test complete");
        self.task.abort();
        self.tcp_task.abort();
    }
}

impl Fixture {
    async fn new(extended_connect: bool) -> Self {
        Self::with_profile(
            extended_connect,
            product_os_request::TlsProfile::Quantum,
        )
        .await
    }

    async fn with_profile(extended_connect: bool, profile: product_os_request::TlsProfile) -> Self {
        use product_os_request::TlsProfile;
        let (root, private, provider) = match profile {
            TlsProfile::Quantum => {
                let cert = Certificates::new_self_signed(
                    vec![],
                    Some(vec!["localhost".into()]),
                    None,
                    None,
                    None,
                    Some(CertificatesFormat::Der),
                );
                (
                    cert.certificates[0].clone(),
                    cert.private,
                    product_os_security::quantum_tls_provider(),
                )
            }
            TlsProfile::PublicCa => {
                let cert = rcgen::generate_simple_self_signed(vec!["localhost".into()]).unwrap();
                (
                    cert.cert.der().to_vec(),
                    cert.signing_key.serialize_der(),
                    product_os_security::quantum_tls_public_ca_provider(),
                )
            }
            #[cfg(feature = "classical_tls")]
            TlsProfile::Classical => {
                let cert = rcgen::generate_simple_self_signed(vec!["localhost".into()]).unwrap();
                (
                    cert.cert.der().to_vec(),
                    cert.signing_key.serialize_der(),
                    product_os_security::classical_tls::classical_tls_provider(),
                )
            }
            #[cfg(feature = "mailbox_public_acme_tls")]
            TlsProfile::MailboxPublicAcme => {
                let key = rcgen::KeyPair::generate_for(&rcgen::PKCS_ECDSA_P256_SHA256).unwrap();
                let cert = rcgen::CertificateParams::new(vec!["localhost".into()])
                    .unwrap()
                    .self_signed(&key)
                    .unwrap();
                (
                    cert.der().to_vec(),
                    key.serialize_der(),
                    product_os_security::quantum_tls::mailbox_public_acme_tls_provider(),
                )
            }
        };
        let tls = rustls::ServerConfig::builder_with_provider(Arc::new(provider))
            .with_protocol_versions(&[&rustls::version::TLS13])
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(
                vec![root.clone().into()],
                rustls::pki_types::PrivatePkcs8KeyDer::from(private).into(),
            )
            .unwrap();

        let tcp = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = tcp.local_addr().unwrap();
        let mut quic_tls = tls.clone();
        quic_tls.alpn_protocols = vec![b"h3".to_vec()];
        let crypto = quinn::crypto::rustls::QuicServerConfig::try_from(quic_tls).unwrap();
        let server = quinn::ServerConfig::with_crypto(Arc::new(crypto));
        let endpoint = quinn::Endpoint::server(server, address).unwrap();
        let accept = endpoint.clone();
        let requests = Arc::new(AtomicUsize::new(0));
        let count = requests.clone();
        let task = tokio::spawn(async move {
            while let Some(incoming) = accept.accept().await {
                let count = count.clone();
                tokio::spawn(async move {
                    let Ok(connection) = incoming.await else {
                        return;
                    };
                    let mut builder = h3::server::builder();
                    builder.enable_extended_connect(extended_connect);
                    let Ok(mut h3) = builder.build(h3_quinn::Connection::new(connection)).await
                    else {
                        return;
                    };
                    while let Ok(Some(resolver)) = h3.accept().await {
                        let count = count.clone();
                        tokio::spawn(async move {
                            let Ok((request, mut stream)) = resolver.resolve_request().await else {
                                return;
                            };
                            count.fetch_add(1, Ordering::SeqCst);
                            let path = request.uri().path();
                            if path == "/socket" {
                                let response = hyper::Response::builder()
                                    .status(200)
                                    .header("sec-websocket-protocol", "chat")
                                    .body(())
                                    .unwrap();
                                stream.send_response(response).await.unwrap();
                                let mut frame = Vec::new();
                                while frame.len() < 6
                                    || frame.len() < 6 + (frame[1] & 0x7f) as usize
                                {
                                    let Ok(Some(mut data)) = stream.recv_data().await else {
                                        return;
                                    };
                                    let len = data.remaining();
                                    frame.extend_from_slice(&data.copy_to_bytes(len));
                                }
                                let size = (frame[1] & 0x7f) as usize;
                                let mask = [frame[2], frame[3], frame[4], frame[5]];
                                let payload: Vec<u8> = frame[6..6 + size]
                                    .iter()
                                    .enumerate()
                                    .map(|(i, b)| b ^ mask[i % 4])
                                    .collect();
                                let mut reply = vec![frame[0], size as u8];
                                reply.extend(payload);
                                stream.send_data(Bytes::from(reply)).await.unwrap();
                                // Keep the stream open for the client's close frame.
                                if let Ok(Some(_)) = stream.recv_data().await {
                                    let _ = stream.send_data(Bytes::from_static(b"\x88\x00")).await;
                                }
                                let _ = stream.finish().await;
                                return;
                            }
                            if path == "/redirect" {
                                stream
                                    .send_response(
                                        hyper::Response::builder()
                                            .status(307)
                                            .header("location", "/echo")
                                            .body(())
                                            .unwrap(),
                                    )
                                    .await
                                    .unwrap();
                                stream.finish().await.unwrap();
                                return;
                            }
                            if path == "/events" {
                                stream
                                    .send_response(
                                        hyper::Response::builder()
                                            .status(200)
                                            .header("content-type", "text/event-stream")
                                            .body(())
                                            .unwrap(),
                                    )
                                    .await
                                    .unwrap();
                                stream
                                    .send_data(Bytes::from_static(b"id: 7\ndata: hello\n\n"))
                                    .await
                                    .unwrap();
                                stream.finish().await.unwrap();
                                return;
                            }
                            if path == "/trailers" {
                                stream
                                    .send_response(hyper::Response::new(()))
                                    .await
                                    .unwrap();
                                stream.send_data(Bytes::from_static(b"body")).await.unwrap();
                                let mut trailers = hyper::HeaderMap::new();
                                trailers.insert("x-check", "complete".parse().unwrap());
                                stream.send_trailers(trailers).await.unwrap();
                                stream.finish().await.unwrap();
                                return;
                            }
                            let mut body = Vec::new();
                            while let Ok(Some(mut data)) = stream.recv_data().await {
                                let len = data.remaining();
                                body.extend_from_slice(&data.copy_to_bytes(len));
                            }
                            let response = hyper::Response::builder()
                                .status(200)
                                .header("x-multi", "one")
                                .header("x-multi", "two")
                                .body(())
                                .unwrap();
                            stream.send_response(response).await.unwrap();
                            if body.is_empty() {
                                body.extend_from_slice(b"hello");
                            }
                            stream.send_data(Bytes::from(body)).await.unwrap();
                            stream.finish().await.unwrap();
                        });
                    }
                });
            }
        });
        let acceptor = tokio_rustls::TlsAcceptor::from(Arc::new(tls));
        let tcp_requests = Arc::new(AtomicUsize::new(0));
        let tcp_count = tcp_requests.clone();
        let tcp_task = tokio::spawn(async move {
            loop {
                let Ok((stream, _)) = tcp.accept().await else {
                    break;
                };
                let acceptor = acceptor.clone();
                let count = tcp_count.clone();
                tokio::spawn(async move {
                    let Ok(stream) = acceptor.accept(stream).await else {
                        return;
                    };
                    let service = hyper::service::service_fn(move |_| {
                        count.fetch_add(1, Ordering::SeqCst);
                        async move {
                            Ok::<_, std::convert::Infallible>(
                                hyper::Response::builder()
                                    .header("alt-svc", format!("h3=\":{}\"; ma=60", address.port()))
                                    .body(http_body_util::Full::new(Bytes::from_static(b"tcp")))
                                    .unwrap(),
                            )
                        }
                    });
                    let _ = hyper::server::conn::http1::Builder::new()
                        .serve_connection(hyper_util::rt::TokioIo::new(stream), service)
                        .await;
                });
            }
        });
        Self {
            address,
            root,
            endpoint,
            task,
            tcp_task,
            requests,
            tcp_requests,
        }
    }

    fn url(&self, path: &str) -> String {
        format!("https://localhost:{}{path}", self.address.port())
    }

    fn builder(&self) -> product_os_request::http_client::HttpClientBuilder {
        HttpClient::builder()
            .custom_roots_only()
            .add_root_certificate(self.root.clone())
            .connect_timeout(Duration::from_secs(3))
            .timeout(Duration::from_secs(5))
    }
}

#[tokio::test]
async fn required_streams_redirects_and_reuses() {
    let fixture = Fixture::new(true).await;
    let client = fixture
        .builder()
        .transport_policy(HttpTransportPolicy::Http3Required)
        .http3_endpoint(&fixture.url("/"), fixture.address)
        .build()
        .unwrap();
    let response = client
        .post(fixture.url("/redirect"))
        .body("payload")
        .send()
        .await
        .unwrap();
    assert_eq!(
        response.version(),
        Some(product_os_request::Version::HTTP_3)
    );
    assert_eq!(response.headers().get_all("x-multi").iter().count(), 2);
    assert_eq!(response.text().await.unwrap(), "payload");
    let mut response = client.get(fixture.url("/hello")).send().await.unwrap();
    assert_eq!(
        response.version(),
        Some(product_os_request::Version::HTTP_3)
    );
    assert_eq!(response.chunk().await.unwrap().unwrap(), "hello");
    assert!(response.chunk().await.unwrap().is_none());
    assert_eq!(fixture.requests.load(Ordering::SeqCst), 3);
}

#[cfg(feature = "blocking_client")]
#[tokio::test]
async fn blocking_client_reads_http3_stream() {
    let fixture = Fixture::new(true).await;
    let origin = fixture.url("/");
    let url = fixture.url("/hello");
    let address = fixture.address;
    let root = fixture.root.clone();
    tokio::task::spawn_blocking(move || {
        use product_os_request::blocking_client::Client;
        use std::io::Read;

        let client = Client::builder()
            .transport_policy(HttpTransportPolicy::Http3Required)
            .http3_endpoint(&origin, address)
            .add_root_certificate(root)
            .build()
            .unwrap();
        let mut response = client.get(url).send().unwrap();
        assert_eq!(
            response.version(),
            Some(product_os_request::Version::HTTP_3)
        );
        let mut body = String::new();
        response.read_to_string(&mut body).unwrap();
        assert_eq!(body, "hello");
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn discovery_fallback_and_security() {
    let fixture = Fixture::new(true).await;
    let preferred = fixture
        .builder()
        .transport_policy(HttpTransportPolicy::Http3Preferred)
        .build()
        .unwrap();
    let first = preferred.get(fixture.url("/hello")).send().await.unwrap();
    assert_eq!(first.version(), Some(product_os_request::Version::HTTP_11));
    assert_eq!(first.text().await.unwrap(), "tcp");
    let second = preferred.get(fixture.url("/hello")).send().await.unwrap();
    assert_eq!(second.version(), Some(product_os_request::Version::HTTP_3));
    assert_eq!(second.text().await.unwrap(), "hello");

    let untrusted = HttpClient::builder()
        .transport_policy(HttpTransportPolicy::Http3Required)
        .http3_endpoint(&fixture.url("/"), fixture.address)
        .build()
        .unwrap();
    assert!(untrusted.get(fixture.url("/hello")).send().await.is_err());
    let plain = fixture
        .builder()
        .https_only(false)
        .transport_policy(HttpTransportPolicy::Http3Required)
        .build()
        .unwrap();
    assert!(matches!(
        plain.get("http://localhost/").send().await,
        Err(product_os_request::http_client::HttpError::Request(
            ProductOSRequestError::Http3(Http3Error::UnsupportedRoute)
        ))
    ));
}

#[cfg(feature = "sse")]
#[tokio::test]
async fn sse_over_http3() {
    use product_os_request::sse::SseOptions;
    let fixture = Fixture::new(true).await;
    let client = fixture
        .builder()
        .transport_policy(HttpTransportPolicy::Http3Required)
        .http3_endpoint(&fixture.url("/"), fixture.address)
        .build()
        .unwrap();
    let response = client.get(fixture.url("/events")).send().await.unwrap();
    assert_eq!(
        response.version(),
        Some(product_os_request::Version::HTTP_3)
    );
    let mut events =
        product_os_request::sse::SseStream::from_response(response, SseOptions::default()).unwrap();
    let event = events.next().await.unwrap().unwrap();
    assert_eq!(event.data, "hello");
    assert_eq!(event.last_event_id, "7");
}

#[cfg(feature = "websocket")]
#[tokio::test]
async fn websocket_extended_connect_over_http3() {
    use product_os_request::websocket::{connect_websocket, Message, WebSocketOptions};
    let fixture = Fixture::new(true).await;
    let mut requester = ProductOSRequester::new();
    requester.add_trusted_certificate_der(fixture.root.clone());
    requester.set_transport_policy(HttpTransportPolicy::Http3Required);
    requester
        .set_http3_endpoint(&fixture.url("/"), fixture.address)
        .unwrap();
    let mut options = WebSocketOptions::default();
    options.subprotocols.push("chat".into());
    let (mut socket, meta) = connect_websocket(
        &format!("wss://localhost:{}/socket", fixture.address.port()),
        &requester,
        options,
    )
    .await
    .unwrap();
    assert_eq!(meta.http_version, product_os_request::Version::HTTP_3);
    assert_eq!(meta.subprotocol.as_deref(), Some("chat"));
    socket.send(Message::text("hello")).await.unwrap();
    assert_eq!(socket.recv().await.unwrap(), Some(Message::text("hello")));
    socket.close(None).await.unwrap();
}

#[cfg(feature = "websocket")]
#[tokio::test]
async fn managed_websocket_reuses_discovered_http3_origin() {
    use product_os_request::websocket::{Message, WebSocketOptions};
    let fixture = Fixture::new(true).await;
    let client = fixture
        .builder()
        .transport_policy(HttpTransportPolicy::Http3Preferred)
        .build()
        .unwrap();
    let first = client.get(fixture.url("/hello")).send().await.unwrap();
    assert_eq!(first.text().await.unwrap(), "tcp");
    let mut options = WebSocketOptions::default();
    options.subprotocols.push("chat".into());
    let (mut socket, metadata) = client
        .connect_websocket(
            &format!("wss://localhost:{}/socket", fixture.address.port()),
            options,
        )
        .await
        .unwrap();
    assert_eq!(metadata.http_version, product_os_request::Version::HTTP_3);
    socket.send(Message::text("hello")).await.unwrap();
    assert_eq!(socket.recv().await.unwrap(), Some(Message::text("hello")));
    socket.close(None).await.unwrap();
}

#[tokio::test]
async fn socks5_udp_tunnel_routes_quic() {
    use product_os_request::{Http3ProxyMode, Protocol};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let fixture = Fixture::new(true).await;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let proxy = listener.local_addr().unwrap();
    let target = fixture.address;
    let task = tokio::spawn(async move {
        let (mut tcp, _) = listener.accept().await.unwrap();
        let mut greeting = [0; 3];
        tcp.read_exact(&mut greeting).await.unwrap();
        assert_eq!(greeting, [5, 1, 0]);
        tcp.write_all(&[5, 0]).await.unwrap();
        let mut associate = [0; 10];
        tcp.read_exact(&mut associate).await.unwrap();
        assert_eq!(&associate[..4], &[5, 3, 0, 1]);
        let relay = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let relay_addr = relay.local_addr().unwrap();
        let mut reply = vec![5, 0, 0, 1, 127, 0, 0, 1];
        reply.extend_from_slice(&relay_addr.port().to_be_bytes());
        tcp.write_all(&reply).await.unwrap();
        let upstream = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
        upstream.connect(target).await.unwrap();
        let mut wire = vec![0; 65536];
        let mut data = vec![0; 65536];
        let mut client = None;
        loop {
            tokio::select! {
                received = relay.recv_from(&mut wire) => {
                    let (n, from) = received.unwrap();
                    client = Some(from);
                    assert_eq!(&wire[..4], &[0, 0, 0, 3]);
                    let offset = 5 + usize::from(wire[4]) + 2;
                    assert_eq!(&wire[5..5+usize::from(wire[4])], b"localhost");
                    upstream.send(&wire[offset..n]).await.unwrap();
                }
                received = upstream.recv(&mut data) => {
                    let n = received.unwrap();
                    let mut reply = vec![0, 0, 0, 1, 127, 0, 0, 1];
                    reply.extend_from_slice(&target.port().to_be_bytes());
                    reply.extend_from_slice(&data[..n]);
                    relay.send_to(&reply, client.unwrap()).await.unwrap();
                }
                _ = tcp.read_u8() => break,
            }
        }
    });
    let client = fixture
        .builder()
        .transport_policy(HttpTransportPolicy::Http3Required)
        .proxy(Protocol::SOCKS5, proxy.to_string())
        .http3_proxy_mode(Http3ProxyMode::Socks5Udp)
        .build()
        .unwrap();
    let response = client.get(fixture.url("/hello")).send().await.unwrap();
    assert_eq!(
        response.version(),
        Some(product_os_request::Version::HTTP_3)
    );
    assert_eq!(response.text().await.unwrap(), "hello");
    task.abort();
}

#[tokio::test]
async fn connect_udp_over_https_h2_routes_quic() {
    use bytes::BytesMut;
    use product_os_request::{Http3ProxyMode, Protocol};
    let fixture = Fixture::new(true).await;
    let cert = Certificates::new_self_signed(
        vec![],
        Some(vec!["localhost".into()]),
        None,
        None,
        None,
        Some(CertificatesFormat::Der),
    );
    let root = cert.certificates[0].clone();
    let mut tls = rustls::ServerConfig::builder_with_provider(Arc::new(
        product_os_security::quantum_tls_provider(),
    ))
    .with_protocol_versions(&[&rustls::version::TLS13])
    .unwrap()
    .with_no_client_auth()
    .with_single_cert(
        vec![root.clone().into()],
        rustls::pki_types::PrivatePkcs8KeyDer::from(cert.private).into(),
    )
    .unwrap();
    tls.alpn_protocols = vec![b"h2".to_vec()];
    let acceptor = tokio_rustls::TlsAcceptor::from(Arc::new(tls));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let proxy = listener.local_addr().unwrap();
    let target = fixture.address;
    let task = tokio::spawn(async move {
        let (tcp, _) = listener.accept().await.unwrap();
        let tls = acceptor.accept(tcp).await.unwrap();
        let mut builder = h2::server::Builder::new();
        builder.enable_connect_protocol();
        let mut conn = builder.handshake::<_, Bytes>(tls).await.unwrap();
        while let Some(request) = conn.accept().await {
            let (request, mut respond) = request.unwrap();
            assert_eq!(request.method(), "CONNECT");
            assert_eq!(
                request
                    .extensions()
                    .get::<h2::ext::Protocol>()
                    .unwrap()
                    .as_str(),
                "connect-udp"
            );
            assert!(request.uri().path().contains("localhost"));
            let mut recv = request.into_body();
            let response = hyper::Response::builder()
                .status(200)
                .header("capsule-protocol", "?1")
                .body(())
                .unwrap();
            let mut send = respond.send_response(response, false).unwrap();
            tokio::spawn(async move {
                let udp = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
                udp.connect(target).await.unwrap();
                let mut buffer = BytesMut::new();
                let mut datagram = vec![0; 65536];
                loop {
                    tokio::select! {
                        frame = recv.data() => {
                            let Some(Ok(frame)) = frame else { break };
                            let len = frame.len();
                            buffer.extend_from_slice(&frame);
                            recv.flow_control().release_capacity(len).unwrap();
                            loop {
                                if buffer.len() < 3 { break; }
                                let (size, header) = if buffer[1] & 0xc0 == 0 {
                                    (usize::from(buffer[1]), 2)
                                } else if buffer.len() >= 4 && buffer[1] & 0xc0 == 0x40 {
                                    (usize::from(u16::from_be_bytes([buffer[1], buffer[2]]) & 0x3fff), 3)
                                } else { break };
                                if buffer.len() < header + size { break; }
                                let packet = buffer.split_to(header + size);
                                assert_eq!(packet[0], 0);
                                assert_eq!(packet[header], 0);
                                udp.send(&packet[header+1..]).await.unwrap();
                            }
                        }
                        received = udp.recv(&mut datagram) => {
                            let n = received.unwrap();
                            let size = n + 1;
                            let mut capsule = vec![0];
                            if size < 64 { capsule.push(size as u8); }
                            else { capsule.extend_from_slice(&((size as u16) | 0x4000).to_be_bytes()); }
                            capsule.push(0);
                            capsule.extend_from_slice(&datagram[..n]);
                            if send.send_data(Bytes::from(capsule), false).is_err() { break; }
                        }
                    }
                }
            });
        }
    });
    let template = format!(
        "https://localhost:{}/.well-known/masque/udp/{{target_host}}/{{target_port}}/",
        proxy.port()
    );
    let client = fixture
        .builder()
        .add_root_certificate(root)
        .transport_policy(HttpTransportPolicy::Http3Required)
        .proxy(Protocol::HTTPS, format!("localhost:{}", proxy.port()))
        .http3_proxy_mode(Http3ProxyMode::ConnectUdp {
            uri_template: template,
        })
        .build()
        .unwrap();
    let response = client.get(fixture.url("/hello")).send().await.unwrap();
    assert_eq!(
        response.version(),
        Some(product_os_request::Version::HTTP_3)
    );
    assert_eq!(response.text().await.unwrap(), "hello");
    task.abort();
}

#[tokio::test]
async fn blackholed_udp_falls_back_before_sending_once() {
    let fixture = Fixture::new(true).await;
    let blackhole = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let client = fixture
        .builder()
        .connect_timeout(Duration::from_millis(150))
        .transport_policy(HttpTransportPolicy::Http3Preferred)
        .http3_endpoint(&fixture.url("/"), blackhole.local_addr().unwrap())
        .build()
        .unwrap();
    let response = client
        .post(fixture.url("/hello"))
        .body("one submission")
        .send()
        .await
        .unwrap();
    assert_eq!(
        response.version(),
        Some(product_os_request::Version::HTTP_11)
    );
    assert_eq!(response.text().await.unwrap(), "tcp");
    assert_eq!(fixture.tcp_requests.load(Ordering::SeqCst), 1);
    assert_eq!(fixture.requests.load(Ordering::SeqCst), 0);

    let required = fixture
        .builder()
        .connect_timeout(Duration::from_millis(150))
        .transport_policy(HttpTransportPolicy::Http3Required)
        .http3_endpoint(&fixture.url("/"), blackhole.local_addr().unwrap())
        .build()
        .unwrap();
    assert!(required.get(fixture.url("/hello")).send().await.is_err());
    assert_eq!(fixture.tcp_requests.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn configured_tls_profiles_and_hostname_verification() {
    use product_os_request::TlsProfile;
    let profiles = [
        TlsProfile::Quantum,
        TlsProfile::PublicCa,
        #[cfg(feature = "classical_tls")]
        TlsProfile::Classical,
        #[cfg(feature = "mailbox_public_acme_tls")]
        TlsProfile::MailboxPublicAcme,
    ];
    for profile in profiles {
        let fixture = Fixture::with_profile(true, profile).await;
        let client = fixture
            .builder()
            .tls_profile(profile)
            .transport_policy(HttpTransportPolicy::Http3Required)
            .http3_endpoint(&fixture.url("/"), fixture.address)
            .build()
            .unwrap();
        let response = client
            .get(fixture.url("/hello"))
            .send()
            .await
            .unwrap_or_else(|error| panic!("{profile:?}: {error:?}"));
        assert_eq!(
            response.version(),
            Some(product_os_request::Version::HTTP_3)
        );
        assert_eq!(response.text().await.unwrap(), "hello");
        let wrong = format!("https://wrong.example:{}/", fixture.address.port());
        let bad = fixture
            .builder()
            .tls_profile(profile)
            .transport_policy(HttpTransportPolicy::Http3Preferred)
            .http3_endpoint(&wrong, fixture.address)
            .build()
            .unwrap();
        let error = bad.get(&wrong).send().await.unwrap_err();
        assert!(
            matches!(
                error,
                product_os_request::http_client::HttpError::Request(ProductOSRequestError::Tls(_))
            ),
            "{error:?}"
        );
    }
}

#[tokio::test]
async fn required_proxy_without_udp_mode_fails_closed() {
    let fixture = Fixture::new(true).await;
    let client = fixture
        .builder()
        .transport_policy(HttpTransportPolicy::Http3Required)
        .proxy(product_os_request::Protocol::SOCKS5, "127.0.0.1:9".into())
        .http3_endpoint(&fixture.url("/"), fixture.address)
        .build()
        .unwrap();
    assert!(matches!(
        client.get(fixture.url("/hello")).send().await,
        Err(product_os_request::http_client::HttpError::Request(
            ProductOSRequestError::Http3(Http3Error::UnsupportedRoute)
        ))
    ));
    assert_eq!(fixture.requests.load(Ordering::SeqCst), 0);
}

#[cfg(feature = "websocket")]
#[tokio::test]
async fn websocket_requires_peer_extended_connect_setting() {
    use product_os_request::websocket::{connect_websocket, WebSocketError, WebSocketOptions};
    let fixture = Fixture::new(false).await;
    let mut requester = ProductOSRequester::new();
    requester.add_trusted_certificate_der(fixture.root.clone());
    requester.set_transport_policy(HttpTransportPolicy::Http3Required);
    requester
        .set_http3_endpoint(&fixture.url("/"), fixture.address)
        .unwrap();
    let options = WebSocketOptions {
        handshake_timeout: Duration::from_millis(100),
        ..WebSocketOptions::default()
    };
    assert!(matches!(
        connect_websocket(
            &format!("wss://localhost:{}/socket", fixture.address.port()),
            &requester,
            options
        )
        .await,
        Err(WebSocketError::UnsupportedTransport)
    ));
    assert_eq!(fixture.requests.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn response_trailers_are_available_after_eof() {
    let fixture = Fixture::new(true).await;
    let client = fixture
        .builder()
        .transport_policy(HttpTransportPolicy::Http3Required)
        .http3_endpoint(&fixture.url("/"), fixture.address)
        .build()
        .unwrap();
    let response = client.get(fixture.url("/trailers")).send().await.unwrap();
    let trailers = response.trailers().unwrap();
    assert!(!trailers.is_complete());
    assert_eq!(response.text().await.unwrap(), "body");
    assert!(trailers.is_complete());
    assert_eq!(trailers.get().unwrap()["x-check"], "complete");
}
