//! Backend-independent, unit-checked metric observations.

use crate::{Measurement, MeasurementUnit};

/// Aggregation expected from a metric consumer.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MetricKind {
    /// A monotonically increasing count of events.
    Counter,
    /// An absolute, monotonically increasing value reported by a probe.
    CumulativeCounter,
    /// A point-in-time value.
    Gauge,
    /// A distribution of observations.
    Histogram,
}

/// Stable metric name, unit and aggregation contract.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct MetricDescriptor {
    /// Low-cardinality metric name.
    pub name: &'static str,
    /// Unit used for each observation.
    pub unit: MeasurementUnit,
    /// Expected aggregation.
    pub kind: MetricKind,
    /// Meaning of the measurement.
    pub description: &'static str,
    /// Approved low-cardinality dimensions.
    pub fields: &'static [crate::FieldDescriptor],
}

/// A metric observation. Counters use integer increments without precision loss.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MetricValue {
    /// Add this amount to a counter.
    Counter(u64),
    /// Report the current absolute value of a monotonic counter.
    CumulativeCounter(u64),
    /// Record a gauge value.
    Gauge(Measurement),
    /// Record one histogram observation.
    Histogram(Measurement),
}

/// A validated metric observation passed to the host.
#[derive(Clone, Copy, Debug)]
pub struct Metric<'a> {
    /// Producer-owned descriptor.
    pub descriptor: &'static MetricDescriptor,
    /// Observation in the descriptor's unit.
    pub value: MetricValue,
    /// Optional low-cardinality categorical attributes.
    pub fields: &'a [crate::EventField<'a>],
}

/// A rejected metric or failed host delivery.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MetricError {
    /// The value does not match the declared aggregation.
    Kind,
    /// The observation uses a different unit.
    Unit,
    /// An attribute does not match its schema.
    Schema(crate::SchemaError),
    /// The host did not accept the observation.
    HookFailed,
}

impl Metric<'_> {
    /// Validate aggregation, units and attributes.
    pub fn validate(&self) -> Result<(), MetricError> {
        let (kind, unit) = match self.value {
            MetricValue::Counter(_) => (MetricKind::Counter, self.descriptor.unit),
            MetricValue::CumulativeCounter(_) => {
                (MetricKind::CumulativeCounter, self.descriptor.unit)
            }
            MetricValue::Gauge(value) => (MetricKind::Gauge, value.unit()),
            MetricValue::Histogram(value) => (MetricKind::Histogram, value.unit()),
        };
        if kind != self.descriptor.kind {
            return Err(MetricError::Kind);
        }
        if unit != self.descriptor.unit {
            return Err(MetricError::Unit);
        }
        // Metric dimensions are limited to bounded categories and booleans.
        if self.descriptor.fields.iter().any(|f| {
            !matches!(f.kind, crate::FieldKind::Bool | crate::FieldKind::Code)
                || (f.kind == crate::FieldKind::Code && f.allowed_codes.is_empty())
        }) {
            return Err(MetricError::Schema(crate::SchemaError::InvalidValueKind));
        }
        static CODE: crate::EventCode = crate::EventCode::new("product_os.metric.attributes");
        // Validate using the same required, duplicate and categorical rules as events.
        let descriptor = crate::EventDescriptor::new(
            CODE,
            "Metric attributes",
            "At observation",
            self.descriptor.fields,
        );
        // Event validation requires a static descriptor. Validate fields directly here.
        for (index, field) in self.fields.iter().enumerate() {
            let allowed = descriptor
                .fields
                .iter()
                .find(|f| f.key == field.key)
                .ok_or(MetricError::Schema(crate::SchemaError::UnknownField))?;
            if self.fields[..index].iter().any(|f| f.key == field.key) {
                return Err(MetricError::Schema(crate::SchemaError::DuplicateField));
            }
            if field.value.kind() != allowed.kind {
                return Err(MetricError::Schema(crate::SchemaError::InvalidValueKind));
            }
            if let crate::FieldValue::Code(value) = field.value {
                if !allowed.allowed_codes.contains(&value) {
                    return Err(MetricError::Schema(crate::SchemaError::InvalidCodeValue));
                }
            }
        }
        if descriptor
            .fields
            .iter()
            .any(|f| f.required && !self.fields.iter().any(|v| v.key == f.key))
        {
            return Err(MetricError::Schema(
                crate::SchemaError::MissingRequiredField,
            ));
        }
        Ok(())
    }
}

/// Host-owned metric consumer. Implementations choose aggregation and export.
pub trait MetricHook: Send + Sync + 'static {
    /// Accept one validated observation.
    fn record(&self, metric: &Metric<'_>) -> Result<(), crate::EmitError>;
}

/// Explicit metric consumer handle.
#[derive(Clone)]
pub struct MetricTrace {
    hook: MetricHookHandle,
}

impl core::fmt::Debug for MetricTrace {
    fn fmt(&self, formatter: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        formatter.write_str("MetricTrace")
    }
}

#[derive(Clone)]
enum MetricHookHandle {
    Static(&'static dyn MetricHook),
    #[cfg(feature = "alloc")]
    Shared(alloc::sync::Arc<dyn MetricHook>),
}

impl MetricTrace {
    /// Use a host-owned static hook without allocating.
    pub const fn from_static(hook: &'static dyn MetricHook) -> Self {
        Self {
            hook: MetricHookHandle::Static(hook),
        }
    }

    /// Use a host-owned shared hook.
    #[cfg(feature = "alloc")]
    pub fn new<H: MetricHook>(hook: H) -> Self {
        Self {
            hook: MetricHookHandle::Shared(alloc::sync::Arc::new(hook)),
        }
    }

    /// Validate and deliver an observation.
    pub fn record(&self, metric: &Metric<'_>) -> Result<(), MetricError> {
        metric.validate()?;
        let result = match &self.hook {
            MetricHookHandle::Static(hook) => hook.record(metric),
            #[cfg(feature = "alloc")]
            MetricHookHandle::Shared(hook) => hook.record(metric),
        };
        result.map_err(|_| MetricError::HookFailed)
    }
}

/// OpenTelemetry metrics adapter for a host-owned meter.
#[cfg(feature = "opentelemetry-metrics")]
pub mod opentelemetry;
