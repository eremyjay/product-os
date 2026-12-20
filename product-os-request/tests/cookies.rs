#![cfg(feature = "hyper_cookies")]

mod support;

use product_os_http_body::BodyBytes;
use product_os_request::{Method, ProductOSClient, ProductOSHyperClient, ProductOSRequester};
use product_os_security::certificates::{Certificates, CertificatesFormat};
use std::sync::Arc;
use support::{HttpFixture, RecordedRequest};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
    sync::mpsc,
};

fn cookie(request: &RecordedRequest) -> Option<&str> {
    request
        .headers
        .iter()
        .find(|(name, _)| name == "cookie")
        .map(|(_, value)| value.as_str())
}

async fn exercise<C>(client: C, independent: C)
where
    C: ProductOSClient<BodyBytes, BodyBytes> + Clone,
{
    let first = HttpFixture::new();
    let second = HttpFixture::new();
    first.respond(
        "/set",
        200,
        &[
            ("Set-Cookie", "session=one; Path=/"),
            ("Set-Cookie", "private=two; Path=/private"),
            ("Set-Cookie", "expired=gone; Max-Age=0; Path=/"),
        ],
    );
    first.respond(
        "/redirect",
        302,
        &[
            ("Location", "/private/next"),
            ("Set-Cookie", "hop=three; Path=/"),
        ],
    );
    let other = second.url("/middle").replace("127.0.0.1", "localhost");
    first.respond("/cross", 302, &[("Location", &other)]);
    second.respond("/middle", 302, &[("Location", &first.url("/end"))]);

    client
        .request_simple(Method::GET, &first.url("/set"))
        .await
        .unwrap();
    let cloned = client.clone();
    cloned
        .request_simple(Method::GET, &first.url("/private/inspect"))
        .await
        .unwrap();
    independent
        .request_simple(Method::GET, &first.url("/private/independent"))
        .await
        .unwrap();
    client
        .request_simple(Method::GET, &first.url("/redirect"))
        .await
        .unwrap();

    let mut explicit = client.new_request(Method::GET, &first.url("/private/explicit"));
    explicit.add_header("Cookie", "manual=only", true);
    client.request(explicit).await.unwrap();
    let mut cross = client.new_request(Method::GET, &first.url("/cross"));
    cross.add_header("Cookie", "manual=secret", true);
    client.request(cross).await.unwrap();

    let records = first.requests();
    let stored = cookie(&records[1]).unwrap();
    assert!(stored.contains("session=one") && stored.contains("private=two"));
    assert!(!stored.contains("expired="));
    assert_eq!(cookie(&records[2]), None);
    let redirected = cookie(&records[4]).unwrap();
    assert!(redirected.contains("hop=three") && redirected.contains("private=two"));
    assert_eq!(cookie(&records[5]), Some("manual=only"));
    assert_eq!(cookie(&records[6]), Some("manual=secret"));
    assert_eq!(cookie(&second.requests()[0]), None);
    let returned = cookie(&records[7]).unwrap();
    assert!(!returned.contains("manual="));
    assert!(returned.contains("session=one"));
}

fn config() -> ProductOSRequester {
    let mut config = ProductOSRequester::new();
    config.force_secure(false);
    config.set_timeout(5000);
    config
}

async fn tls_fixture() -> (
    String,
    Certificates,
    mpsc::UnboundedReceiver<String>,
    tokio::task::JoinHandle<()>,
) {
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
    let acceptor = tokio_rustls::TlsAcceptor::from(Arc::new(tls));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let (sender, receiver) = mpsc::unbounded_channel();
    let task = tokio::spawn(async move {
        loop {
            let (socket, _) = listener.accept().await.unwrap();
            let acceptor = acceptor.clone();
            let sender = sender.clone();
            tokio::spawn(async move {
                let Ok(mut stream) = acceptor.accept(socket).await else {
                    return;
                };
                let mut bytes = Vec::new();
                while !bytes.ends_with(b"\r\n\r\n") && bytes.len() < 16384 {
                    let mut byte = [0];
                    if stream.read_exact(&mut byte).await.is_err() {
                        return;
                    }
                    bytes.push(byte[0]);
                }
                let request = String::from_utf8_lossy(&bytes).into_owned();
                let set = if request.starts_with("GET /set ") {
                    "Set-Cookie: secret=secure; Secure; Path=/\r\n"
                } else {
                    ""
                };
                let _ = sender.send(request);
                let response = format!(
                    "HTTP/1.1 200 OK\r\n{set}Content-Length: 0\r\nConnection: close\r\n\r\n"
                );
                let _ = stream.write_all(response.as_bytes()).await;
            });
        }
    });
    (format!("https://{address}"), cert, receiver, task)
}

async fn secure_cookie_flow<C: ProductOSClient<BodyBytes, BodyBytes>>(
    client: C,
    base: &str,
    mut requests: mpsc::UnboundedReceiver<String>,
) {
    let plain = HttpFixture::new();
    client
        .request_simple(Method::GET, &format!("{base}/set"))
        .await
        .unwrap();
    assert!(requests.recv().await.unwrap().starts_with("GET /set "));
    client
        .request_simple(Method::GET, &format!("{base}/inspect"))
        .await
        .unwrap();
    assert!(requests
        .recv()
        .await
        .unwrap()
        .to_ascii_lowercase()
        .contains("cookie: secret=secure"));
    client
        .request_simple(Method::GET, &plain.url("/inspect"))
        .await
        .unwrap();
    assert_eq!(cookie(&plain.requests()[0]), None);
}

#[tokio::test]
async fn hyper_secure_cookie_requires_https() {
    let (base, cert, requests, task) = tls_fixture().await;
    let mut config = config();
    config.add_trusted_certificate_der(cert.certificates[0].clone());
    let mut client = ProductOSHyperClient::new();
    client.try_build(&config).unwrap();
    secure_cookie_flow(client, &base, requests).await;
    task.abort();
}

#[tokio::test]
async fn hyper_cookie_lifecycle() {
    let mut client = ProductOSHyperClient::new();
    let mut independent = ProductOSHyperClient::new();
    client.try_build(&config()).unwrap();
    independent.try_build(&config()).unwrap();
    exercise(client, independent).await;
}
