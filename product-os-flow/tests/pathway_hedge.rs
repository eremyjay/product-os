#![cfg(feature = "pathway")]

use product_os_flow::{Body, Request, Response, Router, StatusCode};
use product_os_http_body::BodyExt;
use product_os_pathway::{
    recover, service_fn_with_context, AttemptBudget, HedgeError, MetadataBuilder, RequestContext,
    SendHedgeWrapper, Service, Timer, WrapperStack,
};
use std::{
    convert::Infallible,
    future::{pending, ready, Ready},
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
struct Active(Arc<AtomicUsize>);
impl Drop for Active {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

#[tokio::test]
async fn hedged_native_wrapper_preserves_continuation_and_maps_budget_exhaustion() {
    let calls = Arc::new(AtomicUsize::new(0));
    let active = Arc::new(AtomicUsize::new(0));
    let handler = service_fn_with_context({
        let calls = calls.clone();
        let active = active.clone();
        move |_: Request<Body>, context: RequestContext| {
            let attempt = calls.fetch_add(1, Ordering::SeqCst);
            active.fetch_add(1, Ordering::SeqCst);
            let guard = Active(active.clone());
            async move {
                let _guard = guard;
                assert_eq!(context.metadata().unwrap().get("tenant"), Some("caller"));
                if attempt == 0 {
                    pending::<()>().await;
                }
                Ok::<_, Infallible>(Response::new(Body::from("backup")))
            }
        }
    });
    let budget = AttemptBudget::new(2);
    // This fixture sends only controlled, empty-body GET requests. General
    // HTTP request bodies and extension values are not necessarily replay-safe.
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
        recover(|_: HedgeError<Infallible>| {
            Response::builder()
                .status(StatusCode::SERVICE_UNAVAILABLE)
                .body(Body::empty())
                .unwrap()
        }),
        SendHedgeWrapper::new(Immediate, replay, budget.clone(), Duration::ZERO),
    );
    let mut router = Router::new();
    router.add_pathway_service("/hedge", handler, |_: &Request<Body>| {
        panic!("caller context must be inherited")
    });
    router.add_pathway_wrapper(wrapper, |_: &Request<Body>| {
        panic!("caller context must be inherited")
    });
    let request = || {
        Request::builder()
            .method("GET")
            .uri("/hedge")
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
        b"backup"
    );
    assert_eq!(calls.load(Ordering::SeqCst), 2);
    assert_eq!(active.load(Ordering::SeqCst), 0);
    assert_eq!(budget.remaining(), 0);
    assert_eq!(
        router.execute(request(), &context).await.unwrap().status(),
        StatusCode::SERVICE_UNAVAILABLE
    );
    assert_eq!(calls.load(Ordering::SeqCst), 2);
}
