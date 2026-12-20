//! Structured request event middleware
//!
//! Emits safe request method, status, and duration fields through an explicitly
//! injected `product-os-log-trace` hook. It never logs raw paths or headers.

use std::convert::Infallible;
use std::future::Future;
use std::pin::Pin;
use std::prelude::v1::*;
use std::task::{Context, Poll};

extern crate std as real_std;
use real_std::time::Instant;

use tower::{Layer, Service};

use super::super::core::body::{Body, Response};
use crate::Request;
use product_os_log_trace::{EventContext, Identifier, LogTrace};

/// Tower `Layer` that emits a structured event for each response.
#[derive(Clone, Default)]
pub struct TracingLayer {
    log_trace: LogTrace,
}

impl TracingLayer {
    pub fn new() -> Self {
        Self::default()
    }

    /// Creates a request event layer with an explicitly injected hook.
    pub fn new_with_log_trace(log_trace: LogTrace) -> Self {
        Self { log_trace }
    }
}

impl<S> Layer<S> for TracingLayer {
    type Service = TracingService<S>;

    fn layer(&self, inner: S) -> Self::Service {
        TracingService {
            inner,
            log_trace: self.log_trace.clone(),
        }
    }
}

/// Tower `Service` wrapper that records request completion events.
#[derive(Clone)]
pub struct TracingService<S> {
    inner: S,
    log_trace: LogTrace,
}

impl<S> Service<Request<Body>> for TracingService<S>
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

    fn call(&mut self, mut req: Request<Body>) -> Self::Future {
        let method = match req.method().as_str() {
            "GET" => "get",
            "POST" => "post",
            "PUT" => "put",
            "PATCH" => "patch",
            "DELETE" => "delete",
            "HEAD" => "head",
            "OPTIONS" => "options",
            _ => "other",
        };

        // Correlation belongs to this request. Never mutate the shared layer
        // or retain raw header values across requests.
        let inherited = req
            .extensions()
            .get::<EventContext>()
            .copied()
            .unwrap_or_default();
        let context = EventContext {
            request_id: inherited.request_id.or_else(|| {
                req.headers()
                    .get("x-request-id")
                    .and_then(|value| value.to_str().ok())
                    .and_then(Identifier::from_request_header)
            }),
            trace_id: inherited.trace_id.or_else(|| {
                req.headers()
                    .get("traceparent")
                    .and_then(|value| value.to_str().ok())
                    .and_then(Identifier::from_traceparent)
            }),
        };
        req.extensions_mut().insert(context);
        let mut observation = RequestObservation {
            log_trace: self.log_trace.clone().with_context(context),
            method,
            started: Instant::now(),
            stage: "service_call",
            active: true,
        };
        #[cfg(feature = "distributed-tracing")]
        let span = if req.extensions().get::<crate::IngressSpanOwned>().is_some() {
            None
        } else {
            let span =
                crate::distributed_tracing::request_span(req.method().as_str(), req.headers());
            if span.is_some() {
                req.extensions_mut().insert(crate::IngressSpanOwned);
            }
            span
        };
        #[cfg(feature = "distributed-tracing")]
        let head = req.method() == product_os_http::Method::HEAD;
        #[cfg(feature = "distributed-tracing")]
        let fut = match &span {
            Some(span) => span.in_scope(|| self.inner.call(req)),
            None => self.inner.call(req),
        };
        #[cfg(not(feature = "distributed-tracing"))]
        let fut = self.inner.call(req);
        observation.stage = "future_not_polled";

        let operation = async move {
            observation.stage = "response_future";
            let response = fut.await?;
            let status = response.status().as_u16();
            // A consumer panic is not an interrupted handler operation.
            observation.active = false;
            crate::events::emit_request_completed(
                &observation.log_trace,
                method,
                status,
                observation.elapsed(),
            );

            Ok(response)
        };
        #[cfg(feature = "distributed-tracing")]
        let operation = async move {
            match span {
                Some(span) => {
                    let result = span.scope_future(operation).await;
                    result.map(|response| {
                        crate::distributed_tracing::observe_flow_response(response, span, head)
                    })
                }
                None => operation.await,
            }
        };
        Box::pin(operation)
    }
}

struct RequestObservation {
    log_trace: LogTrace,
    method: &'static str,
    started: Instant,
    stage: &'static str,
    active: bool,
}
impl RequestObservation {
    fn elapsed(&self) -> u64 {
        self.started.elapsed().as_millis().min(u64::MAX as u128) as u64
    }
}
impl Drop for RequestObservation {
    fn drop(&mut self) {
        if self.active {
            crate::events::emit_request_interrupted(
                &self.log_trace,
                self.method,
                self.stage,
                self.elapsed(),
                real_std::thread::panicking(),
            );
        }
    }
}

