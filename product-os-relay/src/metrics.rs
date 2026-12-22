//! In-process relay operational metrics.

use std::collections::BTreeMap;
use std::sync::Mutex;
use product_os_log_trace::{metrics::{Metric, MetricDescriptor, MetricKind, MetricTrace, MetricValue}, Measurement, MeasurementUnit};

static ASSIGNMENT_LATENCY: MetricDescriptor = MetricDescriptor {
    name: "product_os.relay.assignment.duration",
    unit: MeasurementUnit::Seconds,
    kind: MetricKind::Histogram,
    description: "Time to successfully assign a relay request.",
    fields: &[],
};

#[cfg(test)]
mod metric_export_tests {
    use super::*;
    use product_os_log_trace::{metrics::MetricHook, EmitError};

    struct Capture(Mutex<Vec<f64>>);
    static CAPTURE: Capture = Capture(Mutex::new(Vec::new()));
    impl MetricHook for Capture {
        fn record(&self, metric: &Metric<'_>) -> Result<(), EmitError> {
            assert_eq!(metric.descriptor, &ASSIGNMENT_LATENCY);
            if let MetricValue::Histogram(value) = metric.value {
                self.0.lock().unwrap().push(value.value());
            } else {
                panic!("expected histogram");
            }
            Ok(())
        }
    }

    #[test]
    fn exports_each_assignment_latency_in_seconds() {
        let metrics = RelayMetrics::default().with_metric_trace(MetricTrace::from_static(&CAPTURE));
        metrics.assignment(250);
        metrics.assignment(1250);
        assert_eq!(*CAPTURE.0.lock().unwrap(), [0.25, 1.25]);
        assert_eq!(metrics.snapshot().assignments, 2);
    }
}

/// Counters and gauges exported by a relay host.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct RelayMetricsSnapshot {
    /// Clients selectable for new work.
    pub online_clients: u64,
    /// Clients finishing existing work but not accepting new work.
    pub draining_clients: u64,
    /// Sum of successful assignment latency in milliseconds.
    pub assignment_latency_ms: u64,
    /// Number of successful assignments contributing to latency.
    pub assignments: u64,
    /// Transferred bytes keyed by `request` or `response`.
    pub transfer_bytes: BTreeMap<String, u64>,
    /// Retry attempts.
    pub retries: u64,
    /// Failures keyed by stable relay error code.
    pub failures: BTreeMap<String, u64>,
    /// Policy denials.
    pub policy_denials: u64,
    /// Capture bytes currently retained, keyed internally by tenant/test-run
    /// scope. Prometheus rendering aggregates this map so a shared scrape
    /// endpoint cannot enumerate tenant identifiers.
    pub capture_bytes: BTreeMap<String, u64>,
    /// Established direct peer tunnels by their selected transport path.
    /// Only the stable labels `direct` and `turn` are emitted.
    pub direct_tunnel_paths: BTreeMap<String, u64>,
    /// Browser sessions created through the hosted browser-control gateway.
    pub browser_sessions_created: u64,
    /// Browser sessions closed through the hosted browser-control gateway.
    pub browser_sessions_closed: u64,
    /// Active single-tab takeover leases across this gateway process.
    pub active_browser_takeovers: u64,
    /// Configured maximum number of active single-tab takeover leases.
    pub browser_takeover_capacity: u64,
    /// Total takeover leases issued by this process.
    pub browser_takeovers_started: u64,
    /// Takeover leases ended through release or revocation.
    pub browser_takeovers_ended: u64,
    /// Takeover leases reaped after expiry.
    pub browser_takeovers_expired: u64,
    /// Takeover requests rejected because the configured capacity was full.
    pub browser_takeover_capacity_rejections: u64,
}

/// Thread-safe metrics recorder with no external metrics-system dependency.
#[derive(Default)]
pub struct RelayMetrics {
    inner: Mutex<RelayMetricsSnapshot>,
    metric_trace: Option<MetricTrace>,
}

