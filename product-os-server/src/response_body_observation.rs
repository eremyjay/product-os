//! Observe frames handed to the HTTP server without claiming network delivery.
extern crate std as real_std;

use core::pin::Pin;
use core::task::{Context, Poll};
use hyper::body::{Body, Bytes, Frame, SizeHint};
use product_os_log_trace::{
    Event, EventContext, EventField, Explanation, FieldValue, Identifier, LogTrace,
};
use real_std::boxed::Box;
use real_std::time::Instant;

use crate::{events, request_context};

#[derive(Clone, Copy)]
pub(crate) struct BodyLimits {
    pub(crate) request: Option<u64>,
    pub(crate) response: Option<u64>,
}

impl From<&crate::Http3Config> for BodyLimits {
    fn from(settings: &crate::Http3Config) -> Self {
        Self {
            request: settings.max_request_body_bytes,
            response: settings.max_response_body_secs,
        }
    }
}

pub(crate) type BoxBodyError = real_std::boxed::Box<dyn real_std::error::Error + Send + Sync>;

// Observation events have a small, fixed set of fields. Keep them on the stack
// while retaining the same validation and hook dispatch for every trace handle.
pub(crate) struct ObservationFields {
    fields: [EventField<'static>; 12],
    len: usize,
}

impl ObservationFields {
    pub(crate) fn new<const N: usize>(base: [EventField<'static>; N]) -> Self {
        let mut fields = [EventField::new("", FieldValue::Code("")); 12];
        fields[..N].copy_from_slice(&base);
        Self { fields, len: N }
    }

    pub(crate) fn push(&mut self, field: EventField<'static>) {
        self.fields[self.len] = field;
        self.len += 1;
    }
}

impl core::ops::Deref for ObservationFields {
    type Target = [EventField<'static>];

    fn deref(&self) -> &Self::Target {
        &self.fields[..self.len]
    }
}

#[derive(Clone)]
#[cfg_attr(not(feature = "distributed-tracing"), derive(Copy))]
pub(crate) struct HttpContext {
    pub(crate) correlation: EventContext,
    pub(crate) method: &'static str,
    pub(crate) protocol: Option<&'static str>,
    pub(crate) connection_id: Option<Identifier>,
    pub(crate) max_request_body_bytes: Option<u64>,
    pub(crate) max_response_body_secs: Option<u64>,
    #[cfg(feature = "distributed-tracing")]
    span: Option<real_std::sync::Arc<ServerSpan>>,
}

#[cfg(feature = "distributed-tracing")]
struct ServerSpan(real_std::sync::Mutex<Option<product_os_log_trace::spans::Span>>);

#[cfg(feature = "distributed-tracing")]
impl ServerSpan {
    fn scope<R>(&self, f: impl FnOnce() -> R) -> R {
        let guard = self.0.lock().unwrap_or_else(|e| e.into_inner());
        match guard.as_ref() {
            Some(span) => span.in_scope(f),
            None => f(),
        }
    }

    fn finish(&self, outcome: product_os_log_trace::spans::SpanOutcome) {
        if let Some(span) = self.0.lock().unwrap_or_else(|e| e.into_inner()).take() {
            span.end(outcome);
        }
    }
}

impl HttpContext {
    pub(crate) fn from_correlation(
        correlation: EventContext,
        connection: Option<crate::ConnectionId>,
    ) -> Self {
        Self {
            correlation,
            method: "other",
            protocol: None,
            connection_id: connection.map(crate::ConnectionId::identifier),
            max_request_body_bytes: None,
            max_response_body_secs: None,
            #[cfg(feature = "distributed-tracing")]
            span: None,
        }
    }

    /// Tell the router that this server owns the ingress span.
    pub(crate) fn mark_request<B>(&self, request: &mut hyper::Request<B>) {
        #[cfg(feature = "distributed-tracing")]
        request
            .extensions_mut()
            .insert(product_os_router::backend::IngressSpanOwned);
        #[cfg(not(feature = "distributed-tracing"))]
        let _ = request;
    }

