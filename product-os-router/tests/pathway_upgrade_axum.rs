#![cfg(all(
    feature = "pathway",
    feature = "framework-axum",
    not(feature = "framework-flow")
))]

use axum::body::Body;
use product_os_router::{
    pathway::{self, RequestContext, Service},
    Protocol, Request, Response, StatusCode, UpgradeHttpLayer,
};
use std::convert::Infallible;

#[tokio::test]
async fn axum_protocol_upgrade_matches_tower_for_redirects_and_tls() {
    use product_os_router::ServiceExt;
    let native = pathway::ServiceWrapper::wrap(
        &UpgradeHttpLayer,
        pathway::service_fn(|_: Request<Body>| async {
            Ok::<_, Infallible>(Response::new(Body::from("secure")))
        }),
    );
    let tower = product_os_router::Layer::layer(
        &UpgradeHttpLayer,
        tower::service_fn(|_: Request<Body>| async {
            Ok::<_, Infallible>(Response::new(Body::from("secure")))
        }),
    );
    for (protocol, expected, location) in [
        (
            Some(Protocol::Plain),
            StatusCode::MOVED_PERMANENTLY,
            Some("https://example.test/path?q=1"),
        ),
        (Some(Protocol::Tls), StatusCode::OK, None),
        (None, StatusCode::INTERNAL_SERVER_ERROR, None),
    ] {
        let make = || {
            let mut req = Request::builder()
                .uri("/path?q=1")
                .header("host", "example.test")
                .body(Body::empty())
                .unwrap();
            if let Some(protocol) = protocol {
                req.extensions_mut().insert(protocol);
            }
            req
        };
        let a = native
            .execute(make(), &RequestContext::new())
            .await
            .unwrap();
        let b = tower.clone().oneshot(make()).await.unwrap();
        assert_eq!(a.status(), expected);
        assert_eq!(a.status(), b.status());
        assert_eq!(a.headers().get("location"), b.headers().get("location"));
        assert_eq!(
            a.headers().get("location").and_then(|v| v.to_str().ok()),
            location
        );
    }
}

#[tokio::test]
async fn native_default_headers_match_tower_and_preserve_existing_values() {
    use product_os_router::{DefaultHeadersLayer, ServiceExt};
    let mut headers = product_os_router::HeaderMap::new();
    headers.insert("x-default", "default".parse().unwrap());
    headers.insert("x-present", "configured".parse().unwrap());
    let layer = DefaultHeadersLayer::new(headers);
    let response = || {
        Response::builder()
            .header("x-present", "inner")
            .body(Body::empty())
            .unwrap()
    };
    let native = pathway::ServiceWrapper::wrap(
        &layer,
        pathway::service_fn(
            move |_: Request<Body>| async move { Ok::<_, std::io::Error>(response()) },
        ),
    );
    let tower = product_os_router::Layer::layer(
        &layer,
        tower::service_fn(
            move |_: Request<Body>| async move { Ok::<_, std::io::Error>(response()) },
        ),
    );
    let request = || Request::new(Body::empty());
    let a = native
        .execute(request(), &RequestContext::new())
        .await
        .unwrap();
    let b = tower.oneshot(request()).await.unwrap();
    assert_eq!(a.headers(), b.headers());
    assert_eq!(a.headers()["x-default"], "default");
    assert_eq!(a.headers()["x-present"], "inner");
}

#[tokio::test]
async fn native_default_headers_preserve_inner_errors() {
    let layer = product_os_router::DefaultHeadersLayer::new(product_os_router::HeaderMap::new());
    let native = pathway::ServiceWrapper::wrap(
        &layer,
        pathway::service_fn(|_: Request<Body>| async {
            Err::<Response<Body>, _>(std::io::Error::other("inner failure"))
        }),
    );
    let error = native
        .execute(Request::new(Body::empty()), &RequestContext::new())
        .await
        .unwrap_err();
    assert_eq!(error.to_string(), "inner failure");
}
