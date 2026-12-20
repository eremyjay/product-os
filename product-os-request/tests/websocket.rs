#![cfg(feature = "websocket")]

use futures_util::{SinkExt, StreamExt};
use product_os_request::{
    websocket::{connect_websocket, Message, WebSocketError, WebSocketOptions},
    ProductOSRequester, Protocol,
};
use product_os_security::certificates::{Certificates, CertificatesFormat};
use std::{sync::Arc, time::Duration};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    time::{sleep, timeout},
};
use tokio_tungstenite::tungstenite::{
    handshake::server::{Request, Response},
    protocol::frame::{
        coding::{Data, OpCode},
        Frame,
    },
};

async fn bind_listener() -> TcpListener {
    TcpListener::bind("127.0.0.1:0").await.unwrap()
}

fn plain() -> ProductOSRequester {
    let mut requester = ProductOSRequester::new();
    requester.force_secure(false);
    requester
}

async fn headers<S: AsyncRead + Unpin>(stream: &mut S) -> String {
    let mut bytes = Vec::new();
    while !bytes.ends_with(b"\r\n\r\n") && bytes.len() < 16384 {
        bytes.push(stream.read_u8().await.unwrap());
    }
    String::from_utf8(bytes).unwrap()
}

#[tokio::test]
async fn secure_policy_and_invalid_options_are_rejected_before_connecting() {
    let requester = ProductOSRequester::new();
    for url in [
        "ws://localhost/",
        "https://localhost/",
        "wss://user:pass@localhost/",
        "wss://localhost/#fragment",
    ] {
        let result = connect_websocket(url, &requester, WebSocketOptions::default()).await;
        assert!(matches!(
            result,
            Err(WebSocketError::SecureRequired | WebSocketError::InvalidUrl)
        ));
    }
    let mut options = WebSocketOptions::default();
    options.subprotocols = vec!["invalid token".into()];
    assert!(matches!(
        connect_websocket("wss://localhost/", &requester, options).await,
        Err(WebSocketError::InvalidOptions)
    ));
    let mut options = WebSocketOptions::default();
    options
        .headers
        .insert("sec-websocket-key", "bad".parse().unwrap());
    assert!(matches!(
        connect_websocket("wss://localhost/", &requester, options).await,
        Err(WebSocketError::InvalidHeader)
    ));
}

#[tokio::test]
async fn ws_negotiation_messages_fragmentation_and_close() {
    let listener = bind_listener().await;
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let (stream, _) = listener.accept().await.unwrap();
        let mut socket = tokio_tungstenite::accept_hdr_async(
            stream,
            |request: &Request, mut response: Response| {
                assert_eq!(request.headers()["origin"], "https://example.test");
                assert_eq!(request.headers()["cookie"], "session=abc");
                assert!(!request.headers().contains_key("traceparent"));
                response
                    .headers_mut()
                    .insert("sec-websocket-protocol", "chat".parse().unwrap());
                Ok(response)
            },
        )
        .await
        .unwrap();
        assert_eq!(
            socket.next().await.unwrap().unwrap(),
            Message::text("hello")
        );
        socket.send(Message::binary(vec![1, 2, 3])).await.unwrap();
        socket
            .send(Message::Frame(Frame::message(
                "frag",
                OpCode::Data(Data::Text),
                false,
            )))
            .await
            .unwrap();
        socket
            .send(Message::Frame(Frame::message(
                "mented",
                OpCode::Data(Data::Continue),
                true,
            )))
            .await
            .unwrap();
        socket.send(Message::Ping(vec![7].into())).await.unwrap();
        assert_eq!(
            socket.next().await.unwrap().unwrap(),
            Message::Pong(vec![7].into())
        );
        socket.send(Message::Pong(vec![8].into())).await.unwrap();
        assert!(matches!(
            socket.next().await.unwrap().unwrap(),
            Message::Close(_)
        ));
        let _ = socket.flush().await;
    });
    let mut options = WebSocketOptions::default();
    options.origin = Some("https://example.test".into());
    options.subprotocols = vec!["chat".into()];
    options
        .headers
        .insert("cookie", "session=abc".parse().unwrap());
    options
        .headers
        .insert("traceparent", "untrusted".parse().unwrap());
    let (mut socket, meta) = connect_websocket(&format!("ws://{address}/chat"), &plain(), options)
        .await
        .unwrap();
    assert_eq!(meta.subprotocol.as_deref(), Some("chat"));
    socket.send(Message::text("hello")).await.unwrap();
    assert_eq!(
        socket.recv().await.unwrap(),
        Some(Message::binary(vec![1, 2, 3]))
    );
    assert_eq!(
        socket.recv().await.unwrap(),
        Some(Message::text("fragmented"))
    );
    assert_eq!(
        socket.recv().await.unwrap(),
        Some(Message::Ping(vec![7].into()))
    );
    assert_eq!(
        socket.recv().await.unwrap(),
        Some(Message::Pong(vec![8].into()))
    );
    socket.close(None).await.unwrap();
    assert!(socket.recv().await.unwrap().is_none());
    server.await.unwrap();
}