#[cfg(test)]
mod diagnostic_tests {
    use super::*;
    use product_os_log_trace::tracing::{
        product_os_server_default_policy, validate_policy_coverage, EventLevel,
    };
    use product_os_log_trace::{EmitError, Event, EventHook, FieldValue};
    use real_std::{format, string::String, sync::Mutex, task::Waker, vec::Vec};

    #[derive(Default)]
    struct Capture(Mutex<Vec<(String, EventLevel, Vec<(String, String)>)>>);
    impl EventHook for Capture {
        fn emit(&self, event: &Event<'_>) -> Result<(), EmitError> {
            event.validate().unwrap();
            let policy = product_os_server_default_policy(event.descriptor.code.as_str()).unwrap();
            validate_policy_coverage(event.descriptor, Some(policy), &[]).unwrap();
            self.0.lock().unwrap().push((
                event.descriptor.code.as_str().into(),
                policy.level,
                event
                    .fields
                    .iter()
                    .map(|field| {
                        (
                            field.key.into(),
                            match field.value {
                                FieldValue::Code(v) => v.into(),
                                FieldValue::Explanation(v) => v.as_str().into(),
                                FieldValue::DurationMs(v) | FieldValue::Count(v) => v.to_string(),
                                FieldValue::StatusCode(v) => v.to_string(),
                                _ => panic!("unexpected router field"),
                            },
                        )
                    })
                    .collect(),
            ));
            Ok(())
        }
    }
    fn request() -> Request<Body> {
        Request::builder()
            .method("PRIVATE_METHOD")
            .uri("/PRIVATE_PATH?token=PRIVATE_TOKEN")
            .header("authorization", "PRIVATE_AUTHORIZATION")
            .body(Body::empty())
            .unwrap()
    }
    fn capture() -> (&'static Capture, TracingLayer) {
        let capture = Box::leak(Box::new(Capture::default()));
        (
            capture,
            TracingLayer::new_with_log_trace(LogTrace::from_static(capture)),
        )
    }

    #[tokio::test]
    async fn diagnostic_actual_responses_keep_class_severity_and_privacy() {
        let (capture, layer) = capture();
        for status in [101, 204, 302, 404, 429, 503, 600] {
            let service = tower::service_fn(move |_req: Request<Body>| async move {
                Ok::<_, Infallible>(
                    product_os_http::Response::builder()
                        .status(status)
                        .body(Body::empty())
                        .unwrap(),
                )
            });
            let mut service = layer.layer(service);
            assert_eq!(
                service.call(request()).await.unwrap().status().as_u16(),
                status
            );
        }
        let rows = capture.0.lock().unwrap();
        assert_eq!(rows.len(), 7);
        for ((code, level, fields), (suffix, expected_level, reason)) in rows.iter().zip([
            ("completed", EventLevel::Debug, "http_informational"),
            ("completed", EventLevel::Debug, "http_success"),
            ("completed", EventLevel::Debug, "http_redirection"),
            ("rejected", EventLevel::Warn, "http_client_error"),
            ("rejected", EventLevel::Warn, "http_client_error"),
            ("failed", EventLevel::Error, "http_server_error"),
            ("unexpected", EventLevel::Warn, "http_nonstandard_status"),
        ]) {
            assert_eq!(code, &format!("product_os.router.request.{suffix}"));
            assert_eq!(*level, expected_level);
            assert!(fields.contains(&("method".into(), "other".into())));
            assert!(fields.contains(&("reason".into(), reason.into())));
            assert!(fields.contains(&("stage".into(), "response_returned".into())));
        }
        assert!(!format!("{rows:?}").contains("PRIVATE_"));
    }

