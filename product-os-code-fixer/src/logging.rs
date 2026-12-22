//! CLI diagnostics go to stderr, leaving machine-readable reports on stdout.
use product_os_log_trace::{
    Event, EventCode, EventDescriptor, EventField, Explanation, FieldDescriptor, FieldValue,
    LogTrace,
};
use product_os_log_trace::tracing::{EventLevel, EventPolicy, TracingEventHook};
use std::sync::{Arc, OnceLock};

const FIELDS: &[FieldDescriptor] = &[
    FieldDescriptor::code("reason", "Observed result category.").required(),
    FieldDescriptor::explanation("explanation", "Reviewed operational detail.").required(),
    FieldDescriptor::code("stage", "Operation boundary.").required(),
    FieldDescriptor::code("outcome", "Observed outcome.").required(),
    FieldDescriptor::code(
        "cause_reason",
        "Typed failure category without private details.",
    ),
    FieldDescriptor::code("checker", "Producer-owned checker name."),
    FieldDescriptor::count("finding_count", "Number of findings observed."),
    FieldDescriptor::duration_ms("duration_ms", "Elapsed time in milliseconds."),
    FieldDescriptor::code_location("source", "Producer-relative operation call site."),
];

pub static CACHE_LOOKUP: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.code_fixer.cache.lookup"),
    "Checker cache lookup returned.",
    "After attempting to read a checker cache entry.",
    FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Observed);
pub static CACHE_WRITE: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.code_fixer.cache.write"),
    "Checker cache write returned.",
    "After attempting to persist checker findings in the local cache.",
    FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Completed);
pub static CHECKER_FINISHED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.code_fixer.checker.finished"),
    "Checker execution returned.",
    "After a checker returns findings or an error.",
    FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Completed);
pub static PROCESS_FINISHED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.code_fixer.process.finished"),
    "Unsandboxed process execution returned.",
    "After the operating system returns a process result or error.",
    FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Completed);
pub static REPORT_WRITE: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.code_fixer.report.write"),
    "Report output returned.",
    "After writing a report to the selected output or encountering a write error.",
    FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Completed);
pub static BASELINE_FINISHED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.code_fixer.baseline.finished"),
    "A baseline operation returned.",
    "After loading or saving a baseline, including an absent baseline lookup.",
    FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Observed);
#[cfg(feature = "watch")]
pub static WATCH_LIFECYCLE: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.code_fixer.watch.lifecycle"),
    "The file watcher changed lifecycle state.",
    "After watch registration or when the watch loop returns.",
    FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Observed);

pub static OPERATION_FAILED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.code_fixer.operation.failed"),
    "A Code Fixer operation failed.",
    "When a checker, process, cache or report operation returns a failure.",
    FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Failed);

const KEYS: &[&str] = &[
    "reason",
    "explanation",
    "stage",
    "outcome",
    "cause_reason",
    "checker",
    "finding_count",
    "duration_ms",
    "source",
];

fn policy(code: &str) -> Option<EventPolicy> {
    let (level, message) = match code {
        "product_os.code_fixer.operation.failed" => {
            (EventLevel::Warn, "Code Fixer operation failed")
        }
        "product_os.code_fixer.cache.lookup" => {
            (EventLevel::Debug, "Checker cache lookup returned")
        }
        "product_os.code_fixer.cache.write" => (EventLevel::Debug, "Checker cache write returned"),
        "product_os.code_fixer.checker.finished" => {
            (EventLevel::Debug, "Checker execution returned")
        }
        "product_os.code_fixer.process.finished" => {
            (EventLevel::Debug, "Unsandboxed process returned")
        }
        "product_os.code_fixer.report.write" => (EventLevel::Debug, "Report output returned"),
        "product_os.code_fixer.baseline.finished" => (EventLevel::Debug, "Baseline operation returned"),
        #[cfg(feature = "watch")]
        "product_os.code_fixer.watch.lifecycle" => (EventLevel::Info, "File watcher lifecycle changed"),
        #[cfg(feature = "sandbox")]
        _ => return product_os_model_sandbox::logging::policy_for(code),
        #[cfg(not(feature = "sandbox"))]
        _ => return None,
    };
    Some(EventPolicy::new(level, message, KEYS))
}

pub(crate) fn init_stderr() {
    let filter = tracing_subscriber::EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info"));
    let _ = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(std::io::stderr)
        .with_ansi(false)
        .try_init();
}

fn observed_trace() -> &'static (LogTrace, Arc<product_os_log_trace::DispatchCounters>) {
    static TRACE: OnceLock<(LogTrace, Arc<product_os_log_trace::DispatchCounters>)> =
        OnceLock::new();
    TRACE.get_or_init(|| {
        LogTrace::new(TracingEventHook::new("product_os_code_fixer", policy)).with_statistics()
    })
}