#[tokio::test]
async fn trusted_and_untrusted_quantum_wss() {
    let cert = Certificates::new_self_signed(
        vec![],
        Some(vec!["localhost".into()]),
        None,
        None,
        None,
        Some(CertificatesFormat::Der),
    );
    let root = cert.certificates[0].clone();
    let tls = rustls::ServerConfig::builder_with_provider(Arc::new(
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
    let listener = bind_listener().await;
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let acceptor = tokio_rustls::TlsAcceptor::from(Arc::new(tls));
        for _ in 0..2 {
            let (stream, _) = listener.accept().await.unwrap();
            if let Ok(stream) = acceptor.accept(stream).await {
                assert_eq!(
                    stream
                        .get_ref()
                        .1
                        .negotiated_key_exchange_group()
                        .unwrap()
                        .name(),
                    rustls::NamedGroup::X25519MLKEM768
                );
                let mut socket = tokio_tungstenite::accept_async(stream).await.unwrap();
                socket.send(Message::text("secure")).await.unwrap();
                let _ = socket.next().await;
                let _ = socket.flush().await;
            }
        }
    });
    let url = format!("wss://localhost:{}/", address.port());
    let untrusted = connect_websocket(
        &url,
        &ProductOSRequester::new(),
        WebSocketOptions::default(),
    )
    .await;
    assert!(matches!(untrusted, Err(WebSocketError::Tls)));
    let mut trusted = ProductOSRequester::new();
    trusted.add_trusted_certificate_der(root);
    let (mut socket, _) = connect_websocket(&url, &trusted, WebSocketOptions::default())
        .await
        .unwrap();
    assert_eq!(socket.recv().await.unwrap(), Some(Message::text("secure")));
    socket.close(None).await.unwrap();
    server.await.unwrap();
}

#[tokio::test]
async fn explicit_http_proxy_tunnels_cleartext_websocket() {
    let origin = bind_listener().await;
    let origin_addr = origin.local_addr().unwrap();
    let proxy = bind_listener().await;
    let proxy_addr = proxy.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let (stream, _) = origin.accept().await.unwrap();
        let mut ws = tokio_tungstenite::accept_async(stream).await.unwrap();
        ws.send(Message::text("through proxy")).await.unwrap();
    });
    let proxy_task = tokio::spawn(async move {
        let (mut client, _) = proxy.accept().await.unwrap();
        let head = headers(&mut client).await;
        assert!(head.starts_with(&format!("CONNECT {origin_addr} HTTP/1.1")));
        assert!(head
            .to_ascii_lowercase()
            .contains("proxy-authorization: basic "));
        let mut upstream = TcpStream::connect(origin_addr).await.unwrap();
        client
            .write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n")
            .await
            .unwrap();
        let _ = tokio::io::copy_bidirectional(&mut client, &mut upstream).await;
    });
    let mut requester = plain();
    requester.set_proxy(Some((
        Protocol::HTTP,
        format!("http://user:pass@{proxy_addr}"),
    )));
    let (mut ws, _) = connect_websocket(
        &format!("ws://{origin_addr}/"),
        &requester,
        WebSocketOptions::default(),
    )
    .await
    .unwrap();
    assert_eq!(
        ws.recv().await.unwrap(),
        Some(Message::text("through proxy"))
    );
    drop(ws);
    server.await.unwrap();
    proxy_task.await.unwrap();
}

