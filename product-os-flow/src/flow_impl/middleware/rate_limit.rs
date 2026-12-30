//! Token-bucket rate limiter middleware
//!
//! Limits the number of requests per time window using a token-bucket
//! algorithm. Clones of a layer share one bucket.

use std::convert::Infallible;
use std::future::Future;
use std::pin::Pin;
use std::prelude::v1::*;
use std::sync::Arc;
use std::sync::Mutex;
use std::task::{Context, Poll};

extern crate std as real_std;
use real_std::time::{Duration, Instant};

#[cfg(feature = "tower-compat")]
use tower::{Layer, Service};

use super::super::core::body::{Body, Response};
use crate::{Request, StatusCode};

/// Configuration for the rate limiter.
#[derive(Clone)]
pub struct RateLimitConfig {
    pub max_tokens: u64,
    pub refill_amount: u64,
    pub refill_interval: Duration,
}

impl Default for RateLimitConfig {
    fn default() -> Self {
        Self {
            max_tokens: 100,
            refill_amount: 10,
            refill_interval: Duration::from_secs(1),
        }
    }
}

struct TokenBucket {
    state: Mutex<BucketState>,
    epoch: Instant,
}

struct BucketState {
    tokens: u64,
    last_refill_ms: u64,
}

/// Tower `Layer` that wraps a service with rate limiting.
#[derive(Clone)]
pub struct RateLimitLayer {
    config: RateLimitConfig,
    bucket: Arc<TokenBucket>,
}

impl RateLimitLayer {
    /// Creates a shared limiter.
    ///
    /// Panics if the token counts are zero, or the refill interval is less
    /// than one millisecond or cannot be represented in milliseconds as u64.
    pub fn new(config: RateLimitConfig) -> Self {
        Self::new_at(config, 0)
    }

    fn new_at(config: RateLimitConfig, now_ms: u64) -> Self {
        assert!(config.max_tokens > 0, "max_tokens must be positive");
        assert!(config.refill_amount > 0, "refill_amount must be positive");
        assert!(
            config.refill_interval.as_millis() > 0
                && config.refill_interval.as_millis() <= u64::MAX as u128,
            "refill_interval must be at least one millisecond and fit in u64 milliseconds"
        );
        let tokens = config.max_tokens;
        Self {
            config,
            bucket: Arc::new(TokenBucket {
                state: Mutex::new(BucketState {
                    tokens,
                    last_refill_ms: now_ms,
                }),
                epoch: Instant::now(),
            }),
        }
    }
}

#[cfg(feature = "tower-compat")]
impl<S> Layer<S> for RateLimitLayer {
    type Service = RateLimitService<S>;

    fn layer(&self, inner: S) -> Self::Service {
        RateLimitService {
            inner,
            config: self.config.clone(),
            bucket: self.bucket.clone(),
        }
    }
}

#[cfg(feature = "pathway")]
impl<S> product_os_pathway::ServiceWrapper<S> for RateLimitLayer {
    type Service = RateLimitService<S>;

    fn wrap(&self, inner: S) -> Self::Service {
        RateLimitService {
            inner,
            config: self.config.clone(),
            bucket: self.bucket.clone(),
        }
    }
}

/// Tower `Service` wrapper implementing token-bucket rate limiting.
#[derive(Clone)]
pub struct RateLimitService<S> {
    inner: S,
    config: RateLimitConfig,
    bucket: Arc<TokenBucket>,
}

impl<S> RateLimitService<S> {
    fn try_acquire(&self) -> Result<(), u64> {
        let now = self
            .bucket
            .epoch
            .elapsed()
            .as_millis()
            .min(u64::MAX as u128) as u64;
        self.acquire_at(now)
    }

    fn acquire_at(&self, now: u64) -> Result<(), u64> {
        let mut state = self.bucket.state.lock().unwrap_or_else(|e| e.into_inner());
        let interval = self.config.refill_interval.as_millis() as u64;
        let elapsed = now.saturating_sub(state.last_refill_ms);
        let refills = elapsed / interval;
        if refills > 0 {
            state.last_refill_ms = state
                .last_refill_ms
                .saturating_add(refills.saturating_mul(interval));
            state.tokens = state
                .tokens
                .saturating_add(refills.saturating_mul(self.config.refill_amount))
                .min(self.config.max_tokens);
        }
        if state.tokens > 0 {
            state.tokens -= 1;
            Ok(())
        } else {
            let remaining = interval.saturating_sub(now.saturating_sub(state.last_refill_ms));
            Err(remaining.saturating_add(999) / 1000)
        }
    }

    #[cfg(all(test, feature = "tower-compat"))]
    fn try_acquire_at(&self, now: u64) -> bool {
        self.acquire_at(now).is_ok()
    }
}

#[cfg(all(test, feature = "tower-compat"))]
mod tests {
    use super::*;

