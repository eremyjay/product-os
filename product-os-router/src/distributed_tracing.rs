//! Request-boundary tracing for standalone routers. Server-owned spans are reused.
use crate::_real_std::{boxed::Box, sync::Mutex};
use product_os_log_trace::{
    opentelemetry::{extract, TracingSpanHook},
    spans::{Span, SpanDescriptor, SpanKind},
    EventField, FieldDescriptor, FieldValue,
};

pub(crate) fn request_span(method: &str, headers: &product_os_http::HeaderMap) -> Option<Span> {
    static FIELDS: &[FieldDescriptor] = &[
        FieldDescriptor::code_with_values(
            "http.method",
            &[
                "get", "post", "put", "patch", "delete", "head", "options", "connect", "other",
            ],
            "Normalized HTTP method",
        ),
        FieldDescriptor::status_code("http.response.status_code", "HTTP response status"),
    ];
    static DESCRIPTOR: SpanDescriptor =
        SpanDescriptor::new("http.server.request", SpanKind::Server, FIELDS);
    let method = match method {
        "GET" => "get",
        "POST" => "post",
        "PUT" => "put",
        "PATCH" => "patch",
        "DELETE" => "delete",
        "HEAD" => "head",
        "OPTIONS" => "options",
        "CONNECT" => "connect",
        _ => "other",
    };
    let header = |name| headers.get(name).and_then(|v| v.to_str().ok());
    let parent =
        if crate::_real_std::env::var("PRODUCT_OS_TRACE_ACCEPT_REMOTE").as_deref() == Ok("1") {
            header("traceparent").and_then(|p| extract(p, header("tracestate")))
        } else {
            None
        };
    Span::start_with(
        &TracingSpanHook,
        &DESCRIPTOR,
        &[EventField::new("http.method", FieldValue::Code(method))],
        parent.as_ref(),
    )
    .ok()
}

#[cfg(feature = "framework_axum")]
pub(crate) async fn axum_request(
    mut request: axum::extract::Request,
    next: axum::middleware::Next,
) -> axum::response::Response {
    if request
        .extensions()
        .get::<crate::IngressSpanOwned>()
        .is_some()
    {
        return next.run(request).await;
    }
    let head = request.method() == product_os_http::Method::HEAD;
    let Some(span) = request_span(request.method().as_str(), request.headers()) else {
        return next.run(request).await;
    };
    request.extensions_mut().insert(crate::IngressSpanOwned);
    let response = span.scope_future(next.run(request)).await;
    observe_axum_response(response, span, head)
}

fn body_suppressed(status: product_os_http::StatusCode, head: bool) -> bool {
    head || status.is_informational() || matches!(status.as_u16(), 204 | 205 | 304)
}

fn response_outcome(
    status: product_os_http::StatusCode,
    span: &Span,
) -> product_os_log_trace::spans::SpanOutcome {
    use product_os_log_trace::spans::SpanOutcome;
    let _ = span.record(&EventField::new(
        "http.response.status_code",
        FieldValue::StatusCode(status.as_u16()),
    ));
    if status.is_server_error() {
        SpanOutcome::Failed
    } else {
        SpanOutcome::Completed
    }
}

#[cfg(any(feature = "framework_axum", feature = "flow_axum_compat"))]
fn observe_axum_response(
    response: axum::response::Response,
    span: Span,
    head: bool,
) -> axum::response::Response {
    let suppressed = body_suppressed(response.status(), head);
    let outcome = response_outcome(response.status(), &span);
    response.map(|body| {
        if suppressed || product_os_http_body::Body::is_end_stream(&body) {
            span.end(outcome);
            body
        } else {
            axum::body::Body::new(ObservedBody::new(body, span, outcome))
        }
    })
}

#[cfg(all(
    all(feature = "framework_flow", not(feature = "framework_axum")),
    feature = "flow_axum_compat"
))]
pub(crate) fn observe_flow_response(
    response: crate::flow_impl::core::body::Response,
    span: Span,
    head: bool,
) -> crate::flow_impl::core::body::Response {
    observe_axum_response(response, span, head)
}

#[cfg(all(
    all(feature = "framework_flow", not(feature = "framework_axum")),
    not(feature = "flow_axum_compat")
))]
pub(crate) fn observe_flow_response(
    response: crate::flow_impl::core::body::Response,
    span: Span,
    head: bool,
) -> crate::flow_impl::core::body::Response {
    let suppressed = body_suppressed(response.status(), head);
    let outcome = response_outcome(response.status(), &span);
    response.map(|body| {
        if suppressed || product_os_http_body::Body::is_end_stream(&body) {
            span.end(outcome);
            body
        } else {
            product_os_http_body::BodyBytes::from(product_os_http_body::combinators::BoxBody::new(
                ObservedBody::new(body, span, outcome),
            ))
        }
    })
}