pub(crate) fn log_trace() -> &'static LogTrace {
    &observed_trace().0
}

/// Keep this guard alive for the entire command, including error returns.
pub(crate) fn start_dispatch_monitor() -> product_os_log_trace::tracing::DispatchMonitor {
    product_os_log_trace::tracing::DispatchMonitor::start(
        "product_os_code_fixer",
        Arc::clone(&observed_trace().1),
        std::time::Duration::from_secs(60),
    )
}

pub(crate) struct Observation {
    pub reason: &'static str,
    pub explanation: &'static str,
    pub stage: &'static str,
    pub outcome: &'static str,
    pub cause: Option<&'static str>,
    pub checker: Option<&'static str>,
    pub findings: Option<usize>,
    pub duration_ms: Option<u64>,
}

#[track_caller]
pub(crate) fn observe(descriptor: &'static EventDescriptor, observation: Observation) {
    use FieldValue as V;
    let mut fields = vec![
        EventField::new("reason", V::Code(observation.reason)),
        EventField::new(
            "explanation",
            V::Explanation(Explanation::from_reviewed(observation.explanation).unwrap()),
        ),
        EventField::new("stage", V::Code(observation.stage)),
        EventField::new("outcome", V::Code(observation.outcome)),
    ];
    if let Some(cause) = observation.cause {
        fields.push(EventField::new("cause_reason", V::Code(cause)));
    }
    if let Some(checker) = observation.checker {
        fields.push(EventField::new("checker", V::Code(checker)));
    }
    if let Some(count) = observation.findings {
        fields.push(EventField::new("finding_count", V::Count(count as u64)));
    }
    if let Some(duration) = observation.duration_ms {
        fields.push(EventField::new("duration_ms", V::DurationMs(duration)));
    }
    let caller = std::panic::Location::caller();
    if let Ok(source) = product_os_log_trace::CodeLocation::from_compiler_location(
        "product-os-code-fixer",
        env!("CARGO_MANIFEST_DIR"),
        caller.file(),
        caller.line(),
        caller.column(),
    ) {
        fields.push(EventField::new("source", V::CodeLocation(source)));
    }
    let _ = log_trace().emit(&Event::new(descriptor, &fields));
}

pub(crate) fn io_reason(error: &std::io::Error) -> &'static str {
    use std::io::ErrorKind::*;
    match error.kind() {
        NotFound => "not_found",
        PermissionDenied => "permission_denied",
        InvalidData => "invalid_data",
        InvalidInput => "invalid_input",
        BrokenPipe => "broken_pipe",
        TimedOut => "timed_out",
        Interrupted => "interrupted",
        _ => "io_other",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cli_monitor_reports_dispatch_failure_on_exit() {
        use std::io::{self, Write};
        use std::sync::Mutex;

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
        let writer = Arc::clone(&output);
        let subscriber = tracing_subscriber::fmt()
            .with_max_level(tracing::Level::ERROR)
            .with_ansi(false)
            .without_time()
            .with_writer(move || Writer(Arc::clone(&writer)))
            .finish();
        tracing::subscriber::with_default(subscriber, || {
            let monitor = start_dispatch_monitor();
            assert!(log_trace().emit(&Event::new(&CACHE_LOOKUP, &[])).is_err());
            drop(monitor);
        });
        let text = String::from_utf8(output.lock().unwrap().clone()).unwrap();
        assert!(text.contains("product_os.log_trace.dispatch.failed"));
        assert!(text.contains("product_os_code_fixer"));
        assert!(text.contains("new_invalid_schema="));
    }

    #[test]
    fn consumer_covers_manifest() {
        for descriptor in [
            &CACHE_LOOKUP,
            &CACHE_WRITE,
            &CHECKER_FINISHED,
            &PROCESS_FINISHED,
            &REPORT_WRITE,
            &BASELINE_FINISHED,
            &OPERATION_FAILED,
        ] {
            product_os_log_trace::tracing::validate_policy_coverage(
                descriptor,
                policy(descriptor.code.as_str()),
                &[],
            )
            .unwrap();
        }
        #[cfg(feature = "watch")]
        product_os_log_trace::tracing::validate_policy_coverage(
            &WATCH_LIFECYCLE, policy(WATCH_LIFECYCLE.code.as_str()), &[],
        ).unwrap();
        #[cfg(feature = "sandbox")]
        for descriptor in product_os_model_sandbox::events::ALL {
            product_os_log_trace::tracing::validate_policy_coverage(
                descriptor,
                policy(descriptor.code.as_str()),
                &[],
            )
            .unwrap();
        }
    }
}