    #[test]
    fn response_reports_configured_retry_delay() {
        use tower::ServiceExt;
        let layer = RateLimitLayer::new(RateLimitConfig {
            max_tokens: 1,
            refill_amount: 1,
            refill_interval: Duration::from_secs(10),
        });
        let service = layer.layer(tower::service_fn(|_: Request<Body>| async {
            Ok::<_, Infallible>(Response::new(Body::empty()))
        }));
        futures::executor::block_on(async {
            assert_eq!(
                service
                    .clone()
                    .oneshot(Request::new(Body::empty()))
                    .await
                    .unwrap()
                    .status(),
                StatusCode::OK
            );
            let rejected = service.oneshot(Request::new(Body::empty())).await.unwrap();
            assert_eq!(rejected.status(), StatusCode::TOO_MANY_REQUESTS);
            assert_eq!(rejected.headers()["retry-after"], "10");
        });
    }

    #[test]
    fn reports_time_until_refill_and_recovers() {
        let layer = RateLimitLayer::new_at(
            RateLimitConfig {
                max_tokens: 1,
                refill_amount: 1,
                refill_interval: Duration::from_millis(2500),
            },
            0,
        );
        let service = layer.layer(());
        assert_eq!(service.acquire_at(0), Ok(()));
        assert_eq!(service.acquire_at(1), Err(3));
        assert_eq!(service.acquire_at(1500), Err(1));
        assert_eq!(service.acquire_at(2500), Ok(()));
    }

    #[test]
    fn concurrent_requests_claim_each_refill_once() {
        let layer = RateLimitLayer::new_at(
            RateLimitConfig {
                max_tokens: 100,
                refill_amount: 10,
                refill_interval: Duration::from_secs(60),
            },
            0,
        );
        layer.bucket.state.lock().unwrap().tokens = 0;
        let service = layer.layer(());
        let barrier = real_std::sync::Barrier::new(16);
        let acquired = real_std::thread::scope(|scope| {
            let tasks: Vec<_> = (0..16)
                .map(|_| {
                    scope.spawn(|| {
                        barrier.wait();
                        service.try_acquire_at(60_000)
                    })
                })
                .collect();
            tasks
                .into_iter()
                .map(|task| task.join().unwrap())
                .filter(|acquired| *acquired)
                .count()
        });
        assert_eq!(
            acquired as u64 + layer.bucket.state.lock().unwrap().tokens,
            10
        );
    }
}

#[pin_project::pin_project(project = RateLimitFutureProj)]
pub enum RateLimitFuture<F> {
    Inner {
        #[pin]
        future: F,
    },
    Rejected {
        response: Option<Response>,
    },
}

impl<F> Future for RateLimitFuture<F>
where
    F: Future<Output = Result<Response, Infallible>>,
{
    type Output = Result<Response, Infallible>;
    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        match self.project() {
            RateLimitFutureProj::Inner { future } => future.poll(cx),
            RateLimitFutureProj::Rejected { response } => {
                Poll::Ready(Ok(response.take().expect("future polled after completion")))
            }
        }
    }
}

#[cfg(feature = "tower-compat")]
impl<S> Service<Request<Body>> for RateLimitService<S>
where
    S: Service<Request<Body>, Response = Response, Error = Infallible>,
{
    type Response = Response;
    type Error = Infallible;
    type Future = RateLimitFuture<S::Future>;

    fn poll_ready(&mut self, cx: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        self.inner.poll_ready(cx)
    }

    fn call(&mut self, req: Request<Body>) -> Self::Future {
        match self.try_acquire() {
            Ok(()) => RateLimitFuture::Inner {
                future: self.inner.call(req),
            },
            Err(seconds) => RateLimitFuture::Rejected {
                response: Some(rejected_response(seconds)),
            },
        }
    }
}

fn rejected_response(seconds: u64) -> Response {
    product_os_http::Response::builder()
        .status(StatusCode::TOO_MANY_REQUESTS)
        .header("Retry-After", seconds.max(1).to_string())
        .body(Body::from("Rate limit exceeded"))
        .unwrap()
}

#[cfg(feature = "pathway")]
impl<S> product_os_pathway::Service<Request<Body>> for RateLimitService<S>
where
    S: product_os_pathway::Service<Request<Body>, Response = Response, Error = Infallible>,
{
    type Response = Response;
    type Error = Infallible;
    type Future<'a>
        = RateLimitFuture<S::Future<'a>>
    where
        Self: 'a,
        Request<Body>: 'a;

    fn execute<'a>(
        &'a self,
        request: Request<Body>,
        context: &'a product_os_pathway::RequestContext,
    ) -> Self::Future<'a>
    where
        Request<Body>: 'a,
    {
        match self.try_acquire() {
            Ok(()) => RateLimitFuture::Inner {
                future: self.inner.execute(request, context),
            },
            Err(seconds) => RateLimitFuture::Rejected {
                response: Some(rejected_response(seconds)),
            },
        }
    }
}
