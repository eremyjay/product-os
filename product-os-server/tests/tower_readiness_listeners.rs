#![cfg(all(
    feature = "framework-axum",
    feature = "core",
    feature = "executor_tokio",
    feature = "tls"
))]

use product_os_async_executor::TokioExecutor;
use product_os_router::backend::{Body, Request};
use product_os_server::backend::{Certificate, ProductOSServer, ServerConfig, TlsMode};
use rustls::pki_types::{pem::PemObject, CertificateDer, ServerName};
use std::{
    future::Future,
    pin::Pin,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc, Mutex,
    },
    task::{Context, Poll},
    time::Duration,
};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader};
use tower::{Layer, Service};

type TestServer = ProductOSServer<(), TokioExecutor, tokio::runtime::Handle>;

#[derive(Default)]
struct ReadinessTrace {
    next_instance: AtomicUsize,
    ready_instances: Mutex<Vec<usize>>,
    called_instances: Mutex<Vec<usize>>,
}

impl ReadinessTrace {
    fn instance(&self) -> usize {
        self.next_instance.fetch_add(1, Ordering::SeqCst)
    }
}

#[derive(Clone)]
struct ReservationLayer(Arc<ReadinessTrace>);

struct ReservationService<S> {
    inner: S,
    trace: Arc<ReadinessTrace>,
    instance: usize,
    reserved: bool,
}

impl<S: Clone> Clone for ReservationService<S> {
    fn clone(&self) -> Self {
        Self {
            inner: self.inner.clone(),
            trace: self.trace.clone(),
            instance: self.trace.instance(),
            reserved: false,
        }
    }
}

impl<S> Layer<S> for ReservationLayer {
    type Service = ReservationService<S>;

    fn layer(&self, inner: S) -> Self::Service {
        ReservationService {
            inner,
            trace: self.0.clone(),
            instance: self.0.instance(),
            reserved: false,
        }
    }
}

impl<S> Service<Request<Body>> for ReservationService<S>
where
    S: Service<Request<Body>> + Send + 'static,
    S::Future: Send + 'static,
    S::Error: Into<product_os_router::backend::BoxError> + 'static,
    S::Response: Send + 'static,
{
    type Response = S::Response;
    type Error = product_os_router::backend::BoxError;
    type Future = Pin<Box<dyn Future<Output = Result<Self::Response, Self::Error>> + Send>>;

    fn poll_ready(&mut self, cx: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        if self.reserved {
            return Poll::Ready(Ok(()));
        }
        match self.inner.poll_ready(cx) {
            Poll::Ready(Ok(())) => {
                self.reserved = true;
                self.trace
                    .ready_instances
                    .lock()
                    .unwrap()
                    .push(self.instance);
                Poll::Ready(Ok(()))
            }
            Poll::Ready(Err(error)) => Poll::Ready(Err(error.into())),
            Poll::Pending => Poll::Pending,
        }
    }

    fn call(&mut self, request: Request<Body>) -> Self::Future {
        assert!(
            self.reserved,
            "HTTP listener called a Tower service clone that was not made ready"
        );
        self.reserved = false;
        self.trace
            .called_instances
            .lock()
            .unwrap()
            .push(self.instance);
        let future = self.inner.call(request);
        Box::pin(async move { future.await.map_err(Into::into) })
    }
}

fn server_config(port: u16, secure: bool) -> ServerConfig {
    let mut config = ServerConfig::new();
    config.network.host = "127.0.0.1".into();
    config.network.port = port;
    config.network.secure = secure;
    config.network.protocol = if secure { "https" } else { "http" }.into();
    config.network.connect_info = true;
    if secure {
        config.tls_mode = TlsMode::Classical;
        config.certificate = Some(Certificate {
            file_kind: None,
            files: None,
            entries: None,
            names: Some(vec!["localhost".into()]),
            serial: None,
            valid_for: None,
        });
    }
    config
}