    #[tokio::test]
    async fn request_correlation_is_scoped_to_each_future() {
        use product_os_log_trace::{EmitError, Event, EventContext, EventHook, Identifier};
        use real_std::vec::Vec;

        #[derive(Default)]
        struct ContextCapture(Mutex<Vec<EventContext>>);
        impl EventHook for ContextCapture {
            fn emit(&self, event: &Event<'_>) -> Result<(), EmitError> {
                event.validate().unwrap();
                self.0.lock().unwrap().push(event.context);
                Ok(())
            }
        }

        let capture: &'static ContextCapture =
            real_std::boxed::Box::leak(real_std::boxed::Box::new(ContextCapture::default()));
        let host = EventContext {
            request_id: Some(Identifier([9; 16])),
            trace_id: Some(Identifier([8; 16])),
        };
        let layer =
            TracingLayer::new_with_log_trace(LogTrace::from_static(capture).with_context(host));
        let mut service = layer.layer(tower::service_fn(|req: Request<Body>| async move {
            let context = req.extensions().get::<EventContext>().unwrap();
            assert!(context.request_id.is_some());
            Ok::<_, Infallible>(product_os_http::Response::new(Body::empty()))
        }));
        let first = Request::builder()
            .header("x-request-id", "11111111-1111-1111-1111-111111111111")
            .header(
                "traceparent",
                "00-22222222222222222222222222222222-3333333333333333-01",
            )
            .body(Body::empty())
            .unwrap();
        let second = Request::builder()
            .header("x-request-id", "44444444444444444444444444444444")
            .header("traceparent", "PRIVATE_INVALID_TRACE")
            .body(Body::empty())
            .unwrap();
        let mut inherited = Request::builder()
            .header("x-request-id", "66666666666666666666666666666666")
            .body(Body::empty())
            .unwrap();
        inherited.extensions_mut().insert(EventContext {
            request_id: Some(Identifier([0x55; 16])),
            trace_id: Some(Identifier([0x77; 16])),
        });
        let first_future = service.call(first);
        let second_future = service.call(second);
        second_future.await.unwrap();
        first_future.await.unwrap();
        service.call(inherited).await.unwrap();
        drop(service.call(request()));

        let contexts = capture.0.lock().unwrap();
        assert_eq!(
            contexts.as_slice(),
            &[
                EventContext {
                    request_id: Some(Identifier([0x44; 16])),
                    trace_id: host.trace_id
                },
                EventContext {
                    request_id: Some(Identifier([0x11; 16])),
                    trace_id: Some(Identifier([0x22; 16]))
                },
                EventContext {
                    request_id: Some(Identifier([0x55; 16])),
                    trace_id: Some(Identifier([0x77; 16]))
                },
                host,
            ]
        );
    }

    #[test]
    fn diagnostic_dropped_and_unwinding_requests_preserve_observed_stage() {
        let (capture, layer) = capture();
        let mut pending = layer.layer(tower::service_fn(|_req: Request<Body>| {
            real_std::future::pending::<Result<Response, Infallible>>()
        }));
        drop(pending.call(request()));
        let mut future = pending.call(request());
        assert!(future
            .as_mut()
            .poll(&mut Context::from_waker(Waker::noop()))
            .is_pending());
        drop(future);

        let mut sync_panic = layer.layer(tower::service_fn(
            |_req: Request<Body>| -> real_std::future::Ready<Result<Response, Infallible>> {
                panic!("PRIVATE_CALL_PANIC");
            },
        ));
        assert!(
            real_std::panic::catch_unwind(real_std::panic::AssertUnwindSafe(
                || sync_panic.call(request())
            ))
            .is_err()
        );
        let mut async_panic = layer.layer(tower::service_fn(|_req: Request<Body>| {
            real_std::future::poll_fn(|_| -> Poll<Result<Response, Infallible>> {
                panic!("PRIVATE_FUTURE_PANIC");
            })
        }));
        let mut future = async_panic.call(request());
        assert!(
            real_std::panic::catch_unwind(real_std::panic::AssertUnwindSafe(|| {
                future
                    .as_mut()
                    .poll(&mut Context::from_waker(Waker::noop()))
            }))
            .is_err()
        );
        drop(future);
        let rows = capture.0.lock().unwrap();
        assert_eq!(rows.len(), 4);
        for ((code, level, fields), (stage, panicked)) in rows.iter().zip([
            ("future_not_polled", false),
            ("response_future", false),
            ("service_call", true),
            ("response_future", true),
        ]) {
            assert!(code.ends_with(if panicked { "panicked" } else { "interrupted" }));
            assert_eq!(
                *level,
                if panicked {
                    EventLevel::Error
                } else {
                    EventLevel::Info
                }
            );
            assert!(fields.contains(&("stage".into(), stage.into())));
            assert!(fields.contains(&("outcome".into(), "unconfirmed".into())));
            assert!(!fields.iter().any(|(key, _)| key == "status"));
        }
        assert!(!format!("{rows:?}").contains("PRIVATE_"));
    }

    #[test]
    fn diagnostic_io_causes_exclude_os_payloads() {
        use real_std::io::{Error, ErrorKind};
        let (capture, _) = capture();
        let trace = LogTrace::from_static(capture);
        for (kind, reason) in [
            (ErrorKind::AddrInUse, "address_in_use"),
            (ErrorKind::AddrNotAvailable, "address_unavailable"),
            (ErrorKind::PermissionDenied, "permission_denied"),
            (ErrorKind::TimedOut, "io_timeout"),
            (ErrorKind::ConnectionReset, "connection_reset"),
            (ErrorKind::ConnectionAborted, "connection_aborted"),
            (ErrorKind::OutOfMemory, "resource_exhausted"),
            (ErrorKind::InvalidInput, "invalid_input"),
            (ErrorKind::Other, "io_failed"),
        ] {
            crate::events::emit_server_io_failed(
                &trace,
                "thread_per_core",
                "accept_loop",
                &Error::new(kind, "PRIVATE_OS_ERROR"),
            );
            assert!(capture
                .0
                .lock()
                .unwrap()
                .last()
                .unwrap()
                .2
                .contains(&("reason".into(), reason.into())));
        }
        assert!(!format!("{:?}", capture.0.lock().unwrap()).contains("PRIVATE_"));
    }

