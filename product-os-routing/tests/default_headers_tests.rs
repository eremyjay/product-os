//! Unit tests for DefaultHeadersLayer

#![cfg(feature = "framework_axum")]

use product_os_routing::{DefaultHeadersLayer, HeaderMap, HeaderName, HeaderValue};

#[test]
fn test_default_headers_layer_new() {
    let mut headers = HeaderMap::new();
    headers.insert(
        HeaderName::from_static("x-custom"),
        HeaderValue::from_static("value"),
    );

    let _layer = DefaultHeadersLayer::new(headers);
    // Should create layer successfully
}

#[test]
fn test_default_headers_layer_clone() {
    let mut headers = HeaderMap::new();
    headers.insert(
        HeaderName::from_static("x-custom"),
        HeaderValue::from_static("value"),
    );

    let layer = DefaultHeadersLayer::new(headers);
    let _cloned = layer.clone();
    // Should clone successfully
}

#[tokio::test]
async fn test_default_headers_service() {
    use axum::{body::Body, http::Request, response::Response};
    use tower::{Layer, Service, ServiceExt};

    // Create a simple service that returns a response
    let service = tower::service_fn(|_req: Request<Body>| async {
        Ok::<_, std::convert::Infallible>(
            Response::builder()
                .status(200)
                .body(Body::from("test"))
                .unwrap(),
        )
    });

    // Create default headers
    let mut headers = HeaderMap::new();
    headers.insert(
        HeaderName::from_static("x-custom-header"),
        HeaderValue::from_static("custom-value"),
    );

    // Apply the layer
    let layer = DefaultHeadersLayer::new(headers);
    let mut service_with_headers = layer.layer(service);

    // Make a request
    let request = Request::builder()
        .uri("/test")
        .body(Body::from(""))
        .unwrap();

    let response = service_with_headers
        .ready()
        .await
        .unwrap()
        .call(request)
        .await
        .unwrap();

    // Check that the default header was added
    assert_eq!(
        response.headers().get("x-custom-header").unwrap(),
        "custom-value"
    );
}

#[tokio::test]
async fn test_default_headers_doesnt_override_existing() {
    use axum::{body::Body, http::Request, response::Response};
    use tower::{Layer, Service, ServiceExt};

    // Create a service that sets a header
    let service = tower::service_fn(|_req: Request<Body>| async {
        Ok::<_, std::convert::Infallible>(
            Response::builder()
                .status(200)
                .header("x-custom-header", "original-value")
                .body(Body::from("test"))
                .unwrap(),
        )
    });

    // Create default headers with the same header name
    let mut headers = HeaderMap::new();
    headers.insert(
        HeaderName::from_static("x-custom-header"),
        HeaderValue::from_static("default-value"),
    );

    // Apply the layer
    let layer = DefaultHeadersLayer::new(headers);
    let mut service_with_headers = layer.layer(service);

    // Make a request
    let request = Request::builder()
        .uri("/test")
        .body(Body::from(""))
        .unwrap();

    let response = service_with_headers
        .ready()
        .await
        .unwrap()
        .call(request)
        .await
        .unwrap();

    // Check that the original header was preserved
    assert_eq!(
        response.headers().get("x-custom-header").unwrap(),
        "original-value"
    );
}

#[tokio::test]
async fn test_default_headers_multiple() {
    use axum::{body::Body, http::Request, response::Response};
    use tower::{Layer, Service, ServiceExt};

    // Create a simple service
    let service = tower::service_fn(|_req: Request<Body>| async {
        Ok::<_, std::convert::Infallible>(
            Response::builder()
                .status(200)
                .body(Body::from("test"))
                .unwrap(),
        )
    });

    // Create multiple default headers
    let mut headers = HeaderMap::new();
    headers.insert(
        HeaderName::from_static("x-header-1"),
        HeaderValue::from_static("value-1"),
    );
    headers.insert(
        HeaderName::from_static("x-header-2"),
        HeaderValue::from_static("value-2"),
    );
    headers.insert(
        HeaderName::from_static("x-header-3"),
        HeaderValue::from_static("value-3"),
    );

    // Apply the layer
    let layer = DefaultHeadersLayer::new(headers);
    let mut service_with_headers = layer.layer(service);

    // Make a request
    let request = Request::builder()
        .uri("/test")
        .body(Body::from(""))
        .unwrap();

    let response = service_with_headers
        .ready()
        .await
        .unwrap()
        .call(request)
        .await
        .unwrap();

    // Check that all default headers were added
    assert_eq!(response.headers().get("x-header-1").unwrap(), "value-1");
    assert_eq!(response.headers().get("x-header-2").unwrap(), "value-2");
    assert_eq!(response.headers().get("x-header-3").unwrap(), "value-3");
}
