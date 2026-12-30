#![cfg(all(
    feature = "pathway",
    feature = "framework-flow",
    not(feature = "tower-compat"),
    not(feature = "framework-axum")
))]

use product_os_http_body::BodyExt;
use product_os_router::{
    pathway::{self, RequestContext, Service},
    Body, ProductOSRouter, Request, Response, StatusCode,
};
use std::convert::Infallible;

#[tokio::test]
async fn pathway_router_routes_applies_context_and_observes_fallback() {
    let mut router = ProductOSRouter::new();
    router.with_log_trace(product_os_log_trace::LogTrace::noop());
    router.add_pathway_service(
        "/native",
        pathway::service_fn_with_context(|_: Request<Body>, context: RequestContext| async move {
            assert_eq!(context.metadata().unwrap().get("tenant"), Some("test"));
            Ok::<_, Infallible>(Response::new(Body::from("native")))
        }),
        |_: &Request<Body>| panic!("caller context expected"),
    );
    router.add_pathway_wrapper(
        pathway::map_response(|mut response: Response<Body>| {
            response
                .headers_mut()
                .insert("x-native", "yes".parse().unwrap());
            response
        }),
        |_: &Request<Body>| panic!("caller context expected"),
    );
    let mut metadata = pathway::MetadataBuilder::new(1, 32);
    metadata.insert("tenant", "test").unwrap();
    let context = RequestContext::new().with_metadata(metadata.build());
    let request = |path| Request::builder().uri(path).body(Body::empty()).unwrap();
    let response = router.execute(request("/native"), &context).await.unwrap();
    assert_eq!(response.headers()["x-native"], "yes");
    assert_eq!(
        response.into_body().collect().await.unwrap().to_bytes(),
        "native"
    );
    assert_eq!(
        router
            .execute(request("/missing"), &context)
            .await
            .unwrap()
            .status(),
        StatusCode::NOT_FOUND
    );
}

#[cfg(feature = "cors")]
#[tokio::test]
async fn pathway_cors_short_circuits_preflight_without_tower() {
    let mut router = ProductOSRouter::new();
    router.add_cors_wrapper(product_os_router::CorsConfig::default());
    let request = Request::builder()
        .method("OPTIONS")
        .uri("/anything")
        .header("origin", "https://example.com")
        .header("access-control-request-method", "GET")
        .body(Body::empty())
        .unwrap();
    let response = router
        .execute(request, &RequestContext::new())
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::NO_CONTENT);
    assert_eq!(response.headers()["access-control-allow-origin"], "*");
}

#[tokio::test]
async fn pathway_default_headers_apply_without_tower() {
    let mut router = ProductOSRouter::new();
    router.add_default_header_no_state("x-default", "native");
    router.add_pathway_service(
        "/native",
        pathway::service_fn(|_: Request<Body>| async {
            Ok::<_, Infallible>(Response::new(Body::from("ok")))
        }),
        |_: &Request<Body>| RequestContext::new(),
    );

    let response = router
        .execute(
            Request::builder()
                .uri("/native")
                .body(Body::empty())
                .unwrap(),
            &RequestContext::new(),
        )
        .await
        .unwrap();

    assert_eq!(response.headers()["x-default"], "native");
    assert_eq!(
        response.into_body().collect().await.unwrap().to_bytes(),
        "ok"
    );
}

