#![cfg(all(feature = "std_hyper", feature = "distributed-tracing"))]

use opentelemetry::trace::TracerProvider;
use opentelemetry_sdk::trace::SdkTracerProvider;
use product_os_log_trace::{
    opentelemetry::{extract, TracingSpanHook},
    spans::{SpanDescriptor, SpanKind, SpanOutcome, SpanTrace},
};
use product_os_request::{
    Method, ProductOSClient, ProductOSHyperClient, ProductOSRequester, TracePropagation,
};
use product_os_security::certificates::{Certificates, CertificatesFormat};
use std::{
    io::{Read, Write},
    net::TcpListener,
    sync::Arc,
    thread::JoinHandle,
    time::{Duration, Instant},
};
use tracing_subscriber::prelude::*;

fn server(cert: &Certificates, location: Option<String>) -> (String, JoinHandle<String>) {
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
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    listener.set_nonblocking(true).unwrap();
    let worker = std::thread::spawn(move || {
        let until = Instant::now() + Duration::from_secs(5);
        let socket = loop {
            match listener.accept() {
                Ok((socket, _)) => break socket,
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock && Instant::now() < until => {
                    std::thread::sleep(Duration::from_millis(5))
                }
                Err(e) => panic!("TLS fixture accept failed: {e}"),
            }
        };
        socket.set_nonblocking(false).unwrap();
        socket
            .set_read_timeout(Some(Duration::from_secs(3)))
            .unwrap();
        let connection = rustls::ServerConnection::new(Arc::new(config)).unwrap();
        let mut stream = rustls::StreamOwned::new(connection, socket);
        let mut request = Vec::new();
        let mut byte = [0];
        while !request.ends_with(b"\r\n\r\n") {
            stream.read_exact(&mut byte).unwrap();
            request.push(byte[0]);
            assert!(request.len() < 16384);
        }
        let response = match location {
            Some(location) => format!("HTTP/1.1 302 Found\r\nLocation: {location}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"),
            None => "HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok".into(),
        };
        stream.write_all(response.as_bytes()).unwrap();
        stream.flush().unwrap();
        String::from_utf8(request).unwrap()
    });
    (format!("https://{address}/"), worker)
}

fn header<'a>(request: &'a str, name: &str) -> Option<&'a str> {
    request
        .lines()
        .filter_map(|line| line.split_once(':'))
        .find(|(key, _)| key.eq_ignore_ascii_case(name))
        .map(|(_, value)| value.trim())
}

async fn exercise<
    C: ProductOSClient<product_os_http_body::BodyBytes, product_os_http_body::BodyBytes>,
>(
    make_client: impl FnOnce(TracePropagation, &Certificates) -> C,
) {
    let cert = Certificates::new_self_signed(
        vec![],
        Some(vec!["127.0.0.1".into()]),
        None,
        None,
        None,
        Some(CertificatesFormat::Der),
    );
    let (last, last_worker) = server(&cert, None);
    let (middle, middle_worker) = server(&cert, Some(last.clone()));
    let (first, first_worker) = server(&cert, Some(middle.clone()));
    let policy =
        TracePropagation::new([first.trim_end_matches('/'), last.trim_end_matches('/')]).unwrap();
    let client = make_client(policy, &cert);
    static ROOT: SpanDescriptor = SpanDescriptor::new("test.root", SpanKind::Server, &[]);
    let root = SpanTrace::new(TracingSpanHook).start(&ROOT, &[], None);
    let root_context = root.context().unwrap();
    let mut request = client.new_request(Method::GET, &format!("{first}?token=PRIVATE_SECRET"));
    request.add_header("traceparent", "stale-parent", false);
    request.add_header("tracestate", "stale=state", false);
    request.add_header("baggage", "secret=PRIVATE_SECRET", false);
    let response = root.scope_future(client.request(request)).await.unwrap();
    assert_eq!(response.status_code(), 200);
    root.end(SpanOutcome::Completed);
    let first = first_worker.join().unwrap();
    let middle = middle_worker.join().unwrap();
    let last = last_worker.join().unwrap();
    for request in [&first, &last] {
        let context = extract(
            header(request, "traceparent").unwrap(),
            header(request, "tracestate"),
        )
        .unwrap();
        assert_eq!(context.trace_id(), root_context.trace_id());
        assert_ne!(context.span_id(), root_context.span_id());
        assert!(header(request, "baggage").is_none());
        assert_ne!(header(request, "tracestate"), Some("stale=state"));
    }
    for name in ["traceparent", "tracestate", "baggage"] {
        assert!(header(&middle, name).is_none());
    }
}

