#![cfg(feature = "opentelemetry")]

use opentelemetry::trace::TracerProvider;
use opentelemetry_sdk::{
    error::OTelSdkResult,
    trace::{SdkTracerProvider, SpanData, SpanExporter},
};
use product_os_log_trace::{
    opentelemetry::{extract, inject, TracingSpanHook},
    spans::{SpanDescriptor, SpanKind, SpanOutcome, SpanTrace},
    EventField, FieldDescriptor, FieldValue,
};
use std::sync::{Arc, Mutex};
use tracing_subscriber::prelude::*;

#[derive(Clone, Debug, Default)]
struct Capture(Arc<Mutex<Vec<SpanData>>>);

impl SpanExporter for Capture {
    async fn export(&self, batch: Vec<SpanData>) -> OTelSdkResult {
        self.0.lock().unwrap().extend(batch);
        Ok(())
    }
}

static FIELDS: &[FieldDescriptor] = &[FieldDescriptor::count("count", "Result count")];
static ROOT: SpanDescriptor = SpanDescriptor::new("test.request", SpanKind::Server, &[]);
static CHILD: SpanDescriptor = SpanDescriptor::new("test.query", SpanKind::Client, FIELDS);

// These tests install different thread-local subscribers, including an absent
// subscriber. Tracing's callsite interest cache is process-wide, so concurrent
// installation can make an unrelated test's span temporarily disabled.
static TRACING_TESTS: Mutex<()> = Mutex::new(());

fn tracing_test_guard() -> std::sync::MutexGuard<'static, ()> {
    TRACING_TESTS
        .lock()
        .unwrap_or_else(|error| error.into_inner())
}

#[test]
fn exports_remote_parent_child_and_approved_attributes() {
    let _guard = tracing_test_guard();
    let capture = Capture::default();
    let provider = SdkTracerProvider::builder()
        .with_simple_exporter(capture.clone())
        .build();
    let tracer = provider.tracer("test");
    let subscriber =
        tracing_subscriber::registry().with(tracing_opentelemetry::layer().with_tracer(tracer));
    tracing::subscriber::with_default(subscriber, || {
        let trace = SpanTrace::new(TracingSpanHook);
        let parent = extract(
            "00-11111111111111111111111111111111-2222222222222222-01",
            Some("vendor=value"),
        )
        .unwrap();
        let root = trace.start(&ROOT, &[], Some(&parent));
        let root_context = root.context().unwrap();
        assert_eq!(root_context.trace_id(), parent.trace_id());
        root.in_scope(|| {
            let child = trace.start(
                &CHILD,
                &[EventField::new("count", FieldValue::Count(3))],
                None,
            );
            let current = product_os_log_trace::opentelemetry::current_context().unwrap();
            assert_eq!(current, root_context);
            let child_context = child.context().unwrap();
            assert_eq!(child_context.trace_id(), root_context.trace_id());
            assert_ne!(child_context.span_id(), root_context.span_id());
            assert_eq!(
                extract(&inject(&child_context).0, None).unwrap().span_id(),
                child_context.span_id()
            );
            child.end(SpanOutcome::Failed);
        });
        root.end(SpanOutcome::Completed);
    });
    provider.force_flush().unwrap();
    let spans = capture.0.lock().unwrap();
    assert_eq!(spans.len(), 2);
    let root = spans.iter().find(|s| s.name == "test.request").unwrap();
    let child = spans.iter().find(|s| s.name == "test.query").unwrap();
    assert_eq!(root.parent_span_id.to_bytes(), [0x22; 8]);
    assert_eq!(child.parent_span_id, root.span_context.span_id());
    assert_eq!(child.span_kind, opentelemetry::trace::SpanKind::Client);
    assert!(child.attributes.iter().any(|a| a.key.as_str() == "count"));
    assert!(matches!(
        child.status,
        opentelemetry::trace::Status::Error { .. }
    ));
    assert!(child.end_time >= child.start_time);
}

#[test]
fn invalid_fields_and_absent_subscriber_are_safe() {
    let _guard = tracing_test_guard();
    let trace = SpanTrace::new(TracingSpanHook);
    assert!(trace
        .try_start(
            &CHILD,
            &[EventField::new("secret", FieldValue::Bool(true))],
            None
        )
        .is_err());
    let span = trace.start(&ROOT, &[], None);
    assert!(span.context().is_none());
    span.end(SpanOutcome::Completed);
}