#[tokio::test]
async fn redirects_invalid_upgrades_and_unrequested_protocols_fail() {
    for (response, expected) in [
        ("HTTP/1.1 302 Found\r\nLocation: ws://elsewhere.invalid/\r\nContent-Length: 0\r\n\r\n", WebSocketError::HandshakeStatus(302)),
        ("HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: invalid\r\n\r\n", WebSocketError::Protocol),
    ] {
        let listener = bind_listener().await;
        let address = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let head = headers(&mut stream).await;
            assert!(head.contains("authorization: Bearer secret") || head.contains("authorization: bearer secret"));
            stream.write_all(response.as_bytes()).await.unwrap();
        });
        let mut options = WebSocketOptions::default();
        options.headers.insert("authorization", "Bearer secret".parse().unwrap());
        let result = connect_websocket(&format!("ws://{address}/"), &plain(), options).await;
        assert!(matches!(result, Err(error) if error == expected));
        server.await.unwrap();
    }
    let listener = bind_listener().await;
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let (stream, _) = listener.accept().await.unwrap();
        let _ =
            tokio_tungstenite::accept_hdr_async(stream, |_: &Request, mut response: Response| {
                response
                    .headers_mut()
                    .insert("sec-websocket-protocol", "other".parse().unwrap());
                Ok(response)
            })
            .await;
    });
    let mut options = WebSocketOptions::default();
    options.subprotocols = vec!["chat".into()];
    let result = connect_websocket(&format!("ws://{address}/"), &plain(), options).await;
    assert!(matches!(result, Err(WebSocketError::Subprotocol)));
    server.await.unwrap();
}

#[tokio::test]
async fn limits_timeout_heartbeat_and_abrupt_disconnect() {
    let slow = bind_listener().await;
    let address = slow.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let (_stream, _) = slow.accept().await.unwrap();
        sleep(Duration::from_secs(1)).await;
    });
    let options = WebSocketOptions {
        handshake_timeout: Duration::from_millis(30),
        ..Default::default()
    };
    let result = connect_websocket(&format!("ws://{address}/"), &plain(), options).await;
    assert!(matches!(result, Err(WebSocketError::HandshakeTimeout)));
    server.abort();

    let listener = bind_listener().await;
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let (stream, _) = listener.accept().await.unwrap();
        let mut ws = tokio_tungstenite::accept_async(stream).await.unwrap();
        assert!(matches!(
            ws.next().await.unwrap().unwrap(),
            Message::Ping(_)
        ));
        ws.send(Message::binary(vec![0; 64])).await.unwrap();
    });
    let options = WebSocketOptions {
        max_message_size: 16,
        max_frame_size: 32,
        heartbeat: Some(Duration::from_millis(20)),
        ..Default::default()
    };
    let (mut ws, _) = connect_websocket(&format!("ws://{address}/"), &plain(), options)
        .await
        .unwrap();
    assert!(matches!(
        timeout(Duration::from_secs(2), ws.recv()).await.unwrap(),
        Err(WebSocketError::Capacity)
    ));
    server.await.unwrap();

    let listener = bind_listener().await;
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let (stream, _) = listener.accept().await.unwrap();
        let _ws = tokio_tungstenite::accept_async(stream).await.unwrap();
    });
    let (mut ws, _) = connect_websocket(&format!("ws://{address}/"), &plain(), Default::default())
        .await
        .unwrap();
    assert!(matches!(
        ws.recv().await,
        Err(WebSocketError::Protocol | WebSocketError::Io)
    ));
    server.await.unwrap();
}

#[tokio::test]
async fn close_timeout_and_cancelled_receive() {
    let listener = bind_listener().await;
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let (stream, _) = listener.accept().await.unwrap();
        let _ws = tokio_tungstenite::accept_async(stream).await.unwrap();
        sleep(Duration::from_secs(1)).await;
    });
    let options = WebSocketOptions {
        close_timeout: Duration::from_millis(30),
        ..Default::default()
    };
    let (mut ws, _) = connect_websocket(&format!("ws://{address}/"), &plain(), options)
        .await
        .unwrap();
    assert!(timeout(Duration::from_millis(20), ws.recv()).await.is_err());
    assert_eq!(ws.close(None).await, Err(WebSocketError::CloseTimeout));
    assert_eq!(
        ws.send(Message::text("after close")).await,
        Err(WebSocketError::Closed)
    );
    server.abort();
}

