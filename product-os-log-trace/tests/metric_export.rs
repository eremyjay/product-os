#![cfg(feature = "opentelemetry-metrics")]

use ::opentelemetry::metrics::MeterProvider;
use opentelemetry_sdk::metrics::{
    data::{AggregatedMetrics, MetricData},
    InMemoryMetricExporter, SdkMeterProvider,
};
use product_os_log_trace::{
    metrics::{opentelemetry::OpenTelemetryMetricHook, *},
    EventField, FieldDescriptor, FieldValue, Measurement, MeasurementUnit,
};

#[test]
fn exports_units_histograms_and_cumulative_resets() {
    static COUNTER: MetricDescriptor = MetricDescriptor {
        name: "test.cpu.time",
        unit: MeasurementUnit::Custom("ns"),
        kind: MetricKind::CumulativeCounter,
        description: "CPU time",
        fields: &[FieldDescriptor::code_with_values("state", &["ready"], "State").required()],
    };
    static HISTOGRAM: MetricDescriptor = MetricDescriptor {
        name: "test.latency",
        unit: MeasurementUnit::Seconds,
        kind: MetricKind::Histogram,
        description: "Latency",
        fields: &[],
    };
    let exporter = InMemoryMetricExporter::default();
    let provider = SdkMeterProvider::builder()
        .with_periodic_exporter(exporter.clone())
        .build();
    let trace = MetricTrace::new(OpenTelemetryMetricHook::new(provider.meter("test")));
    let dimensions = [EventField::new("state", FieldValue::Code("ready"))];
    for value in [10, 15, 2, 5] {
        trace
            .record(&Metric {
                descriptor: &COUNTER,
                value: MetricValue::CumulativeCounter(value),
                fields: &dimensions,
            })
            .unwrap();
    }
    for value in [0.25, 0.75] {
        trace
            .record(&Metric {
                descriptor: &HISTOGRAM,
                value: MetricValue::Histogram(
                    Measurement::new(value, MeasurementUnit::Seconds).unwrap(),
                ),
                fields: &[],
            })
            .unwrap();
    }
    provider.force_flush().unwrap();
    let records = exporter.get_finished_metrics().unwrap();
    let metrics: Vec<_> = records
        .last()
        .unwrap()
        .scope_metrics()
        .flat_map(|scope| scope.metrics())
        .collect();
    let counter = metrics
        .iter()
        .find(|metric| metric.name() == "test.cpu.time")
        .unwrap();
    assert_eq!(counter.unit(), "ns");
    match counter.data() {
        AggregatedMetrics::U64(MetricData::Sum(sum)) => {
            assert_eq!(sum.data_points().next().unwrap().value(), 20)
        }
        other => panic!("unexpected counter {other:?}"),
    }
    let histogram = metrics
        .iter()
        .find(|metric| metric.name() == "test.latency")
        .unwrap();
    assert_eq!(histogram.unit(), "s");
    match histogram.data() {
        AggregatedMetrics::F64(MetricData::Histogram(histogram)) => {
            let point = histogram.data_points().next().unwrap();
            assert_eq!(point.count(), 2);
            assert_eq!(point.sum(), 1.0);
        }
        other => panic!("unexpected histogram {other:?}"),
    }
    provider.shutdown().unwrap();
}
