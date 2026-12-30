//! Tower circuit breaker with one half-open probe and monotonic time.
use super::super::core::body::{Body, Response};
use super::super::core::IntoResponse;
use crate::{Request, StatusCode};
use std::convert::Infallible;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll};
use std::time::{Duration, Instant};
#[cfg(feature = "tower-compat")]
use tower::{Layer, Service};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Closed,
    Open,
    HalfOpen,
}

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
struct SharedState {
    state: State,
    failures: u32,
    successes: u32,
    opened_at: Option<Instant>,
    probe_in_flight: bool,
    generation: u64,
}
#[derive(Clone)]
pub struct CircuitBreakerLayer {
    config: CircuitBreakerConfig,
    shared: Arc<Mutex<SharedState>>,
}
impl CircuitBreakerLayer {
    /// Creates a shared breaker. Half-open requests are admitted one at a time.
    ///
    /// Panics if either threshold is zero.
    pub fn new(config: CircuitBreakerConfig) -> Self {
        assert!(
            config.failure_threshold > 0 && config.half_open_successes > 0,
            "circuit breaker thresholds must be positive"
        );
        Self {
            config,
            shared: Arc::new(Mutex::new(SharedState {
                state: State::Closed,
                failures: 0,
                successes: 0,
                opened_at: None,
                probe_in_flight: false,
                generation: 0,
            })),
        }
    }
    pub fn state(&self) -> State {
        self.shared.lock().unwrap_or_else(|e| e.into_inner()).state
    }
}
#[cfg(feature = "tower-compat")]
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
#[cfg(feature = "pathway")]
impl<S> product_os_pathway::ServiceWrapper<S> for CircuitBreakerLayer {
    type Service = CircuitBreakerService<S>;
    fn wrap(&self, inner: S) -> Self::Service {
        CircuitBreakerService {
            inner,
            config: self.config.clone(),
            shared: self.shared.clone(),
        }
    }
}
#[derive(Clone)]
pub struct CircuitBreakerService<S> {
    inner: S,
    config: CircuitBreakerConfig,
    shared: Arc<Mutex<SharedState>>,
}
impl<S> CircuitBreakerService<S> {
    fn admit(&self) -> Option<Outcome> {
        let mut s = self.shared.lock().unwrap_or_else(|e| e.into_inner());
        if s.state == State::Open
            && s.opened_at
                .is_some_and(|at| at.elapsed() >= self.config.timeout)
        {
            s.state = State::HalfOpen;
            s.successes = 0;
            s.probe_in_flight = false;
            s.generation = s.generation.wrapping_add(1);
        }
        if s.state == State::Open || (s.state == State::HalfOpen && s.probe_in_flight) {
            None
        } else {
            let probe = s.state == State::HalfOpen;
            if probe {
                s.probe_in_flight = true;
            }
            Some(Outcome {
                shared: self.shared.clone(),
                config: self.config.clone(),
                generation: s.generation,
                probe,
                finished: false,
            })
        }
    }
}
// The guard releases a cancelled half-open probe, allowing another request to try.
pub struct Outcome {
    shared: Arc<Mutex<SharedState>>,
    config: CircuitBreakerConfig,
    generation: u64,
    probe: bool,
    finished: bool,
}
impl Outcome {
    fn finish(&mut self, success: bool) {
        let mut s = self.shared.lock().unwrap_or_else(|e| e.into_inner());
        self.finished = true;
        if s.generation != self.generation {
            return;
        }
        if self.probe {
            s.probe_in_flight = false;
            if success {
                s.successes = s.successes.saturating_add(1);
                if s.successes >= self.config.half_open_successes {
                    s.state = State::Closed;
                    s.failures = 0;
                    s.successes = 0;
                    s.generation = s.generation.wrapping_add(1);
                }
            } else {
                s.state = State::Open;
                s.opened_at = Some(Instant::now());
                s.successes = 0;
                s.generation = s.generation.wrapping_add(1);
            }
        } else if s.state == State::Closed {
            if success {
                s.failures = 0;
            } else {
                s.failures = s.failures.saturating_add(1);
                if s.failures >= self.config.failure_threshold {
                    s.state = State::Open;
                    s.opened_at = Some(Instant::now());
                    s.generation = s.generation.wrapping_add(1);
                }
            }
        }
    }
}
impl Drop for Outcome {
    fn drop(&mut self) {
        if self.probe && !self.finished {
            let mut s = self.shared.lock().unwrap_or_else(|e| e.into_inner());
            if s.generation == self.generation {
                s.probe_in_flight = false;
            }
        }
    }
}
#[pin_project::pin_project(project = CircuitFutureProj)]
pub enum CircuitFuture<F> {
    Inner {
        #[pin]
        future: F,
        outcome: Outcome,
    },
    Rejected {
        response: Option<Response>,
    },
}
impl<F: Future<Output = Result<Response, Infallible>>> Future for CircuitFuture<F> {
    type Output = Result<Response, Infallible>;
    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        match self.project() {
            CircuitFutureProj::Inner { future, outcome } => match future.poll(cx) {
                Poll::Ready(Ok(response)) => {
                    outcome.finish(!response.status().is_server_error());
                    Poll::Ready(Ok(response))
                }
                Poll::Ready(Err(e)) => match e {},
                Poll::Pending => Poll::Pending,
            },
            CircuitFutureProj::Rejected { response } => {
                Poll::Ready(Ok(response.take().expect("future polled after completion")))
            }
        }
    }
}
#[cfg(feature = "tower-compat")]
impl<S> Service<Request<Body>> for CircuitBreakerService<S>
where
    S: Service<Request<Body>, Response = Response, Error = Infallible>,
{
    type Response = Response;
    type Error = Infallible;
    type Future = CircuitFuture<S::Future>;
    fn poll_ready(&mut self, cx: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        self.inner.poll_ready(cx)
    }
    fn call(&mut self, req: Request<Body>) -> Self::Future {
        match self.admit() {
            Some(outcome) => CircuitFuture::Inner {
                future: self.inner.call(req),
                outcome,
            },
            None => CircuitFuture::Rejected {
                response: Some(
                    (StatusCode::SERVICE_UNAVAILABLE, "Circuit breaker open").into_response(),
                ),
            },
        }
    }
}

