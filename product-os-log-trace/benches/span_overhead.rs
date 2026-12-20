//! Local microbenchmark. Run with cargo bench --release --features opentelemetry.
use opentelemetry::trace::TracerProvider;
use opentelemetry_sdk::{
    error::OTelSdkResult,
    trace::{Sampler, SdkTracerProvider, SpanData, SpanExporter},
};
use product_os_log_trace::{
    opentelemetry::TracingSpanHook,
    spans::{SpanDescriptor, SpanKind, SpanOutcome, SpanTrace},
};
use std::{hint::black_box, time::Instant};
use tracing_subscriber::prelude::*;

#[derive(Debug)]
struct Discard;
impl SpanExporter for Discard {
    async fn export(&self, _: Vec<SpanData>) -> OTelSdkResult {
        Ok(())
    }
}
static OP: SpanDescriptor = SpanDescriptor::new("benchmark.operation", SpanKind::Internal, &[]);
fn measure(label: &str, mut f: impl FnMut()) {
    const ITERATIONS: u32 = 10_000;
    let start = Instant::now();
    for _ in 0..ITERATIONS {
        f();
    }
    println!(
        "{label}: {:.0} ns/op",
        start.elapsed().as_nanos() as f64 / f64::from(ITERATIONS)
    );
}
fn main() {
    measure("baseline", || {
        black_box(42);
    });
    let noop = SpanTrace::noop();
    measure("noop", || {
        let span = noop.start(&OP, &[], None);
        span.in_scope(|| {
            black_box(42);
        });
        span.end(SpanOutcome::Completed);
    });
    for (label, sampler) in [
        ("unsampled", Sampler::AlwaysOff),
        ("sampled", Sampler::AlwaysOn),
    ] {
        let provider = SdkTracerProvider::builder()
            .with_sampler(sampler)
            .with_simple_exporter(Discard)
            .build();
        let subscriber = tracing_subscriber::registry()
            .with(tracing_opentelemetry::layer().with_tracer(provider.tracer("benchmark")));
        tracing::subscriber::with_default(subscriber, || {
            let trace = SpanTrace::new(TracingSpanHook);
            measure(label, || {
                let span = trace.start(&OP, &[], None);
                span.in_scope(|| {
                    black_box(42);
                });
                span.end(SpanOutcome::Completed);
            });
        });
        provider.shutdown().unwrap();
    }
}