    pub(crate) fn from_request<B>(request: &hyper::Request<B>) -> Self {
        let method = match request.method().as_str() {
            "GET" => "get",
            "POST" => "post",
            "PUT" => "put",
            "PATCH" => "patch",
            "DELETE" => "delete",
            "HEAD" => "head",
            "CONNECT" => "connect",
            "OPTIONS" => "options",
            _ => "other",
        };
        let header = |name: &'static str| {
            request
                .headers()
                .get(name)
                .and_then(|value| value.to_str().ok())
        };
        let inherited = request
            .extensions()
            .get::<EventContext>()
            .copied()
            .unwrap_or_default();
        #[cfg(feature = "distributed-tracing")]
        let span = {
            use product_os_log_trace::{
                opentelemetry::{extract, TracingSpanHook},
                spans::{Span, SpanDescriptor, SpanKind},
                EventField, FieldDescriptor, FieldValue,
            };
            static FIELDS: &[FieldDescriptor] = &[
                FieldDescriptor::code_with_values(
                    "http.method",
                    &[
                        "get", "post", "put", "patch", "delete", "head", "options", "connect",
                        "other",
                    ],
                    "Normalized HTTP method",
                ),
                FieldDescriptor::status_code("http.response.status_code", "HTTP response status"),
            ];
            static DESCRIPTOR: SpanDescriptor =
                SpanDescriptor::new("http.server.request", SpanKind::Server, FIELDS);
            // Remote parentage is an explicit host choice. Headers remain untrusted.
            let parent =
                if real_std::env::var("PRODUCT_OS_TRACE_ACCEPT_REMOTE").as_deref() == Ok("1") {
                    header("traceparent").and_then(|p| extract(p, header("tracestate")))
                } else {
                    None
                };
            let span = Span::start_with(
                &TracingSpanHook,
                &DESCRIPTOR,
                &[EventField::new("http.method", FieldValue::Code(method))],
                parent.as_ref(),
            )
            .expect("method matches the static span schema");
            let trace_id = span.context().map(|c| c.trace_id());
            (
                real_std::sync::Arc::new(ServerSpan(real_std::sync::Mutex::new(Some(span)))),
                trace_id,
            )
        };
        Self {
            max_request_body_bytes: request
                .extensions()
                .get::<BodyLimits>()
                .and_then(|limits| limits.request),
            max_response_body_secs: request
                .extensions()
                .get::<BodyLimits>()
                .and_then(|limits| limits.response),
            connection_id: request
                .extensions()
                .get::<crate::ConnectionId>()
                .map(|id| id.identifier()),
            correlation: EventContext {
                request_id: inherited.request_id.or_else(|| {
                    header("x-request-id").and_then(request_context::parse_request_identifier)
                }),
                trace_id: {
                    #[cfg(feature = "distributed-tracing")]
                    if let Some(id) = span.1 {
                        Some(id)
                    } else {
                        inherited.trace_id.or_else(|| {
                            header("traceparent")
                                .and_then(request_context::parse_traceparent_identifier)
                        })
                    }
                    #[cfg(not(feature = "distributed-tracing"))]
                    inherited.trace_id.or_else(|| {
                        header("traceparent")
                            .and_then(request_context::parse_traceparent_identifier)
                    })
                },
            },
            method,
            protocol: Some(match request.version() {
                hyper::Version::HTTP_10 => "http_1_0",
                hyper::Version::HTTP_11 => "http_1_1",
                hyper::Version::HTTP_2 => "http_2",
                hyper::Version::HTTP_3 => "http_3",
                _ => "other",
            }),
            #[cfg(feature = "distributed-tracing")]
            span: Some(span.0),
        }
    }

    pub(crate) fn in_span<R>(&self, f: impl FnOnce() -> R) -> R {
        #[cfg(feature = "distributed-tracing")]
        if let Some(span) = &self.span {
            return span.scope(f);
        }
        f()
    }

    pub(crate) fn record_status(&self, status: u16) {
        #[cfg(feature = "distributed-tracing")]
        if let Some(span) = &self.span {
            let guard = span.0.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(span) = guard.as_ref() {
                let _ = span.record(&EventField::new(
                    "http.response.status_code",
                    FieldValue::StatusCode(status),
                ));
            }
        }
        #[cfg(not(feature = "distributed-tracing"))]
        let _ = status;
    }

    pub(crate) fn finish_span(&self, outcome: &'static str) {
        #[cfg(feature = "distributed-tracing")]
        if let Some(span) = &self.span {
            use product_os_log_trace::spans::SpanOutcome;
            span.finish(match outcome {
                "completed" => SpanOutcome::Completed,
                "failed" => SpanOutcome::Failed,
                _ => SpanOutcome::Interrupted,
            });
        }
        #[cfg(not(feature = "distributed-tracing"))]
        let _ = outcome;
    }

    pub(crate) fn with_connection(mut self, id: Option<crate::ConnectionId>) -> Self {
        self.connection_id = id.map(crate::ConnectionId::identifier);
        self
    }

    pub(crate) fn with_limits(mut self, settings: Option<&crate::Http3Config>) -> Self {
        if let Some(settings) = settings {
            self.max_request_body_bytes = settings.max_request_body_bytes;
            self.max_response_body_secs = settings.max_response_body_secs;
        }
        self
    }

