#![cfg(feature = "sse")]

use futures_util::StreamExt;
use product_os_request::{
    http_client::HttpClient,
    sse::{ReconnectOptions, SseError, SseOptions, SseStream, SubscriptionOptions},
};
use std::time::Duration;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    time::{sleep, timeout},
};

async fn request(stream: &mut TcpStream) -> String {
    let mut bytes = Vec::new();
    while !bytes.ends_with(b"\r\n\r\n") {
        bytes.push(stream.read_u8().await.unwrap());
        assert!(bytes.len() < 16384);
    }
    String::from_utf8(bytes).unwrap()
}

fn header<'a>(request: &'a str, name: &str) -> Option<&'a str> {
    request
        .lines()
        .filter_map(|line| line.split_once(':'))
        .find(|(key, _)| key.eq_ignore_ascii_case(name))
        .map(|(_, value)| value.trim())
}

async fn respond(stream: &mut TcpStream, status: &str, content_type: &str, body: &[u8]) {
    let head = format!("HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
    stream.write_all(head.as_bytes()).await.unwrap();
    stream.write_all(body).await.unwrap();
}

async fn listen() -> TcpListener {
    TcpListener::bind("127.0.0.1:0").await.unwrap()
}

fn reconnect() -> SubscriptionOptions {
    SubscriptionOptions {
        reconnect: Some(ReconnectOptions {
            max_retries: 3,
            initial_delay: Duration::from_millis(5),
            min_delay: Duration::from_millis(5),
            max_delay: Duration::from_millis(20),
        }),
        ..Default::default()
    }
}

#[tokio::test]
async fn get_reconnects_with_committed_id_and_stops_on_204() {
    let listener = listen().await;
    let url = format!("http://{}/events", listener.local_addr().unwrap());
    let server = tokio::spawn(async move {
        let (mut first, _) = listener.accept().await.unwrap();
        let head = request(&mut first).await;
        assert!(head.starts_with("GET /events "));
        assert_eq!(header(&head, "accept"), Some("text/event-stream"));
        assert_eq!(header(&head, "last-event-id"), None);
        respond(
            &mut first,
            "200 OK",
            "text/event-stream; charset=utf-8",
            b"retry: 1\nid: 42\n\n",
        )
        .await;
        drop(first);

        let (mut second, _) = listener.accept().await.unwrap();
        let head = request(&mut second).await;
        assert_eq!(header(&head, "last-event-id"), Some("42"));
        respond(
            &mut second,
            "200 OK",
            "text/event-stream",
            b"event: update\ndata: first\ndata: second\n\nid:\ndata: cleared\n\n",
        )
        .await;
        drop(second);

        let (mut third, _) = listener.accept().await.unwrap();
        let head = request(&mut third).await;
        assert_eq!(header(&head, "last-event-id"), None);
        respond(&mut third, "204 No Content", "text/event-stream", b"").await;
    });
    let mut events = HttpClient::new().subscribe_sse(&url, reconnect()).unwrap();
    let first = events.next().await.unwrap().unwrap();
    assert_eq!(first.event_type, "update");
    assert_eq!(first.data, "first\nsecond");
    assert_eq!(first.last_event_id, "42");
    assert_eq!(first.retry, Some(Duration::from_millis(1)));
    let second = events.next().await.unwrap().unwrap();
    assert_eq!(second.last_event_id, "");
    assert!(events.next().await.is_none());
    server.await.unwrap();
}

#[tokio::test]
async fn post_response_is_parsed_without_replay() {
    let listener = listen().await;
    let url = format!("http://{}/generate", listener.local_addr().unwrap());
    let server = tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        assert!(request(&mut stream).await.starts_with("POST /generate "));
        respond(
            &mut stream,
            "200 OK",
            "text/event-stream",
            b"data: token\n\ndata: [DONE]\n\n",
        )
        .await;
        drop(stream);
        assert!(timeout(Duration::from_millis(100), listener.accept())
            .await
            .is_err());
    });
    let response = HttpClient::new().post(&url).send().await.unwrap();
    let mut events = SseStream::from_response(response, SseOptions::default()).unwrap();
    assert_eq!(events.next().await.unwrap().unwrap().data, "token");
    assert_eq!(events.next().await.unwrap().unwrap().data, "[DONE]");
    assert!(events.next().await.is_none());
    server.await.unwrap();
}

