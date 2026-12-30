//! Loopback TLS HTTP/1 and HTTP/2 profile with a locally trusted certificate.
use http_body_util::{BodyExt, Full};
use hyper::{body::Bytes, Request};
use hyper_util::rt::{TokioExecutor, TokioIo};
use product_os_log_trace::LogTrace;
use product_os_router::ProductOSRouter;
use product_os_security::certificates::{CertificateDer, Certificates, CertificatesFormat};
use product_os_server::ServerShutdown;
use std::{
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::net::TcpStream;
use tokio_rustls::{client::TlsStream, TlsConnector};

enum Sender {
    H1(hyper::client::conn::http1::SendRequest<Full<Bytes>>),
    H2(hyper::client::conn::http2::SendRequest<Full<Bytes>>),
}

impl Sender {
    async fn request(&mut self, path: &str) {
        let request = Request::builder()
            .uri(format!("https://localhost{path}"))
            .header("host", "localhost")
            .body(Full::new(Bytes::new()))
            .unwrap();
        let response = match self {
            Self::H1(sender) => sender.send_request(request).await.unwrap(),
            Self::H2(sender) => sender.send_request(request).await.unwrap(),
        };
        assert_eq!(response.status(), 200);
        let _ = response.into_body().collect().await.unwrap();
    }
}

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

async fn sender(address: std::net::SocketAddr, connector: &TlsConnector, h2: bool) -> Sender {
    let stream = TokioIo::new(connect(address, connector).await);
    if h2 {
        let (sender, connection) =
            hyper::client::conn::http2::handshake(TokioExecutor::new(), stream)
                .await
                .unwrap();
        tokio::spawn(async move {
            let _ = connection.await;
        });
        Sender::H2(sender)
    } else {
        let (sender, connection) = hyper::client::conn::http1::handshake(stream).await.unwrap();
        tokio::spawn(async move {
            let _ = connection.await;
        });
        Sender::H1(sender)
    }
}

fn main() {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    runtime.block_on(async {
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
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        drop(listener);
        let mut router = ProductOSRouter::new();
        router.add_get("/static", || async { "hello" });
        router.add_get(
            "/items/:id",
            |product_os_router::shared::Path(id): product_os_router::shared::Path<u64>| async move {
                id.to_string()
            },
        );
        let shutdown = ServerShutdown::new(Duration::from_secs(5));
        #[cfg(all(feature = "framework-flow", not(feature = "framework-axum")))]
        let server = tokio::spawn(product_os_server::create_flow_https_service_with_shutdown(
            address,
            Some(certs),
            match router {
                ProductOSRouter::Flow(router) => router,
            },
            false,
            LogTrace::noop(),
            Some(shutdown.clone()),
        ));
        #[cfg(feature = "framework-axum")]
        let server = tokio::spawn(
            product_os_server::create_https_tokio_service_with_alpn_and_log_trace_with_shutdown(
                address,
                Some(certs),
                router.into_axum_router(),
                false,
                vec![b"h2".to_vec(), b"http/1.1".to_vec()],
                LogTrace::noop(),
                Some(shutdown.clone()),
            ),
        );
        let mut ready = false;
        for _ in 0..500 {
            if TcpStream::connect(address).await.is_ok() {
                ready = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert!(ready, "TLS server did not start");
        let iterations = std::env::var("BENCH_ITERATIONS")
            .ok()
            .and_then(|n| n.parse::<usize>().ok())
            .filter(|n| *n > 0)
            .unwrap_or(1_000);
        println!("protocol,workload,concurrency,requests_per_second,p95_us,p99_us");
        for h2 in [false, true] {
            let protocol = if h2 { "h2" } else { "http1" };
            let mut config = rustls::ClientConfig::builder_with_provider(Arc::new(
                product_os_security::quantum_tls_provider(),
            ))
            .with_protocol_versions(&[&rustls::version::TLS13])
            .unwrap()
            .with_root_certificates(roots.clone())
            .with_no_client_auth();
            config.alpn_protocols = vec![if h2 {
                b"h2".to_vec()
            } else {
                b"http/1.1".to_vec()
            }];
            let connector = TlsConnector::from(Arc::new(config));
            for (label, path) in [("static", "/static"), ("parameter", "/items/42")] {
                for concurrency in [1usize, 8] {
                    let mut senders = Vec::new();
                    if h2 {
                        let Sender::H2(base) = sender(address, &connector, true).await else {
                            unreachable!()
                        };
                        for _ in 0..concurrency {
                            senders.push(Sender::H2(base.clone()));
                        }
                    } else {
                        for _ in 0..concurrency {
                            senders.push(sender(address, &connector, false).await);
                        }
                    }
                    for sender in &mut senders {
                        for _ in 0..20 {
                            sender.request(path).await;
                        }
                    }
                    let start = Instant::now();
                    let tasks: Vec<_> = senders
                        .into_iter()
                        .map(|mut sender| {
                            tokio::spawn(async move {
                                let mut times = Vec::with_capacity(iterations);
                                for _ in 0..iterations {
                                    let start = Instant::now();
                                    sender.request(path).await;
                                    times.push(start.elapsed().as_micros());
                                }
                                times
                            })
                        })
                        .collect();
                    let mut times = Vec::with_capacity(iterations * concurrency);
                    for task in tasks {
                        times.extend(task.await.unwrap());
                    }
                    let elapsed = start.elapsed().as_secs_f64();
                    times.sort_unstable();
                    let n = times.len();
                    println!(
                        "{protocol},{label},{concurrency},{:.0},{},{}",
                        n as f64 / elapsed,
                        times[(n - 1) * 95 / 100],
                        times[(n - 1) * 99 / 100]
                    );
                }
            }
        }
        shutdown.request();
        server.await.unwrap().unwrap();
    });
}
