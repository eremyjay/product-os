//! Basic tests for the hyper implementation

#[cfg(feature = "std_hyper")]
mod support;

#[cfg(all(feature = "std_hyper", feature = "json"))]
#[tokio::test]
async fn test_hyper_basic_get() {
    let server = support::HttpFixture::new();
    use product_os_request::{Method, ProductOSClient, ProductOSHyperClient, ProductOSRequester};

    let mut requester = ProductOSRequester::new();
    requester.force_secure(false);
    requester.set_timeout(5000);

    let mut client = ProductOSHyperClient::new();
    requester.build(&mut client);

    let request = client.new_request(Method::GET, &server.url("/get"));
    let response = client.request(request).await;

    assert!(response.is_ok(), "Request should succeed");
    let response = response.unwrap();
    assert_eq!(response.status_code(), 200, "Status code should be 200");
    assert!(server.requests()[0].line.starts_with("GET /get "));
}

#[cfg(all(feature = "std_hyper", feature = "json"))]
#[tokio::test]
async fn test_hyper_json_post() {
    let server = support::HttpFixture::new();
    use product_os_request::{Method, ProductOSClient, ProductOSHyperClient, ProductOSRequester};
    use serde_json::json;

    let mut requester = ProductOSRequester::new();
    requester.force_secure(false);
    requester.set_timeout(5000);

    let mut client = ProductOSHyperClient::new();
    requester.build(&mut client);

    let mut request = client.new_request(Method::POST, &server.url("/post"));

    let json_data = json!({
        "test": "data",
        "number": 42
    });

    client.set_body_json(&mut request, json_data.clone()).await;

    let response = client.request(request).await;

    assert!(response.is_ok(), "Request should succeed");
    let response = response.unwrap();
    assert_eq!(response.status_code(), 200, "Status code should be 200");

    let recorded = server.requests();
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&recorded[0].body).unwrap(),
        json_data
    );
    let json_response = client.json(response).await;
    assert!(json_response.is_ok(), "Should parse JSON response");
}

#[cfg(feature = "std_hyper")]
#[tokio::test]
async fn test_hyper_headers() {
    let server = support::HttpFixture::new();
    use product_os_request::{Method, ProductOSClient, ProductOSHyperClient, ProductOSRequester};

    let mut requester = ProductOSRequester::new();
    requester.force_secure(false);
    requester.set_timeout(5000);
    requester.add_header("X-Custom-Header", "test-value", false);

    let mut client = ProductOSHyperClient::new();
    requester.build(&mut client);

    let mut request = client.new_request(Method::GET, &server.url("/headers"));
    request.add_header("X-Request-Header", "request-value", false);

    let response = client.request(request).await;

    assert!(response.is_ok(), "Request should succeed");
    let response = response.unwrap();
    assert_eq!(response.status_code(), 200, "Status code should be 200");
    let headers = &server.requests()[0].headers;
    assert!(headers
        .iter()
        .any(|(key, value)| key == "x-custom-header" && value == "test-value"));
    assert!(headers
        .iter()
        .any(|(key, value)| key == "x-request-header" && value == "request-value"));
}

#[cfg(feature = "std_hyper")]
#[tokio::test]
async fn test_hyper_redirect() {
    let server = support::HttpFixture::new();
    use product_os_request::{
        Method, ProductOSClient, ProductOSHyperClient, ProductOSRequester, RedirectPolicy,
    };

    let mut requester = ProductOSRequester::new();
    requester.force_secure(false);
    requester.set_timeout(5000);
    requester.set_redirect_policy(RedirectPolicy::Limit(5));

    let mut client = ProductOSHyperClient::new();
    requester.build(&mut client);

    let request = client.new_request(Method::GET, &server.url("/redirect/2"));
    let response = client.request(request).await;

    assert!(response.is_ok(), "Request should succeed after redirects");
    let response = response.unwrap();
    assert_eq!(
        response.status_code(),
        200,
        "Should reach final destination"
    );
    assert_eq!(server.requests().len(), 3);
}
