#![cfg(feature = "std_hyper")]

mod support;

use bytes::Bytes;
use product_os_http_body::BodyBytes;
use product_os_request::{
    Method, ProductOSClient, ProductOSHyperClient, ProductOSRequestError, ProductOSRequester,
    RedirectPolicy,
};
use support::HttpFixture;

fn client(policy: RedirectPolicy) -> ProductOSHyperClient {
    let mut config = ProductOSRequester::new();
    config.force_secure(false);
    config.set_timeout(5000);
    config.set_redirect_policy(policy);
    let mut client = ProductOSHyperClient::new();
    client.try_build(&config).unwrap();
    client
}

fn header<'a>(request: &'a support::RecordedRequest, name: &str) -> Option<&'a str> {
    request
        .headers
        .iter()
        .find(|(key, _)| key == name)
        .map(|(_, value)| value.as_str())
}

#[tokio::test]
async fn buffered_methods_and_headers_follow_status() {
    let server = HttpFixture::new();
    let client = client(RedirectPolicy::Default);
    for (status, method, expected_method, keep_body) in [
        (301, Method::POST, "GET", false),
        (302, Method::POST, "GET", false),
        (302, Method::PUT, "PUT", true),
        (303, Method::PUT, "GET", false),
        (303, Method::HEAD, "HEAD", false),
        (307, Method::POST, "POST", true),
        (308, Method::POST, "POST", true),
    ] {
        let route = format!("/start-{status}-{expected_method}");
        server.respond(&route, status, &[("Location", "/final")]);
        let mut request = client.new_request(method, &server.url(&route));
        if expected_method != "HEAD" {
            request.set_body(BodyBytes::new(Bytes::from_static(b"payload")));
            request.add_header("Content-Type", "text/plain", false);
        }
        request.add_header("Authorization", "Bearer secret", true);
        let response = client.request(request).await.unwrap();
        assert_eq!(response.response_url(), server.url("/final"));
        let records = server.requests();
        let last = records.last().unwrap();
        assert!(last.line.starts_with(&format!("{expected_method} /final ")));
        assert_eq!(
            last.body,
            if keep_body {
                b"payload".as_slice()
            } else {
                b"".as_slice()
            }
        );
        assert_eq!(header(last, "authorization"), Some("Bearer secret"));
        if !keep_body {
            assert_eq!(header(last, "content-type"), None);
        } else {
            assert_eq!(header(last, "content-type"), Some("text/plain"));
        }
    }
}

#[tokio::test]
async fn cross_origin_strips_credentials_and_does_not_restore_them() {
    let first = HttpFixture::new();
    let second = HttpFixture::new();
    first.respond("/start", 307, &[("Location", &second.url("/middle"))]);
    second.respond("/middle", 307, &[("Location", &first.url("/end"))]);
    let client = client(RedirectPolicy::Default);
    let mut request = client.new_request(Method::POST, &first.url("/start"));
    request.set_body(BodyBytes::new(Bytes::from_static(b"payload")));
    for (name, value, sensitive) in [
        ("Authorization", "Bearer secret", true),
        ("Proxy-Authorization", "Basic secret", false),
        ("Cookie", "session=secret", false),
        ("X-Api-Key", "secret", false),
        ("Accept", "secret", true),
        ("Traceparent", "secret", false),
        ("Content-Type", "text/plain", false),
        ("Host", "custom.invalid", false),
    ] {
        request.add_header(name, value, sensitive);
    }
    let response = client.request(request).await.unwrap();
    assert_eq!(response.response_url(), first.url("/end"));
    let middle = second.requests();
    let final_records = first.requests();
    for record in [&middle[0], &final_records[1]] {
        for name in [
            "authorization",
            "proxy-authorization",
            "cookie",
            "x-api-key",
            "accept",
            "traceparent",
        ] {
            assert_eq!(header(record, name), None, "{name}");
        }
        assert_ne!(header(record, "host"), Some("custom.invalid"));
        assert_eq!(header(record, "content-type"), Some("text/plain"));
        assert_eq!(record.body, b"payload");
    }
}

#[tokio::test]
async fn locations_resolve_against_each_hop() {
    let server = HttpFixture::new();
    server.respond("/dir/start", 302, &[("Location", "../next")]);
    server.respond("/next", 302, &[("Location", "?page=2")]);
    let scheme_relative = server
        .url("/last")
        .strip_prefix("http:")
        .unwrap()
        .to_owned();
    server.respond("/next?page=2", 302, &[("Location", &scheme_relative)]);
    let client = client(RedirectPolicy::Default);
    let response = client
        .request_simple(Method::GET, &server.url("/dir/start"))
        .await
        .unwrap();
    assert_eq!(response.response_url(), server.url("/last"));
    let records = server.requests();
    for (record, path) in records
        .iter()
        .zip(["/dir/start", "/next", "/next?page=2", "/last"])
    {
        assert!(record.line.starts_with(&format!("GET {path} ")));
    }
    assert_eq!(records.len(), 4);
}

