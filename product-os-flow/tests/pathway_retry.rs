#![cfg(feature = "pathway")]

use product_os_flow::{
    flow_impl::router::PathwayNext, Body, Request, Response, Router, StatusCode,
};
use product_os_http_body::BodyExt;
use product_os_pathway::{
    recover, send_from_fn, service_fn_with_context, AttemptBudget, MetadataBuilder, RequestContext,
    RetryConfig, RetryError, SendBoxFuture, SendRetryWrapper, Service, Timer, WrapperStack,
};
use std::{
    convert::Infallible,
    future::{ready, Ready},
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
    time::{Duration, Instant},
};

#[derive(Clone, Copy)]
struct Immediate;
impl Timer for Immediate {
    type Sleep<'a> = Ready<()>;
    fn sleep_until(&self, _: Instant) -> Self::Sleep<'_> {
        ready(())
    }
}

fn classify_status<'a>(
    request: Request<Body>,
    context: &'a RequestContext,
    next: &'a PathwayNext<()>,
) -> SendBoxFuture<'a, Result<Response<Body>, StatusCode>> {
    Box::pin(async move {
        let response = match next.execute(request, context).await {
            Ok(response) => response,
            Err(never) => match never {},
        };
        if response.status() == StatusCode::SERVICE_UNAVAILABLE {
            Err(StatusCode::SERVICE_UNAVAILABLE)
        } else {
            Ok(response)
        }
    })
}

#[tokio::test]
async fn retry_wrapper_replays_controlled_get_and_maps_exhausted_budget() {
    let calls = Arc::new(AtomicUsize::new(0));
    let handler = service_fn_with_context({
        let calls = calls.clone();
        move |_: Request<Body>, context: RequestContext| {
            let attempt = calls.fetch_add(1, Ordering::SeqCst);
            async move {
                assert_eq!(context.metadata().unwrap().get("tenant"), Some("caller"));
                let response = if attempt == 0 {
                    Response::builder()
                        .status(StatusCode::SERVICE_UNAVAILABLE)
                        .body(Body::empty())
                        .unwrap()
                } else {
                    Response::new(Body::from("retried"))
                };
                Ok::<_, Infallible>(response)
            }
        }
    });
    let budget = AttemptBudget::new(2);
    // This fixture sends only controlled, empty-body GET requests. General
    // request bodies and extension values are not necessarily replay-safe.
    let replay = |request: &Request<Body>| {
        if request.method() != "GET" {
            return None;
        }
        let mut copy = Request::builder()
            .method(request.method())
            .uri(request.uri())
            .body(Body::empty())
            .unwrap();
        *copy.headers_mut() = request.headers().clone();
        *copy.extensions_mut() = request.extensions().clone();
        Some(copy)
    };
    let wrapper = WrapperStack::new(
        recover(|_: RetryError<StatusCode>| {
            Response::builder()
                .status(StatusCode::SERVICE_UNAVAILABLE)
                .body(Body::empty())
                .unwrap()
        }),
        WrapperStack::new(
            SendRetryWrapper::new(
                Immediate,
                replay,
                budget.clone(),
                RetryConfig::new(2, Duration::ZERO, Duration::ZERO).unwrap(),
                |status: &StatusCode| *status == StatusCode::SERVICE_UNAVAILABLE,
                |delay, _| delay,
            ),
            send_from_fn(classify_status),
        ),
    );
    let mut router = Router::new();
    router.add_pathway_service("/retry", handler, |_: &Request<Body>| {
        panic!("caller context expected")
    });
    router.add_pathway_wrapper(wrapper, |_: &Request<Body>| {
        panic!("caller context expected")
    });
    let request = || {
        Request::builder()
            .method("GET")
            .uri("/retry")
            .body(Body::empty())
            .unwrap()
    };
    let mut metadata = MetadataBuilder::new(1, 32);
    metadata.insert("tenant", "caller").unwrap();
    let context = RequestContext::new().with_metadata(metadata.build());
    let response = router.execute(request(), &context).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        response
            .into_body()
            .collect()
            .await
            .unwrap()
            .to_bytes()
            .as_ref(),
        b"retried"
    );
    assert_eq!(calls.load(Ordering::SeqCst), 2);
    assert_eq!(budget.remaining(), 0);
    assert_eq!(
        router.execute(request(), &context).await.unwrap().status(),
        StatusCode::SERVICE_UNAVAILABLE
    );
    assert_eq!(calls.load(Ordering::SeqCst), 2);
}
