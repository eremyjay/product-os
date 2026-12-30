//! Unit tests for UpgradeHttpLayer and Protocol
#![cfg(feature = "tower-compat")]

use product_os_router::{Protocol, UpgradeHttpLayer};

#[test]
fn test_protocol_tls() {
    let protocol = Protocol::Tls;
    assert!(matches!(protocol, Protocol::Tls));
}

#[test]
fn test_protocol_plain() {
    let protocol = Protocol::Plain;
    assert!(matches!(protocol, Protocol::Plain));
}

#[test]
fn test_protocol_clone() {
    let protocol = Protocol::Tls;
    let cloned = protocol;
    assert!(matches!(cloned, Protocol::Tls));
}

#[test]
fn test_protocol_copy() {
    let protocol = Protocol::Tls;
    let copied = protocol;
    assert!(matches!(copied, Protocol::Tls));
    // original should still be usable
    assert!(matches!(protocol, Protocol::Tls));
}

#[test]
fn test_protocol_debug() {
    let protocol = Protocol::Tls;
    let debug_str = format!("{:?}", protocol);
    assert!(debug_str.contains("Tls"));
}

#[test]
fn test_protocol_eq() {
    assert_eq!(Protocol::Tls, Protocol::Tls);
    assert_eq!(Protocol::Plain, Protocol::Plain);
    assert_ne!(Protocol::Tls, Protocol::Plain);
}

#[test]
fn test_protocol_hash() {
    use std::collections::HashSet;

    let mut set = HashSet::new();
    set.insert(Protocol::Tls);
    set.insert(Protocol::Plain);

    assert_eq!(set.len(), 2);
    assert!(set.contains(&Protocol::Tls));
    assert!(set.contains(&Protocol::Plain));
}

#[test]
fn test_upgrade_http_layer_new() {
    let _layer = UpgradeHttpLayer;
    // Should create successfully
}

#[test]
fn test_upgrade_http_layer_clone() {
    let layer = UpgradeHttpLayer;
    let _cloned = layer;
    // Copy trait should work
}

#[test]
fn test_upgrade_http_layer_debug() {
    let layer = UpgradeHttpLayer;
    let debug_str = format!("{:?}", layer);
    assert!(debug_str.contains("UpgradeHttpLayer"));
}

#[tokio::test]
async fn test_upgrade_http_service_with_tls() {
    use product_os_router::{shared::Body, Request, Response};
    use tower::{Layer, Service, ServiceExt};

    // Create a simple service
    let service = tower::service_fn(|_req: Request<Body>| async {
        Ok::<_, std::convert::Infallible>(
            Response::builder()
                .status(200)
                .body(Body::from("OK"))
                .unwrap(),
        )
    });

    // Apply the upgrade layer
    let layer = UpgradeHttpLayer;
    let mut upgraded_service = layer.layer(service);

    // Create a request with TLS protocol extension
    let mut request = Request::builder()
        .uri("/test")
        .body(Body::from(""))
        .unwrap();
    request.extensions_mut().insert(Protocol::Tls);

    let response: Response<_> = upgraded_service
        .ready()
        .await
        .unwrap()
        .call(request)
        .await
        .unwrap();

    // With TLS, should pass through to the service
    assert_eq!(response.status(), 200);
}

#[tokio::test]
async fn test_upgrade_http_service_with_plain() {
    use product_os_router::{shared::Body, Request, Response, StatusCode};
    use tower::{Layer, Service, ServiceExt};

    // Create a simple service
    let service = tower::service_fn(|_req: Request<Body>| async {
        Ok::<_, std::convert::Infallible>(
            Response::builder()
                .status(200)
                .body(Body::from("OK"))
                .unwrap(),
        )
    });

    // Apply the upgrade layer
    let layer = UpgradeHttpLayer;
    let mut upgraded_service = layer.layer(service);

    // Create a request with Plain protocol extension and Host header
    let mut request = Request::builder()
        .uri("http://example.com/test")
        .header("Host", "example.com")
        .body(Body::from(""))
        .unwrap();
    request.extensions_mut().insert(Protocol::Plain);

    let response: Response<_> = upgraded_service
        .ready()
        .await
        .unwrap()
        .call(request)
        .await
        .unwrap();

    // With Plain HTTP, should return redirect
    assert_eq!(response.status(), StatusCode::MOVED_PERMANENTLY);
    assert!(response.headers().contains_key("location"));
}

#[tokio::test]
async fn test_upgrade_http_websocket() {
    use product_os_router::{shared::Body, Request, Response, StatusCode};
    use tower::{Layer, Service, ServiceExt};

    // Create a simple service
    let service = tower::service_fn(|_req: Request<Body>| async {
        Ok::<_, std::convert::Infallible>(
            Response::builder()
                .status(200)
                .body(Body::from("OK"))
                .unwrap(),
        )
    });

    // Apply the upgrade layer
    let layer = UpgradeHttpLayer;
    let mut upgraded_service = layer.layer(service);

    // Create a WebSocket upgrade request with Plain protocol
    let mut request = Request::builder()
        .uri("ws://example.com/ws")
        .header("Host", "example.com")
        .header("Upgrade", "websocket")
        .body(Body::from(""))
        .unwrap();
    request.extensions_mut().insert(Protocol::Plain);

    let response: Response<_> = upgraded_service
        .ready()
        .await
        .unwrap()
        .call(request)
        .await
        .unwrap();

    // Should redirect to wss://
    assert_eq!(response.status(), StatusCode::MOVED_PERMANENTLY);
    let location = response
        .headers()
        .get("location")
        .unwrap()
        .to_str()
        .unwrap();
    assert!(location.starts_with("wss://"));
}
