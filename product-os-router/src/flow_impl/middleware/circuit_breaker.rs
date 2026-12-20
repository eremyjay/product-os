//! Circuit breaker middleware for fault tolerance
//!
//! Prevents cascading failures by tracking error rates and temporarily
//! blocking requests to failing services. Implements the standard three-state
//! pattern: Closed (normal), Open (blocking), HalfOpen (probing).

use std::convert::Infallible;
use std::future::Future;
use std::pin::Pin;
use std::prelude::v1::*;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::Arc;
use std::task::{Context, Poll};

extern crate std as real_std;
use real_std::time::Duration;

use tower::{Layer, Service};

use super::super::core::body::{Body, Response};
use super::super::core::IntoResponse;
use crate::{Request, StatusCode};

/// Circuit breaker state
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Closed,
    Open,
    HalfOpen,
}

struct SharedState {
    failure_count: AtomicU32,
    success_count: AtomicU32,
    state: AtomicU32,
    opened_at_ms: AtomicU64,
}

/// Configuration for the circuit breaker.
#[derive(Clone)]
pub struct CircuitBreakerConfig {
    pub failure_threshold: u32,
    pub timeout: Duration,
    pub half_open_successes: u32,
}

impl Default for CircuitBreakerConfig {
    fn default() -> Self {
        Self {
            failure_threshold: 5,
            timeout: Duration::from_secs(30),
            half_open_successes: 2,
        }
    }
}

/// Tower `Layer` that wraps a service with a circuit breaker.
#[derive(Clone)]
pub struct CircuitBreakerLayer {
    config: CircuitBreakerConfig,
    shared: Arc<SharedState>,
}

impl CircuitBreakerLayer {
    pub fn new(config: CircuitBreakerConfig) -> Self {
        Self {
            config,
            shared: Arc::new(SharedState {
                failure_count: AtomicU32::new(0),
                success_count: AtomicU32::new(0),
                state: AtomicU32::new(0),
                opened_at_ms: AtomicU64::new(0),
            }),
        }
    }

    pub fn state(&self) -> State {
        match self.shared.state.load(Ordering::Relaxed) {
            1 => State::Open,
            2 => State::HalfOpen,
            _ => State::Closed,
        }
    }
}

impl<S> Layer<S> for CircuitBreakerLayer {
    type Service = CircuitBreakerService<S>;

    fn layer(&self, inner: S) -> Self::Service {
        CircuitBreakerService {
            inner,
            config: self.config.clone(),
            shared: self.shared.clone(),
        }
    }
}

/// Tower `Service` wrapper implementing the circuit breaker logic.
#[derive(Clone)]
pub struct CircuitBreakerService<S> {
    inner: S,
    config: CircuitBreakerConfig,
    shared: Arc<SharedState>,
}

impl<S> CircuitBreakerService<S> {
    fn current_millis() -> u64 {
        real_std::time::SystemTime::now()
            .duration_since(real_std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as u64
    }

    fn current_state(&self) -> State {
        let raw = self.shared.state.load(Ordering::Relaxed);
        match raw {
            1 => {
                let opened = self.shared.opened_at_ms.load(Ordering::Relaxed);
                let elapsed = Self::current_millis().saturating_sub(opened);
                if elapsed >= self.config.timeout.as_millis() as u64 {
                    let _ = self.shared.state.compare_exchange(
                        1,
                        2,
                        Ordering::AcqRel,
                        Ordering::Relaxed,
                    );
                    self.shared.success_count.store(0, Ordering::Relaxed);
                    State::HalfOpen
                } else {
                    State::Open
                }
            }
            2 => State::HalfOpen,
            _ => State::Closed,
        }
    }

    fn record_success(&self) {
        self.shared.failure_count.store(0, Ordering::Relaxed);
        let state = self.shared.state.load(Ordering::Relaxed);
        if state == 2 {
            let successes = self.shared.success_count.fetch_add(1, Ordering::Relaxed) + 1;
            if successes >= self.config.half_open_successes {
                self.shared.state.store(0, Ordering::Release);
                self.shared.success_count.store(0, Ordering::Relaxed);
            }
        }
    }

    fn record_failure(&self) {
        let failures = self.shared.failure_count.fetch_add(1, Ordering::Relaxed) + 1;
        let state = self.shared.state.load(Ordering::Relaxed);
        if state == 2 {
            self.shared.state.store(1, Ordering::Release);
            self.shared
                .opened_at_ms
                .store(Self::current_millis(), Ordering::Relaxed);
        } else if failures >= self.config.failure_threshold {
            self.shared.state.store(1, Ordering::Release);
            self.shared
                .opened_at_ms
                .store(Self::current_millis(), Ordering::Relaxed);
        }
    }
}

impl<S> Service<Request<Body>> for CircuitBreakerService<S>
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
        match self.current_state() {
            State::Open => Box::pin(async move {
                Ok((StatusCode::SERVICE_UNAVAILABLE, "Circuit breaker open").into_response())
            }),
            _ => {
                let mut svc = self.inner.clone();
                let shared = self.shared.clone();
                let config = self.config.clone();
                let svc_wrapper = CircuitBreakerService {
                    inner: svc.clone(),
                    config,
                    shared,
                };

                let fut = svc.call(req);
                Box::pin(async move {
                    let response = fut.await?;
                    if response.status().is_server_error() {
                        svc_wrapper.record_failure();
                    } else {
                        svc_wrapper.record_success();
                    }
                    Ok(response)
                })
            }
        }
    }
}
