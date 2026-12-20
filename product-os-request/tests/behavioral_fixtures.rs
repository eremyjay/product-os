#![cfg(feature = "http_client")]

mod support;

use std::time::Duration;

use product_os_request::{http_client::HttpClient, TlsProfile};
use support::scripted::{Fixture, Reply};

#[tokio::test]
async fn records_requests_and_preserves_response_metadata() {
    let server = Fixture::http(&[(
        "/submit",
        Reply::new(201)
            .header("X-Result", "one")
            .header("X-Result", "two")
            .body(b"created".to_vec()),
    )])
    .await;
    let client = HttpClient::new();
    let response = client
        .post(server.url("/submit?original=%2F"))
        .query(&[("tag", "a b"), ("tag", "c")])
        .basic_auth("user", Some("pass"))
        .form(&[("name", "a+b"), ("name", "two words")])
        .send()
        .await
        .unwrap();
    assert_eq!(response.status().as_u16(), 201);
    assert_eq!(response.headers().get_all("x-result").iter().count(), 2);
    assert_eq!(response.bytes().await.unwrap().as_ref(), b"created");
    let requests = server.requests();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].method, "POST");
    assert_eq!(requests[0].target, "/submit?original=%2F&tag=a+b&tag=c");
    assert_eq!(
        requests[0].header("authorization"),
        Some("Basic dXNlcjpwYXNz")
    );
    assert_eq!(
        requests[0].header("content-type"),
        Some("application/x-www-form-urlencoded")
    );
    assert_eq!(requests[0].body, b"name=a%2Bb&name=two+words");
}

#[tokio::test]
async fn local_tls_verifies_trust_hostname_and_profile() {
    let server = Fixture::tls(&[("/ok", Reply::new(200).body(b"secure".to_vec()))]).await;
    let client = HttpClient::builder()
        .tls_profile(TlsProfile::PublicCa)
        .custom_roots_only()
        .add_root_certificate(server.certificate())
        .build()
        .unwrap();
    assert_eq!(
        client
            .get(server.url("/ok"))
            .send()
            .await
            .unwrap()
            .text()
            .await
            .unwrap(),
        "secure"
    );
    let untrusted = HttpClient::builder()
        .tls_profile(TlsProfile::PublicCa)
        .build()
        .unwrap();
    assert!(untrusted
        .get(server.url("/ok"))
        .send()
        .await
        .unwrap_err()
        .is_connect());
    let wrong_host = server.url("/ok").replace("localhost", "127.0.0.1");
    assert!(client
        .get(wrong_host)
        .send()
        .await
        .unwrap_err()
        .is_connect());
    assert!(HttpClient::new()
        .get(server.url("/ok"))
        .send()
        .await
        .is_err());
}

#[tokio::test]
async fn delays_and_premature_closes_are_observable() {
    let server = Fixture::http(&[
        (
            "/headers",
            Reply::new(200)
                .delay_headers(Duration::from_millis(400))
                .body(b"late".to_vec()),
        ),
        (
            "/chunks",
            Reply::new(200)
                .body(b"a".to_vec())
                .chunk(Duration::from_millis(400), b"b".to_vec()),
        ),
        (
            "/truncated",
            Reply::new(200).declared_length(20).body(b"short".to_vec()),
        ),
        ("/closed", Reply::new(200).close_before_headers()),
    ])
    .await;
    let client = HttpClient::builder()
        .timeout(Duration::from_millis(100))
        .build()
        .unwrap();
    assert!(client
        .get(server.url("/headers"))
        .send()
        .await
        .unwrap_err()
        .is_timeout());
    let response = client.get(server.url("/chunks")).send().await.unwrap();
    assert!(response.bytes().await.unwrap_err().is_timeout());
    let response = client.get(server.url("/truncated")).send().await.unwrap();
    assert!(response.bytes().await.is_err());
    assert!(client.get(server.url("/closed")).send().await.is_err());
}

