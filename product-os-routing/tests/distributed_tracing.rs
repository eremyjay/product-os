#![cfg(feature = "legacy-api")]
#![cfg(all(feature = "distributed-tracing", feature = "framework_axum"))]

use opentelemetry::trace::TracerProvider;
use opentelemetry_sdk::{
    error::OTelSdkResult,
    trace::{SdkTracerProvider, SpanData, SpanExporter},
};
use product_os_log_trace::{
    opentelemetry::start_span,
    spans::{SpanDescriptor, SpanKind, SpanOutcome},
    tracing::{EventLevel, EventPolicy, TracingEventHook},
    Event, EventCode, EventDescriptor, LogTrace,
};
use std::{
    fmt,
    sync::{Arc, Mutex},
};
use tower::ServiceExt;
use tracing::{
    field::{Field, Visit},
    instrument::WithSubscriber,
};
use tracing_subscriber::{layer::Context, prelude::*, Layer};

#[derive(Clone, Debug, Default)]
struct Export(Arc<Mutex<Vec<SpanData>>>);
impl SpanExporter for Export {
    async fn export(&self, spans: Vec<SpanData>) -> OTelSdkResult {
        self.0.lock().unwrap().extend(spans);
        Ok(())
    }
}
#[derive(Clone, Default)]
struct Logs(Arc<Mutex<Vec<String>>>);
struct Fields(String);
impl Visit for Fields {
    fn record_debug(&mut self, _: &Field, value: &dyn fmt::Debug) {
        self.0.push_str(&format!("{value:?} "));
    }
}
impl<S: tracing::Subscriber> Layer<S> for Logs {
    fn on_event(&self, event: &tracing::Event<'_>, _: Context<'_, S>) {
        let mut fields = Fields(String::new());
        event.record(&mut fields);
        self.0.lock().unwrap().push(fields.0);
    }
}
static QUERY: SpanDescriptor = SpanDescriptor::new("test.store.query", SpanKind::Client, &[]);
static EVENT: EventDescriptor = EventDescriptor::new(
    EventCode::new("test.completed"),
    "Completed",
    "After the query",
    &[],
)
.with_outcome(::product_os_log_trace::EventOutcome::Completed);

async fn handler() -> &'static str {
    let span = start_span(&QUERY);
    span.in_scope(|| {
        LogTrace::new(TracingEventHook::new("test", |_| {
            Some(EventPolicy::new(EventLevel::Info, "Completed", &[]))
        }))
        .emit(&Event::new(&EVENT, &[]))
        .unwrap();
    });
    span.end(SpanOutcome::Completed);
    "ok"
}

#[tokio::test]
async fn request_owns_one_server_span_with_correlated_child_log() {
    let export = Export::default();
    let logs = Logs::default();
    let provider = SdkTracerProvider::builder()
        .with_simple_exporter(export.clone())
        .build();
    let subscriber = tracing_subscriber::registry()
        .with(logs.clone())
        .with(tracing_opentelemetry::layer().with_tracer(provider.tracer("router-test")));
    async {
        let mut router = product_os_routing::ProductOSRouter::new();
        router.add_backend_get_no_state("/", handler);
        let request = product_os_routing::Request::builder()
            .uri("/")
            .body(axum::body::Body::empty())
            .unwrap();
        let response = router.into_axum_router().oneshot(request).await.unwrap();
        assert_eq!(response.status(), 200);
        drop(response);
    }
    .with_subscriber(subscriber)
    .await;
    provider.force_flush().unwrap();
    let spans = export.0.lock().unwrap();
    assert_eq!(spans.len(), 2);
    let root = spans
        .iter()
        .find(|s| s.name == "http.server.request")
        .unwrap();
    let child = spans.iter().find(|s| s.name == "test.store.query").unwrap();
    assert_eq!(child.parent_span_id, root.span_context.span_id());
    let span_id = child.span_context.span_id().to_string();
    assert!(logs
        .0
        .lock()
        .unwrap()
        .iter()
        .any(|line| line.contains(&span_id)));
}

#[tokio::test]
async fn active_parent_does_not_hide_ingress_and_explicit_owner_prevents_duplicates() {
    static OUTER: SpanDescriptor = SpanDescriptor::new("test.outer", SpanKind::Internal, &[]);
    for owned in [false, true] {
        let export = Export::default();
        let provider = SdkTracerProvider::builder()
            .with_simple_exporter(export.clone())
            .build();
        let subscriber = tracing_subscriber::registry()
            .with(tracing_opentelemetry::layer().with_tracer(provider.tracer("router-test")));
        async move {
            let outer = start_span(&OUTER);
            let mut router = product_os_routing::ProductOSRouter::new();
            router.add_backend_get_no_state("/", handler);
            let mut request = product_os_routing::Request::builder()
                .uri("/")
                .body(axum::body::Body::empty())
                .unwrap();
            if owned {
                request
                    .extensions_mut()
                    .insert(product_os_routing::IngressSpanOwned);
            }
            let response = outer
                .scope_future(router.into_axum_router().oneshot(request))
                .await
                .unwrap();
            drop(response);
            outer.end(SpanOutcome::Completed);
        }
        .with_subscriber(subscriber)
        .await;
        provider.force_flush().unwrap();
        let spans = export.0.lock().unwrap();
        let outer = spans.iter().find(|s| s.name == "test.outer").unwrap();
        let roots: Vec<_> = spans
            .iter()
            .filter(|s| s.name == "http.server.request")
            .collect();
        assert_eq!(roots.len(), usize::from(!owned));
        if !owned {
            assert_eq!(roots[0].parent_span_id, outer.span_context.span_id());
        }
        let child = spans.iter().find(|s| s.name == "test.store.query").unwrap();
        assert_eq!(
            child.parent_span_id,
            if owned {
                outer.span_context.span_id()
            } else {
                roots[0].span_context.span_id()
            }
        );
    }
}
