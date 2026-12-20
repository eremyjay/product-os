//! Token-bucket rate limiter middleware
//!
//! Limits the number of requests per time window using a token-bucket
//! algorithm. Clones of a layer share one bucket.

use std::convert::Infallible;
use std::future::Future;
use std::pin::Pin;
use std::prelude::v1::*;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::task::{Context, Poll};

extern crate std as real_std;
use real_std::time::Duration;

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
    tokens: AtomicU64,
    last_refill_ms: AtomicU64,
}

/// Tower `Layer` that wraps a service with rate limiting.
#[derive(Clone)]
pub struct RateLimitLayer {
    config: RateLimitConfig,
    bucket: Arc<TokenBucket>,
}

impl RateLimitLayer {
    pub fn new(config: RateLimitConfig) -> Self {
        let tokens = config.max_tokens;
        Self {
            config,
            bucket: Arc::new(TokenBucket {
                tokens: AtomicU64::new(tokens),
                last_refill_ms: AtomicU64::new(Self::now_ms()),
            }),
        }
    }

    fn now_ms() -> u64 {
        real_std::time::SystemTime::now()
            .duration_since(real_std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as u64
    }
}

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

/// Tower `Service` wrapper implementing token-bucket rate limiting.
#[derive(Clone)]
pub struct RateLimitService<S> {
    inner: S,
    config: RateLimitConfig,
    bucket: Arc<TokenBucket>,
}

impl<S> RateLimitService<S> {
    fn try_acquire(&self) -> bool {
        let now = RateLimitLayer::now_ms();
        let last = self.bucket.last_refill_ms.load(Ordering::Relaxed);
        let interval_ms = self.config.refill_interval.as_millis() as u64;

        if interval_ms > 0 {
            let elapsed = now.saturating_sub(last);
            let refills = elapsed / interval_ms;
            if refills > 0 {
                let claimed = self.bucket.last_refill_ms.compare_exchange(
                    last,
                    last.saturating_add(refills.saturating_mul(interval_ms)),
                    Ordering::AcqRel,
                    Ordering::Relaxed,
                );
                if claimed.is_ok() {
                    let add = refills.saturating_mul(self.config.refill_amount);
                    let mut current = self.bucket.tokens.load(Ordering::Relaxed);
                    loop {
                        let new = current.saturating_add(add).min(self.config.max_tokens);
                        match self.bucket.tokens.compare_exchange_weak(
                            current,
                            new,
                            Ordering::AcqRel,
                            Ordering::Relaxed,
                        ) {
                            Ok(_) => break,
                            Err(c) => current = c,
                        }
                    }
                }
            }
        }

        let mut current = self.bucket.tokens.load(Ordering::Relaxed);
        loop {
            if current == 0 {
                return false;
            }
            match self.bucket.tokens.compare_exchange_weak(
                current,
                current - 1,
                Ordering::AcqRel,
                Ordering::Relaxed,
            ) {
                Ok(_) => return true,
                Err(c) => current = c,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn concurrent_requests_claim_each_refill_once() {
        let layer = RateLimitLayer::new(RateLimitConfig {
            max_tokens: 100,
            refill_amount: 10,
            refill_interval: Duration::from_secs(60),
        });
        layer.bucket.tokens.store(0, Ordering::Relaxed);
        layer.bucket.last_refill_ms.store(
            RateLimitLayer::now_ms().saturating_sub(60_000),
            Ordering::Relaxed,
        );
        let service = layer.layer(());
        let barrier = real_std::sync::Barrier::new(16);
        let acquired = real_std::thread::scope(|scope| {
            let tasks: Vec<_> = (0..16)
                .map(|_| {
                    scope.spawn(|| {
                        barrier.wait();
                        service.try_acquire()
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
            acquired as u64 + layer.bucket.tokens.load(Ordering::Relaxed),
            10
        );
    }
}

impl<S> Service<Request<Body>> for RateLimitService<S>
where
    S: Service<Request<Body>, Response = Response, Error = Infallible> + Clone + Send + 'static,
    S::Future: Send,
{
    type Response = Response;
    type Error = Infallible;
    type Future = Pin<Box<dyn Future<Output = Result<Response, Infallible>> + Send>>;

    fn poll_ready(&mut self, cx: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        self.inner.poll_ready(cx)
    }

    fn call(&mut self, req: Request<Body>) -> Self::Future {
        if !self.try_acquire() {
            return Box::pin(async move {
                Ok(product_os_http::Response::builder()
                    .status(StatusCode::TOO_MANY_REQUESTS)
                    .header("Retry-After", "1")
                    .body(Body::from("Rate limit exceeded"))
                    .unwrap())
            });
        }
        let fut = self.inner.call(req);
        Box::pin(async move { fut.await })
    }
}