#[cfg(feature = "hyper_cookies")]
#[tokio::test]
async fn redirect_cookies_are_scoped_to_the_destination() {
    let other = Fixture::http(&[("/end", Reply::new(200).body(b"end".to_vec()))]).await;
    let server = Fixture::http(&[
        (
            "/start",
            Reply::new(302)
                .header("Location", "/next")
                .header("Set-Cookie", "session=one; Path=/"),
        ),
        (
            "/next",
            Reply::new(302).header(
                "Location",
                &other.url("/end").replace("127.0.0.1", "localhost"),
            ),
        ),
    ])
    .await;
    let client = HttpClient::new();
    let response = client
        .get(server.url("/start"))
        .bearer_auth("secret")
        .send()
        .await
        .unwrap();
    assert_eq!(response.text().await.unwrap(), "end");
    let requests = server.requests();
    assert_eq!(requests.len(), 2);
    assert_eq!(requests[1].header("cookie"), Some("session=one"));
    assert_eq!(requests[1].header("authorization"), Some("Bearer secret"));
    let requests = other.requests();
    assert_eq!(requests[0].header("cookie"), None);
    assert_eq!(requests[0].header("authorization"), None);
}

#[cfg(feature = "hyper_compression")]
#[tokio::test]
async fn compressed_chunks_decode_and_corruption_fails() {
    use std::io::Write;
    let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    encoder.write_all(b"compressed response").unwrap();
    let encoded = encoder.finish().unwrap();
    let middle = encoded.len() / 2;
    let server = Fixture::http(&[
        (
            "/gzip",
            Reply::new(200)
                .header("Content-Encoding", "gzip")
                .body(encoded[..middle].to_vec())
                .chunk(Duration::from_millis(10), encoded[middle..].to_vec()),
        ),
        (
            "/bad",
            Reply::new(200)
                .header("Content-Encoding", "gzip")
                .body(b"not gzip".to_vec()),
        ),
    ])
    .await;
    let client = HttpClient::new();
    let response = client.get(server.url("/gzip")).send().await.unwrap();
    assert!(!response.headers().contains_key("content-encoding"));
    assert_eq!(response.text().await.unwrap(), "compressed response");
    let response = client.get(server.url("/bad")).send().await.unwrap();
    assert!(response.bytes().await.is_err());
}

#[tokio::test]
async fn raw_and_high_level_clients_share_wire_behavior() {
    use product_os_http::Request;
    use product_os_http_body::BodyBytes;
    use product_os_request::{ProductOSClient, ProductOSHyperClient, ProductOSRequester};

    let server = Fixture::http(&[
        (
            "/start",
            Reply::new(307)
                .header("Location", "/done")
                .header("Set-Cookie", "session=one; Path=/"),
        ),
        (
            "/done",
            Reply::new(202)
                .header("X-Result", "accepted")
                .body(b"done".to_vec()),
        ),
    ])
    .await;
    let mut config = ProductOSRequester::new();
    config.force_secure(false);
    let mut raw_client = ProductOSHyperClient::new();
    raw_client.try_build(&config).unwrap();
    let raw = Request::builder()
        .method("POST")
        .uri(server.url("/start?x=%2F"))
        .header("Authorization", "Bearer secret")
        .header("Content-Type", "application/octet-stream")
        .body(BodyBytes::new(bytes::Bytes::from_static(b"payload")))
        .unwrap();
    let response = raw_client.request_raw(raw).await.unwrap();
    assert_eq!(response.status_code(), 202);
    assert_eq!(response.response_url(), server.url("/done"));
    assert_eq!(response.try_headers().unwrap()["x-result"], "accepted");
    let raw_body = raw_client.bytes(response).await.unwrap();

    let client = HttpClient::new();
    let response = client
        .post(server.url("/start?x=%2F"))
        .bearer_auth("secret")
        .header("Content-Type", "application/octet-stream")
        .body(b"payload")
        .send()
        .await
        .unwrap();
    assert_eq!(response.status().as_u16(), 202);
    assert_eq!(response.headers()["x-result"], "accepted");
    assert_eq!(response.bytes().await.unwrap(), raw_body);
    let requests = server.requests();
    assert_eq!(requests.len(), 4);
    for (raw, high) in [(0, 2), (1, 3)] {
        assert_eq!(requests[raw].method, requests[high].method);
        assert_eq!(requests[raw].target, requests[high].target);
        assert_eq!(requests[raw].body, requests[high].body);
        for name in ["authorization", "content-type", "cookie"] {
            assert_eq!(requests[raw].header(name), requests[high].header(name));
        }
    }
    assert_eq!(requests[0].target, "/start?x=%2F");
    assert_eq!(requests[1].method, "POST");
    assert_eq!(requests[1].body, b"payload");
    #[cfg(feature = "hyper_cookies")]
    assert_eq!(requests[1].header("cookie"), Some("session=one"));
}
