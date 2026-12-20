//! Tests for optional hyper features (timeout, cookies, compression)

#[cfg(feature = "std_hyper")]
mod support;

#[cfg(all(feature = "std_hyper"))]
#[tokio::test]
async fn test_hyper_timeout() {
    let server = support::HttpFixture::new();
    use product_os_request::{Method, ProductOSClient, ProductOSHyperClient, ProductOSRequester};

    let mut requester = ProductOSRequester::new();
    requester.force_secure(false);
    // Set very short timeout (will likely timeout on slow connections)
    requester.set_timeout(1); // 1ms - very likely to timeout

    let mut client = ProductOSHyperClient::new();
    requester.build(&mut client);

    let request = client.new_request(Method::GET, &server.url("/delay"));
    let response = client.request(request).await;

    // Should timeout
    assert!(response.is_err(), "Request should timeout");
    if let Err(e) = response {
        let error_msg = e.to_string();
        assert!(
            error_msg.contains("timeout") || error_msg.contains("timed out"),
            "Error should mention timeout: {}",
            error_msg
        );
    }
}

#[cfg(all(feature = "std_hyper"))]
#[tokio::test]
async fn test_hyper_no_timeout() {
    let server = support::HttpFixture::new();
    use product_os_request::{Method, ProductOSClient, ProductOSHyperClient, ProductOSRequester};

    let mut requester = ProductOSRequester::new();
    requester.force_secure(false);
    requester.set_timeout(5000); // 5 second timeout

    let mut client = ProductOSHyperClient::new();
    requester.build(&mut client);

    let request = client.new_request(Method::GET, &server.url("/get"));
    let response = client.request(request).await;

    // Should succeed
    assert!(response.is_ok(), "Request should not timeout");
}

#[cfg(all(feature = "std_hyper", feature = "hyper_cookies", feature = "json"))]
#[tokio::test]
async fn test_hyper_cookies() {
    let server = support::HttpFixture::new();
    use product_os_request::{Method, ProductOSClient, ProductOSHyperClient, ProductOSRequester};

    let mut requester = ProductOSRequester::new();
    requester.force_secure(false);
    requester.set_timeout(5000);

    let mut client = ProductOSHyperClient::new();
    requester.build(&mut client);

    let request = client.new_request(Method::GET, &server.url("/cookie/set"));
    assert!(client.request(request).await.is_ok());
    let request = client.new_request(Method::GET, &server.url("/get"));
    assert!(client.request(request).await.is_ok());
    assert!(server.requests()[1]
        .headers
        .iter()
        .any(|(key, value)| { key == "cookie" && value.contains("fulltest=working") }));
}

#[cfg(all(feature = "std_hyper", feature = "hyper_compression", feature = "json"))]
#[tokio::test]
async fn test_hyper_compression_headers() {
    let server = support::HttpFixture::new();
    use product_os_request::{Method, ProductOSClient, ProductOSHyperClient, ProductOSRequester};

    let mut requester = ProductOSRequester::new();
    requester.force_secure(false);
    requester.set_timeout(5000);

    let mut client = ProductOSHyperClient::new();
    requester.build(&mut client);

    let request = client.new_request(Method::GET, &server.url("/get"));
    let response = client.request(request).await;

    assert!(
        response.is_ok(),
        "Request should succeed with compression feature enabled"
    );
    let response = response.unwrap();
    assert_eq!(response.status_code(), 200, "Status code should be 200");
    assert!(server.requests()[0]
        .headers
        .iter()
        .any(|(key, _)| key == "accept-encoding"));
}

#[cfg(all(feature = "std_hyper_full", feature = "json"))]
#[tokio::test]
async fn test_hyper_all_features() {
    let server = support::HttpFixture::new();
    use product_os_request::{
        Method, ProductOSClient, ProductOSHyperClient, ProductOSRequester, RedirectPolicy,
    };

    let mut requester = ProductOSRequester::new();
    requester.force_secure(false);
    requester.set_timeout(5000);
    requester.set_redirect_policy(RedirectPolicy::Limit(10));
    requester.add_header("X-Test-Header", "test-value", false);

    let mut client = ProductOSHyperClient::new();
    requester.build(&mut client);

    // Test with cookies, compression, timeout, and redirects all together
    let request = client.new_request(Method::GET, &server.url("/redirect-to"));
    let response = client.request(request).await;

    assert!(response.is_ok(), "Request with all features should succeed");
    let response = response.unwrap();
    assert_eq!(
        response.status_code(),
        200,
        "Should successfully follow redirect"
    );
}
