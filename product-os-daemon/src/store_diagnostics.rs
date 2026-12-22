//! Observe job-store operations without paths, identifiers or record contents.

use crate::{error::DaemonError, events};
use product_os_log_trace::{Event, EventDescriptor, EventField, Explanation, FieldValue, LogTrace};
use std::time::Instant;

pub(crate) struct Observation {
    trace: LogTrace,
    operation: &'static str,
    started: Instant,
    pub stage: &'static str,
    pub confirmed_steps: u64,
    pub skipped_count: u64,
    cause: Option<&'static str>,
    skipped_stage: Option<&'static str>,
    finished: bool,
}

impl Observation {
    pub fn new(trace: &LogTrace, operation: &'static str) -> Self {
        Self {
            trace: trace.clone(),
            operation,
            started: Instant::now(),
            stage: "prepare",
            confirmed_steps: 0,
            skipped_count: 0,
            cause: None,
            skipped_stage: None,
            finished: false,
        }
    }

    pub fn for_job(trace: &LogTrace, operation: &'static str, job_id: uuid::Uuid) -> Self {
        let trace = trace
            .clone()
            .with_context(product_os_log_trace::EventContext {
                request_id: None,
                trace_id: None,
                span_id: None,
                operation_id: Some(product_os_log_trace::Identifier(*job_id.as_bytes())),
            });
        Self::new(&trace, operation)
    }

    pub fn skipped_error(&mut self, error: &DaemonError) {
        self.skipped_count += 1;
        self.cause = cause(error);
        self.skipped_stage = Some(self.stage);
    }

    pub fn finish<T>(&mut self, result: &Result<T, DaemonError>) {
        self.finished = true;
        match result {
            Err(DaemonError::JobNotFound(_)) => self.emit(&events::STORE_REJECTED, "job_missing", "rejected",
                "The requested job file was absent. Check whether it was removed or never created.", None),
            Err(error) => self.emit(&events::STORE_FAILED, "store_failed", "failed",
                "The recorded storage stage failed. Earlier completed steps may remain; inspect the store before retrying.", cause(error)),
            Ok(_) if self.skipped_count > 0 => {
                self.stage = self.skipped_stage.unwrap_or(self.stage);
                self.emit(&events::STORE_DEGRADED, "records_skipped", "degraded",
                    "The read returned usable records while skipping invalid or unreadable entries. Inspect the store for incomplete data.", self.cause);
            }
            Ok(_) => {}
        }
    }

    fn emit(
        &self,
        descriptor: &'static EventDescriptor,
        reason: &'static str,
        outcome: &'static str,
        explanation: &'static str,
        cause: Option<&'static str>,
    ) {
        let mut fields = vec![
            EventField::new("operation", FieldValue::Code(self.operation)),
            EventField::new("stage", FieldValue::Code(self.stage)),
            EventField::new("reason", FieldValue::Code(reason)),
            EventField::new(
                "explanation",
                FieldValue::Explanation(Explanation::from_reviewed(explanation).unwrap()),
            ),
            EventField::new("outcome", FieldValue::Code(outcome)),
            EventField::new("confirmed_steps", FieldValue::Count(self.confirmed_steps)),
            EventField::new("skipped_count", FieldValue::Count(self.skipped_count)),
            EventField::new(
                "duration_ms",
                FieldValue::DurationMs(
                    self.started.elapsed().as_millis().min(u64::MAX as u128) as u64
                ),
            ),
        ];
        if let Some(cause) = cause {
            fields.push(EventField::new("cause_reason", FieldValue::Code(cause)));
        }
        let _ = self.trace.emit(&Event::new(descriptor, &fields));
    }
}

pub(crate) fn cause(error: &DaemonError) -> Option<&'static str> {
    match error {
        DaemonError::IoError(error) => Some(match error.kind() {
            std::io::ErrorKind::NotFound => "not_found",
            std::io::ErrorKind::PermissionDenied => "permission_denied",
            std::io::ErrorKind::TimedOut => "timeout",
            std::io::ErrorKind::UnexpectedEof => "truncated_input",
            std::io::ErrorKind::InvalidData | std::io::ErrorKind::InvalidInput => "invalid_data",
            _ => "io_failed",
        }),
        DaemonError::SerializationError(error) => Some(if error.is_eof() {
            "incomplete_json"
        } else {
            "invalid_json"
        }),
        _ => None,
    }
}

impl Drop for Observation {
    fn drop(&mut self) {
        if self.finished {
            return;
        }
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            if std::thread::panicking() {
                self.emit(&events::STORE_PANICKED, "panic_unwind", "unconfirmed",
                    "The storage operation unwound. Inspect the store because writes may have completed.", None);
            } else {
                self.emit(&events::STORE_INTERRUPTED, "future_dropped", "unconfirmed",
                    "The polled storage operation ended before returning. Inspect the store because writes may have completed.", None);
            }
        }));
    }
}
