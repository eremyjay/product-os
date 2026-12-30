#![cfg(all(
    feature = "pathway-service",
    feature = "framework-flow",
    not(feature = "framework-axum")
))]

use product_os_http_body::BodyExt;
use product_os_router::{
    pathway::{self, RequestContext, Service},
    Body, Method, ProductOSRouter, Request, Response, StatusCode,
};
use std::convert::Infallible;

fn request(method: &str, path: &str) -> Request<Body> {
    Request::builder()
        .method(method)
        .uri(path)
        .body(Body::empty())
        .unwrap()
}

#[tokio::test]
async fn method_specific_native_service_dispatches_by_method() {
    let mut router = ProductOSRouter::new();
    router.add_pathway_service_for_method(
        "/items/:id",
        Method::GET,
        pathway::service_fn(|_: Request<Body>| async {
            Ok::<_, Infallible>(Response::new(Body::from("item")))
        }),
        |_: &Request<Body>| RequestContext::new(),
    );

    let response = router
        .execute(request("GET", "/items/42"), &RequestContext::new())
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        response.into_body().collect().await.unwrap().to_bytes(),
        "item"
    );

    assert_eq!(
        router
            .execute(request("POST", "/items/42"), &RequestContext::new())
            .await
            .unwrap()
            .status(),
        StatusCode::METHOD_NOT_ALLOWED
    );
}

#[tokio::test]
async fn pathway_facade_executes_flow_routes_and_native_wrappers() {
    let mut metadata = pathway::MetadataBuilder::new(1, 32);
    metadata.insert("source", "caller").unwrap();
    let context = RequestContext::new().with_metadata(metadata.build());
    let service =
        pathway::service_fn_with_context(|_: Request<Body>, context: RequestContext| async move {
            assert_eq!(context.metadata().unwrap().get("source"), Some("caller"));
            Ok::<_, Infallible>(
                Response::builder()
                    .status(201)
                    .body(Body::from("native"))
                    .unwrap(),
            )
        });
    let mut router = ProductOSRouter::new();
    router.add_pathway_service("/native", service, |_: &Request<Body>| {
        panic!("expected caller context")
    });
    router.add_pathway_wrapper(
        pathway::map_response(|mut response: Response<Body>| {
            response
                .headers_mut()
                .insert("x-native", "yes".parse().unwrap());
            response
        }),
        |_: &Request<Body>| panic!("expected caller context"),
    );

    let response = router
        .execute(request("GET", "/native"), &context)
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::CREATED);
    assert_eq!(response.headers()["x-native"], "yes");
    assert_eq!(
        response
            .into_body()
            .collect()
            .await
            .unwrap()
            .to_bytes()
            .as_ref(),
        b"native"
    );
    assert_eq!(
        router
            .execute(request("GET", "/missing"), &context)
            .await
            .unwrap()
            .status(),
        StatusCode::NOT_FOUND
    );
}

#[tokio::test]
async fn native_router_source_limiter_rejects_shared_fallback_bucket() {
    let mut router = ProductOSRouter::new();
    router.add_pathway_service(
        "/auth/login",
        pathway::service_fn(|_: Request<Body>| async {
            Ok::<_, Infallible>(Response::new(Body::from("ok")))
        }),
        |_: &Request<Body>| RequestContext::new(),
    );
    router.add_pathway_service(
        "/health",
        pathway::service_fn(|_: Request<Body>| async {
            Ok::<_, Infallible>(Response::new(Body::from("healthy")))
        }),
        |_: &Request<Body>| RequestContext::new(),
    );
    router.add_pathway_wrapper(
        product_os_router::SourceRateLimitLayer::authentication(vec!["/auth/".into()]),
        |_: &Request<Body>| RequestContext::new(),
    );
    let clone = router.clone();
    let context = RequestContext::new();
    for _ in 0..120 {
        assert_eq!(
            router
                .execute(request("GET", "/auth/login"), &context)
                .await
                .unwrap()
                .status(),
            StatusCode::OK
        );
    }
    let response = clone
        .execute(request("GET", "/auth/login"), &context)
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(response.headers()["cache-control"], "no-store");
    assert_eq!(response.headers()["retry-after"], "60");
    assert_eq!(
        response
            .into_body()
            .collect()
            .await
            .unwrap()
            .to_bytes()
            .as_ref(),
        b"{\"error\":\"too_many_requests\"}"
    );
    assert_eq!(
        clone
            .execute(request("GET", "/health"), &context)
            .await
            .unwrap()
            .status(),
        StatusCode::OK
    );
}

#[test]
fn native_upgrade_drops_pending_tls_service_on_cancellation() {
    use product_os_router::{Protocol, UpgradeHttpLayer};
    use std::{
        future::Future,
        pin::Pin,
        sync::{
            atomic::{AtomicUsize, Ordering},
            Arc,
        },
        task::{Context, Poll, Waker},
    };

    struct Pending(Arc<AtomicUsize>);
    impl Future for Pending {
        type Output = Result<Response<Body>, Infallible>;

        fn poll(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<Self::Output> {
            Poll::Pending
        }
    }

    impl Drop for Pending {
        fn drop(&mut self) {
            self.0.fetch_add(1, Ordering::SeqCst);
        }
    }

    let drops = Arc::new(AtomicUsize::new(0));
    let service = pathway::service_fn({
        let drops = drops.clone();
        move |_: Request<Body>| Pending(drops.clone())
    });
    let service = pathway::ServiceWrapper::wrap(&UpgradeHttpLayer, service);
    let context = RequestContext::new();
    let mut request = request("GET", "/");
    request.extensions_mut().insert(Protocol::Tls);
    let mut future = Box::pin(service.execute(request, &context));
    assert!(future
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
        .is_pending());
    drop(future);
    assert_eq!(drops.load(Ordering::SeqCst), 1);
}
