use product_os_flow::flow_impl::middleware::circuit_breaker::{
    CircuitBreakerConfig, CircuitBreakerLayer, State,
};
#[cfg(feature = "tower-compression")]
use product_os_flow::flow_impl::middleware::compression::{
    TowerCompressionConfig, TowerCompressionLayer,
};
use product_os_flow::flow_impl::middleware::rate_limit::{RateLimitConfig, RateLimitLayer};
use product_os_flow::flow_impl::middleware::validation::{ValidationConfig, ValidationLayer};
use product_os_flow::{Body, IntoResponse, Request, Response, StatusCode};
use std::convert::Infallible;
use std::time::Duration;
use tower::{Layer, Service};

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

#[test]
fn test_circuit_breaker_closed_allows_requests() {
    futures::executor::block_on(async {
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
    });
}

#[test]
fn test_circuit_breaker_opens_after_failures() {
    futures::executor::block_on(async {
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
    });
}

// === Rate Limiter Tests ===

#[test]
fn test_rate_limiter_allows_under_limit() {
    futures::executor::block_on(async {
        let config = RateLimitConfig {
            max_tokens: 5,
            refill_amount: 1,
            refill_interval: Duration::from_secs(100),
        };
        let layer = RateLimitLayer::new(config);
        let mut svc = layer.layer(OkService);

        for _ in 0..5 {
            let resp = svc.call(make_request()).await.unwrap();
            assert_eq!(resp.status(), StatusCode::OK);
        }
    });
}

#[test]
fn test_rate_limiter_rejects_over_limit() {
    futures::executor::block_on(async {
        let config = RateLimitConfig {
            max_tokens: 2,
            refill_amount: 1,
            refill_interval: Duration::from_secs(100),
        };
        let layer = RateLimitLayer::new(config);
        let mut svc = layer.layer(OkService);

        let _ = svc.call(make_request()).await;
        let _ = svc.call(make_request()).await;

        let resp = svc.call(make_request()).await.unwrap();
        assert_eq!(resp.status(), StatusCode::TOO_MANY_REQUESTS);
    });
}

// === Compression Tests ===

#[cfg(feature = "tower-compression")]
#[test]
fn test_compression_adds_vary_header() {
    futures::executor::block_on(async {
        let layer = TowerCompressionLayer::new(TowerCompressionConfig::default());
        let mut svc = layer.layer(OkService);

        let resp = svc.call(make_request()).await.unwrap();
        assert_eq!(
            resp.headers().get("vary").unwrap().to_str().unwrap(),
            "Accept-Encoding"
        );
    });
}

#[cfg(feature = "tower-compression")]
#[test]
fn test_compression_picks_encoding_from_accept() {
    futures::executor::block_on(async {
        let layer = TowerCompressionLayer::new(TowerCompressionConfig {
            min_size: 0,
            gzip: true,
            brotli: false,
            zstd: false,
            deflate: false,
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
    });
}

// === Validation Tests ===

#[test]
fn test_validation_accepts_valid_content_type() {
    futures::executor::block_on(async {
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
    });
}

#[test]
fn test_validation_rejects_invalid_content_type() {
    futures::executor::block_on(async {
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
    });
}

#[test]
fn test_validation_rejects_missing_required_header() {
    futures::executor::block_on(async {
        let config = ValidationConfig {
            allowed_content_types: vec![],
            max_body_size: 0,
            required_headers: vec!["x-api-key".to_string()],
        };
        let layer = ValidationLayer::new(config);
        let mut svc = layer.layer(OkService);

        let resp = svc.call(make_request()).await.unwrap();
        assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
    });
}

#[test]
fn test_validation_rejects_oversized_body() {
    futures::executor::block_on(async {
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
    });
}