impl RelayMetrics {
    /// Export individual assignment latencies to a host-owned metrics sink.
    pub fn with_metric_trace(mut self, trace: MetricTrace) -> Self {
        self.metric_trace = Some(trace);
        self
    }
    /// Replaces the client state gauges.
    pub fn set_clients(&self, online: u64, draining: u64) {
        if let Ok(mut metrics) = self.inner.lock() {
            metrics.online_clients = online;
            metrics.draining_clients = draining;
        }
    }
    /// Records one successful assignment.
    pub fn assignment(&self, latency_ms: u64) {
        if let Ok(mut metrics) = self.inner.lock() {
            metrics.assignments += 1;
            metrics.assignment_latency_ms =
                metrics.assignment_latency_ms.saturating_add(latency_ms);
        }
        if let Some(trace) = &self.metric_trace {
            if let Some(value) = Measurement::new(latency_ms as f64 / 1000.0, MeasurementUnit::Seconds) {
                let _ = trace.record(&Metric {
                    descriptor: &ASSIGNMENT_LATENCY,
                    value: MetricValue::Histogram(value),
                    fields: &[],
                });
            }
        }
    }
    /// Records bytes transferred in one direction.
    pub fn transfer(&self, direction: &str, bytes: u64) {
        if let Ok(mut metrics) = self.inner.lock() {
            *metrics.transfer_bytes.entry(direction.into()).or_default() = metrics
                .transfer_bytes
                .get(direction)
                .copied()
                .unwrap_or(0)
                .saturating_add(bytes);
        }
    }
    /// Records a retry attempt.
    pub fn retry(&self) {
        if let Ok(mut metrics) = self.inner.lock() {
            metrics.retries += 1;
        }
    }
    /// Records a failure, including policy denials separately.
    pub fn failure(&self, code: crate::RelayErrorCode) {
        if let Ok(mut metrics) = self.inner.lock() {
            let name = format!("{code:?}").to_ascii_lowercase();
            *metrics.failures.entry(name).or_default() += 1;
            if code == crate::RelayErrorCode::PolicyDenied {
                metrics.policy_denials += 1;
            }
        }
    }
    /// Sets retained capture bytes for a scope.
    pub fn set_capture_bytes(&self, scope: impl Into<String>, bytes: u64) {
        if let Ok(mut metrics) = self.inner.lock() {
            metrics.capture_bytes.insert(scope.into(), bytes);
        }
    }
    /// Records the nominated path for a successfully opened direct tunnel.
    ///
    /// Older agents do not report a path, so an absent value is deliberately
    /// not counted rather than being guessed as a direct connection.
    pub fn direct_tunnel_opened_path(&self, path: Option<crate::direct::DirectCandidateKind>) {
        let label = match path {
            Some(crate::direct::DirectCandidateKind::TurnRelay) => "turn",
            Some(
                crate::direct::DirectCandidateKind::Host
                | crate::direct::DirectCandidateKind::ServerReflexive,
            ) => "direct",
            None => return,
        };
        if let Ok(mut metrics) = self.inner.lock() {
            *metrics.direct_tunnel_paths.entry(label.into()).or_default() += 1;
        }
    }
    /// Records a successfully created hosted browser session.
    pub fn browser_session_created(&self) {
        if let Ok(mut metrics) = self.inner.lock() {
            metrics.browser_sessions_created = metrics.browser_sessions_created.saturating_add(1);
        }
    }
    /// Records a successfully closed hosted browser session.
    pub fn browser_session_closed(&self) {
        if let Ok(mut metrics) = self.inner.lock() {
            metrics.browser_sessions_closed = metrics.browser_sessions_closed.saturating_add(1);
        }
    }
    /// Sets the configured process-local browser takeover lease capacity.
    pub fn set_browser_takeover_capacity(&self, capacity: u64) {
        if let Ok(mut metrics) = self.inner.lock() {
            metrics.browser_takeover_capacity = capacity;
        }
    }
    /// Records a newly issued single-tab browser takeover lease.
    pub fn browser_takeover_started(&self) {
        if let Ok(mut metrics) = self.inner.lock() {
            metrics.active_browser_takeovers = metrics.active_browser_takeovers.saturating_add(1);
            metrics.browser_takeovers_started = metrics.browser_takeovers_started.saturating_add(1);
        }
    }
    /// Records release or revocation of an active single-tab browser takeover lease.
    pub fn browser_takeover_ended(&self, expired: bool) {
        if let Ok(mut metrics) = self.inner.lock() {
            metrics.active_browser_takeovers = metrics.active_browser_takeovers.saturating_sub(1);
            metrics.browser_takeovers_ended = metrics.browser_takeovers_ended.saturating_add(1);
            if expired {
                metrics.browser_takeovers_expired =
                    metrics.browser_takeovers_expired.saturating_add(1);
            }
        }
    }
    /// Records a takeover rejected because no gateway lease capacity was available.
    pub fn browser_takeover_capacity_rejected(&self) {
        if let Ok(mut metrics) = self.inner.lock() {
            metrics.browser_takeover_capacity_rejections = metrics
                .browser_takeover_capacity_rejections
                .saturating_add(1);
        }
    }
    /// Returns a consistent snapshot.
    pub fn snapshot(&self) -> RelayMetricsSnapshot {
        self.inner.lock().map(|v| v.clone()).unwrap_or_default()
    }
    /// Renders the in-process metrics using the Prometheus text exposition format.
    ///
    /// Hosts may return this string from an authenticated or separately rate-limited metrics
    /// endpoint without coupling relay routing to a specific telemetry SDK.
    pub fn prometheus(&self) -> String {
        let snapshot = self.snapshot();
        let mut output = String::from(
            "# TYPE product_os_relay_online_clients gauge\nproduct_os_relay_online_clients ",
        );
        output.push_str(&snapshot.online_clients.to_string());
        output.push_str(
            "\n# TYPE product_os_relay_draining_clients gauge\nproduct_os_relay_draining_clients ",
        );
        output.push_str(&snapshot.draining_clients.to_string());
        output.push_str("\n# TYPE product_os_relay_assignments_total counter\nproduct_os_relay_assignments_total ");
        output.push_str(&snapshot.assignments.to_string());
        output.push_str("\n# TYPE product_os_relay_assignment_latency_milliseconds_total counter\nproduct_os_relay_assignment_latency_milliseconds_total ");
        output.push_str(&snapshot.assignment_latency_ms.to_string());
        for (direction, bytes) in snapshot.transfer_bytes {
            output.push_str("\nproduct_os_relay_transfer_bytes_total{direction=\"");
            output.push_str(&prometheus_label(&direction));
            output.push_str("\"} ");
            output.push_str(&bytes.to_string());
        }
        output.push_str("\nproduct_os_relay_retries_total ");
        output.push_str(&snapshot.retries.to_string());
        output.push_str("\nproduct_os_relay_policy_denials_total ");
        output.push_str(&snapshot.policy_denials.to_string());
        for (code, count) in snapshot.failures {
            output.push_str("\nproduct_os_relay_failures_total{code=\"");
            output.push_str(&prometheus_label(&code));
            output.push_str("\"} ");
            output.push_str(&count.to_string());
        }
        for (path, count) in snapshot.direct_tunnel_paths {
            output.push_str("\nproduct_os_relay_direct_tunnel_paths_total{path=\"");
            output.push_str(&prometheus_label(&path));
            output.push_str("\"} ");
            output.push_str(&count.to_string());
        }
        let capture_bytes: u64 = snapshot.capture_bytes.into_values().sum();
        output.push_str("\nproduct_os_relay_capture_bytes ");
        output.push_str(&capture_bytes.to_string());
        output.push_str("\n# TYPE product_os_browser_sessions_created_total counter\nproduct_os_browser_sessions_created_total ");
        output.push_str(&snapshot.browser_sessions_created.to_string());
        output.push_str("\n# TYPE product_os_browser_sessions_closed_total counter\nproduct_os_browser_sessions_closed_total ");
        output.push_str(&snapshot.browser_sessions_closed.to_string());
        output.push_str("\n# TYPE product_os_browser_active_takeovers gauge\nproduct_os_browser_active_takeovers ");
        output.push_str(&snapshot.active_browser_takeovers.to_string());
        output.push_str("\n# TYPE product_os_browser_takeover_capacity gauge\nproduct_os_browser_takeover_capacity ");
        output.push_str(&snapshot.browser_takeover_capacity.to_string());
        output.push_str("\n# TYPE product_os_browser_takeovers_started_total counter\nproduct_os_browser_takeovers_started_total ");
        output.push_str(&snapshot.browser_takeovers_started.to_string());
        output.push_str("\n# TYPE product_os_browser_takeovers_ended_total counter\nproduct_os_browser_takeovers_ended_total ");
        output.push_str(&snapshot.browser_takeovers_ended.to_string());
        output.push_str("\n# TYPE product_os_browser_takeovers_expired_total counter\nproduct_os_browser_takeovers_expired_total ");
        output.push_str(&snapshot.browser_takeovers_expired.to_string());
        output.push_str("\n# TYPE product_os_browser_takeover_capacity_rejections_total counter\nproduct_os_browser_takeover_capacity_rejections_total ");
        output.push_str(&snapshot.browser_takeover_capacity_rejections.to_string());
        output.push('\n');
        output
    }
}