#[tokio::test]
async fn validates_status_media_type_and_does_not_follow_redirects() {
    let listener = listen().await;
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        for (status, content_type) in [
            ("200 OK", "application/json"),
            ("200 OK", "text/event-stream; charset=\"unterminated"),
            ("400 Bad Request", "text/event-stream"),
            ("204 No Content", "text/event-stream"),
        ] {
            let (mut stream, _) = listener.accept().await.unwrap();
            request(&mut stream).await;
            respond(&mut stream, status, content_type, b"").await;
        }
        let (mut stream, _) = listener.accept().await.unwrap();
        request(&mut stream).await;
        stream.write_all(format!("HTTP/1.1 302 Found\r\nLocation: http://{address}/other\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").as_bytes()).await.unwrap();
        drop(stream);
        assert!(timeout(Duration::from_millis(100), listener.accept())
            .await
            .is_err());
    });
    let client = HttpClient::new();
    let url = format!("http://{address}/");
    for expected in [0, 0, 400, 204] {
        let response = client.get(&url).send().await.unwrap();
        let error = match SseStream::from_response(response, SseOptions::default()) {
            Err(error) => error,
            Ok(_) => panic!("invalid response accepted"),
        };
        if expected == 0 {
            assert!(matches!(error, SseError::ContentType));
        } else {
            assert!(matches!(error, SseError::Status(status) if status == expected));
        }
    }
    let mut events = client.subscribe_sse(&url, reconnect()).unwrap();
    assert!(matches!(
        events.next().await,
        Some(Err(SseError::Status(302)))
    ));
    assert!(events.next().await.is_none());
    server.await.unwrap();
}

#[tokio::test]
async fn retry_limits_and_terminal_status() {
    let listener = listen().await;
    let url = format!("http://{}/", listener.local_addr().unwrap());
    let server = tokio::spawn(async move {
        for status in [
            "503 Unavailable",
            "503 Unavailable",
            "503 Unavailable",
            "503 Unavailable",
            "400 Bad Request",
        ] {
            let (mut stream, _) = listener.accept().await.unwrap();
            request(&mut stream).await;
            respond(&mut stream, status, "text/event-stream", b"").await;
        }
    });
    let client = HttpClient::new();
    let mut events = client.subscribe_sse(&url, reconnect()).unwrap();
    assert!(matches!(
        events.next().await,
        Some(Err(SseError::RetryExhausted))
    ));
    assert!(events.next().await.is_none());
    let mut terminal = client.subscribe_sse(&url, reconnect()).unwrap();
    assert!(matches!(
        terminal.next().await,
        Some(Err(SseError::Status(400)))
    ));
    server.await.unwrap();
}

#[tokio::test]
async fn truncated_body_idle_timeout_and_drop() {
    let listener = listen().await;
    let url = format!("http://{}/", listener.local_addr().unwrap());
    let server = tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        request(&mut stream).await;
        stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: 100\r\nConnection: close\r\n\r\ndata: one\n\n").await.unwrap();
        drop(stream);
        let (mut stream, _) = listener.accept().await.unwrap();
        request(&mut stream).await;
        stream
            .write_all(
                b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n",
            )
            .await
            .unwrap();
        let mut byte = [0];
        assert_eq!(
            timeout(Duration::from_secs(2), stream.read(&mut byte))
                .await
                .unwrap()
                .unwrap(),
            0
        );
    });
    let client = HttpClient::new();
    let response = client.get(&url).send().await.unwrap();
    let mut events = SseStream::from_response(response, SseOptions::default()).unwrap();
    assert_eq!(events.next().await.unwrap().unwrap().data, "one");
    assert!(matches!(events.next().await, Some(Err(SseError::Body(_)))));
    let response = client.get(&url).no_timeout().send().await.unwrap();
    let options = SseOptions {
        idle_timeout: Some(Duration::from_millis(30)),
        ..Default::default()
    };
    let mut events = SseStream::from_response(response, options).unwrap();
    assert!(matches!(
        events.next().await,
        Some(Err(SseError::IdleTimeout))
    ));
    drop(events);
    server.await.unwrap();
}

#[tokio::test]
async fn cancellation_during_backoff_does_not_reconnect() {
    let listener = listen().await;
    let url = format!("http://{}/", listener.local_addr().unwrap());
    let server = tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        request(&mut stream).await;
        respond(
            &mut stream,
            "200 OK",
            "text/event-stream",
            b"retry: 1000\n\n",
        )
        .await;
        drop(stream);
        assert!(timeout(Duration::from_millis(150), listener.accept())
            .await
            .is_err());
    });
    let mut options = reconnect();
    options.reconnect.as_mut().unwrap().max_delay = Duration::from_secs(2);
    let mut events = HttpClient::new().subscribe_sse(&url, options).unwrap();
    assert!(timeout(Duration::from_millis(60), events.next())
        .await
        .is_err());
    drop(events);
    server.await.unwrap();
}

#[tokio::test]
async fn subscription_header_deadline_and_invalid_options() {
    let listener = listen().await;
    let url = format!("http://{}/", listener.local_addr().unwrap());
    let server = tokio::spawn(async move {
        let (_stream, _) = listener.accept().await.unwrap();
        sleep(Duration::from_secs(1)).await;
    });
    let options = SubscriptionOptions {
        handshake_timeout: Duration::from_millis(30),
        ..Default::default()
    };
    let mut events = HttpClient::new().subscribe_sse(&url, options).unwrap();
    assert!(matches!(
        events.next().await,
        Some(Err(SseError::HandshakeTimeout))
    ));
    server.abort();
    let mut options = SubscriptionOptions::default();
    options
        .headers
        .insert("last-event-id", "unsafe".parse().unwrap());
    assert!(matches!(
        HttpClient::new().subscribe_sse(&url, options),
        Err(SseError::InvalidOptions)
    ));
    let options = SubscriptionOptions {
        initial_last_event_id: "bad\r\nheader".into(),
        ..Default::default()
    };
    assert!(matches!(
        HttpClient::new().subscribe_sse(&url, options),
        Err(SseError::InvalidLastEventId)
    ));
}