#[tokio::test]
async fn wss_through_connect_proxy_and_dns_pin() {
    let cert = Certificates::new_self_signed(
        vec![],
        Some(vec!["localhost".into()]),
        None,
        None,
        None,
        Some(CertificatesFormat::Der),
    );
    let root = cert.certificates[0].clone();
    let tls = rustls::ServerConfig::builder_with_provider(Arc::new(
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
    let origin = bind_listener().await;
    let address = origin.local_addr().unwrap();
    let proxy = bind_listener().await;
    let proxy_address = proxy.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let (stream, _) = origin.accept().await.unwrap();
        let stream = tokio_rustls::TlsAcceptor::from(Arc::new(tls))
            .accept(stream)
            .await
            .unwrap();
        let mut ws = tokio_tungstenite::accept_async(stream).await.unwrap();
        ws.send(Message::text("secure proxy")).await.unwrap();
        let _ = ws.next().await;
        let _ = ws.flush().await;
    });
    let tunnel = tokio::spawn(async move {
        let (mut client, _) = proxy.accept().await.unwrap();
        let head = headers(&mut client).await;
        assert!(head.starts_with(&format!("CONNECT localhost:{} HTTP/1.1", address.port())));
        let mut upstream = TcpStream::connect(address).await.unwrap();
        client
            .write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n")
            .await
            .unwrap();
        let _ = tokio::io::copy_bidirectional(&mut client, &mut upstream).await;
    });
    let mut requester = ProductOSRequester::new();
    requester.add_trusted_certificate_der(root);
    requester.set_proxy(Some((Protocol::HTTP, proxy_address.to_string())));
    let url = format!("wss://localhost:{}/", address.port());
    let (mut ws, _) = connect_websocket(&url, &requester, Default::default())
        .await
        .unwrap();
    assert_eq!(
        ws.recv().await.unwrap(),
        Some(Message::text("secure proxy"))
    );
    ws.close(None).await.unwrap();
    server.await.unwrap();
    tunnel.await.unwrap();

    let origin = bind_listener().await;
    let address = origin.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let (stream, _) = origin.accept().await.unwrap();
        let mut ws = tokio_tungstenite::accept_async(stream).await.unwrap();
        ws.send(Message::text("pinned")).await.unwrap();
    });
    let mut requester = plain();
    requester.set_dns_pin("pinned.example".into(), address);
    let url = format!("ws://pinned.example:{}/", address.port());
    let (mut ws, _) = connect_websocket(&url, &requester, Default::default())
        .await
        .unwrap();
    assert_eq!(ws.recv().await.unwrap(), Some(Message::text("pinned")));
    server.await.unwrap();
}

#[tokio::test]
async fn close_codes_and_slow_reader_backpressure() {
    use tokio_tungstenite::tungstenite::protocol::{frame::coding::CloseCode, CloseFrame};
    let origin = bind_listener().await;
    let address = origin.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let (stream, _) = origin.accept().await.unwrap();
        let mut ws = tokio_tungstenite::accept_async(stream).await.unwrap();
        match ws.next().await.unwrap().unwrap() {
            Message::Close(Some(frame)) => assert_eq!(frame.code, CloseCode::Away),
            _ => panic!("expected close frame"),
        }
        let _ = ws.flush().await;
    });
    let (mut ws, _) = connect_websocket(&format!("ws://{address}/"), &plain(), Default::default())
        .await
        .unwrap();
    ws.close(Some(CloseFrame {
        code: CloseCode::Away,
        reason: "leaving".into(),
    }))
    .await
    .unwrap();
    server.await.unwrap();

    let origin = bind_listener().await;
    let address = origin.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let (stream, _) = origin.accept().await.unwrap();
        let _ws = tokio_tungstenite::accept_async(stream).await.unwrap();
        sleep(Duration::from_secs(2)).await;
    });
    let (mut ws, _) = connect_websocket(&format!("ws://{address}/"), &plain(), Default::default())
        .await
        .unwrap();
    assert!(timeout(
        Duration::from_millis(100),
        ws.send(Message::binary(vec![0; 32 << 20]))
    )
    .await
    .is_err());
    // A cancelled send can have written part of a frame.
    drop(ws);
    server.abort();
}

