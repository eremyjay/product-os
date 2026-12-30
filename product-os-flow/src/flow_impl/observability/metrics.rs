//! Backend-neutral Prometheus instrumentation for HTTP services.
//!
//! Request paths and other request data are deliberately excluded from labels.

use crate::_real_std::boxed::Box;
use crate::_real_std::future::Future;
use crate::_real_std::string::{String, ToString};
use crate::_real_std::sync::OnceLock;
use crate::_real_std::task::{Context, Poll};
use crate::_real_std::time::Instant;
use crate::_real_std::vec;
use crate::_real_std::vec::Vec;
use crate::{Body, FlowResponse as Response, StatusCode};
use pin_project::pin_project;
use prometheus::{HistogramOpts, HistogramVec, IntCounterVec, IntGauge, Opts};
#[cfg(feature = "tower-compat")]
use tower::{Layer, Service};

struct HttpMetrics {
    requests: IntCounterVec,
    duration: HistogramVec,
    active_requests: IntGauge,
}

impl HttpMetrics {
    fn new() -> Self {
        let requests = IntCounterVec::new(
            Opts::new("http_requests_total", "Total HTTP requests"),
            &["method", "status"],
        )
        .expect("valid request counter definition");
        let duration = HistogramVec::new(
            HistogramOpts::new(
                "http_request_duration_seconds",
                "HTTP request duration in seconds",
            )
            .buckets(vec![
                0.001, 0.005, 0.01, 0.025, 0.05, 0.1, 0.25, 0.5, 1.0, 5.0,
            ]),
            &["method"],
        )
        .expect("valid request duration definition");
        let active_requests = IntGauge::with_opts(Opts::new(
            "http_active_requests",
            "Currently active HTTP requests",
        ))
        .expect("valid active requests definition");

        let registry = prometheus::default_registry();
        let _ = registry.register(Box::new(requests.clone()));
        let _ = registry.register(Box::new(duration.clone()));
        let _ = registry.register(Box::new(active_requests.clone()));

        Self {
            requests,
            duration,
            active_requests,
        }
    }

    fn global() -> &'static Self {
        static METRICS: OnceLock<HttpMetrics> = OnceLock::new();
        METRICS.get_or_init(Self::new)
    }
}

struct ActiveRequestGuard;

impl Drop for ActiveRequestGuard {
    fn drop(&mut self) {
        HttpMetrics::global().active_requests.dec();
    }
}

/// Tower layer that records requests and durations without using request paths as labels.
#[derive(Clone, Copy, Debug, Default)]
pub struct MetricsLayer;

impl MetricsLayer {
    pub fn new() -> Self {
        Self
    }
}

#[cfg(feature = "tower-compat")]
impl<S> Layer<S> for MetricsLayer {
    type Service = MetricsService<S>;

    fn layer(&self, inner: S) -> Self::Service {
        MetricsService { inner }
    }
}

#[cfg(feature = "pathway")]
impl<S> product_os_pathway::ServiceWrapper<S> for MetricsLayer {
    type Service = MetricsService<S>;

    fn wrap(&self, inner: S) -> Self::Service {
        MetricsService { inner }
    }
}

/// Service wrapper that records bounded-cardinality Prometheus metrics.
#[derive(Clone)]
pub struct MetricsService<S> {
    inner: S,
}

/// Future returned by [`MetricsService`].
#[doc(hidden)]
#[pin_project]
pub struct MetricsFuture<F> {
    #[pin]
    inner: F,
    method: String,
    started: Instant,
    metrics: &'static HttpMetrics,
    guard: Option<ActiveRequestGuard>,
}

impl<F, ResBody, E> Future for MetricsFuture<F>
where
    F: Future<Output = Result<product_os_http::Response<ResBody>, E>>,
{
    type Output = Result<product_os_http::Response<ResBody>, E>;

    fn poll(
        self: crate::_real_std::pin::Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Self::Output> {
        let mut this = self.project();
        match this.inner.as_mut().poll(cx) {
            Poll::Pending => Poll::Pending,
            Poll::Ready(result) => {
                let status = result
                    .as_ref()
                    .map(|response| response.status().as_u16().to_string())
                    .unwrap_or_else(|_| String::from("error"));
                this.metrics
                    .requests
                    .with_label_values(&[this.method.as_str(), &status])
                    .inc();
                this.metrics
                    .duration
                    .with_label_values(&[this.method.as_str()])
                    .observe(this.started.elapsed().as_secs_f64());
                this.guard.take();
                Poll::Ready(result)
            }
        }
    }
}

#[cfg(feature = "tower-compat")]
impl<S, ReqBody, ResBody> Service<product_os_http::Request<ReqBody>> for MetricsService<S>
where
    S: Service<product_os_http::Request<ReqBody>, Response = product_os_http::Response<ResBody>>,
{
    type Response = product_os_http::Response<ResBody>;
    type Error = S::Error;
    type Future = MetricsFuture<S::Future>;

    fn poll_ready(&mut self, cx: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        self.inner.poll_ready(cx)
    }

    fn call(&mut self, request: product_os_http::Request<ReqBody>) -> Self::Future {
        let method = method_label(request.method().as_str());
        let started = Instant::now();
        let metrics = HttpMetrics::global();
        metrics.active_requests.inc();
        let guard = ActiveRequestGuard;
        let future = self.inner.call(request);

        MetricsFuture {
            inner: future,
            method,
            started,
            metrics,
            guard: Some(guard),
        }
    }
}

fn method_label(method: &str) -> String {
    match method {
        "GET" | "HEAD" | "POST" | "PUT" | "DELETE" | "CONNECT" | "OPTIONS" | "TRACE" | "PATCH" => {
            String::from(method)
        }
        _ => String::from("OTHER"),
    }
}

#[cfg(feature = "pathway")]
impl<S, ReqBody, ResBody> product_os_pathway::Service<product_os_http::Request<ReqBody>>
    for MetricsService<S>
where
    S: product_os_pathway::Service<
        product_os_http::Request<ReqBody>,
        Response = product_os_http::Response<ResBody>,
    >,
{
    type Response = product_os_http::Response<ResBody>;
    type Error = S::Error;
    type Future<'a>
        = MetricsFuture<S::Future<'a>>
    where
        Self: 'a,
        product_os_http::Request<ReqBody>: 'a;

    fn execute<'a>(
        &'a self,
        request: product_os_http::Request<ReqBody>,
        context: &'a product_os_pathway::RequestContext,
    ) -> Self::Future<'a>
    where
        product_os_http::Request<ReqBody>: 'a,
    {
        let method = method_label(request.method().as_str());
        let started = Instant::now();
        let metrics = HttpMetrics::global();
        metrics.active_requests.inc();
        let guard = ActiveRequestGuard;
        let future = self.inner.execute(request, context);
        MetricsFuture {
            inner: future,
            method,
            started,
            metrics,
            guard: Some(guard),
        }
    }
}

/// Render registered Prometheus metrics in the text exposition format.
pub async fn metrics_handler() -> Response {
    use prometheus::Encoder;

    let encoder = prometheus::TextEncoder::new();
    let mut buffer = Vec::new();
    let families = prometheus::gather();
    if encoder.encode(&families, &mut buffer).is_ok() {
        product_os_http::response::Builder::new()
            .status(StatusCode::OK)
            .header("content-type", "text/plain; version=0.0.4")
            .body(Body::from(buffer))
            .expect("metrics response is valid")
    } else {
        product_os_http::response::Builder::new()
            .status(StatusCode::INTERNAL_SERVER_ERROR)
            .body(Body::empty())
            .expect("empty error response is valid")
    }
}