#[cfg(feature = "hyper_cookies")]
#[tokio::test]
async fn subscription_preserves_the_clients_cookie_jar() {
    let listener = listen().await;
    let url = format!("http://{}/", listener.local_addr().unwrap());
    let server = tokio::spawn(async move {
        let (mut first, _) = listener.accept().await.unwrap();
        request(&mut first).await;
        first.write_all(b"HTTP/1.1 200 OK\r\nSet-Cookie: session=one; Path=/\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").await.unwrap();
        drop(first);
        let (mut second, _) = listener.accept().await.unwrap();
        let head = request(&mut second).await;
        assert_eq!(header(&head, "cookie"), Some("session=one"));
        respond(
            &mut second,
            "200 OK",
            "text/event-stream",
            b"data: finite\n\n",
        )
        .await;
        drop(second);
        let (mut third, _) = listener.accept().await.unwrap();
        let head = request(&mut third).await;
        assert_eq!(header(&head, "cookie"), Some("session=one"));
        respond(
            &mut third,
            "200 OK",
            "text/event-stream",
            b"data: cookie\n\n",
        )
        .await;
    });
    let client = HttpClient::new();
    client
        .get(&url)
        .send()
        .await
        .unwrap()
        .bytes()
        .await
        .unwrap();
    let response = client.get(&url).no_timeout().send().await.unwrap();
    let mut finite = SseStream::from_response(response, Default::default()).unwrap();
    assert_eq!(finite.next().await.unwrap().unwrap().data, "finite");
    drop(finite);
    let mut events = client.subscribe_sse(&url, Default::default()).unwrap();
    assert_eq!(events.next().await.unwrap().unwrap().data, "cookie");
    server.await.unwrap();
}

#[cfg(feature = "hyper_compression")]
#[tokio::test]
async fn compressed_events_use_the_http_decoder() {
    use std::io::Write;
    let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    encoder.write_all(b"data: compressed\n\n").unwrap();
    let compressed = encoder.finish().unwrap();
    let listener = listen().await;
    let url = format!("http://{}/", listener.local_addr().unwrap());
    let server = tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        let head = request(&mut stream).await;
        assert!(header(&head, "accept-encoding").unwrap().contains("gzip"));
        let head = format!("HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Encoding: gzip\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", compressed.len());
        stream.write_all(head.as_bytes()).await.unwrap();
        stream.write_all(&compressed).await.unwrap();
    });
    let mut events = HttpClient::new()
        .subscribe_sse(&url, Default::default())
        .unwrap();
    assert_eq!(events.next().await.unwrap().unwrap().data, "compressed");
    assert!(events.next().await.is_none());
    server.await.unwrap();
}

#[tokio::test]
async fn https_subscription_uses_product_os_tls() {
    use product_os_security::certificates::{Certificates, CertificatesFormat};
    use std::sync::Arc;

    let cert = Certificates::new_self_signed(
        vec![],
        Some(vec!["localhost".into()]),
        None,
        None,
        None,
        Some(CertificatesFormat::Der),
    );
    let root = cert.certificates[0].clone();
    let config = rustls::ServerConfig::builder_with_provider(Arc::new(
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
    let acceptor = tokio_rustls::TlsAcceptor::from(Arc::new(config));
    let listener = listen().await;
    let url = format!(
        "https://localhost:{}/",
        listener.local_addr().unwrap().port()
    );
    let server = tokio::spawn(async move {
        for _ in 0..2 {
            let (stream, _) = listener.accept().await.unwrap();
            if let Ok(mut stream) = acceptor.accept(stream).await {
                assert_eq!(
                    stream
                        .get_ref()
                        .1
                        .negotiated_key_exchange_group()
                        .unwrap()
                        .name(),
                    rustls::NamedGroup::X25519MLKEM768
                );
                let mut head = Vec::new();
                while !head.ends_with(b"\r\n\r\n") {
                    head.push(stream.read_u8().await.unwrap());
                }
                stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: 14\r\nConnection: close\r\n\r\ndata: secure\n\n").await.unwrap();
            }
        }
    });
    let mut untrusted = HttpClient::new().subscribe_sse(&url, reconnect()).unwrap();
    assert!(matches!(
        untrusted.next().await,
        Some(Err(SseError::Http(_)))
    ));
    let client = HttpClient::builder()
        .https_only(true)
        .custom_roots_only()
        .add_root_certificate(root)
        .build()
        .unwrap();
    let mut events = client.subscribe_sse(&url, Default::default()).unwrap();
    assert_eq!(events.next().await.unwrap().unwrap().data, "secure");
    assert!(events.next().await.is_none());
    server.await.unwrap();
}
