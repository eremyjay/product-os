//! Content-free tool operation observations.

use product_os_log_trace::{
    DetailLevel, Event, EventCode, EventDescriptor, EventField, EventOutcome, FieldDescriptor,
    FieldValue, LogTrace,
};
use std::time::Instant;

const FIELDS: &[FieldDescriptor] = &[
    FieldDescriptor::code_with_values(
        "operation",
        &[
            "status",
            "capabilities",
            "diff",
            "history",
            "threads",
            "verify",
            "include",
            "exclude",
            "record",
            "recover",
            "thread",
            "vcs",
            "other",
        ],
        "Tool operation category.",
    )
    .required(),
    FieldDescriptor::duration_ms("duration_ms", "Elapsed tool operation time.").required(),
    FieldDescriptor::boolean("outcome_uncertain", "Whether effects may be unconfirmed.").required(),
];
static COMPLETED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.patchwork_mcp.operation.completed"),
    "Patchwork tool returned",
    "The tool operation returned successfully.",
    FIELDS,
)
.with_outcome(EventOutcome::Completed);
static FAILED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.patchwork_mcp.operation.failed"),
    "Patchwork tool failed",
    "The tool operation did not return a confirmed success.",
    FIELDS,
)
.with_outcome(EventOutcome::Failed);

pub(crate) struct Observation<'a> {
    trace: &'a LogTrace,
    operation: &'static str,
    started: Instant,
    finished: bool,
}

impl<'a> Observation<'a> {
    pub(crate) fn new(trace: &'a LogTrace, command: &str) -> Self {
        let operation = match command {
            "status" => "status",
            "capabilities" => "capabilities",
            "diff" => "diff",
            "history" => "history",
            "threads" => "threads",
            "verify" => "verify",
            "include" => "include",
            "exclude" => "exclude",
            "record" => "record",
            "recover" => "recover",
            "thread" => "thread",
            "vcs" => "vcs",
            _ => "other",
        };
        Self {
            trace,
            operation,
            started: Instant::now(),
            finished: false,
        }
    }

    fn emit(&self, success: bool, uncertain: bool) {
        let descriptor = if success { &COMPLETED } else { &FAILED };
        if !self.trace.enabled(descriptor, DetailLevel::Standard) {
            return;
        }
        let fields = [
            EventField::new("operation", FieldValue::Code(self.operation)),
            EventField::new(
                "duration_ms",
                FieldValue::DurationMs(
                    self.started.elapsed().as_millis().min(u64::MAX as u128) as u64
                ),
            ),
            EventField::new("outcome_uncertain", FieldValue::Bool(uncertain)),
        ];
        let _ = self.trace.emit(&Event::new(descriptor, &fields));
    }

    pub(crate) fn finish(mut self, result: &serde_json::Value) {
        self.finished = true;
        let success = result["ok"].as_bool() == Some(true);
        self.emit(
            success,
            result["outcome_uncertain"].as_bool().unwrap_or(!success),
        );
    }
}

impl Drop for Observation<'_> {
    fn drop(&mut self) {
        if !self.finished {
            let _ =
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| self.emit(false, true)));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use product_os_log_trace::tracing::{
        product_os_server_default_policy, validate_policy_coverage,
    };
    #[test]
    fn tool_policy_covers_outcomes() {
        for descriptor in [&COMPLETED, &FAILED] {
            validate_policy_coverage(
                descriptor,
                product_os_server_default_policy(descriptor.code.as_str()),
                &[],
            )
            .unwrap();
        }
        assert_eq!(
            Observation::new(&LogTrace::noop(), "private command").operation,
            "other"
        );
    }
}
