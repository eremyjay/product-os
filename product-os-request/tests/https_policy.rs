#![cfg(feature = "std_hyper")]

mod support;

use product_os_request::{
    Method, ProductOSClient, ProductOSHyperClient, ProductOSRequestError, ProductOSRequester,
};
use product_os_security::certificates::{Certificates, CertificatesFormat};
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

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

fn tls_server(cert: &Certificates, response: String) -> (String, JoinHandle<()>) {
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
        let deadline = Instant::now() + Duration::from_secs(5);
        let socket = loop {
            match listener.accept() {
                Ok((socket, _)) => break socket,
                Err(error)
                    if error.kind() == std::io::ErrorKind::WouldBlock
                        && Instant::now() < deadline =>
                {
                    std::thread::sleep(Duration::from_millis(5));
                }
                Err(_) => return,
            }
        };
        socket.set_nonblocking(false).unwrap();
        socket
            .set_read_timeout(Some(Duration::from_secs(3)))
            .unwrap();
        socket
            .set_write_timeout(Some(Duration::from_secs(3)))
            .unwrap();
        let connection = rustls::ServerConnection::new(Arc::new(config)).unwrap();
        let mut stream = rustls::StreamOwned::new(connection, socket);
        let mut request = [0; 4096];
        if stream.read(&mut request).is_ok_and(|n| n > 0) {
            let _ = stream.write_all(response.as_bytes());
            let _ = stream.flush();
        }
    });
    (format!("https://{address}/"), worker)
}

#[tokio::test]
async fn trusted_and_untrusted_tls() {
    let cert = certificate();
    let response = "HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok";
    let (url, worker) = tls_server(&cert, response.into());
    let mut requester = ProductOSRequester::new();
    requester.set_timeout(5000);
    requester.add_trusted_certificate_der(cert.certificates[0].clone());
    let mut client = ProductOSHyperClient::new();
    client.try_build(&requester).unwrap();
    assert_eq!(
        client
            .request_simple(Method::GET, &url)
            .await
            .unwrap()
            .status_code(),
        200
    );
    worker.join().unwrap();

    let (url, worker) = tls_server(&cert, response.into());
    let client = ProductOSHyperClient::new();
    assert!(matches!(
        client.request_simple(Method::GET, &url).await,
        Err(ProductOSRequestError::Tls(_))
    ));
    worker.join().unwrap();
}

#[tokio::test]
async fn secure_policy_rejects_http_and_allows_explicit_opt_in() {
    let server = support::HttpFixture::new();
    let mut client = ProductOSHyperClient::new();
    let url = server.url("/get");
    assert!(matches!(
        client.request_simple(Method::GET, &url).await,
        Err(ProductOSRequestError::HttpsRequired)
    ));
    assert!(server.requests().is_empty());
    let mut requester = ProductOSRequester::new();
    requester.force_secure(false);
    client.try_build(&requester).unwrap();
    assert_eq!(
        client
            .request_simple(Method::GET, &url)
            .await
            .unwrap()
            .status_code(),
        200
    );
    assert_eq!(server.requests().len(), 1);
}

#[tokio::test]
async fn secure_policy_rejects_redirect_to_http() {
    let target = support::HttpFixture::new();
    let cert = certificate();
    let response = format!(
        "HTTP/1.1 302 Found\r\nLocation: {}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
        target.url("/get")
    );
    let (url, worker) = tls_server(&cert, response);
    let mut requester = ProductOSRequester::new();
    requester.add_trusted_certificate_der(cert.certificates[0].clone());
    let mut client = ProductOSHyperClient::new();
    client.try_build(&requester).unwrap();
    assert!(matches!(
        client.request_simple(Method::GET, &url).await,
        Err(ProductOSRequestError::HttpsRequired)
    ));
    worker.join().unwrap();
    assert!(target.requests().is_empty());
}

#[tokio::test]
async fn invalid_configuration_blocks_previous_client_until_rebuilt() {
    let server = support::HttpFixture::new();
    let mut requester = ProductOSRequester::new();
    requester.force_secure(false);
    let mut client = ProductOSHyperClient::new();
    client.try_build(&requester).unwrap();
    requester.add_trusted_certificate_der(vec![1, 2, 3]);
    assert!(matches!(
        client.try_build(&requester),
        Err(ProductOSRequestError::Configuration(
            product_os_request::ConfigurationError::InvalidCertificate
        ))
    ));
    assert!(matches!(
        client
            .request_simple(Method::GET, &server.url("/get"))
            .await,
        Err(ProductOSRequestError::Configuration(
            product_os_request::ConfigurationError::InvalidCertificate
        ))
    ));
    client.build(&requester);
    assert!(client
        .request_simple(Method::GET, &server.url("/get"))
        .await
        .is_err());
    assert!(server.requests().is_empty());
    let mut valid = ProductOSRequester::new();
    valid.force_secure(false);
    client.try_build(&valid).unwrap();
    assert_eq!(
        client
            .request_simple(Method::GET, &server.url("/get"))
            .await
            .unwrap()
            .status_code(),
        200
    );
}

#[tokio::test]
async fn rejects_non_http_and_incomplete_urls_without_connecting() {
    let mut requester = ProductOSRequester::new();
    requester.force_secure(false);
    let mut client = ProductOSHyperClient::new();
    client.try_build(&requester).unwrap();
    for url in [
        "ftp://example.com/file",
        "/relative",
        "http:///missing-host",
        "https://user:secret@example.com/",
    ] {
        assert!(
            matches!(
                client.request_simple(Method::GET, url).await,
                Err(ProductOSRequestError::InvalidUri(_))
            ),
            "{url}"
        );
    }
}