#[cfg(feature = "pathway")]
impl<S> product_os_pathway::Service<Request<Body>> for CircuitBreakerService<S>
where
    S: product_os_pathway::Service<Request<Body>, Response = Response, Error = Infallible>,
{
    type Response = Response;
    type Error = Infallible;
    type Future<'a>
        = CircuitFuture<S::Future<'a>>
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
        match self.admit() {
            Some(outcome) => CircuitFuture::Inner {
                future: self.inner.execute(request, context),
                outcome,
            },
            None => CircuitFuture::Rejected {
                response: Some(
                    (StatusCode::SERVICE_UNAVAILABLE, "Circuit breaker open").into_response(),
                ),
            },
        }
    }
}

#[cfg(all(test, feature = "tower-compat"))]
mod tests {
    use super::*;
    use tower::ServiceExt;

    #[test]
    fn half_open_allows_one_probe_and_cancellation_releases_it() {
        let layer = CircuitBreakerLayer::new(CircuitBreakerConfig {
            failure_threshold: 1,
            timeout: Duration::ZERO,
            half_open_successes: 1,
        });
        let mut svc = layer.layer(tower::service_fn(|_: Request<Body>| {
            std::future::pending::<Result<Response, Infallible>>()
        }));
        {
            let mut state = layer.shared.lock().unwrap();
            state.state = State::Open;
            state.opened_at = Some(Instant::now());
        }
        let req = || Request::new(Body::empty());
        let first = svc.call(req());
        assert_eq!(layer.state(), State::HalfOpen);
        let rejected = futures::executor::block_on(svc.call(req())).unwrap();
        assert_eq!(rejected.status(), StatusCode::SERVICE_UNAVAILABLE);
        drop(first);
        let retry = svc.call(req());
        assert!(layer.shared.lock().unwrap().probe_in_flight);
        drop(retry);
        assert!(!layer.shared.lock().unwrap().probe_in_flight);
    }

    #[test]
    fn stale_outcomes_cannot_close_a_new_generation() {
        let layer = CircuitBreakerLayer::new(CircuitBreakerConfig {
            failure_threshold: 1,
            timeout: Duration::ZERO,
            half_open_successes: 1,
        });
        let mut old = Outcome {
            shared: layer.shared.clone(),
            config: layer.config.clone(),
            generation: 0,
            probe: false,
            finished: false,
        };
        let mut failed = Outcome {
            shared: layer.shared.clone(),
            config: layer.config.clone(),
            generation: 0,
            probe: false,
            finished: false,
        };
        failed.finish(false);
        old.finish(true);
        assert_eq!(layer.state(), State::Open);
    }

    // Deliberately not Clone. Readiness belongs to this service instance.
    struct ReadyOnce(bool);

    impl Service<Request<Body>> for ReadyOnce {
        type Response = Response;
        type Error = Infallible;
        type Future = std::future::Ready<Result<Response, Infallible>>;

        fn poll_ready(&mut self, _: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
            self.0 = true;
            Poll::Ready(Ok(()))
        }

        fn call(&mut self, _: Request<Body>) -> Self::Future {
            assert!(std::mem::replace(&mut self.0, false));
            std::future::ready(Ok(Response::new(Body::empty())))
        }
    }

    #[test]
    fn calls_the_instance_that_was_polled_ready() {
        futures::executor::block_on(async {
            let service =
                CircuitBreakerLayer::new(CircuitBreakerConfig::default()).layer(ReadyOnce(false));
            let request = Request::builder().body(Body::empty()).unwrap();
            assert!(service.oneshot(request).await.is_ok());
        });
    }
}
