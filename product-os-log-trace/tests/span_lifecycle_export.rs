#![cfg(feature = "opentelemetry")]

use opentelemetry::trace::{SpanId, TracerProvider as _};
use opentelemetry_sdk::{
    error::OTelSdkResult,
    trace::{SdkTracerProvider, SpanData, SpanExporter},
};
use product_os_log_trace::{
    opentelemetry::TracingSpanHook,
    spans::{SpanDescriptor, SpanKind, SpanOutcome, SpanTrace},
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

static ROOT: SpanDescriptor = SpanDescriptor::new("test.root", SpanKind::Server, &[]);
static BATCH: SpanDescriptor = SpanDescriptor::new("test.batch", SpanKind::Consumer, &[]);

#[test]
fn dropped_linked_span_exports_interruption_and_at_most_eight_links() {
    let capture = Capture::default();
    let provider = SdkTracerProvider::builder()
        .with_simple_exporter(capture.clone())
        .build();
    let subscriber = tracing_subscriber::registry()
        .with(tracing_opentelemetry::layer().with_tracer(provider.tracer("test")));
    tracing::subscriber::with_default(subscriber, || {
        let trace = SpanTrace::new(TracingSpanHook);
        let root = trace.start(&ROOT, &[], None);
        let context = root.context().unwrap();
        root.in_scope(|| {
            let batch = trace
                .start_linked(&BATCH, &[], &vec![context.clone(); 10])
                .unwrap();
            assert_ne!(batch.context().unwrap().trace_id(), context.trace_id());
            drop(batch);
        });
        root.end(SpanOutcome::Completed);
    });
    provider.force_flush().unwrap();
    let spans = capture.0.lock().unwrap();
    let batch = spans.iter().find(|span| span.name == "test.batch").unwrap();
    assert_eq!(batch.parent_span_id, SpanId::INVALID);
    assert_eq!(batch.links.len(), 8);
    assert!(batch
        .attributes
        .iter()
        .any(|attribute| attribute.key.as_str() == "product_os.outcome"));
}