#[test]
fn independent_root_links_and_unsampled_context() {
    let _guard = tracing_test_guard();
    use opentelemetry_sdk::trace::Sampler;
    let capture = Capture::default();
    let provider = SdkTracerProvider::builder()
        .with_simple_exporter(capture.clone())
        .build();
    let subscriber = tracing_subscriber::registry()
        .with(tracing_opentelemetry::layer().with_tracer(provider.tracer("test")));
    tracing::subscriber::with_default(subscriber, || {
        let trace = SpanTrace::new(TracingSpanHook);
        let root = trace.start(&ROOT, &[], None);
        let parent = root.context().unwrap();
        root.in_scope(|| {
            let linked = trace.start_linked(&CHILD, &[], &[parent.clone()]).unwrap();
            assert_ne!(linked.context().unwrap().trace_id(), parent.trace_id());
            linked.end(SpanOutcome::Completed);
        });
        root.end(SpanOutcome::Completed);
    });
    provider.force_flush().unwrap();
    let spans = capture.0.lock().unwrap();
    let linked = spans.iter().find(|s| s.name == "test.query").unwrap();
    assert_eq!(linked.parent_span_id, opentelemetry::trace::SpanId::INVALID);
    assert_eq!(linked.links.len(), 1);
    drop(spans);

    let capture = Capture::default();
    let provider = SdkTracerProvider::builder()
        .with_sampler(Sampler::AlwaysOff)
        .with_simple_exporter(capture.clone())
        .build();
    let subscriber = tracing_subscriber::registry()
        .with(tracing_opentelemetry::layer().with_tracer(provider.tracer("test")));
    tracing::subscriber::with_default(subscriber, || {
        let span = SpanTrace::new(TracingSpanHook).start(&ROOT, &[], None);
        assert_eq!(span.context().unwrap().flags() & 1, 0);
        span.end(SpanOutcome::Completed);
    });
    provider.force_flush().unwrap();
    assert!(capture.0.lock().unwrap().is_empty());
}

#[test]
fn event_correlation_respects_explicit_trace_id_and_sampling() {
    let _guard = tracing_test_guard();
    use product_os_log_trace::{
        tracing::{EventLevel, EventPolicy, TracingEventHook},
        Event, EventCode, EventContext, EventDescriptor, Identifier, LogTrace,
    };
    use std::fmt;
    use tracing_subscriber::{layer::Context, Layer};
    #[derive(Clone, Default)]
    struct Logs(Arc<Mutex<Vec<Vec<(String, String)>>>>);
    struct Visitor(Vec<(String, String)>);
    impl tracing::field::Visit for Visitor {
        fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn fmt::Debug) {
            self.0.push((field.name().to_owned(), format!("{value:?}")));
        }
    }
    impl<S: tracing::Subscriber> Layer<S> for Logs {
        fn on_event(&self, event: &tracing::Event<'_>, _: Context<'_, S>) {
            let mut visitor = Visitor(Vec::new());
            event.record(&mut visitor);
            self.0.lock().unwrap().push(visitor.0);
        }
    }
    static EVENT: EventDescriptor =
        EventDescriptor::new(EventCode::new("test.event"), "Test", "On completion", &[])
            .with_outcome(::product_os_log_trace::EventOutcome::Observed);
    let logs = Logs::default();
    let capture = Capture::default();
    let provider = SdkTracerProvider::builder()
        .with_sampler(opentelemetry_sdk::trace::Sampler::AlwaysOff)
        .with_simple_exporter(capture.clone())
        .build();
    let subscriber = tracing_subscriber::registry()
        .with(logs.clone())
        .with(tracing_opentelemetry::layer().with_tracer(provider.tracer("test")));
    tracing::subscriber::with_default(subscriber, || {
        let trace = SpanTrace::new(TracingSpanHook);
        let span = trace.start(&ROOT, &[], None);
        let context = span.context().unwrap();
        let span_id = context
            .span_id()
            .bytes()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>();
        let hook = LogTrace::new(TracingEventHook::new("test", |_| {
            Some(EventPolicy::new(EventLevel::Info, "Test", &[]))
        }));
        span.in_scope(|| {
            hook.emit(&Event::new(&EVENT, &[])).unwrap();
            hook.emit(&Event::new(&EVENT, &[]).with_context(EventContext {
                trace_id: Some(Identifier([9; 16])),
                request_id: None,
                span_id: None,
                operation_id: None,
            }))
            .unwrap();
        });
        span.end(SpanOutcome::Completed);
        let events = logs.0.lock().unwrap();
        assert_eq!(events.len(), 2);
        assert!(events[0]
            .iter()
            .any(|(k, v)| k == "span_id" && v.contains(&span_id)));
        assert!(events[1].iter().any(|(k, v)| k == "span_id" && v == "None"));
        assert!(events[1]
            .iter()
            .any(|(k, v)| k == "trace_id" && v.contains("09090909090909090909090909090909")));
    });
    provider.force_flush().unwrap();
    assert!(capture.0.lock().unwrap().is_empty());
}

