#![cfg(feature = "std_hyper")]

use bytes::Bytes;
use http_body_util::Full;
use hyper::{service::service_fn, Response};
use hyper_util::rt::{TokioExecutor, TokioIo};
use product_os_request::{
    Method, ProductOSClient, ProductOSHyperClient, ProductOSRequester, Protocol,
};
use product_os_security::certificates::{Certificates, CertificatesFormat};
use std::{
    convert::Infallible,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};
use tokio::{
    net::TcpListener,
    task::{JoinHandle, JoinSet},
};

struct Server {
    address: std::net::SocketAddr,
    connections: Arc<AtomicUsize>,
    requests: Arc<Mutex<Vec<String>>>,
    task: JoinHandle<()>,
}

impl Drop for Server {
    fn drop(&mut self) {
        self.task.abort();
    }
}

async fn serve(tls: Option<rustls::ServerConfig>) -> Server {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let connections = Arc::new(AtomicUsize::new(0));
    let requests = Arc::new(Mutex::new(Vec::new()));
    let count = connections.clone();
    let records = requests.clone();
    let task = tokio::spawn(async move {
        let mut tasks = JoinSet::new();
        let acceptor = tls.map(|config| tokio_rustls::TlsAcceptor::from(Arc::new(config)));
        loop {
            tokio::select! {
                accepted = listener.accept() => {
                    let (socket, _) = accepted.unwrap();
                    count.fetch_add(1, Ordering::SeqCst);
                    let records = records.clone();
                    let acceptor = acceptor.clone();
                    tasks.spawn(async move {
                        let service = service_fn(move |request: hyper::Request<hyper::body::Incoming>| {
                            let records = records.clone();
                            async move {
                                let uri = request.uri().to_string();
                                records.lock().unwrap().push(uri.clone());
                                if uri.contains("/slow") {
                                    tokio::time::sleep(Duration::from_millis(100)).await;
                                }
                                let mut response = Response::new(Full::new(Bytes::from_static(b"ok")));
                                if uri.contains("/close") {
                                    response.headers_mut().insert("connection", "close".parse().unwrap());
                                }
                                Ok::<_, Infallible>(response)
                            }
                        });
                        if let Some(acceptor) = acceptor {
                            let stream = acceptor.accept(socket).await.unwrap();
                            let h2 = stream.get_ref().1.alpn_protocol() == Some(b"h2");
                            let io = TokioIo::new(stream);
                            if h2 {
                                let _ = hyper::server::conn::http2::Builder::new(TokioExecutor::new())
                                    .serve_connection(io, service).await;
                            } else {
                                let _ = hyper::server::conn::http1::Builder::new()
                                    .serve_connection(io, service).await;
                            }
                        } else {
                            let _ = hyper::server::conn::http1::Builder::new()
                                .serve_connection(TokioIo::new(socket), service).await;
                        }
                    });
                }
                _ = tasks.join_next(), if !tasks.is_empty() => {}
            }
        }
    });
    Server {
        address,
        connections,
        requests,
        task,
    }
}

fn count(server: &Server) -> usize {
    server.connections.load(Ordering::SeqCst)
}

fn config() -> ProductOSRequester {
    let mut config = ProductOSRequester::new();
    config.force_secure(false);
    config.set_timeout(5000);
    config
}

async fn exercise_pool<
    C: ProductOSClient<product_os_http_body::BodyBytes, product_os_http_body::BodyBytes> + Clone,
>(
    client: C,
    server: &Server,
) {
    let base = format!("http://{}", server.address);
    client
        .request_simple(Method::GET, &format!("{base}/one"))
        .await
        .unwrap();
    let clone = client.clone();
    clone
        .request_simple(Method::GET, &format!("{base}/two"))
        .await
        .unwrap();
    assert_eq!(count(server), 1, "clones share the idle pool");
    let slow = format!("{base}/slow");
    let (a, b) = tokio::join!(
        client.request_simple(Method::GET, &slow),
        clone.request_simple(Method::GET, &slow),
    );
    a.unwrap();
    b.unwrap();
    assert_eq!(
        count(server),
        2,
        "concurrent HTTP/1 requests use separate connections"
    );
    client
        .request_simple(Method::GET, &format!("{base}/close"))
        .await
        .unwrap();
    client
        .request_simple(Method::GET, &format!("{base}/close"))
        .await
        .unwrap();
    let before = count(server);
    clone
        .request_simple(Method::GET, &format!("{base}/after-close"))
        .await
        .unwrap();
    assert_eq!(count(server), before + 1, "closed connections are replaced");
}

#[tokio::test]
async fn hyper_pool_reuse_concurrency_and_closed_connections() {
    let server = serve(None).await;
    let mut client = ProductOSHyperClient::new();
    client.try_build(&config()).unwrap();
    exercise_pool(client, &server).await;
}

#[tokio::test]
async fn idle_timeout_and_zero_idle_limit_are_applied() {
    for limit in [0, 1] {
        let server = serve(None).await;
        let mut config = config();
        config.set_max_idle_per_host(limit);
        config.set_pool_idle_timeout(Some(Duration::from_millis(100)));
        let mut client = ProductOSHyperClient::new();
        client.try_build(&config).unwrap();
        let url = format!("http://{}/", server.address);
        client.request_simple(Method::GET, &url).await.unwrap();
        client.request_simple(Method::GET, &url).await.unwrap();
        assert_eq!(count(&server), if limit == 0 { 2 } else { 1 });
        tokio::time::sleep(Duration::from_millis(350)).await;
        let before = count(&server);
        client.request_simple(Method::GET, &url).await.unwrap();
        assert_eq!(count(&server), before + 1);
    }
}

