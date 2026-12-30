#![cfg(feature = "cors")]

use product_os_flow::{Body, CorsConfig, CorsWrapper, FlowResponse, Request};
use product_os_pathway::{service_fn, RequestContext, Service, ServiceWrapper};
use std::{
    convert::Infallible,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
};

#[tokio::test]
async fn preflight_enforces_explicit_origin_method_and_headers() {
    let calls = Arc::new(AtomicUsize::new(0));
    let service = service_fn({
        let calls = calls.clone();
        move |_: Request<Body>| {
            calls.fetch_add(1, Ordering::SeqCst);
            async { Ok::<_, Infallible>(FlowResponse::new(Body::from("ok"))) }
        }
    });
    let config = CorsConfig::default()
        .allow_origins(["https://app.example"])
        .allow_methods(["POST"])
        .allow_headers(["x-csrf-token"])
        .allow_credentials(true);
    let service = CorsWrapper::new(config).wrap(service);
    let request = |origin: &'static str| {
        Request::builder()
            .method("OPTIONS")
            .header("origin", origin)
            .header("access-control-request-method", "POST")
            .header("access-control-request-headers", "x-csrf-token")
            .body(Body::empty())
            .unwrap()
    };

    let allowed = service
        .execute(request("https://app.example"), &RequestContext::new())
        .await
        .unwrap();
    assert_eq!(allowed.status(), 204);
    assert_eq!(
        allowed.headers()["access-control-allow-origin"],
        "https://app.example"
    );
    assert_eq!(
        allowed.headers()["access-control-allow-credentials"],
        "true"
    );
    assert_eq!(allowed.headers()["access-control-allow-methods"], "POST");

    let denied = service
        .execute(request("https://other.example"), &RequestContext::new())
        .await
        .unwrap();
    assert_eq!(denied.status(), 403);
    assert_eq!(calls.load(Ordering::SeqCst), 0);
}