struct ObservedBody<B> {
    body: Mutex<std::pin::Pin<Box<B>>>,
    span: Option<Span>,
    outcome: product_os_log_trace::spans::SpanOutcome,
}

impl<B> ObservedBody<B> {
    fn new(body: B, span: Span, outcome: product_os_log_trace::spans::SpanOutcome) -> Self {
        Self {
            body: Mutex::new(Box::pin(body)),
            span: Some(span),
            outcome,
        }
    }
}

impl<B: product_os_http_body::Body<Data = product_os_http_body::Bytes>> product_os_http_body::Body
    for ObservedBody<B>
{
    type Data = product_os_http_body::Bytes;
    type Error = B::Error;
    fn poll_frame(
        self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Option<Result<product_os_http_body::Frame<Self::Data>, Self::Error>>> {
        use product_os_log_trace::spans::SpanOutcome;
        use std::task::Poll;
        let this = self.get_mut();
        let body = this.body.get_mut().unwrap_or_else(|e| e.into_inner());
        let mut poll = || body.as_mut().poll_frame(cx);
        let result = match &this.span {
            Some(span) => span.in_scope(poll),
            None => poll(),
        };
        let outcome = match &result {
            Poll::Ready(Some(Err(_))) => Some(SpanOutcome::Failed),
            Poll::Ready(None) => Some(this.outcome),
            Poll::Ready(Some(Ok(_))) if body.as_ref().get_ref().is_end_stream() => {
                Some(this.outcome)
            }
            _ => None,
        };
        if let Some(outcome) = outcome {
            if let Some(span) = this.span.take() {
                span.end(outcome);
            }
        }
        result
    }
    fn is_end_stream(&self) -> bool {
        self.body
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .get_ref()
            .is_end_stream()
    }
    fn size_hint(&self) -> product_os_http_body::SizeHint {
        self.body
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .get_ref()
            .size_hint()
    }
}

#[cfg(test)]
mod tests {
    use super::ObservedBody;
    use crate::_real_std::{
        boxed::Box,
        pin::Pin,
        sync::{Arc, Mutex},
        task::{Context, Poll, Wake, Waker},
    };
    use product_os_http_body::{Body, Bytes, Full};
    use product_os_log_trace::{
        spans::{Span, SpanContext, SpanDescriptor, SpanHandle, SpanHook, SpanKind, SpanOutcome},
        EventField,
    };

    #[derive(Clone, Default)]
    struct Capture(Arc<Mutex<crate::_real_std::vec::Vec<SpanOutcome>>>);
    impl SpanHook for Capture {
        fn start(
            &self,
            _: &'static SpanDescriptor,
            _: &[EventField<'_>],
            _: Option<&SpanContext>,
        ) -> Option<Box<dyn SpanHandle>> {
            Some(Box::new(self.clone()))
        }
    }
    impl SpanHandle for Capture {
        fn context(&self) -> Option<SpanContext> {
            None
        }
        fn in_scope(&self, callback: &mut dyn FnMut()) {
            callback();
        }
        fn record(&self, _: &EventField<'_>) {}
        fn end(self: Box<Self>, outcome: SpanOutcome) {
            self.0.lock().unwrap().push(outcome);
        }
    }
    struct NoWake;
    impl Wake for NoWake {
        fn wake(self: Arc<Self>) {}
    }
    static OP: SpanDescriptor = SpanDescriptor::new("test.request", SpanKind::Server, &[]);

    #[test]
    fn streaming_response_finishes_or_interrupts_once() {
        let capture = Capture::default();
        let make_body = || {
            let span = Span::start_with(&capture, &OP, &[], None).unwrap();
            ObservedBody::new(
                Full::new(Bytes::from_static(b"data")),
                span,
                SpanOutcome::Completed,
            )
        };
        let waker = Waker::from(Arc::new(NoWake));
        let mut cx = Context::from_waker(&waker);
        let mut body = make_body();
        assert!(matches!(
            Pin::new(&mut body).poll_frame(&mut cx),
            Poll::Ready(Some(Ok(_)))
        ));
        drop(body);
        drop(make_body());
        assert_eq!(
            *capture.0.lock().unwrap(),
            [SpanOutcome::Completed, SpanOutcome::Interrupted]
        );
    }
}