#[cfg(feature = "distributed-tracing")]
#[tokio::test(flavor = "current_thread")]
async fn trace_context_requires_an_exact_wss_origin() {
    use opentelemetry::trace::TracerProvider;
    use opentelemetry_sdk::trace::SdkTracerProvider;
    use product_os_log_trace::{
        opentelemetry::TracingSpanHook,
        spans::{SpanDescriptor, SpanKind, SpanOutcome, SpanTrace},
    };
    use product_os_request::TracePropagation;
    use tracing_subscriber::prelude::*;

    let provider = SdkTracerProvider::builder().build();
    let subscriber = tracing_subscriber::registry()
        .with(tracing_opentelemetry::layer().with_tracer(provider.tracer("websocket-test")));
    let _subscriber = tracing::subscriber::set_default(subscriber);
    static ROOT: SpanDescriptor = SpanDescriptor::new("test.websocket", SpanKind::Client, &[]);
    let root = SpanTrace::new(TracingSpanHook).start(&ROOT, &[], None);

    let cert = Certificates::new_self_signed(
        vec![],
        Some(vec!["localhost".into()]),
        None,
        None,
        None,
        Some(CertificatesFormat::Der),
    );
    let ca = cert.certificates[0].clone();
    let tls = rustls::ServerConfig::builder_with_provider(Arc::new(
        product_os_security::quantum_tls_provider(),
    ))
    .with_protocol_versions(&[&rustls::version::TLS13])
    .unwrap()
    .with_no_client_auth()
    .with_single_cert(
        vec![ca.clone().into()],
        rustls::pki_types::PrivatePkcs8KeyDer::from(cert.private).into(),
    )
    .unwrap();
    let listener = bind_listener().await;
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let acceptor = tokio_rustls::TlsAcceptor::from(Arc::new(tls));
        let mut seen = Vec::new();
        for _ in 0..2 {
            let (stream, _) = listener.accept().await.unwrap();
            let stream = acceptor.accept(stream).await.unwrap();
            let (send, receive) = tokio::sync::oneshot::channel();
            let mut send = Some(send);
            let _ws = tokio_tungstenite::accept_hdr_async(
                stream,
                |request: &Request, response: Response| {
                    if let Some(send) = send.take() {
                        let _ = send.send(request.headers().clone());
                    }
                    Ok(response)
                },
            )
            .await
            .unwrap();
            seen.push(receive.await.unwrap());
        }
        seen
    });
    let mut requester = ProductOSRequester::new();
    requester.add_trusted_certificate_der(ca);
    let url = format!("wss://localhost:{}/", address.port());
    for origin in [
        format!("https://localhost:{}", address.port()),
        "https://other.example".into(),
    ] {
        let mut options = WebSocketOptions::default();
        options.trace_propagation = Some(TracePropagation::new([origin.as_str()]).unwrap());
        options
            .headers
            .insert("traceparent", "stale".parse().unwrap());
        options
            .headers
            .insert("baggage", "secret=value".parse().unwrap());
        let (ws, _) = root
            .scope_future(connect_websocket(&url, &requester, options))
            .await
            .unwrap();
        drop(ws);
    }
    root.end(SpanOutcome::Completed);
    let seen = server.await.unwrap();
    assert!(seen[0].get("traceparent").is_some_and(|v| v != "stale"));
    assert!(!seen[1].contains_key("traceparent"));
    assert!(!seen[0].contains_key("baggage"));
    assert!(!seen[1].contains_key("baggage"));
}