fn build_server(port: u16, secure: bool, trace: Arc<ReadinessTrace>) -> TestServer {
    let mut server = TestServer::new_with_config(server_config(port, secure));
    server
        .get_router()
        .add_backend_get("/ready", || async { "ready" });
    server
        .get_router()
        .add_backend_middleware(ReservationLayer(trace));
    server
}

fn assert_readiness_matches_calls(trace: &ReadinessTrace, expected: usize) {
    let ready = trace.ready_instances.lock().unwrap().clone();
    let called = trace.called_instances.lock().unwrap().clone();
    assert_eq!(called.len(), expected, "every request must reach the layer");
    assert_eq!(
        ready, called,
        "poll_ready and call must use the same service instance"
    );
}

async fn request_twice<S>(stream: &mut BufReader<S>)
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    for index in 0..2 {
        let connection = if index == 1 { "close" } else { "keep-alive" };
        stream
            .get_mut()
            .write_all(
                format!(
                    "GET /ready HTTP/1.1\r\nHost: localhost\r\nConnection: {connection}\r\n\r\n"
                )
                .as_bytes(),
            )
            .await
            .unwrap();

        let mut line = String::new();
        assert!(stream.read_line(&mut line).await.unwrap() > 0);
        assert!(line.starts_with("HTTP/1.1 200"), "{line}");
        let mut content_length = None;
        loop {
            line.clear();
            assert!(stream.read_line(&mut line).await.unwrap() > 0);
            if line == "\r\n" {
                break;
            }
            if let Some((name, value)) = line.split_once(':') {
                if name.eq_ignore_ascii_case("content-length") {
                    content_length = Some(value.trim().parse::<usize>().unwrap());
                }
            }
        }
        let mut body = vec![0; content_length.expect("Axum response content length")];
        stream.read_exact(&mut body).await.unwrap();
        assert_eq!(body, b"ready");
    }
}

fn free_port() -> u16 {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.local_addr().unwrap().port()
}

#[tokio::test]
async fn http_connections_poll_and_call_the_same_tower_instance() {
    tokio::time::timeout(Duration::from_secs(15), async {
        let port = free_port();
        let trace = Arc::new(ReadinessTrace::default());
        let mut server = build_server(port, false, trace.clone());
        let shutdown = server.shutdown_handle().unwrap();
        server.start(false).await.unwrap();

        for _ in 0..2 {
            let socket = tokio::net::TcpStream::connect(("127.0.0.1", port))
                .await
                .unwrap();
            request_twice(&mut BufReader::new(socket)).await;
        }

        assert_readiness_matches_calls(&trace, 4);
        shutdown.request();
    })
    .await
    .expect("HTTP readiness integration timed out");
}

#[tokio::test]
async fn https_connections_poll_and_call_the_same_tower_instance() {
    tokio::time::timeout(Duration::from_secs(15), async {
        let port = free_port();
        let trace = Arc::new(ReadinessTrace::default());
        let mut server = build_server(port, true, trace.clone());
        let certificate = server.tls_certificate_chain()[0].clone();
        let shutdown = server.shutdown_handle().unwrap();
        server.start(false).await.unwrap();

        let mut roots = rustls::RootCertStore::empty();
        for cert in CertificateDer::pem_slice_iter(&certificate) {
            roots.add(cert.unwrap()).unwrap();
        }
        let tls = rustls::ClientConfig::builder_with_provider(Arc::new(
            product_os_security::classical_tls::classical_tls_provider(),
        ))
        .with_protocol_versions(&[&rustls::version::TLS13])
        .unwrap()
        .with_root_certificates(roots)
        .with_no_client_auth();
        let connector = tokio_rustls::TlsConnector::from(Arc::new(tls));

        for _ in 0..2 {
            let socket = tokio::net::TcpStream::connect(("127.0.0.1", port))
                .await
                .unwrap();
            let stream = connector
                .connect(ServerName::try_from("localhost").unwrap(), socket)
                .await
                .unwrap();
            request_twice(&mut BufReader::new(stream)).await;
        }

        assert_readiness_matches_calls(&trace, 4);
        shutdown.request();
    })
    .await
    .expect("HTTPS readiness integration timed out");
}
