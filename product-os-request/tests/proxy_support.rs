#![cfg(feature = "std_hyper")]

use product_os_request::{
    Method, ProductOSClient, ProductOSHyperClient, ProductOSRequestError, ProductOSRequester,
    Protocol,
};
use product_os_security::certificates::{Certificates, CertificatesFormat};
use std::{net::SocketAddr, sync::Arc, time::Duration};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    sync::mpsc,
    task::JoinHandle,
};

struct Listener {
    address: SocketAddr,
    task: JoinHandle<()>,
}
impl Drop for Listener {
    fn drop(&mut self) {
        self.task.abort();
    }
}

fn certificate() -> Certificates {
    Certificates::new_self_signed(
        vec![],
        Some(vec!["127.0.0.1".into()]),
        None,
        None,
        None,
        Some(CertificatesFormat::Der),
    )
}

fn tls_acceptor(cert: &Certificates) -> tokio_rustls::TlsAcceptor {
    let config = rustls::ServerConfig::builder_with_provider(Arc::new(
        product_os_security::quantum_tls_provider(),
    ))
    .with_protocol_versions(&[&rustls::version::TLS13])
    .unwrap()
    .with_no_client_auth()
    .with_single_cert(
        vec![rustls::pki_types::CertificateDer::from(
            cert.certificates[0].clone(),
        )],
        rustls::pki_types::PrivatePkcs8KeyDer::from(cert.private.clone()).into(),
    )
    .unwrap();
    tokio_rustls::TlsAcceptor::from(Arc::new(config))
}