#[tokio::test]
async fn wss_public_ca_and_explicit_classical_profiles() {
    use product_os_request::TlsProfile;

    let profiles = [
        TlsProfile::PublicCa,
        #[cfg(feature = "classical_tls")]
        TlsProfile::Classical,
    ];
    for profile in profiles {
        let certified = rcgen::generate_simple_self_signed(vec!["localhost".into()]).unwrap();
        let cert = certified.cert.der().clone();
        let provider = match profile {
            TlsProfile::PublicCa => product_os_security::quantum_tls_public_ca_provider(),
            #[cfg(feature = "classical_tls")]
            TlsProfile::Classical => product_os_security::classical_tls::classical_tls_provider(),
            _ => unreachable!(),
        };
        let tls = rustls::ServerConfig::builder_with_provider(Arc::new(provider))
            .with_protocol_versions(&[&rustls::version::TLS13])
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(
                vec![cert.clone()],
                rustls::pki_types::PrivatePkcs8KeyDer::from(certified.signing_key.serialize_der())
                    .into(),
            )
            .unwrap();
        let listener = bind_listener().await;
        let address = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let stream = tokio_rustls::TlsAcceptor::from(Arc::new(tls))
                .accept(stream)
                .await
                .unwrap();
            let group = stream
                .get_ref()
                .1
                .negotiated_key_exchange_group()
                .unwrap()
                .name();
            let mut ws = tokio_tungstenite::accept_async(stream).await.unwrap();
            let _ = ws.next().await;
            let _ = ws.flush().await;
            group
        });
        let mut requester = ProductOSRequester::new();
        requester.set_tls_profile(profile);
        requester.add_trusted_certificate_der(cert.as_ref().to_vec());
        let (mut ws, _) = connect_websocket(
            &format!("wss://localhost:{}/", address.port()),
            &requester,
            Default::default(),
        )
        .await
        .unwrap();
        ws.close(None).await.unwrap();
        let group = server.await.unwrap();
        match profile {
            TlsProfile::PublicCa => assert_eq!(group, rustls::NamedGroup::X25519MLKEM768),
            #[cfg(feature = "classical_tls")]
            TlsProfile::Classical => assert!(matches!(
                group,
                rustls::NamedGroup::X25519
                    | rustls::NamedGroup::secp256r1
                    | rustls::NamedGroup::secp384r1
            )),
            _ => unreachable!(),
        }
    }
}

#[tokio::test]
async fn wss_over_tls_proxy_verifies_both_hops() {
    let cert = Certificates::new_self_signed(
        vec![],
        Some(vec!["localhost".into()]),
        None,
        None,
        None,
        Some(CertificatesFormat::Der),
    );
    let root = cert.certificates[0].clone();
    let tls = rustls::ServerConfig::builder_with_provider(Arc::new(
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
    let acceptor = tokio_rustls::TlsAcceptor::from(Arc::new(tls));
    let origin = bind_listener().await;
    let address = origin.local_addr().unwrap();
    let proxy = bind_listener().await;
    let proxy_address = proxy.local_addr().unwrap();
    let origin_acceptor = acceptor.clone();
    let server = tokio::spawn(async move {
        let (stream, _) = origin.accept().await.unwrap();
        let stream = origin_acceptor.accept(stream).await.unwrap();
        let mut ws = tokio_tungstenite::accept_async(stream).await.unwrap();
        ws.send(Message::text("two TLS hops")).await.unwrap();
        let _ = ws.next().await;
        let _ = ws.flush().await;
    });
    let tunnel = tokio::spawn(async move {
        let (stream, _) = proxy.accept().await.unwrap();
        let mut client = acceptor.accept(stream).await.unwrap();
        let head = headers(&mut client).await;
        assert!(head.starts_with(&format!("CONNECT localhost:{} HTTP/1.1", address.port())));
        let mut upstream = TcpStream::connect(address).await.unwrap();
        client
            .write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n")
            .await
            .unwrap();
        let _ = tokio::io::copy_bidirectional(&mut client, &mut upstream).await;
    });
    let mut requester = ProductOSRequester::new();
    requester.add_trusted_certificate_der(root);
    requester.set_proxy(Some((
        Protocol::HTTPS,
        format!("https://localhost:{}", proxy_address.port()),
    )));
    let (mut ws, _) = connect_websocket(
        &format!("wss://localhost:{}/", address.port()),
        &requester,
        Default::default(),
    )
    .await
    .unwrap();
    assert_eq!(
        ws.recv().await.unwrap(),
        Some(Message::text("two TLS hops"))
    );
    ws.close(None).await.unwrap();
    server.await.unwrap();
    tunnel.await.unwrap();
}
