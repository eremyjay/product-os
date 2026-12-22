#![cfg(feature = "tracing")]

use product_os_log_trace::{
    json_lines::{BufferedJsonLinesHook, JsonLinesHook},
    metrics::{Metric, MetricDescriptor, MetricError, MetricKind, MetricValue},
    tracing::{event_attributes, EventLevel, EventPolicy},
    *,
};
use std::io::{self, Write};
use std::sync::{mpsc, Arc, Mutex};

static FIELDS: &[FieldDescriptor] = &[
    FieldDescriptor::signed("delta", "Signed change").required(),
    FieldDescriptor::measurement("load", MeasurementUnit::Percent, "Observed load").required(),
    FieldDescriptor::timestamp_micros("time", "Observation time").required(),
    FieldDescriptor::diagnostic_text("diagnostic", "Unreviewed detail"),
    FieldDescriptor::code_with_values("state", &["ready", "busy"], "State").required(),
];
static DESCRIPTOR: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.test.observed"),
    "Test",
    "On observation",
    FIELDS,
);
fn fields() -> Vec<EventField<'static>> {
    vec![
        EventField::new("delta", FieldValue::Signed(-4)),
        EventField::new(
            "load",
            FieldValue::Measurement(Measurement::new(12.5, MeasurementUnit::Percent).unwrap()),
        ),
        EventField::new("time", FieldValue::TimestampMicros(123)),
        EventField::new("state", FieldValue::Code("ready")),
        EventField::new(
            "diagnostic",
            FieldValue::DiagnosticText(DiagnosticText::new("private detail")),
        ),
    ]
}
fn policy(_: &Event<'_>) -> Option<EventPolicy> {
    Some(EventPolicy::new(
        EventLevel::Info,
        "Observation",
        &["delta", "load", "time", "state", "diagnostic"],
    ))
}

#[test]
fn validates_units_categories_and_context() {
    assert!(Measurement::new(f64::NAN, MeasurementUnit::Ratio).is_none());
    assert!(Measurement::new(f64::INFINITY, MeasurementUnit::Ratio).is_none());
    let mut fields = fields();
    assert!(Event::new(&DESCRIPTOR, &fields).validate().is_ok());
    fields[1].value =
        FieldValue::Measurement(Measurement::new(12.5, MeasurementUnit::Ratio).unwrap());
    assert_eq!(
        Event::new(&DESCRIPTOR, &fields).validate(),
        Err(SchemaError::InvalidValueKind)
    );
    fields[1] = self::fields()[1];
    fields[3].value = FieldValue::Code("unknown");
    assert_eq!(
        Event::new(&DESCRIPTOR, &fields).validate(),
        Err(SchemaError::InvalidCodeValue)
    );

    let defaults = EventContext {
        request_id: Some(Identifier([1; 16])),
        trace_id: Some(Identifier([2; 16])),
        span_id: SpanIdentifier::new([3; 8]),
        operation_id: Some(Identifier([4; 16])),
    };
    let context = EventContext {
        trace_id: Some(Identifier([5; 16])),
        ..EventContext::default()
    }
    .with_defaults(defaults);
    assert_eq!(context.request_id, defaults.request_id);
    assert_eq!(context.operation_id, defaults.operation_id);
    assert_eq!(context.span_id, None);
    assert!(SpanIdentifier::new([0; 8]).is_none());
}

