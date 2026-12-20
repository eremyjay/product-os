//! Transition reporting for the controller's periodic process sampler.
//!
//! Thresholds use thousandths of a percent. Sampling remains controlled by the
//! configured monitor schedule. Freshness is evaluated at each sampling pass.

use std::time::{Duration, Instant};

use product_os_log_trace::LogTrace;
use product_os_monitoring::ProcessStats;

use crate::events;

/// A high-water threshold with a lower recovery point to prevent flapping.
#[derive(Clone, Copy, Debug)]
pub struct Threshold {
    enter_milli: u64,
    recover_milli: u64,
}

impl Threshold {
    /// Create a threshold in thousandths of a percent.
    pub fn new(enter_milli: u64, recover_milli: u64) -> Result<Self, &'static str> {
        if enter_milli == 0 || recover_milli >= enter_milli {
            return Err("recovery must be below a positive entry threshold");
        }
        Ok(Self {
            enter_milli,
            recover_milli,
        })
    }
}

/// Host-selected freshness and utilization thresholds.
#[derive(Clone, Copy, Debug)]
pub struct MonitorHealthPolicy {
    max_sample_age: Duration,
    cpu: Option<Threshold>,
    memory: Option<Threshold>,
}

impl MonitorHealthPolicy {
    /// Create a policy. Memory thresholds must be at most 100 percent.
    pub fn new(
        max_sample_age: Duration,
        cpu: Option<Threshold>,
        memory: Option<Threshold>,
    ) -> Result<Self, &'static str> {
        if max_sample_age.is_zero() {
            return Err("maximum sample age must be positive");
        }
        if memory.is_some_and(|threshold| threshold.enter_milli > 100_000) {
            return Err("memory threshold must be at most 100 percent");
        }
        Ok(Self {
            max_sample_age,
            cpu,
            memory,
        })
    }

    pub(crate) fn freshness_only(max_sample_age: Duration) -> Self {
        Self {
            max_sample_age: max_sample_age.max(Duration::from_millis(1)),
            cpu: None,
            memory: None,
        }
    }
}

pub(crate) struct MonitorHealth {
    policy: MonitorHealthPolicy,
    last_success_or_start: Instant,
    stale: bool,
    cpu_high: bool,
    memory_high: bool,
}

impl MonitorHealth {
    pub(crate) fn new(policy: MonitorHealthPolicy, now: Instant) -> Self {
        Self {
            policy,
            last_success_or_start: now,
            stale: false,
            cpu_high: false,
            memory_high: false,
        }
    }

    pub(crate) fn observe(
        &mut self,
        now: Instant,
        sample: Option<&ProcessStats>,
        trace: &LogTrace,
    ) {
        let Some(age) = now.checked_duration_since(self.last_success_or_start) else {
            return;
        };
        if age >= self.policy.max_sample_age && !self.stale {
            self.stale = true;
            transition(
                trace,
                false,
                "sample_stale",
                "freshness",
                "No successful process sample arrived within the configured maximum age.",
                Some(age),
            );
        }
        let Some(sample) = sample.filter(|sample| {
            sample.cpu_percent.is_finite()
                && sample.cpu_percent >= 0.0
                && sample.memory.percent.is_finite()
                && sample.memory.percent >= 0.0
        }) else {
            return;
        };
        if self.stale {
            self.stale = false;
            transition(
                trace,
                true,
                "sample_fresh",
                "freshness",
                "A successful process sample restored freshness.",
                Some(age),
            );
        }
        self.last_success_or_start = now;
        update_threshold(
            trace,
            self.policy.cpu,
            &mut self.cpu_high,
            (f64::from(sample.cpu_percent) * 1000.0) as u64,
            "cpu_percent",
        );
        update_threshold(
            trace,
            self.policy.memory,
            &mut self.memory_high,
            (f64::from(sample.memory.percent) * 1000.0) as u64,
            "memory_percent",
        );
    }
}

