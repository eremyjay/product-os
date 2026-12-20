use product_os_router::flow_impl::middleware::circuit_breaker::{
    CircuitBreakerConfig, CircuitBreakerLayer, State,
};
#[cfg(feature = "compression")]
use product_os_router::flow_impl::middleware::compression::{CompressionConfig, CompressionLayer};
use product_os_router::flow_impl::middleware::rate_limit::{RateLimitConfig, RateLimitLayer};
use product_os_router::flow_impl::middleware::validation::{ValidationConfig, ValidationLayer};
use product_os_router::{Body, IntoResponse, Request, Response, StatusCode};
use std::convert::Infallible;
use std::time::Duration;
use tower::{Layer, Service, ServiceExt};

type BoxResponse = Response<Body>;

/// A simple echo service that returns 200 OK
#[derive(Clone)]
struct OkService;

impl Service<Request<Body>> for OkService {
    type Response = BoxResponse;
    type Error = Infallible;
    type Future = std::pin::Pin<
        Box<dyn std::future::Future<Output = Result<BoxResponse, Infallible>> + Send>,
    >;

    fn poll_ready(
        &mut self,
        _cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Result<(), Self::Error>> {
        std::task::Poll::Ready(Ok(()))
    }

    fn call(&mut self, _req: Request<Body>) -> Self::Future {
        Box::pin(async { Ok("OK".into_response()) })
    }
}

/// A service that returns 500 Internal Server Error
#[derive(Clone)]
struct ErrorService;

impl Service<Request<Body>> for ErrorService {
    type Response = BoxResponse;
    type Error = Infallible;
    type Future = std::pin::Pin<
        Box<dyn std::future::Future<Output = Result<BoxResponse, Infallible>> + Send>,
    >;

    fn poll_ready(
        &mut self,
        _cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Result<(), Self::Error>> {
        std::task::Poll::Ready(Ok(()))
    }

    fn call(&mut self, _req: Request<Body>) -> Self::Future {
        Box::pin(async {
            Ok(Response::builder()
                .status(StatusCode::INTERNAL_SERVER_ERROR)
                .body(Body::from("error"))
                .unwrap())
        })
    }
}

fn make_request() -> Request<Body> {
    Request::builder()
        .uri("/test")
        .method("GET")
        .body(Body::empty())
        .unwrap()
}

// === Circuit Breaker Tests ===

#[tokio::test]
async fn test_circuit_breaker_closed_allows_requests() {
    let config = CircuitBreakerConfig {
        failure_threshold: 3,
        timeout: Duration::from_secs(5),
        half_open_successes: 1,
    };
    let layer = CircuitBreakerLayer::new(config);
    assert_eq!(layer.state(), State::Closed);

    let mut svc = layer.layer(OkService);
    let resp = svc.call(make_request()).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
}

#[tokio::test]
async fn test_circuit_breaker_opens_after_failures() {
    let config = CircuitBreakerConfig {
        failure_threshold: 2,
        timeout: Duration::from_secs(60),
        half_open_successes: 1,
    };
    let layer = CircuitBreakerLayer::new(config);
    let mut svc = layer.layer(ErrorService);

    // Two failures should open the circuit
    let _ = svc.call(make_request()).await;
    let _ = svc.call(make_request()).await;

    assert_eq!(layer.state(), State::Open);

    // Next request should be rejected
    let resp = svc.call(make_request()).await.unwrap();
    assert_eq!(resp.status(), StatusCode::SERVICE_UNAVAILABLE);
}

// === Rate Limiter Tests ===

#[tokio::test]
async fn test_rate_limiter_allows_under_limit() {
    let config = RateLimitConfig {
        max_tokens: 5,
        refill_amount: 0,
        refill_interval: Duration::from_secs(100),
    };
    let layer = RateLimitLayer::new(config);
    let mut svc = layer.layer(OkService);

    for _ in 0..5 {
        let resp = svc.call(make_request()).await.unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
    }
}

#[tokio::test]
async fn test_rate_limiter_rejects_over_limit() {
    let config = RateLimitConfig {
        max_tokens: 2,
        refill_amount: 0,
        refill_interval: Duration::from_secs(100),
    };
    let layer = RateLimitLayer::new(config);
    let mut svc = layer.layer(OkService);

    let _ = svc.call(make_request()).await;
    let _ = svc.call(make_request()).await;

    let resp = svc.call(make_request()).await.unwrap();
    assert_eq!(resp.status(), StatusCode::TOO_MANY_REQUESTS);
}

// === Compression Tests ===

#[cfg(feature = "compression")]
#[tokio::test]
async fn test_compression_adds_vary_header() {
    let layer = CompressionLayer::new(CompressionConfig::default());
    let mut svc = layer.layer(OkService);

    let resp = svc.call(make_request()).await.unwrap();
    assert_eq!(
        resp.headers().get("vary").unwrap().to_str().unwrap(),
        "Accept-Encoding"
    );
}

#[cfg(feature = "compression")]
#[tokio::test]
async fn test_compression_picks_encoding_from_accept() {
    let layer = CompressionLayer::new(CompressionConfig {
        min_size: 0,
        gzip: true,
        brotli: false,
        zstd: false,
    });
    let mut svc = layer.layer(OkService);

    let req = Request::builder()
        .uri("/test")
        .header("accept-encoding", "gzip, deflate")
        .body(Body::empty())
        .unwrap();

    let resp = svc.call(req).await.unwrap();
    assert_eq!(
        resp.headers()
            .get("content-encoding")
            .unwrap()
            .to_str()
            .unwrap(),
        "gzip"
    );
}

// === Validation Tests ===

#[tokio::test]
async fn test_validation_accepts_valid_content_type() {
    let config = ValidationConfig {
        allowed_content_types: vec!["application/json".to_string()],
        max_body_size: 0,
        required_headers: vec![],
    };
    let layer = ValidationLayer::new(config);
    let mut svc = layer.layer(OkService);

    let req = Request::builder()
        .uri("/test")
        .header("content-type", "application/json")
        .body(Body::empty())
        .unwrap();

    let resp = svc.call(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
}

#[tokio::test]
async fn test_validation_rejects_invalid_content_type() {
    let config = ValidationConfig {
        allowed_content_types: vec!["application/json".to_string()],
        max_body_size: 0,
        required_headers: vec![],
    };
    let layer = ValidationLayer::new(config);
    let mut svc = layer.layer(OkService);

    let req = Request::builder()
        .uri("/test")
        .header("content-type", "text/plain")
        .body(Body::empty())
        .unwrap();

    let resp = svc.call(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::UNSUPPORTED_MEDIA_TYPE);
}

#[tokio::test]
async fn test_validation_rejects_missing_required_header() {
    let config = ValidationConfig {
        allowed_content_types: vec![],
        max_body_size: 0,
        required_headers: vec!["x-api-key".to_string()],
    };
    let layer = ValidationLayer::new(config);
    let mut svc = layer.layer(OkService);

    let resp = svc.call(make_request()).await.unwrap();
    assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn test_validation_rejects_oversized_body() {
    let config = ValidationConfig {
        allowed_content_types: vec![],
        max_body_size: 100,
        required_headers: vec![],
    };
    let layer = ValidationLayer::new(config);
    let mut svc = layer.layer(OkService);

    let req = Request::builder()
        .uri("/test")
        .header("content-length", "200")
        .body(Body::empty())
        .unwrap();

    let resp = svc.call(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::PAYLOAD_TOO_LARGE);
}