#[derive(Clone, Default)]
struct SharedWriter(Arc<Mutex<Vec<u8>>>);
impl Write for SharedWriter {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[test]
fn structured_output_preserves_types_and_passes_diagnostic_text() {
    let writer = SharedWriter::default();
    let bytes = writer.0.clone();
    let trace = LogTrace::new(JsonLinesHook::new("test", writer, policy));
    let context = EventContext {
        trace_id: Some(Identifier([1; 16])),
        span_id: SpanIdentifier::new([2; 8]),
        operation_id: Some(Identifier([3; 16])),
        ..EventContext::default()
    };
    trace
        .emit(&Event::new(&DESCRIPTOR, &fields()).with_context(context))
        .unwrap();
    let raw = String::from_utf8(bytes.lock().unwrap().clone()).unwrap();
    assert!(raw.ends_with('\n'));
    assert!(raw.contains("private detail"));
    let record: serde_json::Value = serde_json::from_str(&raw).unwrap();
    assert_eq!(record["attributes"]["delta"], -4);
    assert_eq!(record["attributes"]["load"]["value"], 12.5);
    assert_eq!(record["attributes"]["load"]["unit"], "%");
    assert_eq!(record["attributes"]["time"], 123);
    assert_eq!(record["attributes"]["diagnostic"]["text"], "private detail");
    assert_eq!(record["span_id"], "0202020202020202");
    assert_eq!(record["operation_id"], "03030303030303030303030303030303");
    let attrs = event_attributes(&Event::new(&DESCRIPTOR, &fields()), &["state"]);
    assert_eq!(attrs.len(), 1);
    assert!(!format!("{:?}", DiagnosticText::new("private detail")).contains("private detail"));
}

struct BlockingWriter {
    entered: Option<mpsc::Sender<()>>,
    release: mpsc::Receiver<()>,
}
impl Write for BlockingWriter {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if let Some(entered) = self.entered.take() {
            entered.send(()).unwrap();
            self.release.recv().unwrap();
        }
        Ok(bytes.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[test]
fn bounded_queue_reports_drops_and_drains() {
    let (entered, wait_entered) = mpsc::channel();
    let (release, wait_release) = mpsc::channel();
    let (hook, controller) = BufferedJsonLinesHook::new(
        "test",
        BlockingWriter {
            entered: Some(entered),
            release: wait_release,
        },
        1,
        policy,
    )
    .unwrap();
    let trace = LogTrace::new(hook);
    let event_fields = fields();
    let event = Event::new(&DESCRIPTOR, &event_fields);
    trace.emit(&event).unwrap();
    wait_entered.recv().unwrap();
    trace.emit(&event).unwrap();
    assert_eq!(trace.emit(&event), Err(DispatchError::HookFailed));
    assert_eq!(controller.snapshot().dropped, 1);
    assert_eq!(controller.snapshot().pending, 2);
    release.send(()).unwrap();
    controller.flush().unwrap();
    let health = controller.snapshot();
    assert_eq!(
        (health.pending, health.written, health.writer_errors),
        (0, 2, 0)
    );
    controller.shutdown().unwrap();
    assert_eq!(trace.emit(&event), Err(DispatchError::HookFailed));
}

struct FailingWriter;
impl Write for FailingWriter {
    fn write(&mut self, _: &[u8]) -> io::Result<usize> {
        Err(io::Error::other("failed"))
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[test]
fn writer_errors_are_reported_at_flush() {
    let (hook, controller) = BufferedJsonLinesHook::new("test", FailingWriter, 2, policy).unwrap();
    let trace = LogTrace::new(hook);
    trace.emit(&Event::new(&DESCRIPTOR, &fields())).unwrap();
    assert_eq!(controller.flush(), Err(EmitError));
    assert_eq!(controller.snapshot().writer_errors, 1);
    controller.shutdown().unwrap();
}

#[test]
fn metrics_validate_kind_unit_and_bounded_dimensions() {
    static METRIC: MetricDescriptor = MetricDescriptor {
        name: "test.load",
        unit: MeasurementUnit::Percent,
        kind: MetricKind::Histogram,
        description: "Load distribution",
        fields: &[FieldDescriptor::code_with_values("state", &["ready"], "State").required()],
    };
    let attrs = [EventField::new("state", FieldValue::Code("ready"))];
    let value = Measurement::new(10.0, MeasurementUnit::Percent).unwrap();
    let mut metric = Metric {
        descriptor: &METRIC,
        value: MetricValue::Histogram(value),
        fields: &attrs,
    };
    assert_eq!(metric.validate(), Ok(()));
    metric.value = MetricValue::Gauge(value);
    assert_eq!(metric.validate(), Err(MetricError::Kind));
    metric.value = MetricValue::Histogram(Measurement::new(10.0, MeasurementUnit::Ratio).unwrap());
    assert_eq!(metric.validate(), Err(MetricError::Unit));
    metric.value = MetricValue::Histogram(value);
    metric.fields = &[];
    assert_eq!(
        metric.validate(),
        Err(MetricError::Schema(SchemaError::MissingRequiredField))
    );
}

#[test]
fn event_aware_policy_selects_severity_and_detail() {
    use product_os_log_trace::tracing::TracingEventHook;
    use tracing_subscriber::{layer::Context, prelude::*, Layer};
    #[derive(Clone, Default)]
    struct Capture(Arc<Mutex<Vec<::tracing::Level>>>);
    impl<S: ::tracing::Subscriber> Layer<S> for Capture {
        fn on_event(&self, event: &::tracing::Event<'_>, _: Context<'_, S>) {
            self.0.lock().unwrap().push(*event.metadata().level());
        }
    }
    let capture = Capture::default();
    let subscriber = tracing_subscriber::registry().with(capture.clone());
    ::tracing::subscriber::with_default(subscriber, || {
        let hook = TracingEventHook::new_event_aware("test", |event| {
            let busy = event
                .fields
                .iter()
                .any(|field| field.value == FieldValue::Code("busy"));
            Some(EventPolicy::new(
                if busy {
                    EventLevel::Warn
                } else {
                    EventLevel::Info
                },
                "State",
                &["state"],
            ))
        })
        .with_detail_level(DetailLevel::Standard);
        let trace = LogTrace::new(hook);
        assert!(trace.enabled(&DESCRIPTOR, DetailLevel::Standard));
        assert!(!trace.enabled(&DESCRIPTOR, DetailLevel::Verbose));
        let mut values = fields();
        trace.emit(&Event::new(&DESCRIPTOR, &values)).unwrap();
        values[3].value = FieldValue::Code("busy");
        trace.emit(&Event::new(&DESCRIPTOR, &values)).unwrap();
    });
    assert_eq!(
        *capture.0.lock().unwrap(),
        vec![::tracing::Level::INFO, ::tracing::Level::WARN]
    );
}

#[cfg(feature = "spans")]
#[test]
fn span_start_health_distinguishes_schema_and_backend() {
    use product_os_log_trace::spans::*;
    static SPAN: SpanDescriptor = SpanDescriptor::new(
        "test.operation",
        SpanKind::Internal,
        &[FieldDescriptor::code_with_values("state", &["ready"], "State").required()],
    );
    struct Declines;
    impl SpanHook for Declines {
        fn start(
            &self,
            _: &'static SpanDescriptor,
            _: &[EventField<'_>],
            _: Option<&SpanContext>,
        ) -> Option<Box<dyn SpanHandle>> {
            None
        }
    }
    let (noop, health) = SpanTrace::noop().with_statistics();
    assert!(matches!(
        noop.start_active(&SPAN, &[], None),
        Err(SpanStartError::Schema(SchemaError::MissingRequiredField))
    ));
    let attrs = [EventField::new("state", FieldValue::Code("ready"))];
    assert!(matches!(
        noop.start_active(&SPAN, &attrs, None),
        Err(SpanStartError::BackendUnavailable)
    ));
    assert_eq!(health.snapshot().invalid_schema, 1);
    assert_eq!(health.snapshot().missing_backend, 1);
    let (declined, health) = SpanTrace::new(Declines).with_statistics();
    assert!(matches!(
        declined.start_active(&SPAN, &attrs, None),
        Err(SpanStartError::BackendUnavailable)
    ));
    assert_eq!(health.snapshot().declined, 1);
}
