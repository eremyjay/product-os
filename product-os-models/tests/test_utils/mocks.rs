//! Mock implementations for testing.
//!
//! Provides mock loggers, stores, and adapters for use in both
//! Tier 1 (fast, in-memory) and Tier 2 (integration) tests.

use std::collections::HashMap;
use std::sync::Mutex;

use product_os_models::core::traits::MetricLogger;

/// A test metric logger that records all logged data for later assertion.
///
/// Thread-safe via internal `Mutex`.
///
/// # Example
///
/// ```rust,ignore
/// let logger = RecordingLogger::new();
/// logger.log_metric("loss", 0.5, 1);
/// assert_eq!(logger.metrics()[0], ("loss".to_string(), 0.5, 1));
/// ```
pub struct RecordingLogger {
    /// `(metric_name, value, step)` triples.
    metrics: Mutex<Vec<(String, f64, usize)>>,
    /// `(epoch, metrics_map)` pairs from `log_epoch`.
    epochs: Mutex<Vec<(usize, HashMap<String, f64>)>>,
    /// Free-form messages from `log_message`.
    messages: Mutex<Vec<String>>,
}

impl RecordingLogger {
    pub fn new() -> Self {
        Self {
            metrics: Mutex::new(Vec::new()),
            epochs: Mutex::new(Vec::new()),
            messages: Mutex::new(Vec::new()),
        }
    }

    /// Return all logged metrics as `(name, value, step)`.
    pub fn metrics(&self) -> Vec<(String, f64, usize)> {
        self.metrics.lock().unwrap().clone()
    }

    /// Return all logged epoch records.
    pub fn epochs(&self) -> Vec<(usize, HashMap<String, f64>)> {
        self.epochs.lock().unwrap().clone()
    }

    /// Return all logged messages.
    pub fn messages(&self) -> Vec<String> {
        self.messages.lock().unwrap().clone()
    }

    /// Get the last logged value for a given metric name.
    pub fn last_metric(&self, name: &str) -> Option<f64> {
        self.metrics
            .lock()
            .unwrap()
            .iter()
            .rev()
            .find(|(n, _, _)| n == name)
            .map(|(_, v, _)| *v)
    }

    /// Return all values for a given metric name, in order.
    pub fn metric_series(&self, name: &str) -> Vec<f64> {
        self.metrics
            .lock()
            .unwrap()
            .iter()
            .filter(|(n, _, _)| n == name)
            .map(|(_, v, _)| *v)
            .collect()
    }
}

impl MetricLogger for RecordingLogger {
    fn log_metric(&self, name: &str, value: f64, step: usize) {
        self.metrics
            .lock()
            .unwrap()
            .push((name.to_string(), value, step));
    }

    fn log_epoch(&self, epoch: usize, metrics: &HashMap<String, f64>) {
        self.epochs.lock().unwrap().push((epoch, metrics.clone()));
    }

    fn log_message(&self, message: &str) {
        self.messages.lock().unwrap().push(message.to_string());
    }
}

/// A simple no-op logger that discards all metrics and messages.
///
/// Useful when you need a `&dyn MetricLogger` but don't care about the output.
pub struct NoopLogger;

impl MetricLogger for NoopLogger {
    fn log_metric(&self, _name: &str, _value: f64, _step: usize) {}
    fn log_epoch(&self, _epoch: usize, _metrics: &HashMap<String, f64>) {}
    fn log_message(&self, _message: &str) {}
}
