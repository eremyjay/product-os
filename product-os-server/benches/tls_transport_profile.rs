//! Measure TLS connection reuse and small, delayed streaming responses.
use http_body_util::{BodyExt, Full};
use hyper::{body::Bytes, Request};
use hyper_util::rt::TokioIo;
use product_os_flow::{Body, Response, Router};
use product_os_log_trace::LogTrace;
use product_os_security::certificates::{CertificateDer, Certificates, CertificatesFormat};
use product_os_server::ServerShutdown;
use std::{sync::Arc, time::Duration, time::Instant};
use tokio::net::TcpStream;
use tokio_rustls::{client::TlsStream, TlsConnector};

async fn connect(address: std::net::SocketAddr, connector: &TlsConnector) -> TlsStream<TcpStream> {
    let tcp = TcpStream::connect(address).await.unwrap();
    tcp.set_nodelay(true).unwrap();
    connector
        .connect(
            rustls::pki_types::ServerName::try_from("localhost").unwrap(),
            tcp,
        )
        .await
        .unwrap()
}

async fn sender(
    stream: TlsStream<TcpStream>,
) -> hyper::client::conn::http1::SendRequest<Full<Bytes>> {
    let (sender, connection) = hyper::client::conn::http1::handshake(TokioIo::new(stream))
        .await
        .unwrap();
    tokio::spawn(async move {
        let _ = connection.await;
    });
    sender
}

async fn request(sender: &mut hyper::client::conn::http1::SendRequest<Full<Bytes>>, path: &str) {
    let request = Request::builder()
        .uri(path)
        .header("host", "localhost")
        .body(Full::new(Bytes::new()))
        .unwrap();
    let response = sender.send_request(request).await.unwrap();
    assert_eq!(response.status(), 200);
    response.into_body().collect().await.unwrap();
}

fn p99(values: &mut [u128]) -> u128 {
    values.sort_unstable();
    values[(values.len() - 1) * 99 / 100]
}

fn main() {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap()
        .block_on(async {
            let certs = Certificates::new_self_signed(
                vec![],
                Some(vec!["localhost".into()]),
                None,
                None,
                None,
                Some(CertificatesFormat::Der),
            );
            let mut roots = rustls::RootCertStore::empty();
            roots
                .add(CertificateDer::from(certs.certificates[0].clone()))
                .unwrap();
            let reservation = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let address = reservation.local_addr().unwrap();
            drop(reservation);
            let mut router = Router::new();
            router.add_get("/static", || async { "hello" });
            router.add_get("/stream", || async {
                let chunks = futures::stream::unfold(0, |index| async move {
                    if index == 8 {
                        return None;
                    }
                    tokio::time::sleep(Duration::from_millis(1)).await;
                    Some((
                        Ok::<_, std::io::Error>(Bytes::from_static(b"small stream chunk")),
                        index + 1,
                    ))
                });
                Response::new(Body::from_stream(chunks))
            });
            let shutdown = ServerShutdown::new(Duration::from_secs(5));
            let server = tokio::spawn(
                product_os_flow::server::create_flow_https_service_with_shutdown(
                    address,
                    Some(certs),
                    router,
                    false,
                    LogTrace::noop(),
                    Some(shutdown.clone()),
                ),
            );
            for _ in 0..500 {
                if TcpStream::connect(address).await.is_ok() {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            println!("workload,connections,full,resumed,mean_us,p99_us");
            for resumption in [false, true] {
                let mut config = rustls::ClientConfig::builder_with_provider(Arc::new(
                    product_os_security::quantum_tls_provider(),
                ))
                .with_protocol_versions(&[&rustls::version::TLS13])
                .unwrap()
                .with_root_certificates(roots.clone())
                .with_no_client_auth();
                config.alpn_protocols = vec![b"http/1.1".to_vec()];
                if !resumption {
                    config.resumption = rustls::client::Resumption::disabled();
                }
                let connector = TlsConnector::from(Arc::new(config));
                let mut times = Vec::new();
                let (mut full, mut resumed) = (0, 0);
                for _ in 0..100 {
                    let start = Instant::now();
                    let stream = connect(address, &connector).await;
                    times.push(start.elapsed().as_micros());
                    match stream.get_ref().1.handshake_kind() {
                        Some(rustls::HandshakeKind::Resumed) => resumed += 1,
                        Some(_) => full += 1,
                        None => panic!("handshake incomplete"),
                    }
                    let mut sender = sender(stream).await;
                    request(&mut sender, "/static").await;
                }
                let mean = times.iter().sum::<u128>() / times.len() as u128;
                println!(
                    "{},100,{full},{resumed},{mean},{}",
                    if resumption { "resumption" } else { "full" },
                    p99(&mut times)
                );
            }
            let mut config = rustls::ClientConfig::builder_with_provider(Arc::new(
                product_os_security::quantum_tls_provider(),
            ))
            .with_protocol_versions(&[&rustls::version::TLS13])
            .unwrap()
            .with_root_certificates(roots)
            .with_no_client_auth();
            config.alpn_protocols = vec![b"http/1.1".to_vec()];
            let connector = TlsConnector::from(Arc::new(config));
            let mut sender = sender(connect(address, &connector).await).await;
            let mut times = Vec::new();
            for _ in 0..30 {
                let start = Instant::now();
                request(&mut sender, "/stream").await;
                times.push(start.elapsed().as_micros());
            }
            let mean = times.iter().sum::<u128>() / times.len() as u128;
            println!("stream,1,0,0,{mean},{}", p99(&mut times));
            drop(sender);
            shutdown.request();
            tokio::time::timeout(Duration::from_secs(10), server)
                .await
                .unwrap()
                .unwrap()
                .unwrap();
        });
}
