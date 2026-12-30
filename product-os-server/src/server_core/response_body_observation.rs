//! Observe frames handed to the HTTP server without claiming network delivery.
extern crate std as real_std;
#[allow(unused_imports)]
use self::real_std::{
    borrow::ToOwned,
    format,
    string::{String, ToString},
    vec,
    vec::Vec,
};

use core::pin::Pin;
use core::task::{Context, Poll};
use hyper::body::{Body, Bytes, Frame, SizeHint};
use product_os_log_trace::{
    Event, EventContext, EventField, Explanation, FieldValue, Identifier, LogTrace,
};
use real_std::boxed::Box;
use real_std::time::Instant;

use crate::server_core::{events, request_context};

#[derive(Clone, Copy)]
pub struct BodyLimits {
    pub request: Option<u64>,
    pub response: Option<u64>,
}

impl From<&crate::server_core::Http3Config> for BodyLimits {
    fn from(settings: &crate::server_core::Http3Config) -> Self {
        Self {
            request: settings.max_request_body_bytes,
            response: settings.max_response_body_secs,
        }
    }
}

pub type BoxBodyError = real_std::boxed::Box<dyn real_std::error::Error + Send + Sync>;

// Observation events have a small, fixed set of fields. Keep them on the stack
// while retaining the same validation and hook dispatch for every trace handle.
pub struct ObservationFields {
    fields: [EventField<'static>; 12],
    len: usize,
}

impl ObservationFields {
    pub fn new<const N: usize>(base: [EventField<'static>; N]) -> Self {
        let mut fields = [EventField::new("", FieldValue::Code("")); 12];
        fields[..N].copy_from_slice(&base);
        Self { fields, len: N }
    }

    pub fn push(&mut self, field: EventField<'static>) {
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
pub struct HttpContext {
    pub correlation: EventContext,
    pub method: &'static str,
    pub protocol: Option<&'static str>,
    pub connection_id: Option<Identifier>,
    pub max_request_body_bytes: Option<u64>,
    pub max_response_body_secs: Option<u64>,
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
    pub fn from_correlation(
        correlation: EventContext,
        connection: Option<crate::server_core::ConnectionId>,
    ) -> Self {
        Self {
            correlation,
            method: "other",
            protocol: None,
            connection_id: connection.map(crate::server_core::ConnectionId::identifier),
            max_request_body_bytes: None,
            max_response_body_secs: None,
            #[cfg(feature = "distributed-tracing")]
            span: None,
        }
    }

    /// Tell the router that this server owns the ingress span.
    pub fn mark_request<B>(&self, request: &mut hyper::Request<B>) {
        #[cfg(feature = "distributed-tracing")]
        request
            .extensions_mut()
            .insert(crate::server_core::IngressSpanOwned);
        #[cfg(not(feature = "distributed-tracing"))]
        let _ = request;
    }

    pub fn from_request<B>(request: &hyper::Request<B>) -> Self {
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
            let span_context = span.context();
            let trace_id = span_context.as_ref().map(|c| c.trace_id());
            let span_id = span_context
                .as_ref()
                .and_then(|c| product_os_log_trace::SpanIdentifier::new(c.span_id().bytes()));
            (
                real_std::sync::Arc::new(ServerSpan(real_std::sync::Mutex::new(Some(span)))),
                trace_id,
                span_id,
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
                .get::<crate::server_core::ConnectionId>()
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
                #[cfg(feature = "distributed-tracing")]
                span_id: span.2,
                #[cfg(not(feature = "distributed-tracing"))]
                span_id: None,
                operation_id: None,
            }
            .with_defaults(inherited),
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

    pub fn in_span<R>(&self, f: impl FnOnce() -> R) -> R {
        #[cfg(feature = "distributed-tracing")]
        if let Some(span) = &self.span {
            return span.scope(f);
        }
        f()
    }

    pub fn record_status(&self, status: u16) {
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

    pub fn finish_span(&self, outcome: &'static str) {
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

    pub fn with_connection(mut self, id: Option<crate::server_core::ConnectionId>) -> Self {
        self.connection_id = id.map(crate::server_core::ConnectionId::identifier);
        self
    }

    pub fn with_limits(mut self, settings: Option<&crate::server_core::Http3Config>) -> Self {
        if let Some(settings) = settings {
            self.max_request_body_bytes = settings.max_request_body_bytes;
            self.max_response_body_secs = settings.max_response_body_secs;
        }
        self
    }

    pub fn add_connection_field(&self, fields: &mut ObservationFields) {
        if let Some(protocol) = self.protocol {
            fields.push(EventField::new("protocol", FieldValue::Code(protocol)));
        }
        if let Some(id) = self.connection_id {
            fields.push(EventField::new("connection_id", FieldValue::Identifier(id)));
        }
    }
}

pub fn observe_response<B: Body<Data = Bytes>>(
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
        #[cfg(all())]
        let deadline = context.max_response_body_secs.map(|seconds| {
            Box::pin(tokio::time::sleep(real_std::time::Duration::from_secs(
                seconds,
            )))
        });
        let mut observed = ObservedBody {
            inner: Some(Box::pin(body)),
            log_trace,
            context,
            status,
            started: Instant::now(),
            bytes: 0,
            frames: 0,
            active: true,
            #[cfg(all())]
            permit: None,
            #[cfg(all())]
            deadline,
            terminated: false,
        };
        if suppressed {
            observed.finish("body_not_expected");
        } else if already_done {
            observed.finish("body_complete");
        }
        observed
    })
}

pub struct ObservedBody<B> {
    // Taking the pinned box drops the producer before releasing capacity.
    inner: Option<Pin<Box<B>>>,
    log_trace: LogTrace,
    context: HttpContext,
    status: u16,
    started: Instant,
    bytes: u64,
    frames: u64,
    active: bool,
    #[cfg(all())]
    permit: Option<tokio::sync::OwnedSemaphorePermit>,
    #[cfg(all())]
    deadline: Option<Pin<Box<tokio::time::Sleep>>>,
    // A timeout, body error, panic, or completed stream cannot be polled again.
    terminated: bool,
}

impl<B> ObservedBody<B> {
    #[cfg(all())]
    pub fn with_permit(mut self, permit: Option<tokio::sync::OwnedSemaphorePermit>) -> Self {
        self.permit = permit;
        self
    }

    fn finish(&mut self, reason: &'static str) {
        if !self.active {
            return;
        }
        self.active = false;
        #[cfg(all())]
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
        crate::server_core::unwind_observation::observe_safely(|| {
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
            self.0.terminated = true;
            crate::server_core::unwind_observation::observe_safely(|| {
                self.0.inner.take();
            });
            crate::server_core::unwind_observation::observe_safely(|| {
                self.0.finish("panic_unwind")
            });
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
        if this.terminated {
            return Poll::Ready(None);
        }
        #[cfg(all())]
        if let Some(deadline) = &mut this.deadline {
            use core::future::Future;
            if deadline.as_mut().poll(cx).is_ready() {
                this.terminated = true;
                this.inner.take();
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
            body.context.in_span(|| {
                body.inner
                    .as_mut()
                    .expect("active body")
                    .as_mut()
                    .poll_frame(cx)
            })
        };
        match result {
            Poll::Ready(Some(Ok(frame))) => {
                this.frames = this.frames.saturating_add(1);
                if let Some(data) = frame.data_ref() {
                    this.bytes = this.bytes.saturating_add(data.len() as u64);
                }
                if this.inner.as_ref().expect("active body").is_end_stream() {
                    this.terminated = true;
                    this.inner.take();
                    this.finish("body_complete");
                }
                Poll::Ready(Some(Ok(frame)))
            }
            Poll::Ready(Some(Err(error))) => {
                this.terminated = true;
                this.inner.take();
                this.finish("body_error");
                Poll::Ready(Some(Err(error.into())))
            }
            Poll::Ready(None) => {
                this.terminated = true;
                this.inner.take();
                this.finish("body_complete");
                Poll::Ready(None)
            }
            Poll::Pending => Poll::Pending,
        }
    }

    fn is_end_stream(&self) -> bool {
        self.terminated || self.inner.as_ref().is_none_or(|body| body.is_end_stream())
    }
    fn size_hint(&self) -> SizeHint {
        self.inner
            .as_ref()
            .map_or_else(|| SizeHint::with_exact(0), |body| body.size_hint())
    }
}

impl<B> Drop for ObservedBody<B> {
    fn drop(&mut self) {
        self.inner.take();
        if self.active {
            crate::server_core::unwind_observation::observe_safely(|| self.finish("body_dropped"));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use http_body_util::BodyExt as _;
    use product_os_log_trace::{EmitError, EventHook, Identifier};
    use real_std::collections::VecDeque;
    use real_std::prelude::v1::*;
    use real_std::sync::{Arc, Mutex};
    use real_std::task::{Wake, Waker};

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

    #[tokio::test]
    async fn dropped_failed_or_timed_out_body_drops_producer_before_permit() {
        use real_std::sync::atomic::{AtomicUsize, Ordering};
        struct PendingBody {
            semaphore: Arc<tokio::sync::Semaphore>,
            dropped_while_held: Arc<AtomicUsize>,
            fail: bool,
        }
        impl Body for PendingBody {
            type Data = Bytes;
            type Error = real_std::io::Error;
            fn poll_frame(
                self: Pin<&mut Self>,
                _: &mut Context<'_>,
            ) -> Poll<Option<Result<Frame<Bytes>, Self::Error>>> {
                if self.fail {
                    Poll::Ready(Some(Err(real_std::io::Error::new(
                        real_std::io::ErrorKind::Other,
                        "body failure",
                    ))))
                } else {
                    Poll::Pending
                }
            }
        }
        impl Drop for PendingBody {
            fn drop(&mut self) {
                if self.semaphore.try_acquire().is_err() {
                    self.dropped_while_held.fetch_add(1, Ordering::SeqCst);
                }
            }
        }

        for outcome in ["drop", "error", "timeout"] {
            let semaphore = Arc::new(tokio::sync::Semaphore::new(1));
            let permit = semaphore.clone().acquire_owned().await.unwrap();
            let observed = Arc::new(AtomicUsize::new(0));
            let request = hyper::Request::new(());
            let mut context = HttpContext::from_request(&request);
            if outcome == "timeout" {
                context.max_response_body_secs = Some(1);
            }
            let response = hyper::Response::new(PendingBody {
                semaphore: semaphore.clone(),
                dropped_while_held: observed.clone(),
                fail: outcome == "error",
            });
            let mut body = observe_response(response, LogTrace::noop(), context)
                .into_body()
                .with_permit(Some(permit));
            if outcome != "drop" {
                let result =
                    tokio::time::timeout(real_std::time::Duration::from_secs(3), body.frame())
                        .await
                        .unwrap()
                        .expect("timeout must yield an error");
                assert!(result.is_err());
                assert_eq!(
                    observed.load(Ordering::SeqCst),
                    1,
                    "failure drops producer immediately"
                );
                assert!(body.frame().await.is_none());
            } else {
                drop(body);
            }
            assert_eq!(
                observed.load(Ordering::SeqCst),
                1,
                "producer must drop while capacity is held"
            );
            assert!(
                semaphore.try_acquire().is_ok(),
                "capacity must then be released"
            );
        }
    }

    #[tokio::test]
    async fn panicking_body_is_dropped_before_its_permit_is_released() {
        use real_std::sync::atomic::{AtomicBool, Ordering};
        struct PanicWithPermit {
            semaphore: Arc<tokio::sync::Semaphore>,
            dropped_while_held: Arc<AtomicBool>,
        }
        impl Body for PanicWithPermit {
            type Data = Bytes;
            type Error = core::convert::Infallible;
            fn poll_frame(
                self: Pin<&mut Self>,
                _: &mut Context<'_>,
            ) -> Poll<Option<Result<Frame<Bytes>, Self::Error>>> {
                core::panic!("body poll failed")
            }
        }
        impl Drop for PanicWithPermit {
            fn drop(&mut self) {
                self.dropped_while_held
                    .store(self.semaphore.try_acquire().is_err(), Ordering::SeqCst);
            }
        }
        let semaphore = Arc::new(tokio::sync::Semaphore::new(1));
        let permit = semaphore.clone().acquire_owned().await.unwrap();
        let held = Arc::new(AtomicBool::new(false));
        let request = hyper::Request::new(());
        let response = hyper::Response::new(PanicWithPermit {
            semaphore: semaphore.clone(),
            dropped_while_held: held.clone(),
        });
        let mut body = Box::pin(
            observe_response(
                response,
                LogTrace::noop(),
                HttpContext::from_request(&request),
            )
            .into_body()
            .with_permit(Some(permit)),
        );
        let waker = Waker::from(Arc::new(Noop));
        let mut cx = Context::from_waker(&waker);
        assert!(
            real_std::panic::catch_unwind(real_std::panic::AssertUnwindSafe(|| {
                let _ = body.as_mut().poll_frame(&mut cx);
            }))
            .is_err()
        );
        assert!(held.load(Ordering::SeqCst));
        assert!(semaphore.try_acquire().is_ok());
        assert!(body.as_mut().poll_frame(&mut cx).is_ready());
    }

    #[tokio::test]
    async fn final_frame_drops_producer_before_releasing_capacity() {
        use real_std::sync::atomic::{AtomicBool, Ordering};
        struct LastFrame {
            done: bool,
            semaphore: Arc<tokio::sync::Semaphore>,
            dropped_while_held: Arc<AtomicBool>,
        }
        impl Body for LastFrame {
            type Data = Bytes;
            type Error = core::convert::Infallible;
            fn poll_frame(
                mut self: Pin<&mut Self>,
                _: &mut Context<'_>,
            ) -> Poll<Option<Result<Frame<Bytes>, Self::Error>>> {
                self.done = true;
                Poll::Ready(Some(Ok(Frame::data(Bytes::from_static(b"last")))))
            }
            fn is_end_stream(&self) -> bool {
                self.done
            }
        }
        impl Drop for LastFrame {
            fn drop(&mut self) {
                self.dropped_while_held
                    .store(self.semaphore.try_acquire().is_err(), Ordering::SeqCst);
            }
        }
        let semaphore = Arc::new(tokio::sync::Semaphore::new(1));
        let permit = semaphore.clone().acquire_owned().await.unwrap();
        let held = Arc::new(AtomicBool::new(false));
        let request = hyper::Request::new(());
        let response = hyper::Response::new(LastFrame {
            done: false,
            semaphore: semaphore.clone(),
            dropped_while_held: held.clone(),
        });
        let mut body = observe_response(
            response,
            LogTrace::noop(),
            HttpContext::from_request(&request),
        )
        .into_body()
        .with_permit(Some(permit));
        assert_eq!(
            body.frame().await.unwrap().unwrap().into_data().unwrap(),
            Bytes::from_static(b"last")
        );
        assert!(held.load(Ordering::SeqCst));
        assert!(semaphore.try_acquire().is_ok());
        assert!(body.frame().await.is_none());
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
            let mut body = Box::pin(crate::server_core::request_body_observation::observe_body(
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
}
