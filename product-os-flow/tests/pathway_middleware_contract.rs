#![cfg(feature = "tower-compat")]

use product_os_flow::{Body, NextService, Request, Response, Router, StatusCode};
use std::{
    convert::Infallible,
    future::Future,
    pin::Pin,
    sync::{Arc, Mutex},
    task::{Context, Poll},
};
use tower::{Layer, Service, ServiceExt};

type Trace = Arc<Mutex<Vec<&'static str>>>;

#[derive(Clone)]
struct TraceLayer {
    trace: Trace,
    enter: &'static str,
    exit: &'static str,
    reject: bool,
}

#[derive(Clone)]
struct TraceService {
    inner: NextService<()>,
    layer: TraceLayer,
}

impl Layer<NextService<()>> for TraceLayer {
    type Service = TraceService;

    fn layer(&self, inner: NextService<()>) -> Self::Service {
        TraceService {
            inner,
            layer: self.clone(),
        }
    }
}

impl Service<Request<Body>> for TraceService {
    type Response = Response<Body>;
    type Error = Infallible;
    type Future = Pin<Box<dyn Future<Output = Result<Self::Response, Self::Error>> + Send>>;

    fn poll_ready(&mut self, cx: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        self.inner.poll_ready(cx)
    }

    fn call(&mut self, request: Request<Body>) -> Self::Future {
        self.layer.trace.lock().unwrap().push(self.layer.enter);
        let layer = self.layer.clone();
        if layer.reject {
            return Box::pin(async move {
                layer.trace.lock().unwrap().push(layer.exit);
                Ok(Response::builder().status(429).body(Body::empty()).unwrap())
            });
        }
        let future = self.inner.call(request);
        Box::pin(async move {
            let response = future.await;
            layer.trace.lock().unwrap().push(layer.exit);
            response
        })
    }
}

#[test]
fn middleware_order_and_short_circuit_are_stable() {
    futures::executor::block_on(async {
        for reject in [false, true] {
            let trace = Trace::default();
            let mut router = Router::new();
            let handler_trace = trace.clone();
            router.add_get("/", move || {
                let trace = handler_trace.clone();
                async move {
                    trace.lock().unwrap().push("handler");
                    "ok"
                }
            });
            router.add_middleware(TraceLayer {
                trace: trace.clone(),
                enter: "outer request",
                exit: "outer response",
                reject: false,
            });
            router.add_middleware(TraceLayer {
                trace: trace.clone(),
                enter: "inner request",
                exit: "inner response",
                reject,
            });
            let response = (&mut router)
                .oneshot(Request::builder().uri("/").body(Body::empty()).unwrap())
                .await
                .unwrap();
            let expected = if reject {
                assert_eq!(response.status(), StatusCode::TOO_MANY_REQUESTS);
                vec![
                    "outer request",
                    "inner request",
                    "inner response",
                    "outer response",
                ]
            } else {
                assert_eq!(response.status(), StatusCode::OK);
                vec![
                    "outer request",
                    "inner request",
                    "handler",
                    "inner response",
                    "outer response",
                ]
            };
            assert_eq!(*trace.lock().unwrap(), expected);
        }
    });
}