    #[cfg(any(feature = "flow_perf_native", feature = "flow_perf_portable"))]
    #[test]
    fn diagnostic_runtime_errors_preserve_typed_categories() {
        use product_os_io_uring::Error;
        let (capture, _) = capture();
        let trace = LogTrace::from_static(capture);
        for (error, reason) in [
            (
                Error::Io(real_std::io::Error::new(
                    real_std::io::ErrorKind::PermissionDenied,
                    "PRIVATE_IO",
                )),
                "permission_denied",
            ),
            (
                Error::Listen(real_std::io::Error::new(
                    real_std::io::ErrorKind::AddrInUse,
                    "PRIVATE_ADDRESS",
                )),
                "address_in_use",
            ),
            (
                Error::UnsupportedFeature {
                    feature: "PRIVATE_FEATURE",
                    reason: "PRIVATE_REASON",
                },
                "unsupported_backend_feature",
            ),
            (
                Error::BackendSetup("PRIVATE_SETUP".into()),
                "backend_setup_failed",
            ),
            (
                Error::Affinity("PRIVATE_AFFINITY".into()),
                "affinity_failed",
            ),
            (Error::WorkerPanic, "worker_panicked"),
            (
                Error::BufferRegister("PRIVATE_BUFFER".into()),
                "buffer_registration_failed",
            ),
        ] {
            crate::events::emit_runtime_failed(&trace, "portable", "backend_run", &error);
            assert!(capture
                .0
                .lock()
                .unwrap()
                .last()
                .unwrap()
                .2
                .contains(&("reason".into(), reason.into())));
        }
        assert!(!format!("{:?}", capture.0.lock().unwrap()).contains("PRIVATE_"));
    }

    #[cfg(all(feature = "flow_perf_native", not(target_os = "linux")))]
    #[test]
    fn diagnostic_actual_unsupported_backend_returns_failure_without_readiness() {
        let (capture, _) = capture();
        let server = crate::flow_impl::performance::thread_per_core::ThreadPerCoreServer::new()
            .with_log_trace(LogTrace::from_static(capture));
        assert!(server
            .run(
                "127.0.0.1:0".parse().unwrap(),
                crate::flow_impl::Router::<()>::new()
            )
            .is_err());
        let io_uring = crate::flow_impl::performance::io_uring::IoUringServer::new()
            .with_log_trace(LogTrace::from_static(capture));
        assert!(io_uring
            .run(
                "127.0.0.1:0".parse().unwrap(),
                crate::flow_impl::Router::<()>::new()
            )
            .is_err());
        let rows = capture.0.lock().unwrap();
        assert_eq!(rows.len(), 2);
        assert!(rows.iter().all(|(code, _, fields)| code
            == "product_os.router.server.operation.failed"
            && fields.contains(&("reason".into(), "unsupported_platform".into()))));
        assert_eq!(rows[0].0, "product_os.router.server.operation.failed");
        assert!(rows[0]
            .2
            .contains(&("reason".into(), "unsupported_platform".into())));
    }

    #[test]
    fn diagnostic_startup_does_not_claim_bound_listeners_and_manifests_are_covered() {
        let (capture, _) = capture();
        let trace = LogTrace::from_static(capture);
        crate::events::emit_server_started(&trace, "portable", 3);
        for (stage, reason) in [
            ("listener_initialize", "unsupported_platform"),
            ("worker_configuration", "cpu_core_detection_failed"),
            ("worker_join", "worker_panicked"),
            ("accept_loop", "backend_error"),
            ("runtime_initialize", "backend_error"),
            ("connection_bridge", "backend_error"),
        ] {
            crate::events::emit_server_failed(&trace, "portable", stage, reason);
        }
        let rows = capture.0.lock().unwrap();
        assert_eq!(rows.len(), 7);
        assert!(rows[0].2.contains(&("outcome".into(), "requested".into())));
        assert!(rows[0].2.contains(&("worker_count".into(), "3".into())));
        assert!(rows[1..]
            .iter()
            .all(|(_, level, _)| *level == EventLevel::Error));
        for descriptor in crate::events::ALL {
            validate_policy_coverage(
                descriptor,
                product_os_server_default_policy(descriptor.code.as_str()),
                &[],
            )
            .unwrap();
        }
    }
}