fn update_threshold(
    trace: &LogTrace,
    threshold: Option<Threshold>,
    high: &mut bool,
    value: u64,
    stage: &'static str,
) {
    let Some(threshold) = threshold else {
        return;
    };
    if !*high && value >= threshold.enter_milli {
        *high = true;
        let (reason, explanation) = match stage {
            "cpu_percent" => (
                "cpu_threshold_exceeded",
                "Average process CPU utilization crossed the configured high threshold.",
            ),
            _ => (
                "memory_threshold_exceeded",
                "Process memory utilization crossed the configured high threshold.",
            ),
        };
        transition(trace, false, reason, stage, explanation, None);
    } else if *high && value <= threshold.recover_milli {
        *high = false;
        let (reason, explanation) = match stage {
            "cpu_percent" => (
                "cpu_threshold_recovered",
                "Average process CPU utilization returned to or below the recovery threshold.",
            ),
            _ => (
                "memory_threshold_recovered",
                "Process memory utilization returned to or below the recovery threshold.",
            ),
        };
        transition(trace, true, reason, stage, explanation, None);
    }
}

fn transition(
    trace: &LogTrace,
    recovered: bool,
    reason: &'static str,
    stage: &'static str,
    explanation: &'static str,
    age: Option<Duration>,
) {
    let descriptor = if recovered {
        &events::OPERATION_COMPLETED
    } else {
        &events::OPERATION_DEGRADED
    };
    events::emit_operation_timed(
        trace,
        descriptor,
        "monitor_sample",
        if recovered { "completed" } else { "degraded" },
        reason,
        explanation,
        stage,
        None,
        age,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use product_os_log_trace::{EmitError, Event, EventHook, FieldValue};
    use product_os_monitoring::ProcessMemoryInfo;
    use std::{
        borrow::ToOwned,
        string::String,
        sync::{Arc, Mutex},
        vec::Vec,
    };

    #[derive(Clone, Default)]
    struct Capture(Arc<Mutex<Vec<(String, String, String)>>>);

    impl EventHook for Capture {
        fn emit(&self, event: &Event<'_>) -> Result<(), EmitError> {
            event.validate().unwrap();
            let code = event.descriptor.code.as_str().to_owned();
            let field = |key| {
                event
                    .fields
                    .iter()
                    .find_map(|field| match field.value {
                        FieldValue::Code(value) if field.key == key => Some(value.to_owned()),
                        _ => None,
                    })
                    .unwrap()
            };
            self.0
                .lock()
                .unwrap()
                .push((code, field("reason"), field("stage")));
            Ok(())
        }
    }

    fn sample(cpu: f32, memory: f32) -> ProcessStats {
        ProcessStats {
            pid: 123,
            cpu_percent: cpu,
            memory: ProcessMemoryInfo {
                vms: 0,
                rss: 0,
                percent: memory,
                rss_formatted: String::new(),
                vms_formatted: String::new(),
            },
        }
    }

    #[test]
    fn reports_staleness_thresholds_and_recovery_once() {
        let policy = MonitorHealthPolicy::new(
            Duration::from_secs(10),
            Some(Threshold::new(80_000, 60_000).unwrap()),
            Some(Threshold::new(90_000, 70_000).unwrap()),
        )
        .unwrap();
        let start = Instant::now();
        let mut health = MonitorHealth::new(policy, start);
        let capture = Capture::default();
        let trace = LogTrace::new(capture.clone());
        let at = |seconds| start + Duration::from_secs(seconds);
        health.observe(at(5), Some(&sample(20.0, 30.0)), &trace);
        health.observe(at(15), None, &trace);
        health.observe(at(16), None, &trace);
        health.observe(at(17), Some(&sample(85.0, 95.0)), &trace);
        health.observe(at(18), Some(&sample(75.0, 80.0)), &trace);
        health.observe(at(19), Some(&sample(60.0, 70.0)), &trace);
        health.observe(at(20), Some(&sample(60.0, 70.0)), &trace);
        health.observe(at(19), None, &trace);
        let events = capture.0.lock().unwrap();
        let reasons: Vec<_> = events
            .iter()
            .map(|(_, reason, _)| reason.as_str())
            .collect();
        assert_eq!(
            reasons,
            [
                "sample_stale",
                "sample_fresh",
                "cpu_threshold_exceeded",
                "memory_threshold_exceeded",
                "cpu_threshold_recovered",
                "memory_threshold_recovered",
            ]
        );
        assert!(events[0].0.ends_with("operation.degraded"));
        assert!(events[1].0.ends_with("operation.completed"));
        assert_eq!(events[2].2, "cpu_percent");
        assert_eq!(events[3].2, "memory_percent");
    }

    #[test]
    fn rejects_invalid_policy_and_keeps_unknown_samples_unknown() {
        assert!(Threshold::new(0, 0).is_err());
        assert!(Threshold::new(10, 10).is_err());
        assert!(MonitorHealthPolicy::new(Duration::ZERO, None, None).is_err());
        assert!(MonitorHealthPolicy::new(
            Duration::from_secs(1),
            None,
            Some(Threshold::new(100_001, 0).unwrap())
        )
        .is_err());
        let policy = MonitorHealthPolicy::new(
            Duration::from_secs(2),
            Some(Threshold::new(150_000, 100_000).unwrap()),
            None,
        )
        .unwrap();
        let start = Instant::now();
        let mut health = MonitorHealth::new(policy, start);
        let capture = Capture::default();
        let trace = LogTrace::new(capture.clone());
        health.observe(start, Some(&sample(f32::NAN, 0.0)), &trace);
        health.observe(start + Duration::from_secs(2), None, &trace);
        health.observe(
            start + Duration::from_secs(3),
            Some(&sample(160.0, 0.0)),
            &trace,
        );
        let events = capture.0.lock().unwrap();
        assert_eq!(events.len(), 3);
        assert_eq!(events[2].1, "cpu_threshold_exceeded");
    }

    #[test]
    fn transitions_reach_the_shared_host_policy() {
        use product_os_log_trace::tracing::{
            product_os_command_control_default_policy, TracingEventHook,
        };
        use std::io::{self, Write};
        use tracing_subscriber::util::SubscriberInitExt;

        struct Writer(Arc<Mutex<Vec<u8>>>);
        impl Write for Writer {
            fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
                self.0.lock().unwrap().extend_from_slice(bytes);
                Ok(bytes.len())
            }
            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }
        let output = Arc::new(Mutex::new(Vec::new()));
        let writer = output.clone();
        let _guard = tracing_subscriber::fmt()
            .with_max_level(tracing_subscriber::filter::LevelFilter::DEBUG)
            .with_ansi(false)
            .without_time()
            .with_writer(move || Writer(writer.clone()))
            .finish()
            .set_default();
        let (trace, counters) = LogTrace::new(TracingEventHook::new(
            "monitor_test",
            product_os_command_control_default_policy,
        ))
        .with_statistics();
        let policy = MonitorHealthPolicy::new(
            Duration::from_secs(5),
            Some(Threshold::new(80_000, 60_000).unwrap()),
            None,
        )
        .unwrap();
        let start = Instant::now();
        let mut health = MonitorHealth::new(policy, start);
        health.observe(start, Some(&sample(85.0, 0.0)), &trace);
        health.observe(start + Duration::from_secs(6), None, &trace);
        health.observe(
            start + Duration::from_secs(7),
            Some(&sample(50.0, 0.0)),
            &trace,
        );
        let text = String::from_utf8(output.lock().unwrap().clone()).unwrap();
        for reason in [
            "cpu_threshold_exceeded",
            "sample_stale",
            "sample_fresh",
            "cpu_threshold_recovered",
        ] {
            assert!(text.contains(reason), "{reason}: {text}");
        }
        assert_eq!(counters.snapshot().delivered, 4);
        assert_eq!(counters.snapshot().invalid_schema, 0);
        assert_eq!(counters.snapshot().hook_failed, 0);
    }
}
