//! Runtime gauges for live workers and connection tasks.

use product_os_log_trace::{
    metrics::{Metric, MetricDescriptor, MetricKind, MetricTrace, MetricValue},
    Measurement, MeasurementUnit,
};
use std::sync::{Arc, Mutex};

static WORKERS: MetricDescriptor = MetricDescriptor {
    name: "product_os.runtime.workers",
    unit: MeasurementUnit::Custom("{worker}"),
    kind: MetricKind::Gauge,
    description: "Workers with an initialized listener.",
    fields: &[],
};
static CONNECTIONS: MetricDescriptor = MetricDescriptor {
    name: "product_os.runtime.connections",
    unit: MeasurementUnit::Custom("{connection}"),
    kind: MetricKind::Gauge,
    description: "Active connection handler tasks.",
    fields: &[],
};

pub(super) struct RuntimeMetrics {
    trace: Option<MetricTrace>,
    counts: Mutex<(usize, usize)>,
}

impl RuntimeMetrics {
    pub(super) fn new(trace: Option<MetricTrace>) -> Arc<Self> {
        Arc::new(Self {
            trace,
            counts: Mutex::new((0, 0)),
        })
    }

    pub(super) fn worker(self: &Arc<Self>) -> Option<Active> {
        self.enter(true)
    }
    pub(super) fn connection(self: &Arc<Self>) -> Option<Active> {
        self.enter(false)
    }

    fn enter(self: &Arc<Self>, worker: bool) -> Option<Active> {
        self.trace.as_ref()?;
        let active = Active {
            metrics: self.clone(),
            worker,
        };
        active.change(true);
        Some(active)
    }
}

pub(super) struct Active {
    metrics: Arc<RuntimeMetrics>,
    worker: bool,
}

impl Active {
    fn change(&self, entering: bool) {
        // Serialize updates and publication so concurrent workers cannot publish stale gauges.
        let mut counts = self
            .metrics
            .counts
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let (counter, descriptor) = if self.worker {
            (&mut counts.0, &WORKERS)
        } else {
            (&mut counts.1, &CONNECTIONS)
        };
        *counter = if entering {
            counter.saturating_add(1)
        } else {
            counter.saturating_sub(1)
        };
        let count = *counter;
        if let Some(trace) = &self.metrics.trace {
            if let Some(value) = Measurement::new(count as f64, descriptor.unit) {
                let _ = trace.record(&Metric {
                    descriptor,
                    value: MetricValue::Gauge(value),
                    fields: &[],
                });
            }
        }
    }
}

impl Drop for Active {
    fn drop(&mut self) {
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| self.change(false)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use product_os_log_trace::{metrics::MetricHook, EmitError};

    struct Capture(Mutex<Vec<(&'static str, f64)>>);
    static CAPTURE: Capture = Capture(Mutex::new(Vec::new()));
    impl MetricHook for Capture {
        fn record(&self, metric: &Metric<'_>) -> Result<(), EmitError> {
            if let MetricValue::Gauge(value) = metric.value {
                self.0
                    .lock()
                    .unwrap()
                    .push((metric.descriptor.name, value.value()));
            }
            Ok(())
        }
    }

    #[test]
    fn gauges_return_to_zero_when_guards_drop() {
        let metrics = RuntimeMetrics::new(Some(MetricTrace::from_static(&CAPTURE)));
        let worker = metrics.worker();
        let connection = metrics.connection();
        drop(connection);
        drop(worker);
        assert_eq!(
            *CAPTURE.0.lock().unwrap(),
            [
                (WORKERS.name, 1.0),
                (CONNECTIONS.name, 1.0),
                (CONNECTIONS.name, 0.0),
                (WORKERS.name, 0.0)
            ]
        );
    }
}