#[tokio::test]
async fn method_specific_pathway_services_preserve_routing_and_context() {
    use product_os_router::Method;
    use std::sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    };
    let calls = Arc::new(AtomicUsize::new(0));
    let mut router = ProductOSRouter::new();
    for (method, body) in [(Method::GET, "get"), (Method::POST, "post")] {
        let calls = calls.clone();
        router.add_pathway_service_for_method(
            "/items/:id",
            method,
            pathway::service_fn_with_context(
                move |request: Request<Body>, context: RequestContext| {
                    let calls = calls.clone();
                    async move {
                        assert_eq!(context.metadata().unwrap().get("tenant"), Some("caller"));
                        assert_eq!(request.uri().path(), "/items/42");
                        calls.fetch_add(1, Ordering::SeqCst);
                        Ok::<_, Infallible>(Response::new(Body::from(body)))
                    }
                },
            ),
            |_: &Request<Body>| panic!("caller context must be inherited"),
        );
    }
    let mut metadata = pathway::MetadataBuilder::new(1, 32);
    metadata.insert("tenant", "caller").unwrap();
    let context = RequestContext::new().with_metadata(metadata.build());
    for (method, expected) in [("GET", "get"), ("POST", "post"), ("HEAD", "")] {
        let request = Request::builder()
            .method(method)
            .uri("/items/42")
            .body(Body::empty())
            .unwrap();
        let response = router.execute(request, &context).await.unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            response.into_body().collect().await.unwrap().to_bytes(),
            expected
        );
    }
    let request = Request::builder()
        .method("DELETE")
        .uri("/items/42")
        .body(Body::empty())
        .unwrap();
    let response = router.execute(request, &context).await.unwrap();
    assert_eq!(response.status(), StatusCode::METHOD_NOT_ALLOWED);
    assert_eq!(response.headers()["allow"], "GET, HEAD, POST");
    assert_eq!(calls.load(Ordering::SeqCst), 3);
}

#[tokio::test]
async fn source_limiter_pathway_registration_preserves_identity_and_shared_limits() {
    use product_os_router::{shared::ConnectInfo, SourceRateLimitLayer, VerifiedClientIp};
    use std::{
        net::{IpAddr, SocketAddr},
        sync::{
            atomic::{AtomicUsize, Ordering},
            Arc,
        },
    };

    let calls = Arc::new(AtomicUsize::new(0));
    let mut router = ProductOSRouter::new();
    let service = pathway::service_fn({
        let calls = calls.clone();
        move |_: Request<Body>| {
            calls.fetch_add(1, Ordering::SeqCst);
            async { Ok::<_, Infallible>(Response::new(Body::from("ok"))) }
        }
    });
    router.add_pathway_service("/auth/login", service.clone(), |_: &Request<Body>| {
        RequestContext::new()
    });
    router.add_pathway_service("/health", service, |_: &Request<Body>| {
        RequestContext::new()
    });
    router.add_pathway_wrapper(
        SourceRateLimitLayer::authentication(vec!["/auth/".into()]),
        |_: &Request<Body>| RequestContext::new(),
    );
    let other_router = router.clone();
    let context = RequestContext::new();
    let make = |path: &str, peer: &str, forwarded: &str, verified: Option<&str>| {
        let mut request = Request::builder()
            .uri(path)
            .header("x-forwarded-for", forwarded)
            .body(Body::empty())
            .unwrap();
        request
            .extensions_mut()
            .insert(ConnectInfo(peer.parse::<SocketAddr>().unwrap()));
        if let Some(ip) = verified {
            request
                .extensions_mut()
                .insert(VerifiedClientIp(ip.parse::<IpAddr>().unwrap()));
        }
        request
    };
    for i in 0..120 {
        let forwarded = if i % 2 == 0 {
            "198.51.100.1"
        } else {
            "198.51.100.2"
        };
        let response = router
            .execute(
                make("/auth/login", "192.0.2.1:1234", forwarded, None),
                &context,
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
    }
    let rejected = other_router
        .execute(
            make("/auth/login", "192.0.2.1:4321", "198.51.100.3", None),
            &context,
        )
        .await
        .unwrap();
    assert_eq!(rejected.status(), StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(rejected.headers()["cache-control"], "no-store");
    assert_eq!(rejected.headers()["retry-after"], "60");
    assert_eq!(
        rejected
            .into_body()
            .collect()
            .await
            .unwrap()
            .to_bytes()
            .as_ref(),
        b"{\"error\":\"too_many_requests\"}"
    );
    // A different socket peer and a trusted proxy-supplied identity have separate buckets.
    for (peer, verified) in [
        ("192.0.2.2:1234", None),
        ("192.0.2.1:1234", Some("203.0.113.7")),
    ] {
        assert_eq!(
            other_router
                .execute(
                    make("/auth/login", peer, "198.51.100.1", verified),
                    &context
                )
                .await
                .unwrap()
                .status(),
            StatusCode::OK
        );
    }
    assert_eq!(
        other_router
            .execute(
                make("/health", "192.0.2.1:1234", "198.51.100.1", None),
                &context
            )
            .await
            .unwrap()
            .status(),
        StatusCode::OK
    );
    assert_eq!(calls.load(Ordering::SeqCst), 123);
}
