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

/// Record a resource sample through the host's metrics pipeline when configured.
/// Metric delivery failures never change the probe result.
pub(crate) fn record_metric(
    trace: Option<&product_os_log_trace::metrics::MetricTrace>,
    name: &'static str,
    value: f64,
) {
    use product_os_log_trace::metrics::{Metric, MetricDescriptor, MetricKind, MetricValue};
    use product_os_log_trace::{Measurement, MeasurementUnit};
    const fn gauge(
        name: &'static str,
        unit: MeasurementUnit,
        description: &'static str,
    ) -> MetricDescriptor {
        MetricDescriptor {
            name,
            unit,
            kind: MetricKind::Gauge,
            description,
            fields: &[],
        }
    }
    static MEMORY: MetricDescriptor = gauge(
        "system.memory.used",
        MeasurementUnit::Bytes,
        "Used system memory",
    );
    static MEMORY_PERCENT: MetricDescriptor = gauge(
        "system.memory.used_percent",
        MeasurementUnit::Percent,
        "Used system memory percentage",
    );
    static RSS: MetricDescriptor = gauge(
        "process.memory.rss",
        MeasurementUnit::Bytes,
        "Resident process memory",
    );
    static RSS_PERCENT: MetricDescriptor = gauge(
        "process.memory.rss_percent",
        MeasurementUnit::Percent,
        "Resident memory as a percentage of system memory",
    );
    static CPU: MetricDescriptor = gauge(
        "process.cpu.percent",
        MeasurementUnit::Percent,
        "Average CPU usage since process start",
    );
    let Some(trace) = trace else {
        return;
    };
    let descriptor = match name {
        "system.memory.used" => &MEMORY,
        "system.memory.used_percent" => &MEMORY_PERCENT,
        "process.memory.rss" => &RSS,
        "process.memory.rss_percent" => &RSS_PERCENT,
        "process.cpu.percent" => &CPU,
        _ => return,
    };
    if let Some(value) = Measurement::new(value, descriptor.unit) {
        let _ = trace.record(&Metric {
            descriptor,
            value: MetricValue::Gauge(value),
            fields: &[],
        });
    }
}

pub(crate) fn record_cpu_time(
    trace: Option<&product_os_log_trace::metrics::MetricTrace>,
    nanos: u64,
) {
    use product_os_log_trace::metrics::{Metric, MetricDescriptor, MetricKind, MetricValue};
    use product_os_log_trace::MeasurementUnit;
    static CPU_TIME: MetricDescriptor = MetricDescriptor {
        name: "process.cpu.time",
        unit: MeasurementUnit::Custom("ns"),
        kind: MetricKind::CumulativeCounter,
        description: "Total user and system CPU time in nanoseconds",
        fields: &[],
    };
    if let Some(trace) = trace {
        let _ = trace.record(&Metric {
            descriptor: &CPU_TIME,
            value: MetricValue::CumulativeCounter(nanos),
            fields: &[],
        });
    }
}

#[cfg(test)]
mod observability_policy_contract {
    use super::*;
    use product_os_log_trace::tracing::{
        product_os_server_default_policy, validate_policy_coverage,
    };

    #[test]
    fn shared_policy_covers_compiled_descriptors() {
        for manifest in [ALL] {
            for descriptor in manifest {
                let suppressions = &[];
                let policy = product_os_server_default_policy(descriptor.code.as_str());
                let result = validate_policy_coverage(descriptor, policy, suppressions);
                assert!(result.is_ok(), "{}: {result:?}", descriptor.code.as_str());
            }
        }
    }
}