fn prometheus_label(value: &str) -> String {
    value
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('\n', "\\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_prometheus_with_escaped_labels_without_scope_disclosure() {
        let metrics = RelayMetrics::default();
        metrics.set_clients(2, 1);
        metrics.transfer("response", 7);
        metrics.failure(crate::RelayErrorCode::PolicyDenied);
        metrics.direct_tunnel_opened_path(Some(crate::direct::DirectCandidateKind::TurnRelay));
        metrics.set_capture_bytes("tenant\"one", 3);
        metrics.browser_session_created();
        metrics.set_browser_takeover_capacity(3);
        metrics.browser_takeover_started();
        metrics.browser_takeover_ended(true);
        let output = metrics.prometheus();
        assert!(output.contains("product_os_relay_online_clients 2"));
        assert!(output.contains("direction=\"response\""));
        assert!(output.contains("product_os_relay_capture_bytes 3"));
        assert!(output.contains("product_os_relay_direct_tunnel_paths_total{path=\"turn\"} 1"));
        assert!(!output.contains("tenant"));
        assert!(output.contains("product_os_browser_sessions_created_total 1"));
        assert!(output.contains("product_os_browser_active_takeovers 0"));
        assert!(output.contains("product_os_browser_takeover_capacity 3"));
        assert!(output.contains("product_os_browser_takeovers_expired_total 1"));
    }
}