#[test]
fn exporter_failure_does_not_change_business_result() {
    let _guard = tracing_test_guard();
    use opentelemetry_sdk::error::OTelSdkError;
    use std::sync::atomic::{AtomicUsize, Ordering};
    #[derive(Debug)]
    struct Unavailable(Arc<AtomicUsize>);
    impl SpanExporter for Unavailable {
        async fn export(&self, _: Vec<SpanData>) -> OTelSdkResult {
            self.0.fetch_add(1, Ordering::SeqCst);
            Err(OTelSdkError::InternalFailure(
                "collector unavailable".into(),
            ))
        }
    }
    let attempts = Arc::new(AtomicUsize::new(0));
    let provider = SdkTracerProvider::builder()
        .with_simple_exporter(Unavailable(attempts.clone()))
        .build();
    let subscriber = tracing_subscriber::registry()
        .with(tracing_opentelemetry::layer().with_tracer(provider.tracer("test")));
    let result = tracing::subscriber::with_default(subscriber, || {
        let span = SpanTrace::new(TracingSpanHook).start(&ROOT, &[], None);
        let result = span.in_scope(|| 42);
        span.end(SpanOutcome::Completed);
        result
    });
    assert_eq!(result, 42);
    assert_eq!(attempts.load(Ordering::SeqCst), 1);
    let _ = provider.force_flush();
    let _ = provider.shutdown();
}

#[test]
fn interleaved_futures_restore_context_on_every_poll() {
    let _guard = tracing_test_guard();
    use std::{
        future::Future,
        pin::Pin,
        task::{Context, Poll, Wake, Waker},
    };
    struct NoWake;
    impl Wake for NoWake {
        fn wake(self: Arc<Self>) {}
    }
    struct YieldOnce(bool);
    impl Future for YieldOnce {
        type Output = ();
        fn poll(mut self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<()> {
            if self.0 {
                Poll::Ready(())
            } else {
                self.0 = true;
                Poll::Pending
            }
        }
    }
    let provider = SdkTracerProvider::builder()
        .with_simple_exporter(Capture::default())
        .build();
    let subscriber = tracing_subscriber::registry()
        .with(tracing_opentelemetry::layer().with_tracer(provider.tracer("test")));
    tracing::subscriber::with_default(subscriber, || {
        let trace = SpanTrace::new(TracingSpanHook);
        let a = trace.start(&ROOT, &[], None);
        let b = trace.start(&ROOT, &[], None);
        let ac = a.context().unwrap();
        let bc = b.context().unwrap();
        assert_ne!(ac.trace_id(), bc.trace_id());
        let check = |expected: product_os_log_trace::spans::SpanContext| async move {
            assert_eq!(
                product_os_log_trace::opentelemetry::current_context(),
                Some(expected.clone())
            );
            YieldOnce(false).await;
            assert_eq!(
                product_os_log_trace::opentelemetry::current_context(),
                Some(expected)
            );
        };
        let mut af = Box::pin(a.scope_future(check(ac)));
        let mut bf = Box::pin(b.scope_future(check(bc)));
        let waker = Waker::from(Arc::new(NoWake));
        let mut cx = Context::from_waker(&waker);
        assert!(af.as_mut().poll(&mut cx).is_pending());
        assert!(product_os_log_trace::opentelemetry::current_context().is_none());
        assert!(bf.as_mut().poll(&mut cx).is_pending());
        assert!(product_os_log_trace::opentelemetry::current_context().is_none());
        assert!(af.as_mut().poll(&mut cx).is_ready());
        assert!(bf.as_mut().poll(&mut cx).is_ready());
        assert!(product_os_log_trace::opentelemetry::current_context().is_none());
        drop(af);
        drop(bf);
        a.end(SpanOutcome::Completed);
        b.end(SpanOutcome::Completed);
    });
    provider.shutdown().unwrap();
}

#[test]
fn w3c_headers_interoperate_with_sdk_propagator() {
    use opentelemetry::{propagation::TextMapPropagator, trace::TraceContextExt, Context};
    use opentelemetry_sdk::propagation::TraceContextPropagator;
    use std::collections::HashMap;
    let parent = "00-11111111111111111111111111111111-2222222222222222-01";
    let state = "vendor=value";
    let context = extract(parent, Some(state)).unwrap();
    let (encoded, encoded_state) = inject(&context);
    let headers = HashMap::from([
        ("traceparent".to_owned(), encoded),
        ("tracestate".to_owned(), encoded_state.unwrap()),
    ]);
    let sdk = TraceContextPropagator::new();
    let extracted = sdk.extract_with_context(&Context::new(), &headers);
    let span = extracted.span();
    assert_eq!(
        span.span_context().trace_id().to_bytes(),
        context.trace_id().0
    );
    assert_eq!(
        span.span_context().span_id().to_bytes(),
        context.span_id().bytes()
    );
    assert_eq!(span.span_context().trace_state().header(), state);
    let mut output = HashMap::new();
    sdk.inject_context(&extracted, &mut output);
    assert_eq!(
        extract(&output["traceparent"], Some(&output["tracestate"])).unwrap(),
        context
    );
}