    pub(crate) fn add_connection_field(&self, fields: &mut ObservationFields) {
        if let Some(protocol) = self.protocol {
            fields.push(EventField::new("protocol", FieldValue::Code(protocol)));
        }
        if let Some(id) = self.connection_id {
            fields.push(EventField::new("connection_id", FieldValue::Identifier(id)));
        }
    }
}

pub(crate) fn observe_response<B: Body<Data = Bytes>>(
    response: hyper::Response<B>,
    log_trace: LogTrace,
    context: HttpContext,
) -> hyper::Response<ObservedBody<B>> {
    let status = response.status().as_u16();
    context.record_status(status);
    response.map(|body| {
        let suppressed = context.method == "head"
            || (100..200).contains(&status)
            || (context.method == "connect"
                && context.protocol != Some("http_3")
                && (200..300).contains(&status))
            || status == 204
            || status == 205
            || status == 304;
        let already_done = body.is_end_stream();
        #[cfg(feature = "executor_tokio")]
        let deadline = context.max_response_body_secs.map(|seconds| {
            Box::pin(tokio::time::sleep(real_std::time::Duration::from_secs(
                seconds,
            )))
        });
        let mut observed = ObservedBody {
            inner: Box::pin(body),
            log_trace,
            context,
            status,
            started: Instant::now(),
            bytes: 0,
            frames: 0,
            active: true,
            #[cfg(feature = "executor_tokio")]
            permit: None,
            #[cfg(feature = "executor_tokio")]
            deadline,
            timed_out: false,
        };
        if suppressed {
            observed.finish("body_not_expected");
        } else if already_done {
            observed.finish("body_complete");
        }
        observed
    })
}

pub(crate) struct ObservedBody<B> {
    inner: Pin<Box<B>>,
    log_trace: LogTrace,
    context: HttpContext,
    status: u16,
    started: Instant,
    bytes: u64,
    frames: u64,
    active: bool,
    #[cfg(feature = "executor_tokio")]
    permit: Option<tokio::sync::OwnedSemaphorePermit>,
    #[cfg(feature = "executor_tokio")]
    deadline: Option<Pin<Box<tokio::time::Sleep>>>,
    timed_out: bool,
}

impl<B> ObservedBody<B> {
    #[cfg(feature = "executor_tokio")]
    pub(crate) fn with_permit(mut self, permit: Option<tokio::sync::OwnedSemaphorePermit>) -> Self {
        self.permit = permit;
        self
    }

    fn finish(&mut self, reason: &'static str) {
        if !self.active {
            return;
        }
        self.active = false;
        #[cfg(feature = "executor_tokio")]
        self.permit.take();
        let (descriptor, outcome, explanation) = match reason {
            "body_complete" => (
                &events::RESPONSE_BODY_COMPLETED,
                "completed",
                "The body reached end-of-stream at the HTTP server boundary. Bytes count frames yielded to the server and do not establish network delivery or client receipt.",
            ),
            "body_not_expected" => (
                &events::RESPONSE_BODY_COMPLETED,
                "body_not_expected",
                "The response method or status does not require a body. This does not establish protocol upgrade completion or client receipt.",
            ),
            "body_error" | "body_timeout" => (
                &events::RESPONSE_BODY_FAILED,
                "failed",
                "The response body returned an error after the recorded frames. The client may have received a partial response; inspect the producer's diagnostics. Raw errors are excluded.",
            ),
            "panic_unwind" => (
                &events::RESPONSE_BODY_FAILED,
                "failed",
                "Polling the response body unwound after any recorded frames. Client receipt is unconfirmed. Panic details are excluded.",
            ),
            _ => (
                &events::RESPONSE_BODY_INTERRUPTED,
                "unconfirmed",
                "The body was dropped before end-of-stream was observed. Cancellation, connection shutdown or an intentionally unused body may explain this; client receipt is unconfirmed.",
            ),
        };
        let mut fields = ObservationFields::new([
            EventField::new("method", FieldValue::Code(self.context.method)),
            EventField::new("status", FieldValue::StatusCode(self.status)),
            EventField::new("stage", FieldValue::Code("response_body")),
            EventField::new("reason", FieldValue::Code(reason)),
            EventField::new("outcome", FieldValue::Code(outcome)),
            EventField::new(
                "explanation",
                FieldValue::Explanation(Explanation::from_reviewed(explanation).unwrap()),
            ),
            EventField::new("byte_count", FieldValue::Count(self.bytes)),
            EventField::new("frame_count", FieldValue::Count(self.frames)),
            EventField::new(
                "duration_ms",
                FieldValue::DurationMs(
                    self.started.elapsed().as_millis().min(u64::MAX as u128) as u64
                ),
            ),
        ]);
        self.context.add_connection_field(&mut fields);
        crate::unwind_observation::observe_safely(|| {
            self.context.in_span(|| {
                let _ = self
                    .log_trace
                    .emit(&Event::new(descriptor, &fields).with_context(self.context.correlation));
            });
        });
        self.context.finish_span(match reason {
            "body_complete" | "body_not_expected" if self.status < 500 => "completed",
            "body_error" | "panic_unwind" | "body_complete" | "body_not_expected" => "failed",
            _ => "interrupted",
        });
    }
}

// Record a poll panic even if the caller catches it and retains the body.
struct PollObservation<'a, B>(&'a mut ObservedBody<B>);
impl<B> Drop for PollObservation<'_, B> {
    fn drop(&mut self) {
        if real_std::thread::panicking() {
            crate::unwind_observation::observe_safely(|| self.0.finish("panic_unwind"));
        }
    }
}

