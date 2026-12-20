#[cfg(any(feature = "axum", feature = "compat"))]
use product_os_http_body::BodyExt;
use product_os_router::backend::{
    from_fn, Body, ConnectInfo, Next, ProductOSRouter, Request, Response, SourceRateLimitLayer,
    StatusCode, VerifiedClientIp,
};
use std::sync::{Arc, Mutex};
use tower::ServiceExt;

fn events(log: &Arc<Mutex<Vec<&'static str>>>) -> Vec<&'static str> {
    std::mem::take(&mut *log.lock().unwrap())
}

#[tokio::test]
async fn global_middleware_order_scope_and_short_circuit_match() {
    let log = Arc::new(Mutex::new(Vec::new()));
    let mut router = ProductOSRouter::new();

    let outer_log = log.clone();
    router.add_backend_middleware(from_fn(move |request: Request<Body>, next: Next| {
        let log = outer_log.clone();
        async move {
            log.lock().unwrap().push("outer-request");
            let mut response = next.run(request).await;
            log.lock().unwrap().push("outer-response");
            response
                .headers_mut()
                .insert("x-outer", "applied".parse().unwrap());
            response
        }
    }));

    let inner_log = log.clone();
    router.add_backend_middleware(from_fn(move |request: Request<Body>, next: Next| {
        let log = inner_log.clone();
        async move {
            log.lock().unwrap().push("inner-request");
            if request.uri().path() == "/short" {
                log.lock().unwrap().push("inner-short-circuit");
                return Response::builder()
                    .status(StatusCode::UNAUTHORIZED)
                    .body(Body::empty())
                    .unwrap();
            }
            let response = next.run(request).await;
            log.lock().unwrap().push("inner-response");
            response
        }
    }));

    // Registering routes after layers must still put those routes inside the
    // router-wide middleware stack when the service snapshot is built.
    let handler_log = log.clone();
    router.add_backend_get("/ok", move || {
        let log = handler_log.clone();
        async move {
            log.lock().unwrap().push("handler");
            StatusCode::OK
        }
    });
    let fallback_log = log.clone();
    router.set_backend_fallback_handler(move || {
        let log = fallback_log.clone();
        async move {
            log.lock().unwrap().push("fallback");
            (StatusCode::NOT_FOUND, "missing")
        }
    });

    let service = router.into_service();
    let response = service
        .clone()
        .oneshot(
            Request::builder()
                .uri("/ok")
                .body(product_os_router::shared::Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()["x-outer"], "applied");
    assert_eq!(
        events(&log),
        [
            "outer-request",
            "inner-request",
            "handler",
            "inner-response",
            "outer-response"
        ]
    );

    let response = service
        .clone()
        .oneshot(
            Request::builder()
                .uri("/missing")
                .body(product_os_router::shared::Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
    assert_eq!(response.headers()["x-outer"], "applied");
    assert_eq!(
        events(&log),
        [
            "outer-request",
            "inner-request",
            "fallback",
            "inner-response",
            "outer-response"
        ]
    );

    let response = service
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/ok")
                .body(product_os_router::shared::Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::METHOD_NOT_ALLOWED);
    assert_eq!(response.headers()["x-outer"], "applied");
    assert_eq!(
        events(&log),
        [
            "outer-request",
            "inner-request",
            "inner-response",
            "outer-response"
        ]
    );

    let response = service
        .oneshot(
            Request::builder()
                .uri("/short")
                .body(product_os_router::shared::Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(response.headers()["x-outer"], "applied");
    assert_eq!(
        events(&log),
        [
            "outer-request",
            "inner-request",
            "inner-short-circuit",
            "outer-response"
        ]
    );
}

#[cfg(any(feature = "axum", feature = "compat"))]
#[derive(Clone)]
struct ErrorLayer {
    readiness_failure: bool,
    calls: Arc<std::sync::atomic::AtomicUsize>,
}

#[cfg(any(feature = "axum", feature = "compat"))]
struct ErrorService<S> {
    _inner: S,
    readiness_failure: bool,
    calls: Arc<std::sync::atomic::AtomicUsize>,
}

#[cfg(any(feature = "axum", feature = "compat"))]
impl<S: Clone> Clone for ErrorService<S> {
    fn clone(&self) -> Self {
        Self {
            _inner: self._inner.clone(),
            readiness_failure: self.readiness_failure,
            calls: self.calls.clone(),
        }
    }
}

#[cfg(any(feature = "axum", feature = "compat"))]
impl<S> tower::Layer<S> for ErrorLayer {
    type Service = ErrorService<S>;

    fn layer(&self, inner: S) -> Self::Service {
        ErrorService {
            _inner: inner,
            readiness_failure: self.readiness_failure,
            calls: self.calls.clone(),
        }
    }
}

#[cfg(any(feature = "axum", feature = "compat"))]
impl<S> tower::Service<Request<Body>> for ErrorService<S> {
    type Response = Response<Body>;
    type Error = std::io::Error;
    type Future = std::future::Ready<Result<Self::Response, Self::Error>>;

    fn poll_ready(
        &mut self,
        _: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Result<(), Self::Error>> {
        if self.readiness_failure {
            return std::task::Poll::Ready(Err(std::io::Error::other(
                "sensitive readiness diagnostic",
            )));
        }
        std::task::Poll::Ready(Ok(()))
    }

    fn call(&mut self, _: Request<Body>) -> Self::Future {
        self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        std::future::ready(Err(std::io::Error::other("sensitive backend diagnostic")))
    }
}

#[cfg(any(feature = "axum", feature = "compat"))]
#[tokio::test]
async fn middleware_failures_return_generic_server_errors() {
    use std::sync::atomic::{AtomicUsize, Ordering};

    let calls = Arc::new(AtomicUsize::new(0));
    let mut router = ProductOSRouter::new();
    router.add_backend_get("/", || async { "must not run" });
    router.add_backend_middleware(ErrorLayer {
        readiness_failure: false,
        calls: calls.clone(),
    });
    let response = router
        .into_service()
        .oneshot(
            Request::builder()
                .uri("/")
                .body(product_os_router::shared::Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
    let body = response.into_body().collect().await.unwrap().to_bytes();
    assert_eq!(body, "Internal Server Error");
    assert!(!String::from_utf8_lossy(&body).contains("sensitive"));
    assert_eq!(calls.load(Ordering::SeqCst), 1);
}

#[cfg(any(feature = "axum", feature = "compat"))]
#[tokio::test]
async fn readiness_errors_return_generic_server_errors_without_calling_service() {
    use std::sync::atomic::{AtomicUsize, Ordering};

    let calls = Arc::new(AtomicUsize::new(0));
    let mut router = ProductOSRouter::new();
    router.add_backend_get("/", || async { "must not run" });
    router.add_backend_middleware(ErrorLayer {
        readiness_failure: true,
        calls: calls.clone(),
    });
    let response = router
        .into_service()
        .oneshot(
            Request::builder()
                .uri("/")
                .body(product_os_router::shared::Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
    let body = response.into_body().collect().await.unwrap().to_bytes();
    assert_eq!(body, "Internal Server Error");
    assert_eq!(calls.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn source_rate_limit_ignores_forwarded_headers_and_prefers_verified_peers() {
    let mut router = ProductOSRouter::new();
    router.add_middleware(SourceRateLimitLayer::authentication(vec!["/auth/".into()]));
    router.add_backend_get("/auth/login", || async { StatusCode::OK });
    let service = router.into_service();

    // Without socket or verified peer metadata, every forwarding-header value
    // shares the same bounded fallback budget.
    for index in 0..120 {
        let request = Request::builder()
            .uri("/auth/login")
            .header("x-forwarded-for", format!("198.51.100.{index}"))
            .body(product_os_router::shared::Body::empty())
            .unwrap();
        assert_eq!(
            service.clone().oneshot(request).await.unwrap().status(),
            StatusCode::OK
        );
    }
    let response = service
        .clone()
        .oneshot(
            Request::builder()
                .uri("/auth/login")
                .header("x-forwarded-for", "203.0.113.77")
                .body(product_os_router::shared::Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(response.headers()["cache-control"], "no-store");

    let mut request = Request::builder()
        .uri("/auth/login")
        .header("x-forwarded-for", "203.0.113.77")
        .body(product_os_router::shared::Body::empty())
        .unwrap();
    request.extensions_mut().insert(ConnectInfo(
        "192.0.2.10:1234".parse::<std::net::SocketAddr>().unwrap(),
    ));
    assert_eq!(
        service.clone().oneshot(request).await.unwrap().status(),
        StatusCode::OK
    );

    // A verified proxy identity is used instead of different socket peers.
    for index in 0..120 {
        let mut request = Request::builder()
            .uri("/auth/login")
            .header("x-forwarded-for", format!("198.51.100.{index}"))
            .body(product_os_router::shared::Body::empty())
            .unwrap();
        request.extensions_mut().insert(ConnectInfo(
            format!("192.0.2.{}:1234", index + 20)
                .parse::<std::net::SocketAddr>()
                .unwrap(),
        ));
        request
            .extensions_mut()
            .insert(VerifiedClientIp("203.0.113.200".parse().unwrap()));
        assert_eq!(
            service.clone().oneshot(request).await.unwrap().status(),
            StatusCode::OK
        );
    }
    let mut request = Request::builder()
        .uri("/auth/login")
        .header("x-forwarded-for", "203.0.113.201")
        .body(product_os_router::shared::Body::empty())
        .unwrap();
    request.extensions_mut().insert(ConnectInfo(
        "192.0.2.250:1234".parse::<std::net::SocketAddr>().unwrap(),
    ));
    request
        .extensions_mut()
        .insert(VerifiedClientIp("203.0.113.200".parse().unwrap()));
    assert_eq!(
        service.oneshot(request).await.unwrap().status(),
        StatusCode::TOO_MANY_REQUESTS
    );
}
