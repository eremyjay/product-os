//! Run with cargo bench --profile release --features tracing,masking --bench event_overhead.
use product_os_log_trace::{
    json_lines::JsonLinesHook,
    tracing::{EventLevel, EventPolicy, TracingEventHook},
    *,
};
use std::{hint::black_box, io, time::Instant};

static FIELDS: &[FieldDescriptor] = &[
    FieldDescriptor::code_with_values("state", &["ready"], "State").required(),
    FieldDescriptor::count("count", "Items").required(),
];
static EVENT: EventDescriptor =
    EventDescriptor::new(EventCode::new("test.operation"), "Test", "On test", FIELDS);

fn measure(label: &str, mut f: impl FnMut()) {
    const ITERATIONS: u32 = 100_000;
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
    let fields = [
        EventField::new("state", FieldValue::Code("ready")),
        EventField::new("count", FieldValue::Count(3)),
    ];
    let event = Event::new(&EVENT, &fields);
    let noop = LogTrace::noop();
    measure("baseline", || {
        black_box(&event);
    });
    measure("validation", || {
        black_box(event.validate()).unwrap();
    });
    measure("no-op dispatch", || {
        black_box(noop.emit(&event)).unwrap();
    });
    let disabled = LogTrace::new(TracingEventHook::new("bench", |_| {
        Some(EventPolicy::new(
            EventLevel::Trace,
            "Test",
            &["state", "count"],
        ))
    }));
    ::tracing::subscriber::with_default(tracing_subscriber::registry(), || {
        measure("tracing without output layer", || {
            black_box(disabled.emit(&event)).unwrap();
        });
    });
    let json = LogTrace::new(JsonLinesHook::new("bench", io::sink(), |_| {
        Some(EventPolicy::new(
            EventLevel::Info,
            "Test",
            &["state", "count"],
        ))
    }));
    measure("structured JSON to sink", || {
        black_box(json.emit(&event)).unwrap();
    });
    #[cfg(feature = "masking")]
    {
        use product_os_log_trace::masking::{MaskAction, MaskRule, MaskingPolicy};
        let pass = MaskingPolicy::default();
        let mask = MaskingPolicy::new(vec![MaskRule::new(
            r"token=([A-Za-z0-9]+)",
            None,
            1,
            MaskAction::Partial {
                keep_start: 1,
                keep_end: 2,
                mask: '*',
            },
        )
        .unwrap()])
        .unwrap();
        let message = "connection failed for token=abcdef123456";
        measure("masking disabled", || {
            black_box(pass.apply("message", black_box(message)));
        });
        measure("masking enabled", || {
            black_box(mask.apply("message", black_box(message)));
        });
    }
}
