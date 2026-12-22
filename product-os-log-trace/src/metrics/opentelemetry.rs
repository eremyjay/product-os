//! Export validated observations through a host-provided OpenTelemetry meter.

use super::{Metric, MetricDescriptor, MetricHook, MetricKind, MetricValue};
use crate::{EmitError, FieldValue};
use opentelemetry::metrics::{Counter, Gauge, Histogram, Meter};
use opentelemetry::KeyValue;
use std::collections::BTreeMap;
use std::sync::Mutex;

enum Instrument {
    Counter(Counter<u64>),
    Cumulative(
        Counter<u64>,
        BTreeMap<Vec<(&'static str, &'static str)>, u64>,
    ),
    Gauge(Gauge<f64>),
    Histogram(Histogram<f64>),
}

struct Entry {
    descriptor: &'static MetricDescriptor,
    instrument: Instrument,
}

/// Host-owned instrument registry. The host installs its own meter provider.
///
/// Cumulative counters are converted to increments per dimension set. A
/// decrease is treated as a reset. Use a separate hook for independent
/// sources that share a metric name and dimension set.
pub struct OpenTelemetryMetricHook {
    meter: Meter,
    instruments: Mutex<BTreeMap<&'static str, Entry>>,
}

impl OpenTelemetryMetricHook {
    /// Create a registry for the supplied meter.
    pub fn new(meter: Meter) -> Self {
        Self {
            meter,
            instruments: Mutex::new(BTreeMap::new()),
        }
    }

    fn instrument(&self, descriptor: &'static MetricDescriptor) -> Instrument {
        let name = descriptor.name;
        let unit = descriptor.unit.as_str();
        let description = descriptor.description;
        match descriptor.kind {
            MetricKind::Counter => Instrument::Counter(
                self.meter
                    .u64_counter(name)
                    .with_unit(unit)
                    .with_description(description)
                    .build(),
            ),
            MetricKind::CumulativeCounter => Instrument::Cumulative(
                self.meter
                    .u64_counter(name)
                    .with_unit(unit)
                    .with_description(description)
                    .build(),
                BTreeMap::new(),
            ),
            MetricKind::Gauge => Instrument::Gauge(
                self.meter
                    .f64_gauge(name)
                    .with_unit(unit)
                    .with_description(description)
                    .build(),
            ),
            MetricKind::Histogram => Instrument::Histogram(
                self.meter
                    .f64_histogram(name)
                    .with_unit(unit)
                    .with_description(description)
                    .build(),
            ),
        }
    }
}

impl MetricHook for OpenTelemetryMetricHook {
    fn record(&self, metric: &Metric<'_>) -> Result<(), EmitError> {
        metric.validate().map_err(|_| EmitError)?;
        let mut attributes = Vec::with_capacity(metric.fields.len());
        let mut dimensions = Vec::with_capacity(metric.fields.len());
        for field in metric.fields {
            match field.value {
                FieldValue::Code(value) => {
                    attributes.push(KeyValue::new(field.key, value));
                    dimensions.push((field.key, value));
                }
                FieldValue::Bool(value) => {
                    attributes.push(KeyValue::new(field.key, value));
                    dimensions.push((field.key, if value { "true" } else { "false" }));
                }
                _ => return Err(EmitError),
            }
        }
        dimensions.sort_unstable();
        let mut instruments = self.instruments.lock().map_err(|_| EmitError)?;
        let entry = instruments
            .entry(metric.descriptor.name)
            .or_insert_with(|| Entry {
                descriptor: metric.descriptor,
                instrument: self.instrument(metric.descriptor),
            });
        if entry.descriptor != metric.descriptor {
            return Err(EmitError);
        }
        match (&mut entry.instrument, metric.value) {
            (Instrument::Counter(counter), MetricValue::Counter(value)) => {
                counter.add(value, &attributes)
            }
            (Instrument::Cumulative(counter, previous), MetricValue::CumulativeCounter(value)) => {
                let last = previous.insert(dimensions, value);
                let delta = last
                    .and_then(|last| value.checked_sub(last))
                    .unwrap_or(value);
                counter.add(delta, &attributes);
            }
            (Instrument::Gauge(gauge), MetricValue::Gauge(value)) => {
                gauge.record(value.value(), &attributes)
            }
            (Instrument::Histogram(histogram), MetricValue::Histogram(value)) => {
                histogram.record(value.value(), &attributes)
            }
            _ => return Err(EmitError),
        }
        Ok(())
    }
}
