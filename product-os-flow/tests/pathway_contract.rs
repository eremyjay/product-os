#![cfg(feature = "pathway")]

use product_os_flow::{Body, Request, Response, Router, StatusCode};
use product_os_http_body::BodyExt;
use product_os_pathway::{map_response, service_fn, RequestContext, Service};
use std::convert::Infallible;

#[tokio::test]
async fn pathway_router_wrappers_services_and_method_routes_work_without_tower() {
    let mut router = Router::new();
    let handler = service_fn(|_: Request<Body>| async {
        Ok::<_, Infallible>(Response::new(Body::from("pathway")))
    });
    router.add_pathway_service("/service", handler, |_: &Request<Body>| {
        RequestContext::new()
    });
    router.add_route(
        "/methods",
        product_os_flow::get(|| async { "get" })
            .post(|| async { "post" })
            .pathway_wrapper(
                map_response(|mut response: Response<Body>| {
                    response
                        .headers_mut()
                        .insert("x-method", "yes".parse().unwrap());
                    response
                }),
                |_: &Request<Body>| RequestContext::new(),
            ),
    );
    router.add_pathway_wrapper(
        map_response(|mut response: Response<Body>| {
            response
                .headers_mut()
                .insert("x-layer", "yes".parse().unwrap());
            response
        }),
        |_: &Request<Body>| RequestContext::new(),
    );
    let context = RequestContext::new();
    let make = |method: &str, path: &str| {
        Request::builder()
            .method(method)
            .uri(path)
            .body(Body::empty())
            .unwrap()
    };
    let response = router
        .execute(make("GET", "/service"), &context)
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()["x-layer"], "yes");
    assert_eq!(
        response
            .into_body()
            .collect()
            .await
            .unwrap()
            .to_bytes()
            .as_ref(),
        b"pathway"
    );
    let response = router
        .execute(make("POST", "/methods"), &context)
        .await
        .unwrap();
    assert_eq!(response.headers()["x-method"], "yes");
    assert_eq!(
        response
            .into_body()
            .collect()
            .await
            .unwrap()
            .to_bytes()
            .as_ref(),
        b"post"
    );
    let response = router
        .execute(make("DELETE", "/methods"), &context)
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::METHOD_NOT_ALLOWED);
    assert_eq!(response.headers()["allow"], "GET, HEAD, POST");
}

struct FirstExtractor;
struct SecondExtractor;

type ExtractorOrder = std::sync::Arc<std::sync::Mutex<Vec<&'static str>>>;

impl product_os_flow::FromRequestParts<ExtractorOrder> for FirstExtractor {
    type Rejection = Response<Body>;

    async fn from_request_parts(
        _: &mut product_os_flow::RequestParts,
        order: &ExtractorOrder,
    ) -> Result<Self, Self::Rejection> {
        order.lock().unwrap().push("first");
        Ok(Self)
    }
}

impl product_os_flow::FromRequestParts<ExtractorOrder> for SecondExtractor {
    type Rejection = Response<Body>;

    async fn from_request_parts(
        _: &mut product_os_flow::RequestParts,
        order: &ExtractorOrder,
    ) -> Result<Self, Self::Rejection> {
        order.lock().unwrap().push("second");
        Ok(Self)
    }
}

#[tokio::test]
async fn pathway_route_preserves_extractor_order_and_fallback_behavior() {
    let order = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let mut router = Router::new_with_state(order.clone());
    router.add_get("/ordered", |_: FirstExtractor, _: SecondExtractor| async {
        "ordered"
    });
    router.set_fallback_handler(|_: Request<Body>| async {
        Response::builder()
            .status(StatusCode::IM_A_TEAPOT)
            .body(Body::from("fallback"))
            .unwrap()
    });
    let context = RequestContext::new();
    let make = |path: &str| Request::builder().uri(path).body(Body::empty()).unwrap();

    let response = router.execute(make("/ordered"), &context).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(*order.lock().unwrap(), ["first", "second"]);

    let response = router.execute(make("/missing"), &context).await.unwrap();
    assert_eq!(response.status(), StatusCode::IM_A_TEAPOT);
    assert_eq!(
        response
            .into_body()
            .collect()
            .await
            .unwrap()
            .to_bytes()
            .as_ref(),
        b"fallback"
    );
}

#[tokio::test]
async fn pathway_method_routes_preserve_head_and_allow_responses() {
    let mut router = Router::new();
    router.add_route(
        "/methods",
        product_os_flow::get(|| async { "get-body" }).post(|| async { "post-body" }),
    );
    let context = RequestContext::new();

    let head = router
        .execute(
            Request::builder()
                .method("HEAD")
                .uri("/methods")
                .body(Body::empty())
                .unwrap(),
            &context,
        )
        .await
        .unwrap();
    assert_eq!(head.status(), StatusCode::OK);
    assert!(head
        .into_body()
        .collect()
        .await
        .unwrap()
        .to_bytes()
        .is_empty());

    let rejected = router
        .execute(
            Request::builder()
                .method("DELETE")
                .uri("/methods")
                .body(Body::empty())
                .unwrap(),
            &context,
        )
        .await
        .unwrap();
    assert_eq!(rejected.status(), StatusCode::METHOD_NOT_ALLOWED);
    assert_eq!(rejected.headers()["allow"], "GET, HEAD, POST");
}

