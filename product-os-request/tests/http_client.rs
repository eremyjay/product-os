#![cfg(feature = "http_client")]

mod support;

use futures_util::StreamExt;
use product_os_request::http_client::{HttpClient, HttpError};
use product_os_request::RedirectPolicy;
use serde_json::json;
use std::time::Duration;
use support::HttpFixture;

#[tokio::test]
async fn sends_json_query_and_authentication() {
    let server = HttpFixture::new();
    let client = HttpClient::builder()
        .user_agent("test-agent")
        .build()
        .unwrap();
    let payload = json!({"message": "hello"});
    let response = client
        .post(server.url("/submit"))
        .query(&[("q", "a b")])
        .bearer_auth("secret")
        .json(&payload)
        .send()
        .await
        .unwrap();
    assert_eq!(
        response.json::<serde_json::Value>().await.unwrap(),
        json!({"ok": true})
    );
    let request = &server.requests()[0];
    assert!(request.line.starts_with("POST /submit?q=a+b "));
    assert!(request
        .headers
        .iter()
        .any(|(k, v)| k == "authorization" && v == "Bearer secret"));
    assert!(request
        .headers
        .iter()
        .any(|(k, v)| k == "user-agent" && v == "test-agent"));
    assert!(request
        .headers
        .iter()
        .any(|(k, v)| k == "content-type" && v == "application/json"));
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&request.body).unwrap(),
        payload
    );
}

#[tokio::test]
async fn streams_forms_and_obeys_redirect_and_status_policies() {
    let server = HttpFixture::new();
    server.respond("/failure", 503, &[]);
    let client = HttpClient::builder()
        .redirect(RedirectPolicy::None)
        .no_timeout()
        .build()
        .unwrap();
    let response = client
        .post(server.url("/form"))
        .form(&[("a", "b c")])
        .send()
        .await
        .unwrap();
    let mut stream = response.bytes_stream();
    let mut body = Vec::new();
    while let Some(chunk) = stream.next().await {
        body.extend_from_slice(&chunk.unwrap());
    }
    assert_eq!(body, br#"{"ok":true}"#);
    assert_eq!(server.requests()[0].body, b"a=b+c");
    let redirect = client.get(server.url("/redirect/1")).send().await.unwrap();
    assert_eq!(redirect.status().as_u16(), 302);
    let failure = client.get(server.url("/failure")).send().await.unwrap();
    assert!(
        matches!(failure.error_for_status(), Err(HttpError::Status(status)) if status.as_u16() == 503)
    );
}

#[tokio::test]
async fn rejects_invalid_headers_and_insecure_destinations_and_honors_deadlines() {
    let server = HttpFixture::new();
    let client = HttpClient::new();
    assert!(matches!(
        client
            .get(server.url("/get"))
            .header("bad\nname", "value")
            .send()
            .await,
        Err(HttpError::InvalidRequest)
    ));
    let secure = HttpClient::builder().https_only(true).build().unwrap();
    assert!(secure.get(server.url("/get")).send().await.is_err());
    let timeout = client
        .get(server.url("/delay"))
        .timeout(Duration::from_millis(20))
        .send()
        .await;
    assert!(matches!(timeout, Err(error) if error.is_timeout()));
}

#[test]
fn private_trust_store_requires_valid_explicit_roots() {
    assert!(HttpClient::builder().custom_roots_only().build().is_err());
    assert!(HttpClient::builder()
        .custom_roots_only()
        .add_root_certificate(vec![1, 2, 3])
        .build()
        .is_err());
}

#[tokio::test]
async fn dns_pin_preserves_host_and_rejects_other_destinations() {
    let server = HttpFixture::new();
    let address = product_os_request::http_client::Url::parse(&server.url("/get"))
        .unwrap()
        .socket_addrs(|| None)
        .unwrap()[0];
    let client = HttpClient::builder()
        .pin_dns("pinned.example".into(), address)
        .build()
        .unwrap();
    let url = format!("http://pinned.example:{}/get", address.port());
    assert!(client.get(&url).send().await.unwrap().status().is_success());
    assert!(server.requests()[0].headers.iter().any(
        |(key, value)| key == "host" && value == &format!("pinned.example:{}", address.port())
    ));
    assert!(client.get(server.url("/get")).send().await.is_err());
    let other_port = if address.port() == u16::MAX {
        1
    } else {
        address.port() + 1
    };
    assert!(client
        .get(format!("http://pinned.example:{other_port}/get"))
        .send()
        .await
        .is_err());
    assert_eq!(server.requests().len(), 1);
    server.respond("/redirect", 302, &[("Location", &server.url("/other"))]);
    assert!(client
        .get(format!("http://pinned.example:{}/redirect", address.port()))
        .send()
        .await
        .is_err());
    assert_eq!(server.requests().len(), 2);
    assert!(HttpClient::builder()
        .pin_dns("127.0.0.2".into(), address)
        .build()
        .is_err());
}
