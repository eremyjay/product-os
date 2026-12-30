#![cfg(all(
    feature = "framework-flow",
    feature = "core",
    feature = "executor_tokio",
    feature = "tls"
))]

use product_os_async_executor::TokioExecutor;
use product_os_flow::{Body, Request, Response};
use product_os_router::pathway::{service_fn_with_context, RequestContext};
use product_os_server::backend::{ProductOSServer, ServerConfig, TlsMode};
use rustls::pki_types::{pem::PemObject, CertificateDer, ServerName};
use std::{sync::Arc, time::Duration};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

#[tokio::test]
async fn pathway_https_serves_requests_with_security_headers() {
    tokio::time::timeout(Duration::from_secs(10), async {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        drop(listener);
        let mut config = ServerConfig::new();
        config.network.host = "127.0.0.1".into();
        config.network.port = port;
        config.network.secure = true;
        config.network.protocol = "https".into();
        config.tls_mode = TlsMode::Classical;
        config.security = Some(serde_json::json!({"enable": true, "csrf": false}));
        let mut server: ProductOSServer<(), TokioExecutor, tokio::runtime::Handle> =
            ProductOSServer::new_with_config(config);
        let (token_sender, mut token_receiver) = tokio::sync::mpsc::unbounded_channel();
        server.get_router().add_pathway_service(
            "/pathway",
            service_fn_with_context(move |_: Request<Body>, context: RequestContext| {
                token_sender
                    .send(context.cancellation().unwrap().clone())
                    .unwrap();
                async {
                    Ok::<_, std::convert::Infallible>(Response::new(Body::from("Pathway HTTPS")))
                }
            }),
            |_: &Request<Body>| panic!("server context expected"),
        );
        let mut roots = rustls::RootCertStore::empty();
        for pem in server.tls_certificate_chain() {
            for certificate in CertificateDer::pem_slice_iter(pem) {
                roots.add(certificate.unwrap()).unwrap();
            }
        }
        let tls = rustls::ClientConfig::builder_with_provider(Arc::new(
            product_os_security::classical_tls::classical_tls_provider(),
        ))
        .with_protocol_versions(&[&rustls::version::TLS13])
        .unwrap()
        .with_root_certificates(roots)
        .with_no_client_auth();
        let shutdown = server.shutdown_handle().unwrap();
        server.start(false).await.unwrap();
        let socket = tokio::net::TcpStream::connect(("127.0.0.1", port))
            .await
            .unwrap();
        let mut stream = tokio_rustls::TlsConnector::from(Arc::new(tls))
            .connect(ServerName::try_from("localhost").unwrap(), socket)
            .await
            .unwrap();
        stream
            .write_all(b"GET /pathway HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")
            .await
            .unwrap();
        let mut response = String::new();
        stream.read_to_string(&mut response).await.unwrap();
        assert!(response.starts_with("HTTP/1.1 200"));
        assert!(response
            .to_ascii_lowercase()
            .contains("x-content-type-options: nosniff"));
        assert!(response.ends_with("Pathway HTTPS"));
        assert!(token_receiver.recv().await.unwrap().is_cancelled());
        shutdown.request();
    })
    .await
    .expect("Pathway HTTPS test timed out");
}