#[tokio::test(flavor = "current_thread")]
async fn active_context_is_rechecked_on_hyper_redirects() {
    let provider = SdkTracerProvider::builder().build();
    let subscriber = tracing_subscriber::registry()
        .with(tracing_opentelemetry::layer().with_tracer(provider.tracer("test")));
    let _subscriber = tracing::subscriber::set_default(subscriber);
    exercise(|policy, cert| {
        let mut config = ProductOSRequester::new();
        config.set_timeout(5000);
        config.add_trusted_certificate_der(cert.certificates[0].clone());
        let mut client = ProductOSHyperClient::new();
        client.try_build(&config).unwrap();
        client.set_trace_propagation(policy);
        client
    })
    .await;
}

#[cfg(feature = "stream_hyper")]
#[tokio::test(flavor = "current_thread")]
async fn streaming_spans_end_once_for_completion_failure_and_drop() {
    use opentelemetry_sdk::{
        error::OTelSdkResult,
        trace::{SpanData, SpanExporter},
    };
    use std::sync::Mutex;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    #[derive(Clone, Debug, Default)]
    struct Capture(Arc<Mutex<Vec<SpanData>>>);
    impl SpanExporter for Capture {
        async fn export(&self, spans: Vec<SpanData>) -> OTelSdkResult {
            self.0.lock().unwrap().extend(spans);
            Ok(())
        }
    }
    let capture = Capture::default();
    let provider = SdkTracerProvider::builder()
        .with_simple_exporter(capture.clone())
        .build();
    let subscriber = tracing_subscriber::registry()
        .with(tracing_opentelemetry::layer().with_tracer(provider.tracer("test")));
    let _subscriber = tracing::subscriber::set_default(subscriber);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/", listener.local_addr().unwrap());
    let server = tokio::spawn(async move {
        for length in [2, 10, 2] {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut headers = Vec::new();
            let mut byte = [0];
            while !headers.ends_with(b"\r\n\r\n") {
                socket.read_exact(&mut byte).await.unwrap();
                headers.push(byte[0]);
            }
            socket.write_all(format!("HTTP/1.1 200 OK\r\nContent-Length: {length}\r\nConnection: close\r\n\r\nok").as_bytes()).await.unwrap();
        }
    });
    let mut config = ProductOSRequester::new();
    config.force_secure(false);
    config.set_timeout(5000);
    let mut client = ProductOSHyperClient::new();
    client.try_build(&config).unwrap();
    let mut complete = client
        .request_stream(client.new_request(Method::GET, &url))
        .await
        .unwrap();
    while client.next_bytes(&mut complete).await.unwrap().is_some() {}
    drop(complete);
    let mut failed = client
        .request_stream(client.new_request(Method::GET, &url))
        .await
        .unwrap();
    loop {
        match client.next_bytes(&mut failed).await {
            Ok(Some(_)) => {}
            Err(_) => break,
            Ok(None) => panic!("truncated body unexpectedly completed"),
        }
    }
    drop(failed);
    let early = client
        .request_stream(client.new_request(Method::GET, &url))
        .await
        .unwrap();
    drop(early);
    server.await.unwrap();
    provider.force_flush().unwrap();
    let spans = capture.0.lock().unwrap();
    let body: Vec<_> = spans
        .iter()
        .filter(|span| span.name == "http.client.response.body")
        .collect();
    assert_eq!(body.len(), 3);
    assert!(body
        .iter()
        .any(|span| matches!(span.status, opentelemetry::trace::Status::Error { .. })));
    assert!(body.iter().any(|span| span
        .attributes
        .iter()
        .any(|field| field.key.as_str() == "product_os.outcome"
            && field.value.as_str() == "interrupted")));
}
