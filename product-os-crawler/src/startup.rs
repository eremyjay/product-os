//! Startup observations describe returned calls, not operational readiness.
use product_os_log_trace::{Event, EventDescriptor, EventField, Explanation, FieldValue, LogTrace};
use std::time::Instant;

pub(crate) struct Startup {
    trace: LogTrace,
    started: Instant,
    stage: &'static str,
    discovered: bool,
    browsers: u64,
    attempted: u64,
    returned: u64,
    failed: u64,
    lock_timeouts: u64,
    index: Option<u64>,
    finished: bool,
}
impl Startup {
    pub(crate) fn new(trace: LogTrace) -> Self {
        Self {
            trace,
            started: Instant::now(),
            stage: "seeder_lock",
            discovered: false,
            browsers: 0,
            attempted: 0,
            returned: 0,
            failed: 0,
            lock_timeouts: 0,
            index: None,
            finished: false,
        }
    }
    pub(crate) fn begin(&mut self, stage: &'static str) {
        self.stage = stage;
        self.emit(&crate::events::STARTUP_PROGRESS, "stage_started", "started",
            "The initialization stage was entered. This does not confirm that its lock or dependency is available, or that a browser/proxy is ready.", None);
    }
    pub(crate) fn discovered(&mut self, count: usize) {
        self.discovered = true;
        self.browsers = count as u64;
    }
    pub(crate) fn browser_lock(&mut self, index: usize) {
        self.index = Some(index as u64);
        self.begin("browser_lock");
    }
    pub(crate) fn browser_lock_timeout(&mut self) {
        self.lock_timeouts += 1;
        self.emit(&crate::events::STARTUP_DEGRADED, "browser_lock_timeout", "continued",
            "The browser lock was not acquired within ten seconds. Initialization skips this browser and continues; no initialization call was made for it. Check contention or a stalled owner.", None);
    }
    pub(crate) fn browser_start(&mut self) {
        self.attempted += 1;
        self.begin("browser_init");
    }
    pub(crate) fn browser_result(
        &mut self,
        result: Result<(), product_os_browser::ProductOSError>,
    ) {
        match result {
            Ok(()) => {
                self.returned += 1;
                self.emit(&crate::events::STARTUP_PROGRESS, "browser_init_returned", "returned",
                    "The browser initialization call returned successfully. It may be a no-op when auto-start is disabled or the browser is already active; no live-session health or readiness is implied.", None);
            }
            Err(error) => {
                self.failed += 1;
                self.emit(&crate::events::STARTUP_DEGRADED, "browser_init_failed", "continued",
                    "Browser initialization failed, but the existing crawler startup path continues. Earlier browser work or partial effects may remain. Inspect the typed cause; proxy startup can still succeed while this browser is unavailable.", Some(&error));
            }
        }
    }
    pub(crate) fn proxy_lock(&mut self) {
        self.index = None;
        self.begin("proxy_lock");
    }
    pub(crate) fn seeder_lock_failed(&mut self) {
        self.finished = true;
        self.emit(&crate::events::STARTUP_FAILED, "seeder_lock_timeout", "failed",
            "The seeder lock was not acquired within ten seconds. Browser discovery and proxy startup were not attempted by this initialization call. Check seeder contention; zero counts do not mean no browsers are configured.", None);
    }
    pub(crate) fn proxy_failed(&mut self, timeout: bool) {
        self.finished = true;
        let (reason, explanation) = if timeout {
            (if self.stage == "proxy_lock" { "proxy_lock_timeout" } else { "proxy_start_timeout" }, "The shared thirty-second budget for proxy lock acquisition and startup expired. The stage identifies where polling stopped. Earlier browser/proxy effects may remain; the deadline does not prove shutdown, rollback or safe retry.")
        } else {
            ("proxy_start_failed", "The proxy start service call returned an error after browser initialization was attempted. This service API erases the underlying error to unit; inspect proxy diagnostics for the cause. Earlier browser effects remain possible.")
        };
        self.emit(
            &crate::events::STARTUP_FAILED,
            reason,
            "failed",
            explanation,
            None,
        );
    }
    pub(crate) fn returned(&mut self) {
        self.finished = true;
        self.stage = "returned";
        let (descriptor, reason, explanation) = if self.browsers == 0 {
            (&crate::events::STARTUP_DEGRADED, "no_browsers_discovered", "Proxy startup returned successfully, but no browser instances were discovered. The existing API returns success; inspect seeder instance configuration before expecting downloads. This is not a readiness claim.")
        } else if self.failed > 0 || self.lock_timeouts > 0 {
            (&crate::events::STARTUP_DEGRADED, "partial_init_returned", "Proxy startup returned successfully despite skipped or failed browser initialization. The existing API returns success with partial initialization; inspect the browser counts and earlier causes. Ready browser or listener counts are not established.")
        } else {
            (&crate::events::STARTUP_RETURNED, "init_calls_returned", "All discovered browser initialization calls and proxy startup returned successfully. Browser initialization may be a no-op; these call results do not establish active sessions, listener readiness, healthy downloads or whole-service readiness.")
        };
        self.emit(descriptor, reason, "returned", explanation, None);
    }
    fn emit(
        &self,
        descriptor: &'static EventDescriptor,
        reason: &'static str,
        outcome: &'static str,
        text: &'static str,
        cause: Option<&product_os_browser::ProductOSError>,
    ) {
        let mut fields = vec![
            EventField::new("operation", FieldValue::Code("initialize")),
            EventField::new("stage", FieldValue::Code(self.stage)),
            EventField::new("reason", FieldValue::Code(reason)),
            EventField::new("outcome", FieldValue::Code(outcome)),
            EventField::new(
                "explanation",
                FieldValue::Explanation(
                    Explanation::from_reviewed(text).expect("reviewed startup explanation"),
                ),
            ),
            EventField::new(
                "duration_ms",
                FieldValue::DurationMs(
                    self.started.elapsed().as_millis().min(u64::MAX as u128) as u64
                ),
            ),
            EventField::new("discovery_complete", FieldValue::Bool(self.discovered)),
            EventField::new("browser_count", FieldValue::Count(self.browsers)),
            EventField::new("browser_attempted", FieldValue::Count(self.attempted)),
            EventField::new("browser_returned", FieldValue::Count(self.returned)),
            EventField::new("browser_failed", FieldValue::Count(self.failed)),
            EventField::new(
                "browser_lock_timeouts",
                FieldValue::Count(self.lock_timeouts),
            ),
        ];
        if let Some(index) = self.index {
            fields.push(EventField::new("browser_index", FieldValue::Count(index)));
        }
        let timeout = match self.stage {
            "seeder_lock" | "browser_lock" => Some(10_000),
            "proxy_lock" | "proxy_start" => Some(30_000),
            _ => None,
        };
        if let Some(timeout) = timeout {
            fields.push(EventField::new(
                "timeout_ms",
                FieldValue::DurationMs(timeout),
            ));
        }
        if let Some(cause) = cause {
            let (reason, explanation) = crate::logging::browser_error_detail(cause);
            fields.push(EventField::new("cause_reason", FieldValue::Code(reason)));
            fields.push(EventField::new(
                "cause_explanation",
                FieldValue::Explanation(
                    Explanation::from_reviewed(explanation).expect("reviewed browser cause"),
                ),
            ));
        }
        let _ = self.trace.emit(&Event::new(descriptor, &fields));
    }
}
impl Drop for Startup {
    fn drop(&mut self) {
        if !self.finished {
            let panicking = std::thread::panicking();
            self.emit(if panicking { &crate::events::STARTUP_PANICKED } else { &crate::events::STARTUP_INTERRUPTED },
                if panicking { "panic_unwind" } else { "outcome_unconfirmed" }, "unconfirmed",
                "Initialization was dropped before its final result was observed. The stage and counts describe observed calls only; earlier browser/proxy effects may remain. Check cancellation or unwind diagnostics. This does not prove rollback or stop detached dependency tasks.", None);
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use product_os_log_trace::{EmitError, EventHook};
    use std::sync::{Arc, Mutex};
    #[derive(Default)]
    pub(crate) struct Capture(pub(crate) Mutex<Vec<(String, Vec<(String, String)>)>>);
    impl EventHook for Capture {
        fn emit(&self, event: &Event<'_>) -> Result<(), EmitError> {
            event.validate().unwrap();
            let fields = event
                .fields
                .iter()
                .map(|field| {
                    (
                        field.key.into(),
                        match field.value {
                            FieldValue::Code(value) => value.to_owned(),
                            FieldValue::Explanation(value) => value.as_str().to_owned(),
                            FieldValue::Count(value) | FieldValue::DurationMs(value) => {
                                value.to_string()
                            }
                            FieldValue::Bool(value) => value.to_string(),
                            _ => panic!("unexpected field"),
                        },
                    )
                })
                .collect::<Vec<_>>();
            assert!(!format!("{fields:?}").contains("PRIVATE_"));
            self.0
                .lock()
                .unwrap()
                .push((event.descriptor.code.as_str().into(), fields));
            Ok(())
        }
    }
    pub(crate) fn field<'a>(fields: &'a [(String, String)], key: &str) -> Option<&'a str> {
        fields
            .iter()
            .find(|(name, _)| name == key)
            .map(|(_, value)| value.as_str())
    }
    #[test]
    fn diagnostic_startup_partial_counts_causes_and_policy() {
        let capture = Arc::new(Capture::default());
        let mut progress = Startup::new(LogTrace::from_arc(capture.clone()));
        progress.begin("seeder_lock");
        progress.discovered(3);
        progress.browser_lock(0);
        progress.browser_lock_timeout();
        progress.browser_lock(1);
        progress.browser_start();
        progress.browser_result(Err(product_os_browser::ProductOSError::Timeout(
            "PRIVATE_browser".into(),
        )));
        progress.browser_lock(2);
        progress.browser_start();
        progress.browser_result(Ok(()));
        progress.proxy_lock();
        progress.begin("proxy_start");
        progress.returned();
        drop(progress);
        let records = capture.0.lock().unwrap();
        let (code, fields) = records.last().unwrap();
        assert_eq!(code, "product_os.crawler.startup.degraded");
        for (key, value) in [
            ("browser_count", "3"),
            ("browser_attempted", "2"),
            ("browser_returned", "1"),
            ("browser_failed", "1"),
            ("browser_lock_timeouts", "1"),
            ("reason", "partial_init_returned"),
        ] {
            assert_eq!(field(fields, key), Some(value));
        }
        assert_eq!(field(fields, "browser_index"), None);
        assert_eq!(field(fields, "timeout_ms"), None);
        let failed = records
            .iter()
            .find(|(_, f)| field(f, "reason") == Some("browser_init_failed"))
            .unwrap();
        assert_eq!(field(&failed.1, "cause_reason"), Some("browser_timeout"));
        assert_eq!(field(&failed.1, "browser_index"), Some("1"));
        assert_eq!(field(&failed.1, "timeout_ms"), None); // No initialization deadline is imposed.
        use product_os_log_trace::tracing::{product_os_crawler_default_policy, EventLevel};
        for (descriptor, level) in [
            (&crate::events::STARTUP_PROGRESS, EventLevel::Debug),
            (&crate::events::STARTUP_RETURNED, EventLevel::Info),
            (&crate::events::STARTUP_DEGRADED, EventLevel::Warn),
            (&crate::events::STARTUP_FAILED, EventLevel::Error),
            (&crate::events::STARTUP_INTERRUPTED, EventLevel::Info),
            (&crate::events::STARTUP_PANICKED, EventLevel::Error),
        ] {
            product_os_log_trace::tracing::validate_policy_coverage(
                descriptor,
                product_os_log_trace::tracing::product_os_server_default_policy(
                    descriptor.code.as_str(),
                ),
                &[],
            )
            .unwrap();
            assert_eq!(
                product_os_crawler_default_policy(descriptor.code.as_str())
                    .unwrap()
                    .level,
                level
            );
        }
    }
    #[test]
    fn diagnostic_startup_return_failure_and_unwind_limits() {
        let capture = Arc::new(Capture::default());
        let trace = LogTrace::from_arc(capture.clone());
        for count in [0, 1] {
            let mut progress = Startup::new(trace.clone());
            progress.discovered(count);
            if count == 1 {
                progress.browser_lock(0);
                progress.browser_start();
                progress.browser_result(Ok(()));
            }
            progress.proxy_lock();
            progress.begin("proxy_start");
            progress.returned();
        }
        let mut progress = Startup::new(trace.clone());
        progress.seeder_lock_failed();
        for timeout in [false, true] {
            let mut progress = Startup::new(trace.clone());
            progress.discovered(0);
            progress.proxy_lock();
            progress.begin("proxy_start");
            progress.proxy_failed(timeout);
        }
        assert!(std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let mut progress = Startup::new(trace.clone());
            progress.discovered(1);
            progress.browser_lock(0);
            progress.browser_start();
            panic!("injected startup unwind");
        }))
        .is_err());
        let records = capture.0.lock().unwrap();
        for reason in [
            "no_browsers_discovered",
            "init_calls_returned",
            "seeder_lock_timeout",
            "proxy_start_failed",
            "proxy_start_timeout",
            "panic_unwind",
        ] {
            assert_eq!(
                records
                    .iter()
                    .filter(|(_, fields)| field(fields, "reason") == Some(reason))
                    .count(),
                1
            );
        }
        let unknown = records
            .iter()
            .find(|(_, fields)| field(fields, "reason") == Some("seeder_lock_timeout"))
            .unwrap();
        assert_eq!(field(&unknown.1, "discovery_complete"), Some("false"));
        assert_eq!(
            field(&records.last().unwrap().1, "stage"),
            Some("browser_init")
        );
        assert_eq!(
            field(&records.last().unwrap().1, "browser_returned"),
            Some("0")
        );
    }
}
