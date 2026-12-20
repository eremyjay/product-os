#![cfg(feature = "std_hyper")]

mod support;

use product_os_http_body::BodyBytes;
use product_os_request::{
    ConfigurationError, Method, ProductOSClient, ProductOSRequestError, ProductOSRequester,
    Protocol, ProxyError,
};

async fn exercise<C: ProductOSClient<BodyBytes, BodyBytes>>(
    client: &mut C,
    build: impl Fn(&mut C, &ProductOSRequester) -> Result<(), ProductOSRequestError>,
) {
    let target = support::HttpFixture::new();
    let mut valid = ProductOSRequester::new();
    valid.force_secure(false);
    valid.set_timeout(5000);
    build(client, &valid).unwrap();
    let invalid_text = product_os_request::ProductOSResponse::from_body(
        BodyBytes::new(bytes::Bytes::from_static(b"\xff")),
        "http://example.test/".into(),
    );
    assert!(matches!(
        client.text(invalid_text).await,
        Err(ProductOSRequestError::Decode(
            product_os_request::DecodeError::Text
        ))
    ));
    #[cfg(feature = "json")]
    {
        let invalid_json = product_os_request::ProductOSResponse::from_body(
            BodyBytes::new(bytes::Bytes::from_static(b"PRIVATE_SECRET")),
            "http://example.test/".into(),
        );
        let error = client.json(invalid_json).await.unwrap_err();
        assert!(matches!(
            error,
            ProductOSRequestError::Decode(product_os_request::DecodeError::Json)
        ));
        assert!(!format!("{error:?} {error}").contains("PRIVATE_SECRET"));
    }

    let mut cert = valid.clone();
    cert.add_trusted_certificate_der(vec![1, 2, 3]);
    let mut proxy = valid.clone();
    proxy.set_proxy(Some((
        Protocol::HTTP,
        "http://user:PRIVATE_SECRET@/".into(),
    )));
    let mut timeout = valid.clone();
    timeout.set_timeout(u64::MAX);
    let mut headers = valid.clone();
    headers.add_header("bad name", "PRIVATE_SECRET", true);

    for (invalid, expected) in [
        (cert, ConfigurationError::InvalidCertificate),
        (proxy, ConfigurationError::InvalidProxy),
        (timeout, ConfigurationError::InvalidTimeout),
        (headers, ConfigurationError::InvalidHeader),
    ] {
        let error = build(client, &invalid).unwrap_err();
        assert!(matches!(error, ProductOSRequestError::Configuration(kind) if kind == expected));
        assert!(!format!("{error:?} {error}").contains("PRIVATE_SECRET"));
        let error = client
            .request_simple(Method::GET, &target.url("/get"))
            .await
            .err()
            .unwrap();
        assert!(matches!(error, ProductOSRequestError::Configuration(kind) if kind == expected));
        client.build(&invalid);
        assert!(matches!(
            client.request_simple(Method::GET, &target.url("/get")).await,
            Err(ProductOSRequestError::Configuration(kind)) if kind == expected
        ));
        assert!(target.requests().is_empty());
    }

    build(client, &valid).unwrap();
    assert_eq!(
        client
            .request_simple(Method::GET, &target.url("/get"))
            .await
            .unwrap()
            .status_code(),
        200
    );
    assert_eq!(target.requests().len(), 1);

    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    drop(listener);
    let url = format!("http://{address}/?token=PRIVATE_SECRET");
    let error = client
        .request_simple(Method::GET, &url)
        .await
        .err()
        .unwrap();
    assert!(
        matches!(error, ProductOSRequestError::Connection),
        "{error:?}"
    );
    assert!(!format!("{error:?} {error}").contains("PRIVATE_SECRET"));

    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    drop(listener);
    let mut unavailable_proxy = valid.clone();
    unavailable_proxy.set_proxy(Some((
        Protocol::HTTP,
        format!("user:PRIVATE_SECRET@{address}"),
    )));
    build(client, &unavailable_proxy).unwrap();
    let error = client
        .request_simple(Method::GET, &target.url("/get"))
        .await
        .err()
        .unwrap();
    assert!(
        matches!(error, ProductOSRequestError::Proxy(_)),
        "{error:?}"
    );
    assert!(!format!("{error:?} {error}").contains("PRIVATE_SECRET"));

    let proxy = support::HttpFixture::new();
    proxy.respond(
        &target.url("/get"),
        407,
        &[("Proxy-Authenticate", "Basic realm=test")],
    );
    let mut proxied = valid.clone();
    proxied.set_proxy(Some((
        Protocol::HTTP,
        format!(
            "user:PRIVATE_SECRET@{}",
            proxy
                .url("/")
                .trim_start_matches("http://")
                .trim_end_matches('/')
        ),
    )));
    build(client, &proxied).unwrap();
    let error = client
        .request_simple(Method::GET, &target.url("/get"))
        .await
        .err()
        .unwrap();
    assert!(
        matches!(
            error,
            ProductOSRequestError::Proxy(ProxyError::Authentication)
        ),
        "{error:?}"
    );
    assert!(!format!("{error:?} {error}").contains("PRIVATE_SECRET"));
    assert_eq!(target.requests().len(), 1);
}

#[cfg(feature = "std_hyper")]
#[tokio::test]
async fn hyper_configuration_and_errors() {
    let mut client = product_os_request::ProductOSHyperClient::new();
    exercise(&mut client, |client, config| client.try_build(config)).await;
}

#[cfg(feature = "json")]
#[test]
fn json_serialization_failure_is_typed_and_atomic() {
    struct Fails;
    impl serde::Serialize for Fails {
        fn serialize<S: serde::Serializer>(&self, _: S) -> Result<S::Ok, S::Error> {
            Err(serde::ser::Error::custom("PRIVATE_SECRET"))
        }
    }
    let mut request = product_os_request::ProductOSRequest::<BodyBytes>::new(
        Method::POST,
        "http://example.test/",
    );
    request
        .try_set_json(&serde_json::json!({"original": true}))
        .unwrap();
    let error = request.try_set_json(&Fails).unwrap_err();
    assert!(matches!(
        error,
        ProductOSRequestError::Serialization(product_os_request::SerializationError::Json)
    ));
    assert!(!format!("{error:?} {error}").contains("PRIVATE_SECRET"));
    assert!(request.body.is_some());
}

#[cfg(feature = "form")]
#[test]
fn form_serialization_failure_converts_to_typed_error() {
    struct Fails;
    impl serde::Serialize for Fails {
        fn serialize<S: serde::Serializer>(&self, _: S) -> Result<S::Ok, S::Error> {
            Err(serde::ser::Error::custom("PRIVATE_SECRET"))
        }
    }
    let mut request = product_os_request::ProductOSRequest::<BodyBytes>::new(
        Method::POST,
        "http://example.test/",
    );
    let error: ProductOSRequestError = request.try_set_form(&Fails).unwrap_err().into();
    assert!(matches!(
        error,
        ProductOSRequestError::Serialization(product_os_request::SerializationError::Form)
    ));
    assert!(!format!("{error:?} {error}").contains("PRIVATE_SECRET"));
    assert!(request.body.is_none());
}