#[tokio::test]
async fn pathway_from_fn_extracts_short_circuits_and_preserves_context() {
    use product_os_flow::{
        flow_impl::from_fn::{from_fn, Next},
        Extension,
    };
    async fn wrapper(
        Extension(value): Extension<String>,
        request: Request<Body>,
        next: Next,
    ) -> Response<Body> {
        let mut response = next.run(request).await;
        response
            .headers_mut()
            .insert("x-extracted", value.parse().unwrap());
        response
    }
    let service = product_os_pathway::service_fn_with_context(
        |_: Request<Body>, context: RequestContext| async move {
            assert_eq!(context.metadata().unwrap().get("key"), Some("caller"));
            Ok::<_, Infallible>(Response::new(Body::from("ok")))
        },
    );
    let mut metadata = product_os_pathway::MetadataBuilder::new(1, 32);
    metadata.insert("key", "caller").unwrap();
    let context = RequestContext::new().with_metadata(metadata.build());
    let make = || Request::builder().uri("/").body(Body::empty()).unwrap();
    let mut router = Router::new();
    router.add_pathway_service("/", service, |_: &Request<Body>| {
        panic!("caller context expected")
    });
    router.add_pathway_wrapper(from_fn(wrapper), |_: &Request<Body>| {
        panic!("caller context expected")
    });
    let rejected = router.execute(make(), &context).await.unwrap();
    assert_eq!(rejected.status(), StatusCode::INTERNAL_SERVER_ERROR);
    let mut with_extension = Router::new();
    with_extension.add_pathway_service(
        "/",
        product_os_pathway::service_fn_with_context(
            |_: Request<Body>, context: RequestContext| async move {
                assert_eq!(context.metadata().unwrap().get("key"), Some("caller"));
                Ok::<_, Infallible>(Response::new(Body::from("ok")))
            },
        ),
        |_: &Request<Body>| panic!("caller context expected"),
    );
    with_extension.add_extension("present".to_owned());
    with_extension.add_pathway_wrapper(from_fn(wrapper), |_: &Request<Body>| {
        panic!("caller context expected")
    });
    let response = with_extension.execute(make(), &context).await.unwrap();
    assert_eq!(response.headers()["x-extracted"], "present");
    assert_eq!(
        response
            .into_body()
            .collect()
            .await
            .unwrap()
            .to_bytes()
            .as_ref(),
        b"ok"
    );
}

#[cfg(feature = "cors")]
#[tokio::test]
async fn pathway_cors_short_circuits_options_and_preserves_response_body() {
    use std::sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    };
    let calls = Arc::new(AtomicUsize::new(0));
    let mut router = Router::new();
    let inner_calls = calls.clone();
    router.add_pathway_service(
        "/",
        service_fn(move |_: Request<Body>| {
            inner_calls.fetch_add(1, Ordering::SeqCst);
            async {
                Ok::<_, Infallible>(
                    Response::builder()
                        .header("vary", "accept-encoding")
                        .body(Body::from("payload"))
                        .unwrap(),
                )
            }
        }),
        |_: &Request<Body>| RequestContext::new(),
    );
    router.add_pathway_wrapper(
        product_os_flow::CorsWrapper::default(),
        |_: &Request<Body>| RequestContext::new(),
    );
    let context = RequestContext::new();
    let preflight = Request::builder()
        .method("OPTIONS")
        .uri("/")
        .header("origin", "https://example.test")
        .header("access-control-request-method", "POST")
        .header("access-control-request-headers", "x-test")
        .body(Body::empty())
        .unwrap();
    let response = router.execute(preflight, &context).await.unwrap();
    assert_eq!(response.status(), StatusCode::NO_CONTENT);
    assert_eq!(response.headers()["access-control-allow-origin"], "*");
    assert_eq!(response.headers()["access-control-allow-methods"], "POST");
    assert_eq!(response.headers()["access-control-allow-headers"], "x-test");
    assert!(response
        .headers()
        .get("access-control-allow-credentials")
        .is_none());
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    let request = Request::builder()
        .uri("/")
        .header("origin", "https://example.test")
        .body(Body::empty())
        .unwrap();
    let response = router.execute(request, &context).await.unwrap();
    let vary: Vec<_> = response
        .headers()
        .get_all("vary")
        .iter()
        .map(|value| value.to_str().unwrap())
        .collect();
    assert!(vary
        .iter()
        .any(|value| value.eq_ignore_ascii_case("accept-encoding")));
    assert!(vary
        .iter()
        .any(|value| value.eq_ignore_ascii_case("origin")));
    assert_eq!(
        response
            .into_body()
            .collect()
            .await
            .unwrap()
            .to_bytes()
            .as_ref(),
        b"payload"
    );
    assert_eq!(calls.load(Ordering::SeqCst), 1);
}