async fn read_headers<S: AsyncRead + Unpin>(stream: &mut S) -> std::io::Result<String> {
    let mut bytes = Vec::new();
    while !bytes.ends_with(b"\r\n\r\n") && bytes.len() < 16384 {
        let mut byte = [0];
        stream.read_exact(&mut byte).await?;
        bytes.push(byte[0]);
    }
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

async fn origin<S: AsyncRead + AsyncWrite + Unpin>(
    mut stream: S,
    events: mpsc::UnboundedSender<String>,
) {
    if let Ok(headers) = read_headers(&mut stream).await {
        let _ = events.send(headers);
        let _ = stream
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok")
            .await;
    }
}

async fn start_origin(cert: Option<&Certificates>) -> (Listener, mpsc::UnboundedReceiver<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let acceptor = cert.map(tls_acceptor);
    let (events, received) = mpsc::unbounded_channel();
    let task = tokio::spawn(async move {
        loop {
            let (socket, _) = listener.accept().await.unwrap();
            let acceptor = acceptor.clone();
            let events = events.clone();
            tokio::spawn(async move {
                if let Some(acceptor) = acceptor {
                    if let Ok(stream) = acceptor.accept(socket).await {
                        origin(stream, events).await;
                    }
                } else {
                    origin(socket, events).await;
                }
            });
        }
    });
    (Listener { address, task }, received)
}

async fn http_proxy<S: AsyncRead + AsyncWrite + Unpin>(
    mut stream: S,
    auth: bool,
    events: mpsc::UnboundedSender<String>,
) {
    let Ok(headers) = read_headers(&mut stream).await else {
        return;
    };
    let _ = events.send(headers.clone());
    if auth
        && !headers
            .lines()
            .any(|line| line.eq_ignore_ascii_case("proxy-authorization: Basic dXNlcjpwYXNz"))
    {
        let _ = stream
            .write_all(b"HTTP/1.1 407 Proxy Authentication Required\r\nContent-Length: 0\r\n\r\n")
            .await;
        return;
    }
    let mut words = headers.lines().next().unwrap().split_whitespace();
    let method = words.next().unwrap();
    let target = words.next().unwrap();
    let (authority, forwarded) = if method == "CONNECT" {
        (target.to_owned(), None)
    } else {
        let url = url::Url::parse(target).unwrap();
        let authority = format!(
            "{}:{}",
            url.host_str().unwrap(),
            url.port_or_known_default().unwrap()
        );
        let path = match url.query() {
            Some(q) => format!("{}?{q}", url.path()),
            None => url.path().to_owned(),
        };
        let mut request = format!("{method} {path} HTTP/1.1\r\n");
        for line in headers.lines().skip(1).filter(|line| {
            !line.is_empty()
                && !line
                    .to_ascii_lowercase()
                    .starts_with("proxy-authorization:")
        }) {
            request.push_str(line);
            request.push_str("\r\n");
        }
        request.push_str("\r\n");
        (authority, Some(request))
    };
    let Ok(mut upstream) = TcpStream::connect(authority).await else {
        return;
    };
    if let Some(request) = forwarded {
        if upstream.write_all(request.as_bytes()).await.is_err() {
            return;
        }
    } else if stream
        .write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n")
        .await
        .is_err()
    {
        return;
    }
    let _ = tokio::io::copy_bidirectional(&mut stream, &mut upstream).await;
}

async fn start_http_proxy(
    cert: Option<&Certificates>,
    auth: bool,
) -> (Listener, mpsc::UnboundedReceiver<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let acceptor = cert.map(tls_acceptor);
    let (events, received) = mpsc::unbounded_channel();
    let task = tokio::spawn(async move {
        loop {
            let (socket, _) = listener.accept().await.unwrap();
            let acceptor = acceptor.clone();
            let events = events.clone();
            tokio::spawn(async move {
                if let Some(acceptor) = acceptor {
                    if let Ok(stream) = acceptor.accept(socket).await {
                        http_proxy(stream, auth, events).await;
                    }
                } else {
                    http_proxy(socket, auth, events).await;
                }
            });
        }
    });
    (Listener { address, task }, received)
}

async fn socks_proxy(
    mut stream: TcpStream,
    require_auth: bool,
    events: mpsc::UnboundedSender<String>,
) {
    let mut greeting = [0; 2];
    if stream.read_exact(&mut greeting).await.is_err() {
        return;
    }
    let mut methods = vec![0; greeting[1] as usize];
    stream.read_exact(&mut methods).await.unwrap();
    let method = if require_auth { 2 } else { 0 };
    if !methods.contains(&method) {
        let _ = stream.write_all(&[5, 0xff]).await;
        return;
    }
    stream.write_all(&[5, method]).await.unwrap();
    if require_auth {
        let mut prefix = [0; 2];
        stream.read_exact(&mut prefix).await.unwrap();
        let mut user = vec![0; prefix[1] as usize];
        stream.read_exact(&mut user).await.unwrap();
        let len = stream.read_u8().await.unwrap();
        let mut pass = vec![0; len as usize];
        stream.read_exact(&mut pass).await.unwrap();
        let ok = user == b"user" && pass == b"pass";
        stream
            .write_all(&[1, if ok { 0 } else { 1 }])
            .await
            .unwrap();
        if !ok {
            return;
        }
    }
    let mut header = [0; 4];
    stream.read_exact(&mut header).await.unwrap();
    let host = match header[3] {
        1 => {
            let mut ip = [0; 4];
            stream.read_exact(&mut ip).await.unwrap();
            std::net::Ipv4Addr::from(ip).to_string()
        }
        3 => {
            let len = stream.read_u8().await.unwrap();
            let mut host = vec![0; len as usize];
            stream.read_exact(&mut host).await.unwrap();
            String::from_utf8(host).unwrap()
        }
        4 => {
            let mut ip = [0; 16];
            stream.read_exact(&mut ip).await.unwrap();
            std::net::Ipv6Addr::from(ip).to_string()
        }
        _ => return,
    };
    let port = stream.read_u16().await.unwrap();
    let _ = events.send(host.clone());
    let Ok(mut upstream) = TcpStream::connect((host.as_str(), port)).await else {
        let _ = stream.write_all(&[5, 5, 0, 1, 0, 0, 0, 0, 0, 0]).await;
        return;
    };
    stream
        .write_all(&[5, 0, 0, 1, 0, 0, 0, 0, 0, 0])
        .await
        .unwrap();
    let _ = tokio::io::copy_bidirectional(&mut stream, &mut upstream).await;
}

async fn start_socks(auth: bool) -> (Listener, mpsc::UnboundedReceiver<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let (events, received) = mpsc::unbounded_channel();
    let task = tokio::spawn(async move {
        loop {
            let (socket, _) = listener.accept().await.unwrap();
            tokio::spawn(socks_proxy(socket, auth, events.clone()));
        }
    });
    (Listener { address, task }, received)
}

fn config(
    protocol: Protocol,
    address: String,
    secure: bool,
    cert: Option<&Certificates>,
) -> ProductOSRequester {
    let mut config = ProductOSRequester::new();
    config.force_secure(secure);
    config.set_timeout(5000);
    config.set_connect_timeout(2000);
    config.set_proxy(Some((protocol, address)));
    if let Some(cert) = cert {
        config.add_trusted_certificate_der(cert.certificates[0].clone());
    }
    config
}

#[tokio::test]
async fn http_connect_and_tls_destination_keep_proxy_credentials_separate() {
    let cert = certificate();
    for secure in [false, true] {
        let (origin, mut origin_events) =
            start_origin(if secure { Some(&cert) } else { None }).await;
        let (proxy, mut proxy_events) = start_http_proxy(None, true).await;
        let config = config(
            Protocol::HTTP,
            format!("%75ser:%70ass@{}", proxy.address),
            secure,
            Some(&cert),
        );
        let mut client = ProductOSHyperClient::new();
        client.try_build(&config).unwrap();
        let url = format!(
            "{}://{}/test",
            if secure { "https" } else { "http" },
            origin.address
        );
        let response = client.request_simple(Method::GET, &url).await.unwrap();
        assert_eq!(response.status_code(), 200);
        let proxy_request = proxy_events.recv().await.unwrap();
        let expected = if secure {
            format!("CONNECT {} HTTP/1.1", origin.address)
        } else {
            format!("GET http://{}/test HTTP/1.1", origin.address)
        };
        assert!(proxy_request.starts_with(&expected), "{proxy_request}");
        assert!(
            proxy_request.contains("Proxy-Authorization: Basic dXNlcjpwYXNz")
                || proxy_request.contains("proxy-authorization: Basic dXNlcjpwYXNz")
        );
        assert!(!origin_events
            .recv()
            .await
            .unwrap()
            .to_ascii_lowercase()
            .contains("proxy-authorization"));
    }
}

#[tokio::test]
async fn tls_proxy_verifies_its_certificate_and_destination() {
    let cert = certificate();
    let (origin, _) = start_origin(Some(&cert)).await;
    let (proxy, mut events) = start_http_proxy(Some(&cert), false).await;
    let url = format!("https://{}/", origin.address);
    let mut client = ProductOSHyperClient::new();
    client
        .try_build(&config(
            Protocol::HTTPS,
            proxy.address.to_string(),
            true,
            Some(&cert),
        ))
        .unwrap();
    assert_eq!(
        client
            .request_simple(Method::GET, &url)
            .await
            .unwrap()
            .status_code(),
        200
    );
    assert!(events.recv().await.unwrap().starts_with("CONNECT "));
    client
        .try_build(&config(
            Protocol::HTTPS,
            proxy.address.to_string(),
            true,
            None,
        ))
        .unwrap();
    assert!(client.request_simple(Method::GET, &url).await.is_err());
    assert!(events.try_recv().is_err());
}

#[tokio::test]
async fn tls_proxy_forwards_plain_http() {
    let cert = certificate();
    let (origin, mut origin_events) = start_origin(None).await;
    let (proxy, mut events) = start_http_proxy(Some(&cert), true).await;
    let mut client = ProductOSHyperClient::new();
    client
        .try_build(&config(
            Protocol::HTTPS,
            format!("user:pass@{}", proxy.address),
            false,
            Some(&cert),
        ))
        .unwrap();
    let url = format!("http://{}/path", origin.address);
    assert_eq!(
        client
            .request_simple(Method::GET, &url)
            .await
            .unwrap()
            .status_code(),
        200
    );
    assert!(events
        .recv()
        .await
        .unwrap()
        .starts_with(&format!("GET {url} HTTP/1.1")));
    assert!(!origin_events
        .recv()
        .await
        .unwrap()
        .to_ascii_lowercase()
        .contains("proxy-authorization"));
}

#[tokio::test]
async fn destination_tls_is_verified_independently_of_proxy_tls() {
    let proxy_cert = certificate();
    let origin_cert = certificate();
    let (origin, mut origin_events) = start_origin(Some(&origin_cert)).await;
    let (proxy, mut proxy_events) = start_http_proxy(Some(&proxy_cert), false).await;
    let mut client = ProductOSHyperClient::new();
    client
        .try_build(&config(
            Protocol::HTTPS,
            proxy.address.to_string(),
            true,
            Some(&proxy_cert),
        ))
        .unwrap();
    let url = format!("https://{}/", origin.address);
    assert!(client.request_simple(Method::GET, &url).await.is_err());
    assert!(proxy_events.recv().await.unwrap().starts_with("CONNECT "));
    assert!(origin_events.try_recv().is_err());
}

#[tokio::test]
async fn rebuilding_replaces_proxy_routes() {
    let (origin, mut origin_events) = start_origin(None).await;
    let (first, mut first_events) = start_http_proxy(None, false).await;
    let (second, mut second_events) = start_http_proxy(None, false).await;
    let mut client = ProductOSHyperClient::new();
    let url = format!("http://{}/", origin.address);
    client
        .try_build(&config(
            Protocol::HTTP,
            first.address.to_string(),
            false,
            None,
        ))
        .unwrap();
    let old_client = client.clone();
    client
        .try_build(&config(
            Protocol::HTTP,
            second.address.to_string(),
            false,
            None,
        ))
        .unwrap();
    client.request_simple(Method::GET, &url).await.unwrap();
    assert!(second_events.recv().await.is_some());
    assert!(first_events.try_recv().is_err());
    old_client.request_simple(Method::GET, &url).await.unwrap();
    assert!(first_events.recv().await.is_some());
    let mut direct = ProductOSRequester::new();
    direct.force_secure(false);
    direct.set_proxy(None);
    client.try_build(&direct).unwrap();
    client.request_simple(Method::GET, &url).await.unwrap();
    for _ in 0..3 {
        assert!(origin_events.recv().await.is_some());
    }
    assert!(first_events.try_recv().is_err());
    assert!(second_events.try_recv().is_err());
}

#[tokio::test]
async fn socks5_uses_remote_dns_and_authentication() {
    let (origin, _) = start_origin(None).await;
    let (proxy, mut events) = start_socks(true).await;
    let mut client = ProductOSHyperClient::new();
    client
        .try_build(&config(
            Protocol::SOCKS5,
            format!("user:pass@{}", proxy.address),
            false,
            None,
        ))
        .unwrap();
    let url = format!("http://localhost:{}/", origin.address.port());
    assert_eq!(
        client
            .request_simple(Method::GET, &url)
            .await
            .unwrap()
            .status_code(),
        200
    );
    assert_eq!(events.recv().await.as_deref(), Some("localhost"));
    client
        .try_build(&config(
            Protocol::SOCKS5,
            format!("user:wrong@{}", proxy.address),
            false,
            None,
        ))
        .unwrap();
    assert!(client.request_simple(Method::GET, &url).await.is_err());
    assert!(events.try_recv().is_err());
}

#[tokio::test]
async fn invalid_or_failed_proxy_never_connects_directly() {
    let (origin, mut origin_events) = start_origin(None).await;
    let url = format!("http://{}/", origin.address);
    let mut client = ProductOSHyperClient::new();
    for address in [
        "",
        "http://",
        "https://wrong-scheme:443",
        "localhost:80/path",
        "localhost:0",
    ] {
        assert!(
            client
                .try_build(&config(Protocol::HTTP, address.into(), false, None))
                .is_err(),
            "{address}"
        );
        assert!(client.request_simple(Method::GET, &url).await.is_err());
    }
    let unused = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = unused.local_addr().unwrap();
    drop(unused);
    client
        .try_build(&config(Protocol::HTTP, address.to_string(), false, None))
        .unwrap();
    assert!(client.request_simple(Method::GET, &url).await.is_err());
    let (proxy, _) = start_http_proxy(None, true).await;
    client
        .try_build(&config(
            Protocol::HTTP,
            proxy.address.to_string(),
            false,
            None,
        ))
        .unwrap();
    assert!(client.request_simple(Method::GET, &url).await.is_err());
    assert!(
        tokio::time::timeout(Duration::from_millis(100), origin_events.recv())
            .await
            .is_err()
    );
}

#[tokio::test]
async fn proxy_negotiation_is_in_connection_deadline() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let task = tokio::spawn(async move {
        let (socket, _) = listener.accept().await.unwrap();
        tokio::time::sleep(Duration::from_secs(5)).await;
        drop(socket);
    });
    let mut config = config(Protocol::HTTP, address.to_string(), false, None);
    config.set_connect_timeout(100);
    let mut client = ProductOSHyperClient::new();
    client.try_build(&config).unwrap();
    let result = tokio::time::timeout(
        Duration::from_millis(1500),
        client.request_simple(Method::GET, "https://example.invalid/"),
    )
    .await
    .unwrap();
    task.abort();
    assert!(matches!(result, Err(ProductOSRequestError::Timeout(_))));
}
