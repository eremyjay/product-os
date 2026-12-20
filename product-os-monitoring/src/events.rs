//! Numeric resource sample events suitable for a consumer metrics adapter.

use product_os_log_trace::{
    Event, EventCode, EventDescriptor, EventField, Explanation, FieldDescriptor, FieldValue,
    LogTrace,
};

const SAMPLE_FIELDS: &[FieldDescriptor] = &[
    FieldDescriptor::code(
        "resource",
        "Resource category, without process identifiers.",
    )
    .required(),
    FieldDescriptor::code("metric", "Metric name and unit category.").required(),
    FieldDescriptor::count("value", "Unsigned sample in the metric's stated unit.").required(),
];
const FAILURE_FIELDS: &[FieldDescriptor] = &[
    FieldDescriptor::code("resource", "Resource category.").required(),
    FieldDescriptor::code("reason", "Sample failure category.").required(),
    FieldDescriptor::explanation("explanation", "Reviewed cause and investigation guidance.")
        .required(),
    FieldDescriptor::code("stage", "Probe stage that failed.").required(),
    FieldDescriptor::count(
        "available_sample_count",
        "Valid numeric samples emitted before this failure.",
    )
    .required(),
];

/// Numeric resource sample. Consumers can route this event to a metrics sink.
pub const SAMPLE: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.monitoring.sample"),
    "Resource sample captured",
    "Emitted by explicit hook-aware sampling APIs after a successful measurement.",
    SAMPLE_FIELDS,
)
    .with_outcome(::product_os_log_trace::EventOutcome::Observed);

/// Resource sample could not be captured.
pub const SAMPLE_FAILED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.monitoring.sample.failed"),
    "Resource sample failed",
    "Emitted by explicit hook-aware sampling APIs when the operating system read fails.",
    FAILURE_FIELDS,
)
    .with_outcome(::product_os_log_trace::EventOutcome::Failed);

/// Emits one numeric resource sample.
pub fn emit_sample(log_trace: &LogTrace, resource: &'static str, metric: &'static str, value: u64) {
    let _ = log_trace.emit(&Event::new(
        &SAMPLE,
        &[
            EventField::new("resource", FieldValue::Code(resource)),
            EventField::new("metric", FieldValue::Code(metric)),
            EventField::new("value", FieldValue::Count(value)),
        ],
    ));
}

/// A probe produced some valid measurements but could not complete the sample.
/// Consumers should use Warn for this outcome and Debug/Trace for numeric samples.
pub const SAMPLE_PARTIAL: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.monitoring.sample.partial"),
    "Resource sample incomplete",
    "Valid measurements were emitted, but a dependent probe failed. Missing metrics must not be interpreted as zero.",
    FAILURE_FIELDS,
)
    .with_outcome(::product_os_log_trace::EventOutcome::Degraded);

/// Emits a categorized failure with reviewed guidance and an unspecified probe stage.
pub fn emit_failed(log_trace: &LogTrace, resource: &'static str, reason: &'static str) {
    let explanation = match reason {
        "not_found" => "The process was unavailable at sampling time. It may have exited between selection and the probe.",
        "read_error" => "The operating system probe could not be read. Check probe availability and process access permissions.",
        "memory_read_error" => "System memory information could not be read. Check platform probe support and access permissions.",
        _ => "The resource sample failed. Inspect the caller's typed result for the failing probe.",
    };
    emit_probe_failure(log_trace, resource, "probe", reason, explanation, 0);
}

/// Emits reviewed probe details without formatting raw OS errors or process IDs.
pub(crate) fn emit_probe_failure(
    log_trace: &LogTrace,
    resource: &'static str,
    stage: &'static str,
    reason: &'static str,
    explanation: &'static str,
    available_sample_count: u64,
) {
    let explanation = Explanation::from_reviewed(explanation).expect("reviewed probe explanation");
    let descriptor = if available_sample_count == 0 {
        &SAMPLE_FAILED
    } else {
        &SAMPLE_PARTIAL
    };
    let _ = log_trace.emit(&Event::new(
        descriptor,
        &[
            EventField::new("resource", FieldValue::Code(resource)),
            EventField::new("reason", FieldValue::Code(reason)),
            EventField::new("explanation", FieldValue::Explanation(explanation)),
            EventField::new("stage", FieldValue::Code(stage)),
            EventField::new(
                "available_sample_count",
                FieldValue::Count(available_sample_count),
            ),
        ],
    ));
}

/// Complete producer descriptor manifest for consumer policy coverage.
pub const ALL: &[&EventDescriptor] = &[&SAMPLE, &SAMPLE_FAILED, &SAMPLE_PARTIAL];