#[tokio::test]
async fn limits_no_follow_and_non_redirect_statuses() {
    let server = HttpFixture::new();
    server.respond("/loop", 302, &[("Location", "/loop")]);
    server.respond("/multiple", 300, &[("Location", "/end")]);
    server.respond("/no-location", 302, &[]);
    server.respond("/bad", 302, &[("Location", "ftp://example.com/file")]);
    let limited = client(RedirectPolicy::Limit(2));
    assert!(matches!(
        limited
            .request_simple(Method::GET, &server.url("/loop"))
            .await,
        Err(ProductOSRequestError::Redirect(
            product_os_request::RedirectError::LimitExceeded
        ))
    ));
    assert_eq!(server.requests().len(), 3);
    let no_follow = client(RedirectPolicy::None);
    let response = no_follow
        .request_simple(Method::GET, &server.url("/loop"))
        .await
        .unwrap();
    assert_eq!(response.status_code(), 302);
    assert_eq!(response.response_url(), server.url("/loop"));
    for (path, status) in [("/multiple", 300), ("/no-location", 302)] {
        assert_eq!(
            limited
                .request_simple(Method::GET, &server.url(path))
                .await
                .unwrap()
                .status_code(),
            status
        );
    }
    assert!(matches!(
        limited
            .request_simple(Method::GET, &server.url("/bad"))
            .await,
        Err(ProductOSRequestError::Redirect(
            product_os_request::RedirectError::InvalidLocation
        ))
    ));
    let zero = client(RedirectPolicy::Limit(0));
    assert!(zero
        .request_simple(Method::GET, &server.url("/loop"))
        .await
        .is_err());
}

#[cfg(feature = "stream_hyper")]
async fn streaming_redirects<C: ProductOSClient<BodyBytes, BodyBytes>>(client: &C) {
    let server = HttpFixture::new();
    for status in [302, 307, 308] {
        let route = format!("/stream-{status}");
        server.respond(&route, status, &[("Location", "/end")]);
        let mut request = client.new_request(Method::POST, &server.url(&route));
        request.set_body(BodyBytes::new_stream(futures_util::stream::iter(vec![
            Ok::<_, std::io::Error>(Bytes::from_static(b"streamed")),
        ])));
        let result = client.request(request).await;
        if status == 302 {
            assert_eq!(result.unwrap().response_url(), server.url("/end"));
        } else {
            assert!(matches!(
                result,
                Err(ProductOSRequestError::Redirect(
                    product_os_request::RedirectError::BodyNotReplayable
                ))
            ));
        }
    }
    let records = server.requests();
    assert_eq!(records.len(), 4);
    assert_eq!(records[0].body, b"streamed");
    assert!(records[1].line.starts_with("GET /end "));
}

#[cfg(feature = "stream_hyper")]
#[tokio::test]
async fn streaming_body_is_only_discarded_when_method_changes() {
    streaming_redirects(&client(RedirectPolicy::Default)).await;
}

#[cfg(feature = "hyper_cookies")]
#[tokio::test]
async fn cookies_are_stored_and_scoped_per_hop() {
    let server = HttpFixture::new();
    server.respond(
        "/start",
        302,
        &[
            ("Location", "/private/next"),
            ("Set-Cookie", "token=one; Path=/private"),
        ],
    );
    server.respond("/private/next", 302, &[("Location", "/outside")]);
    let client = client(RedirectPolicy::Default);
    let response = client
        .request_simple(Method::GET, &server.url("/start"))
        .await
        .unwrap();
    assert_eq!(response.response_url(), server.url("/outside"));
    let records = server.requests();
    assert_eq!(header(&records[0], "cookie"), None);
    assert_eq!(header(&records[1], "cookie"), Some("token=one"));
    assert_eq!(header(&records[2], "cookie"), None);
}

#[cfg(feature = "distributed-tracing")]
#[tokio::test]
async fn trace_policy_is_applied_on_every_hop() {
    let server = HttpFixture::new();
    server.respond("/start", 302, &[("Location", "/end")]);
    let mut client = client(RedirectPolicy::Default);
    client.set_trace_propagation(product_os_request::TracePropagation::default());
    let mut request = client.new_request(Method::GET, &server.url("/start"));
    request.add_header("traceparent", "caller-context", false);
    request.add_header("tracestate", "caller-state", false);
    client.request(request).await.unwrap();
    for record in server.requests() {
        assert_eq!(header(&record, "traceparent"), None);
        assert_eq!(header(&record, "tracestate"), None);
    }
}
