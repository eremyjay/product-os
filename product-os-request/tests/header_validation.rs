#![cfg(feature = "std_hyper")]

mod support;

use product_os_http::Request;
use product_os_http_body::BodyBytes;
use product_os_request::{Method, ProductOSClient, ProductOSRequester};
use support::HttpFixture;

fn config() -> ProductOSRequester {
    let mut config = ProductOSRequester::new();
    config.force_secure(false);
    config.set_timeout(5000);
    config.add_header("X-Default", "default", false);
    config.add_header("X-Multi", "default-one", false);
    config.add_header("x-multi", "default-two", false);
    config.add_header("Authorization", "Bearer default", false);
    config.add_header("X-Private", "PRIVATE_SECRET", true);
    config
}

fn values<'a>(record: &'a support::RecordedRequest, name: &str) -> Vec<&'a str> {
    record
        .headers
        .iter()
        .filter(|(key, _)| key == name)
        .map(|(_, value)| value.as_str())
        .collect()
}

async fn exercise<C: ProductOSClient<BodyBytes, BodyBytes>>(client: &C) {
    let first = HttpFixture::new();
    let second = HttpFixture::new();
    first.respond("/start", 302, &[("Location", &second.url("/next"))]);
    second.respond("/next", 302, &[("Location", &first.url("/end"))]);

    let mut request = client.new_request(Method::GET, &first.url("/start"));
    request.add_header("x-default", "override", false);
    request.add_header("X-Multi", "one", false);
    request.append_header("x-multi", "two", false);
    request.add_header("Authorization", "Bearer header", false);
    request.add_header("X-Request-Private", "PRIVATE_SECRET", true);
    request.bearer_auth("explicit-token".into());
    client.request(request).await.unwrap();

    let records = first.requests();
    assert_eq!(records.len(), 2);
    assert_eq!(values(&records[0], "x-default"), ["override"]);
    assert_eq!(values(&records[0], "x-multi"), ["one", "two"]);
    assert_eq!(
        values(&records[0], "authorization"),
        ["Bearer explicit-token"]
    );
    assert_eq!(values(&records[0], "x-private"), ["PRIVATE_SECRET"]);
    assert_eq!(values(&records[0], "x-request-private"), ["PRIVATE_SECRET"]);
    let second_records = second.requests();
    assert_eq!(second_records.len(), 1);
    for record in [&second_records[0], &records[1]] {
        for name in ["authorization", "x-private", "x-request-private", "x-multi"] {
            assert!(
                values(record, name).is_empty(),
                "{name} leaked across origin"
            );
        }
    }

    let mut raw = Request::builder()
        .uri(first.url("/start"))
        .header("X-Raw-Private", "PRIVATE_SECRET")
        .body(BodyBytes::empty())
        .unwrap();
    raw.headers_mut()
        .get_mut("x-raw-private")
        .unwrap()
        .set_sensitive(true);
    client.request_raw(raw).await.unwrap();
    assert!(values(&second.requests()[1], "x-raw-private").is_empty());

    for (name, value) in [
        ("bad name", "value"),
        ("x-valid", "PRIVATE_SECRET\r\ninjected: yes"),
    ] {
        let mut request = client.new_request(Method::GET, &first.url("/invalid"));
        request.add_header(name, value, false);
        let error = client.request(request).await.err().unwrap().to_string();
        assert!(!error.contains("PRIVATE_SECRET"));
    }
    for token in ["", "bad token", "PRIVATE_SECRET\r\nx: y", "ab=cd"] {
        let mut request = client.new_request(Method::GET, &first.url("/invalid"));
        request.bearer_auth(token.into());
        let error = client.request(request).await.err().unwrap().to_string();
        assert!(!error.contains("PRIVATE_SECRET"));
    }
    for url in [
        "ftp://example.invalid/PRIVATE_SECRET",
        "http://user:PRIVATE_SECRET@example.invalid/",
        "http:///PRIVATE_SECRET",
        "/PRIVATE_SECRET",
        "http://example.invalid/a/../PRIVATE_SECRET",
    ] {
        let request = client.new_request(Method::GET, url);
        let error = client.request(request).await.err().unwrap().to_string();
        assert!(!error.contains("PRIVATE_SECRET"));
    }
    assert_eq!(first.requests().len(), 4);
}

fn invalid_config() -> ProductOSRequester {
    let mut config = config();
    assert!(config
        .try_add_header("bad name", "PRIVATE_SECRET", false)
        .is_err());
    config.add_header("x-bad", "PRIVATE_SECRET\r\n", false);
    config
}

#[cfg(feature = "std_hyper")]
#[tokio::test]
async fn hyper_headers_and_validation() {
    let mut client = product_os_request::ProductOSHyperClient::new();
    assert!(client.try_build(&invalid_config()).is_err());
    client.try_build(&config()).unwrap();
    exercise(&client).await;
}

#[test]
fn invalid_default_replacement_is_atomic() {
    let mut config = config();
    let mut invalid = std::collections::BTreeMap::new();
    invalid.insert("x-good".into(), "ok".into());
    invalid.insert("x-invalid".into(), "PRIVATE_SECRET\r\n".into());
    assert!(config.try_set_headers(invalid.clone()).is_err());
    config.set_headers(invalid);
    config.try_set_headers(Default::default()).unwrap();
    config.try_add_header("x-valid", "ok", true).unwrap();
}
