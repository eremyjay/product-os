#![cfg(all(feature = "tracing", feature = "masking"))]

use product_os_log_trace::{
    json_lines::JsonLinesHook,
    masking::{MaskAction, MaskRule, MaskingPolicy},
    tracing::{EventLevel, EventPolicy, TracingEventHook},
    DiagnosticText, Event, EventCode, EventDescriptor, EventField, FieldDescriptor, FieldValue,
    LogTrace,
};
use std::{
    io,
    sync::{Arc, Mutex},
};
use tracing_subscriber::{layer::Context, prelude::*, Layer};

static FIELDS: &[FieldDescriptor] = &[FieldDescriptor::diagnostic_text(
    "detail",
    "Diagnostic detail",
)];
static DESCRIPTOR: EventDescriptor = EventDescriptor::new(
    EventCode::new("test.diagnostic"),
    "Test",
    "During a test",
    FIELDS,
);

fn policy(_: &Event<'_>) -> Option<EventPolicy> {
    Some(EventPolicy::new(
        EventLevel::Warn,
        "secret=abcdef",
        &["detail"],
    ))
}

fn masking() -> MaskingPolicy {
    MaskingPolicy::new(vec![MaskRule::new(
        r"secret=([a-z]+)",
        None,
        1,
        MaskAction::Partial {
            keep_start: 1,
            keep_end: 1,
            mask: '*',
        },
    )
    .unwrap()])
    .unwrap()
}

#[derive(Clone, Default)]
struct Writer(Arc<Mutex<Vec<u8>>>);
impl io::Write for Writer {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[test]
fn json_writer_masks_message_and_attributes_only_when_configured() {
    for enabled in [false, true] {
        let writer = Writer::default();
        let hook = JsonLinesHook::new("test", writer.clone(), policy);
        let hook = if enabled {
            hook.with_masking(masking())
        } else {
            hook
        };
        let fields = [EventField::new(
            "detail",
            FieldValue::DiagnosticText(DiagnosticText::new("secret=abcdef")),
        )];
        LogTrace::new(hook)
            .emit(&Event::new(&DESCRIPTOR, &fields))
            .unwrap();
        let bytes = writer.0.lock().unwrap();
        let record: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        let expected = if enabled {
            "secret=a****f"
        } else {
            "secret=abcdef"
        };
        assert_eq!(record["message"], expected);
        assert_eq!(record["attributes"]["detail"]["text"], expected);
    }
}

#[test]
fn json_writer_escapes_diagnostic_controls_without_splitting_records() {
    let writer = Writer::default();
    let text = "quoted \"value\"\nnext\tline\u{0000}界";
    let fields = [EventField::new(
        "detail",
        FieldValue::DiagnosticText(DiagnosticText::new(text)),
    )];
    LogTrace::new(JsonLinesHook::new("test", writer.clone(), policy))
        .emit(&Event::new(&DESCRIPTOR, &fields))
        .unwrap();
    let bytes = writer.0.lock().unwrap();
    assert_eq!(bytes.iter().filter(|byte| **byte == b'\n').count(), 1);
    let record: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(record["attributes"]["detail"]["text"], text);
}

#[test]
fn tracing_hook_masks_message_and_attributes() {
    #[derive(Clone, Default)]
    struct Capture(Arc<Mutex<Vec<(String, String)>>>);
    impl<S: tracing::Subscriber> Layer<S> for Capture {
        fn on_event(&self, event: &tracing::Event<'_>, _: Context<'_, S>) {
            struct Visitor(Vec<(String, String)>);
            impl tracing::field::Visit for Visitor {
                fn record_debug(
                    &mut self,
                    field: &tracing::field::Field,
                    value: &dyn std::fmt::Debug,
                ) {
                    self.0.push((field.name().into(), format!("{value:?}")));
                }
                fn record_str(&mut self, field: &tracing::field::Field, value: &str) {
                    self.0.push((field.name().into(), value.into()));
                }
            }
            let mut visitor = Visitor(Vec::new());
            event.record(&mut visitor);
            self.0.lock().unwrap().extend(visitor.0);
        }
    }
    let capture = Capture::default();
    let subscriber = tracing_subscriber::registry().with(capture.clone());
    tracing::subscriber::with_default(subscriber, || {
        let hook = TracingEventHook::new_event_aware("test", policy).with_masking(masking());
        let fields = [EventField::new(
            "detail",
            FieldValue::DiagnosticText(DiagnosticText::new("secret=abcdef")),
        )];
        LogTrace::new(hook)
            .emit(&Event::new(&DESCRIPTOR, &fields))
            .unwrap();
    });
    let fields = capture.0.lock().unwrap();
    assert!(fields
        .iter()
        .any(|(key, value)| key == "message" && value == "secret=a****f"));
    assert!(fields
        .iter()
        .any(|(key, value)| key == "attributes" && value.contains("secret=a****f")));
    assert!(!fields.iter().any(|(_, value)| value.contains("abcdef")));
}

#[cfg(feature = "opentelemetry")]
#[test]
fn span_export_masks_initial_and_later_attributes() {
    use opentelemetry::trace::TracerProvider;
    use opentelemetry_sdk::{
        error::OTelSdkResult,
        trace::{SdkTracerProvider, SpanData, SpanExporter},
    };
    use product_os_log_trace::{
        opentelemetry::MaskedTracingSpanHook,
        spans::{SpanDescriptor, SpanKind, SpanOutcome, SpanTrace},
    };
    #[derive(Clone, Debug, Default)]
    struct Export(Arc<Mutex<Vec<SpanData>>>);
    impl SpanExporter for Export {
        async fn export(&self, batch: Vec<SpanData>) -> OTelSdkResult {
            self.0.lock().unwrap().extend(batch);
            Ok(())
        }
    }
    static SPAN_FIELDS: &[FieldDescriptor] = &[
        FieldDescriptor::diagnostic_text("detail", "Diagnostic detail"),
        FieldDescriptor::code("state", "State"),
    ];
    static SPAN: SpanDescriptor = SpanDescriptor::new("test.span", SpanKind::Internal, SPAN_FIELDS);
    let export = Export::default();
    let provider = SdkTracerProvider::builder()
        .with_simple_exporter(export.clone())
        .build();
    let subscriber = tracing_subscriber::registry()
        .with(tracing_opentelemetry::layer().with_tracer(provider.tracer("test")));
    tracing::subscriber::with_default(subscriber, || {
        let trace = SpanTrace::new(MaskedTracingSpanHook::new(masking()));
        let span = trace.start(
            &SPAN,
            &[EventField::new(
                "detail",
                FieldValue::DiagnosticText(DiagnosticText::new("secret=abcdef")),
            )],
            None,
        );
        span.record(EventField::new("state", FieldValue::Code("secret=abcdef")))
            .unwrap();
        span.end(SpanOutcome::Completed);
    });
    provider.force_flush().unwrap();
    let spans = export.0.lock().unwrap();
    let attributes = format!("{:?}", spans[0].attributes);
    assert!(attributes.contains("secret=a****f"));
    assert!(!attributes.contains("abcdef"));
    assert_eq!(
        spans[0]
            .attributes
            .iter()
            .filter(|a| a.value.to_string().contains("secret=a****f"))
            .count(),
        2
    );
}
