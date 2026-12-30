#![cfg(all(feature = "pathway", feature = "prometheus"))]

use product_os_router::pathway::{service_fn, RequestContext, Service, ServiceWrapper};
use product_os_router::shared::{observability::MetricsLayer, Body};
use product_os_router::{Request, Response};
use std::{
    future::{pending, ready, Future},
    task::{Context, Poll, Waker},
};

fn gauge() -> i64 {
    prometheus::gather()
        .into_iter()
        .find(|family| family.name() == "http_active_requests")
        .and_then(|family| {
            family
                .get_metric()
                .first()
                .map(|metric| metric.get_gauge().as_ref().unwrap().value() as i64)
        })
        .unwrap_or(0)
}
fn count(method: &str, status: &str) -> f64 {
    prometheus::gather()
        .into_iter()
        .find(|family| family.name() == "http_requests_total")
        .map(|family| {
            family
                .get_metric()
                .iter()
                .filter(|metric| {
                    let has = |key: &str, value: &str| {
                        metric
                            .get_label()
                            .iter()
                            .any(|label| label.name() == key && label.value() == value)
                    };
                    has("method", method) && has("status", status)
                })
                .map(|metric| metric.get_counter().as_ref().unwrap().value())
                .sum()
        })
        .unwrap_or(0.0)
}
fn request() -> Request<Body> {
    Request::builder()
        .method("CUSTOM")
        .body(Body::empty())
        .unwrap()
}

#[test]
fn native_metrics_record_bounded_labels_and_release_cancelled_work() {
    let context = RequestContext::new();
    let pending_service = MetricsLayer::new().wrap(service_fn(|_: Request<Body>| {
        pending::<Result<Response<Body>, &'static str>>()
    }));
    let mut pending = Box::pin(pending_service.execute(request(), &context));
    let mut cx = Context::from_waker(Waker::noop());
    assert!(pending.as_mut().poll(&mut cx).is_pending());
    assert_eq!(gauge(), 1);
    drop(pending);
    assert_eq!(gauge(), 0);
    let success = MetricsLayer::new().wrap(service_fn(|_: Request<Body>| {
        ready(Ok::<_, &'static str>(Response::new(Body::empty())))
    }));
    let before = count("OTHER", "200");
    let mut future = Box::pin(success.execute(request(), &context));
    assert!(matches!(future.as_mut().poll(&mut cx), Poll::Ready(Ok(_))));
    assert_eq!(gauge(), 0);
    assert_eq!(count("OTHER", "200"), before + 1.0);
    let error = MetricsLayer::new().wrap(service_fn(|_: Request<Body>| {
        ready(Err::<Response<Body>, _>("failure"))
    }));
    let before = count("OTHER", "error");
    let mut future = Box::pin(error.execute(request(), &context));
    assert!(matches!(
        future.as_mut().poll(&mut cx),
        Poll::Ready(Err("failure"))
    ));
    assert_eq!(gauge(), 0);
    assert_eq!(count("OTHER", "error"), before + 1.0);
}