impl<B: Body<Data = Bytes>> Body for ObservedBody<B>
where
    B::Error: Into<BoxBodyError>,
{
    type Data = Bytes;
    type Error = BoxBodyError;

    fn poll_frame(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, Self::Error>>> {
        let this = self.get_mut();
        if this.timed_out {
            return Poll::Ready(None);
        }
        #[cfg(feature = "executor_tokio")]
        if let Some(deadline) = &mut this.deadline {
            use core::future::Future;
            if deadline.as_mut().poll(cx).is_ready() {
                this.timed_out = true;
                this.finish("body_timeout");
                return Poll::Ready(Some(Err(real_std::io::Error::new(
                    real_std::io::ErrorKind::TimedOut,
                    "response body deadline exceeded",
                )
                .into())));
            }
        }
        let result = {
            let guard = PollObservation(this);
            let body = &mut *guard.0;
            body.context.in_span(|| body.inner.as_mut().poll_frame(cx))
        };
        match result {
            Poll::Ready(Some(Ok(frame))) => {
                this.frames = this.frames.saturating_add(1);
                if let Some(data) = frame.data_ref() {
                    this.bytes = this.bytes.saturating_add(data.len() as u64);
                }
                if this.inner.is_end_stream() {
                    this.finish("body_complete");
                }
                Poll::Ready(Some(Ok(frame)))
            }
            Poll::Ready(Some(Err(error))) => {
                this.finish("body_error");
                Poll::Ready(Some(Err(error.into())))
            }
            Poll::Ready(None) => {
                this.finish("body_complete");
                Poll::Ready(None)
            }
            Poll::Pending => Poll::Pending,
        }
    }

    fn is_end_stream(&self) -> bool {
        self.timed_out || self.inner.is_end_stream()
    }
    fn size_hint(&self) -> SizeHint {
        self.inner.size_hint()
    }
}

impl<B> Drop for ObservedBody<B> {
    fn drop(&mut self) {
        if self.active {
            crate::unwind_observation::observe_safely(|| self.finish("body_dropped"));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use http_body_util::BodyExt as _;
    use product_os_log_trace::{EmitError, EventHook, Identifier};
    use real_std::collections::VecDeque;
    use real_std::sync::{Arc, Mutex};
    use real_std::task::{Wake, Waker};
    use std::prelude::v1::*;

    #[derive(Default)]
    struct Capture(
        Mutex<
            real_std::vec::Vec<(
                real_std::string::String,
                EventContext,
                real_std::vec::Vec<(real_std::string::String, real_std::string::String)>,
            )>,
        >,
    );
    impl EventHook for Capture {
        fn emit(&self, event: &Event<'_>) -> Result<(), EmitError> {
            event.validate().unwrap();
            let code = event.descriptor.code.as_str();
            if !code.starts_with("product_os.server.response_body.")
                && !code.starts_with("product_os.server.request_handler.")
                && !code.starts_with("product_os.server.request_body.")
            {
                return Ok(());
            }
            let fields = event
                .fields
                .iter()
                .map(|field| {
                    let value = match field.value {
                        FieldValue::Code(v) => v.into(),
                        FieldValue::Explanation(v) => v.as_str().into(),
                        FieldValue::Count(v) | FieldValue::DurationMs(v) => v.to_string(),
                        FieldValue::StatusCode(v) => v.to_string(),
                        FieldValue::Identifier(v) => real_std::format!("{v:?}"),
                        _ => core::panic!("unexpected body field"),
                    };
                    (field.key.into(), value)
                })
                .collect();
            self.0.lock().unwrap().push((
                event.descriptor.code.as_str().into(),
                event.context,
                fields,
            ));
            Ok(())
        }
    }

    #[cfg(all(feature = "compression", feature = "distributed-tracing"))]
    async fn exercise_compressed_streamed_upload<S, B>(service: S)
    where
        S: tower::Service<
                hyper::Request<product_os_router::shared::Body>,
                Response = hyper::Response<B>,
                Error = core::convert::Infallible,
            > + Send,
        S::Future: Send,
        B: Body<Data = Bytes> + Send + 'static,
        B::Error: Into<BoxBodyError> + Send + Sync + 'static,
    {
        use product_os_router::shared;
        use real_std::io::Read as _;
        use tower::ServiceExt as _;

        const TOTAL: usize = 12 * 1024 * 1024;
        const CHUNK: usize = 4 * 1024 * 1024;
        let expected = Bytes::from(real_std::vec![b'x'; TOTAL]);
        let chunks = (0..TOTAL)
            .step_by(CHUNK)
            .map(|start| Ok::<_, real_std::io::Error>(expected.slice(start..start + CHUNK)))
            .collect::<real_std::vec::Vec<_>>();
        let request = hyper::Request::builder()
            .method("POST")
            .uri("/upload")
            .header("accept-encoding", "gzip")
            .body(shared::Body::new_stream(futures::stream::iter(chunks)))
            .unwrap();
        let response = service.oneshot(request).await.unwrap();
        assert_eq!(response.status(), hyper::StatusCode::OK);
        assert_eq!(response.headers()["content-encoding"], "gzip");

        let capture: &'static Capture = Box::leak(Box::new(Capture::default()));
        let context_request = hyper::Request::builder()
            .method("POST")
            .header("x-request-id", "11111111111111111111111111111111")
            .header(
                "traceparent",
                "00-22222222222222222222222222222222-3333333333333333-01",
            )
            .body(())
            .unwrap();
        let mut observed = observe_response(
            response,
            LogTrace::from_static(capture),
            HttpContext::from_request(&context_request),
        )
        .into_body();
        let mut compressed = real_std::vec::Vec::new();
        while let Some(frame) = http_body_util::BodyExt::frame(&mut observed).await {
            let frame = frame.expect("compressed response should stream without errors");
            if let Some(bytes) = frame.data_ref() {
                compressed.extend_from_slice(bytes);
            }
        }
        assert!(compressed.len() < expected.len());
        let mut decoded = real_std::vec::Vec::new();
        flate2::read::GzDecoder::new(compressed.as_slice())
            .read_to_end(&mut decoded)
            .unwrap();
        assert_eq!(decoded.as_slice(), expected.as_ref());

        let records = capture.0.lock().unwrap();
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].0, "product_os.server.response_body.completed");
        assert!(records[0].2.iter().any(|(key, value)| {
            key == "byte_count" && value.parse::<u64>().is_ok_and(|count| count > 0)
        }));
    }

    struct Frames(VecDeque<Result<Frame<Bytes>, real_std::io::Error>>);
    impl Body for Frames {
        type Data = Bytes;
        type Error = real_std::io::Error;
        fn poll_frame(
            self: Pin<&mut Self>,
            _: &mut Context<'_>,
        ) -> Poll<Option<Result<Frame<Bytes>, Self::Error>>> {
            Poll::Ready(self.get_mut().0.pop_front())
        }
    }
    struct Noop;
    impl Wake for Noop {
        fn wake(self: Arc<Self>) {}
    }

    struct PanickingBody;
    impl Body for PanickingBody {
        type Data = Bytes;
        type Error = core::convert::Infallible;
        fn poll_frame(
            self: Pin<&mut Self>,
            _: &mut Context<'_>,
        ) -> Poll<Option<Result<Frame<Bytes>, Self::Error>>> {
            core::panic!("private body panic")
        }
    }

    #[test]
    fn body_poll_panics_are_observed_once_even_when_the_hook_panics() {
        struct Hook {
            codes: Mutex<real_std::vec::Vec<real_std::string::String>>,
            panic: bool,
        }
        impl EventHook for Hook {
            fn emit(&self, event: &Event<'_>) -> Result<(), EmitError> {
                event.validate().unwrap();
                self.codes
                    .lock()
                    .unwrap()
                    .push(event.descriptor.code.as_str().into());
                if self.panic {
                    core::panic!("private hook panic");
                }
                Ok(())
            }
        }
        let request = hyper::Request::new(());
        let waker = Waker::from(Arc::new(Noop));
        let mut cx = Context::from_waker(&waker);
        for panic in [false, true] {
            let hook = Box::leak(Box::new(Hook {
                codes: Mutex::new(real_std::vec::Vec::new()),
                panic,
            }));
            let trace = LogTrace::from_static(hook);
            let mut response = Box::pin(
                observe_response(
                    hyper::Response::new(PanickingBody),
                    trace.clone(),
                    HttpContext::from_request(&request),
                )
                .into_body(),
            );
            let error = real_std::panic::catch_unwind(real_std::panic::AssertUnwindSafe(|| {
                let _ = response.as_mut().poll_frame(&mut cx);
            }))
            .unwrap_err();
            assert_eq!(error.downcast_ref::<&str>(), Some(&"private body panic"));
            drop(response);
            let mut body = Box::pin(crate::request_body_observation::observe_body(
                PanickingBody,
                trace,
                HttpContext::from_request(&request),
            ));
            let error = real_std::panic::catch_unwind(real_std::panic::AssertUnwindSafe(|| {
                let _ = body.as_mut().poll_frame(&mut cx);
            }))
            .unwrap_err();
            assert_eq!(error.downcast_ref::<&str>(), Some(&"private body panic"));
            drop(body);
            let codes = hook.codes.lock().unwrap();
            assert_eq!(
                &*codes,
                &[
                    "product_os.server.response_body.failed",
                    "product_os.server.request_body.failed"
                ]
            );
        }
    }

    #[test]
    fn response_body_observes_frames_failure_drop_and_correlation() {
        let capture = Box::leak(Box::new(Capture::default()));
        let trace = LogTrace::from_static(capture);
        let request = hyper::Request::builder()
            .method("GET")
            .header("x-request-id", "11111111111111111111111111111111")
            .header(
                "traceparent",
                "00-22222222222222222222222222222222-3333333333333333-01",
            )
            .body(())
            .unwrap();
        let waker = Waker::from(Arc::new(Noop));
        let mut cx = Context::from_waker(&waker);
        for outcome in ["completed", "failed", "interrupted"] {
            let mut frames = VecDeque::new();
            frames.push_back(Ok(Frame::data(Bytes::from_static(b"PRIVATE"))));
            if outcome == "failed" {
                frames.push_back(Err(real_std::io::Error::new(
                    real_std::io::ErrorKind::Other,
                    "PRIVATE error",
                )));
            }
            let response = hyper::Response::new(Frames(frames));
            let mut body = Box::pin(
                observe_response(response, trace.clone(), HttpContext::from_request(&request))
                    .into_body(),
            );
            assert!(matches!(
                body.as_mut().poll_frame(&mut cx),
                Poll::Ready(Some(Ok(_)))
            ));
            if outcome != "interrupted" {
                let _ = body.as_mut().poll_frame(&mut cx);
            }
            drop(body);
        }
        let records = capture.0.lock().unwrap();
        assert_eq!(records.len(), 3);
        for (record, outcome) in records.iter().zip(["completed", "failed", "interrupted"]) {
            assert_eq!(
                record.0,
                format!("product_os.server.response_body.{outcome}")
            );
            assert_eq!(record.1.request_id, Some(Identifier([0x11; 16])));
            assert_eq!(record.1.trace_id, Some(Identifier([0x22; 16])));
            assert!(record.2.contains(&("byte_count".into(), "7".into())));
            assert!(record.2.contains(&("frame_count".into(), "1".into())));
            assert!(!record.2.iter().any(|(_, value)| value.contains("PRIVATE")));
        }
    }

    #[cfg(all(
        feature = "framework_flow",
        feature = "compression",
        feature = "distributed-tracing"
    ))]
    #[tokio::test]
    async fn compressed_slow_reader_disconnect_is_observed_and_cancels_source() {
        use futures::Stream;
        use product_os_router::backend::flow_impl::{
            core::body::Body as FlowBody,
            middleware::compression::{CompressionConfig, CompressionLayer},
        };
        use real_std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
        use tower::{Layer, ServiceExt};

        struct Source {
            emitted: bool,
            polls: Arc<AtomicUsize>,
            dropped: Arc<AtomicBool>,
        }
        impl Stream for Source {
            type Item = Result<Bytes, real_std::io::Error>;

            fn poll_next(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<Option<Self::Item>> {
                let this = self.get_mut();
                this.polls.fetch_add(1, Ordering::SeqCst);
                if this.emitted {
                    Poll::Pending
                } else {
                    this.emitted = true;
                    Poll::Ready(Some(Ok(Bytes::from(real_std::vec![b'x'; 64 * 1024]))))
                }
            }
        }
        impl Drop for Source {
            fn drop(&mut self) {
                self.dropped.store(true, Ordering::SeqCst);
            }
        }

        let capture: &'static Capture = Box::leak(Box::new(Capture::default()));
        let trace = LogTrace::from_static(capture);
        let polls = Arc::new(AtomicUsize::new(0));
        let dropped = Arc::new(AtomicBool::new(false));
        let source_polls = polls.clone();
        let source_dropped = dropped.clone();
        let service = tower::service_fn(move |_: hyper::Request<FlowBody>| {
            let source = Source {
                emitted: false,
                polls: source_polls.clone(),
                dropped: source_dropped.clone(),
            };
            async move {
                Ok::<_, core::convert::Infallible>(hyper::Response::new(FlowBody::new_stream(
                    source,
                )))
            }
        });
        let service = CompressionLayer::new(CompressionConfig::default()).layer(service);
        let request = hyper::Request::builder()
            .header("accept-encoding", "gzip")
            .body(FlowBody::empty())
            .unwrap();
        let response = service.oneshot(request).await.unwrap();
        assert_eq!(response.headers()["content-encoding"], "gzip");

        let context_request = hyper::Request::builder()
            .method("GET")
            .header("x-request-id", "11111111111111111111111111111111")
            .body(())
            .unwrap();
        let mut observed =
            observe_response(response, trace, HttpContext::from_request(&context_request))
                .into_body();
        let first_frame = real_std::time::Duration::from_secs(2);
        let frame =
            tokio::time::timeout(first_frame, http_body_util::BodyExt::frame(&mut observed))
                .await
                .expect("compressed body should yield data")
                .expect("compressed stream should remain open while the source is pending")
                .expect("compressed source should not error");
        assert!(frame.data_ref().is_some());

        let polls_while_reading = polls.load(Ordering::SeqCst);
        tokio::time::sleep(real_std::time::Duration::from_millis(20)).await;
        assert_eq!(polls.load(Ordering::SeqCst), polls_while_reading);

        drop(observed);
        assert!(dropped.load(Ordering::SeqCst));
        let records = capture.0.lock().unwrap();
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].0, "product_os.server.response_body.interrupted");
        assert!(records[0].2.iter().any(|(key, value)| {
            key == "frame_count" && value.parse::<u64>().is_ok_and(|count| count > 0)
        }));
        assert!(records[0].2.iter().any(|(key, value)| {
            key == "byte_count" && value.parse::<u64>().is_ok_and(|count| count > 0)
        }));
    }

    #[cfg(all(
        feature = "framework_flow",
        feature = "compression",
        feature = "distributed-tracing"
    ))]
    #[tokio::test]
    async fn flow_compression_traces_large_download_and_streamed_upload() {
        use product_os_router::backend::flow_impl::middleware::compression::{
            CompressionConfig, CompressionLayer,
        };
        use product_os_router::shared;
        use tower::Layer;

        let service = tower::service_fn(|request: hyper::Request<shared::Body>| async move {
            let uploaded = request.into_body().collect().await.unwrap().to_bytes();
            assert_eq!(uploaded.len(), 12 * 1024 * 1024);
            assert!(uploaded.iter().all(|byte| *byte == b'x'));
            Ok::<_, core::convert::Infallible>(
                hyper::Response::builder()
                    .header("content-type", "text/plain")
                    .body(shared::Body::from(uploaded))
                    .unwrap(),
            )
        });
        let service = CompressionLayer::new(CompressionConfig {
            min_size: 0,
            gzip: true,
            brotli: false,
            zstd: false,
        })
        .layer(service);
        exercise_compressed_streamed_upload(service).await;
    }

    #[cfg(all(
        feature = "framework_axum",
        feature = "compression",
        feature = "distributed-tracing"
    ))]
    #[tokio::test]
    async fn axum_compression_traces_large_download_and_streamed_upload() {
        use product_os_router::shared;
        use tower::Layer;

        let service = tower::service_fn(|request: hyper::Request<shared::Body>| async move {
            let uploaded = request.into_body().collect().await.unwrap().to_bytes();
            assert_eq!(uploaded.len(), 12 * 1024 * 1024);
            assert!(uploaded.iter().all(|byte| *byte == b'x'));
            Ok::<_, core::convert::Infallible>(
                hyper::Response::builder()
                    .header("content-type", "text/plain")
                    .body(shared::Body::from(uploaded))
                    .unwrap(),
            )
        });
        let service = tower_http::compression::CompressionLayer::new()
            .gzip(true)
            .br(false)
            .deflate(false)
            .zstd(false)
            .layer(service);
        exercise_compressed_streamed_upload(service).await;
    }

    #[cfg(all(
        feature = "framework_axum",
        feature = "compression",
        feature = "distributed-tracing"
    ))]
    #[tokio::test]
    async fn axum_compressed_slow_reader_disconnect_is_observed_and_cancels_source() {
        use axum::body::Body as AxumBody;
        use futures::Stream;
        use real_std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
        use tower::{Layer, ServiceExt};

        struct Source {
            emitted: bool,
            polls: Arc<AtomicUsize>,
            dropped: Arc<AtomicBool>,
        }
        impl Stream for Source {
            type Item = Result<Bytes, real_std::io::Error>;

            fn poll_next(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<Option<Self::Item>> {
                let this = self.get_mut();
                this.polls.fetch_add(1, Ordering::SeqCst);
                if this.emitted {
                    Poll::Pending
                } else {
                    this.emitted = true;
                    Poll::Ready(Some(Ok(Bytes::from(real_std::vec![b'x'; 64 * 1024]))))
                }
            }
        }
        impl Drop for Source {
            fn drop(&mut self) {
                self.dropped.store(true, Ordering::SeqCst);
            }
        }

        let capture: &'static Capture = Box::leak(Box::new(Capture::default()));
        let trace = LogTrace::from_static(capture);
        let polls = Arc::new(AtomicUsize::new(0));
        let dropped = Arc::new(AtomicBool::new(false));
        let source_polls = polls.clone();
        let source_dropped = dropped.clone();
        let service = tower::service_fn(move |_: hyper::Request<AxumBody>| {
            let source = Source {
                emitted: false,
                polls: source_polls.clone(),
                dropped: source_dropped.clone(),
            };
            async move {
                let response = hyper::Response::builder()
                    .header("content-type", "text/plain")
                    .body(AxumBody::from_stream(source))
                    .unwrap();
                Ok::<_, core::convert::Infallible>(response)
            }
        });
        let service = tower_http::compression::CompressionLayer::new()
            .gzip(true)
            .br(false)
            .deflate(false)
            .zstd(false)
            .layer(service);
        let request = hyper::Request::builder()
            .header("accept-encoding", "gzip")
            .body(AxumBody::empty())
            .unwrap();
        let response = service.oneshot(request).await.unwrap();
        assert_eq!(response.headers()["content-encoding"], "gzip");

        let context_request = hyper::Request::builder()
            .method("GET")
            .header("x-request-id", "11111111111111111111111111111111")
            .body(())
            .unwrap();
        let mut observed =
            observe_response(response, trace, HttpContext::from_request(&context_request))
                .into_body();
        let frame = tokio::time::timeout(
            real_std::time::Duration::from_secs(2),
            http_body_util::BodyExt::frame(&mut observed),
        )
        .await
        .expect("compressed body should yield data")
        .expect("compressed stream should remain open while the source is pending")
        .expect("compressed source should not error");
        assert!(frame.data_ref().is_some());

        let polls_while_reading = polls.load(Ordering::SeqCst);
        tokio::time::sleep(real_std::time::Duration::from_millis(20)).await;
        assert_eq!(polls.load(Ordering::SeqCst), polls_while_reading);

        drop(observed);
        assert!(dropped.load(Ordering::SeqCst));
        let records = capture.0.lock().unwrap();
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].0, "product_os.server.response_body.interrupted");
        assert!(records[0].2.iter().any(|(key, value)| {
            key == "frame_count" && value.parse::<u64>().is_ok_and(|count| count > 0)
        }));
        assert!(records[0].2.iter().any(|(key, value)| {
            key == "byte_count" && value.parse::<u64>().is_ok_and(|count| count > 0)
        }));
    }

    #[test]
    fn head_and_upgrade_do_not_claim_body_or_upgrade_delivery() {
        let capture = Box::leak(Box::new(Capture::default()));
        let trace = LogTrace::from_static(capture);
        let request = hyper::Request::builder().method("HEAD").body(()).unwrap();
        let response = hyper::Response::new(Frames(VecDeque::new()));
        drop(observe_response(
            response,
            trace.clone(),
            HttpContext::from_request(&request),
        ));
        let request = hyper::Request::builder().method("GET").body(()).unwrap();
        let response = hyper::Response::builder()
            .status(101)
            .body(Frames(VecDeque::new()))
            .unwrap();
        drop(observe_response(
            response,
            trace,
            HttpContext::from_request(&request),
        ));
        let records = capture.0.lock().unwrap();
        assert_eq!(records.len(), 2);
        assert!(records.iter().all(|record| {
            record
                .2
                .contains(&("reason".into(), "body_not_expected".into()))
        }));
    }

    #[cfg(feature = "framework_axum")]
    #[tokio::test]
    #[ignore = "requires permission to bind a loopback TCP listener"]
    async fn http_server_emits_body_observation_for_a_real_response() {
        let listener = real_std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        drop(listener);
        let capture = Box::leak(Box::new(Capture::default()));
        let trace = LogTrace::from_static(capture);
        let ids = Arc::new(Mutex::new(real_std::vec::Vec::new()));
        let handler_ids = ids.clone();
        let router = axum::Router::new().route(
            "/",
            axum::routing::get(
                move |axum::extract::Extension(context): axum::extract::Extension<EventContext>,
                      axum::extract::Extension(connection): axum::extract::Extension<
                    crate::ConnectionId,
                >| {
                    let handler_ids = handler_ids.clone();
                    async move {
                        assert!(context.request_id.is_some() && context.trace_id.is_some());
                        handler_ids.lock().unwrap().push(connection.identifier());
                        "response"
                    }
                },
            ),
        );
        let server = tokio::spawn(crate::http_server::create_http_tokio_service(
            address, router, false, trace,
        ));
        let response = tokio::task::spawn_blocking(move || {
            use real_std::io::{Read, Write};
            let mut stream = (0..100).find_map(|_| {
                let connection = real_std::net::TcpStream::connect(address).ok();
                if connection.is_none() { real_std::thread::sleep(real_std::time::Duration::from_millis(10)); }
                connection
            }).expect("local server did not start");
            stream.set_read_timeout(Some(real_std::time::Duration::from_secs(3))).unwrap();
            stream.write_all(b"GET / HTTP/1.1\r\nHost: localhost\r\nx-request-id: 11111111111111111111111111111111\r\ntraceparent: 00-22222222222222222222222222222222-3333333333333333-01\r\n\r\nGET / HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\nx-request-id: 44444444444444444444444444444444\r\ntraceparent: 00-55555555555555555555555555555555-6666666666666666-01\r\n\r\n").unwrap();
            let mut response = real_std::string::String::new();
            stream.read_to_string(&mut response).unwrap();
            response
        }).await.unwrap();
        server.abort();
        assert_eq!(response.matches("response").count(), 2);
        let ids = ids.lock().unwrap();
        assert_eq!(ids.len(), 2);
        assert_eq!(ids[0], ids[1]);
        let connection = real_std::format!("{:?}", ids[0]);
        let records = capture.0.lock().unwrap();
        assert!(records.iter().all(|record| {
            record
                .2
                .contains(&("connection_id".into(), connection.clone()))
        }));
        let event = records
            .iter()
            .find(|record| record.0 == "product_os.server.response_body.completed")
            .unwrap();
        assert_eq!(event.1.request_id, Some(Identifier([0x11; 16])));
        assert!(event.2.contains(&("byte_count".into(), "8".into())));
        let handler = records
            .iter()
            .find(|record| record.0 == "product_os.server.request_handler.returned")
            .unwrap();
        assert_eq!(handler.1, event.1);
        assert_eq!(handler.1.trace_id, Some(Identifier([0x22; 16])));
        assert!(handler.2.contains(&("status".into(), "200".into())));
        assert!(records.iter().any(|record| record.0
            == "product_os.server.request_handler.returned"
            && record.1.request_id == Some(Identifier([0x44; 16]))
            && record.1.trace_id == Some(Identifier([0x55; 16]))));
    }
}