#[tokio::test]
async fn canceled_http1_request_does_not_reuse_the_connection() {
    let server = serve(None).await;
    let mut client = ProductOSHyperClient::new();
    client.try_build(&config()).unwrap();
    let slow = format!("http://{}/slow", server.address);
    let worker = tokio::spawn({
        let client = client.clone();
        async move { client.request_simple(Method::GET, &slow).await }
    });
    tokio::time::timeout(Duration::from_secs(3), async {
        while server.requests.lock().unwrap().is_empty() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap();
    worker.abort();
    let _ = worker.await;
    client
        .request_simple(Method::GET, &format!("http://{}/next", server.address))
        .await
        .unwrap();
    assert_eq!(count(&server), 2);
}

#[tokio::test]
async fn proxy_pool_is_isolated_by_destination() {
    let proxy = serve(None).await;
    let mut config = config();
    config.set_proxy(Some((Protocol::HTTP, proxy.address.to_string())));
    let mut client = ProductOSHyperClient::new();
    client.try_build(&config).unwrap();
    for url in [
        "http://first.invalid/a",
        "http://first.invalid/b",
        "http://second.invalid/c",
        "http://first.invalid/d",
    ] {
        client.request_simple(Method::GET, url).await.unwrap();
    }
    assert_eq!(count(&proxy), 2);
    assert_eq!(
        *proxy.requests.lock().unwrap(),
        [
            "http://first.invalid/a",
            "http://first.invalid/b",
            "http://second.invalid/c",
            "http://first.invalid/d",
        ]
    );
}

#[tokio::test]
async fn connect_tunnels_are_reused_and_isolated_by_destination() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let cert = Certificates::new_self_signed(
        vec![],
        Some(vec!["127.0.0.1".into()]),
        None,
        None,
        None,
        Some(CertificatesFormat::Der),
    );
    let tls = rustls::ServerConfig::builder_with_provider(Arc::new(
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
    let first = serve(Some(tls.clone())).await;
    let second = serve(Some(tls)).await;
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let proxy_address = listener.local_addr().unwrap();
    let tunnels = Arc::new(AtomicUsize::new(0));
    let observed = tunnels.clone();
    let proxy = tokio::spawn(async move {
        let mut tasks = JoinSet::new();
        loop {
            tokio::select! {
                accepted = listener.accept() => {
                    let (mut socket, _) = accepted.unwrap();
                    observed.fetch_add(1, Ordering::SeqCst);
                    tasks.spawn(async move {
                        let mut head = Vec::new();
                        let mut byte = [0];
                        while !head.ends_with(b"\r\n\r\n") {
                            socket.read_exact(&mut byte).await.unwrap();
                            head.push(byte[0]);
                        }
                        let head = String::from_utf8(head).unwrap();
                        let target = head.split_whitespace().nth(1).unwrap();
                        let mut upstream = tokio::net::TcpStream::connect(target).await.unwrap();
                        socket.write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n").await.unwrap();
                        let _ = tokio::io::copy_bidirectional(&mut socket, &mut upstream).await;
                    });
                }
                _ = tasks.join_next(), if !tasks.is_empty() => {}
            }
        }
    });
    let mut config = ProductOSRequester::new();
    config.set_timeout(5000);
    config.add_trusted_certificate_der(cert.certificates[0].clone());
    config.set_proxy(Some((Protocol::HTTP, proxy_address.to_string())));
    let mut client = ProductOSHyperClient::new();
    client.try_build(&config).unwrap();
    for address in [first.address, first.address, second.address, first.address] {
        client
            .request_simple(Method::GET, &format!("https://{address}/"))
            .await
            .unwrap();
    }
    assert_eq!(tunnels.load(Ordering::SeqCst), 2);
    assert_eq!(count(&first), 1);
    assert_eq!(count(&second), 1);
    drop(client);
    proxy.abort();
}

#[tokio::test]
async fn tls_alpn_negotiates_http1_and_http2_with_reuse() {
    let cert = Certificates::new_self_signed(
        vec![],
        Some(vec!["127.0.0.1".into()]),
        None,
        None,
        None,
        Some(CertificatesFormat::Der),
    );
    for h2 in [false, true] {
        let mut tls = rustls::ServerConfig::builder_with_provider(Arc::new(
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
        tls.alpn_protocols = if h2 {
            vec![b"h2".to_vec(), b"http/1.1".to_vec()]
        } else {
            vec![b"http/1.1".to_vec()]
        };
        let server = serve(Some(tls)).await;
        let mut config = ProductOSRequester::new();
        config.set_timeout(5000);
        config.add_trusted_certificate_der(cert.certificates[0].clone());
        let mut client = ProductOSHyperClient::new();
        client.try_build(&config).unwrap();
        let url = format!("https://{}/", server.address);
        for _ in 0..2 {
            let response = client.request_simple(Method::GET, &url).await.unwrap();
            assert_eq!(
                response.try_version(),
                Some(if h2 {
                    product_os_http::Version::HTTP_2
                } else {
                    product_os_http::Version::HTTP_11
                })
            );
        }
        assert_eq!(count(&server), 1);
    }
}
