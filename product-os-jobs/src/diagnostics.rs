//! Observes scheduler progress without exporting payloads or backend messages.

use crate::{
    error::{JobsError, Result},
    events,
};
use product_os_log_trace::{Event, EventDescriptor, EventField, Explanation, FieldValue, LogTrace};
use std::time::Instant;

pub(crate) struct Observation {
    trace: LogTrace,
    operation: &'static str,
    started: Instant,
    pub stage: &'static str,
    pub dispatch_returned: u64,
    pub run_saved: u64,
    pub lease_claimed: u64,
    pub lease_released: u64,
    pub retry_enqueued: u64,
    pub prior_cause: Option<&'static str>,
    finished: bool,
}

impl Observation {
    pub fn new(trace: &LogTrace, operation: &'static str) -> Self {
        Self {
            trace: trace.clone(),
            operation,
            started: Instant::now(),
            stage: "load",
            dispatch_returned: 0,
            run_saved: 0,
            lease_claimed: 0,
            lease_released: 0,
            retry_enqueued: 0,
            prior_cause: None,
            finished: false,
        }
    }

    pub fn finish<T>(&mut self, result: &Result<T>) {
        self.finished = true;
        match result {
            Err(error) => self.emit(&events::FAILED, "stage_failed", "failed",
                "A scheduler stage failed. External dispatch or earlier writes may have returned successfully; reconcile state before retrying.",
                Some(cause(error))),
            Ok(_) if self.dispatch_returned + self.run_saved + self.lease_released > 0 =>
                self.emit(&events::COMPLETED, "completed", "completed",
                    "The scheduler operation returned successfully. Counts describe returned calls, not independent durability checks.", None),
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
            EventField::new(
                "duration_ms",
                FieldValue::DurationMs(
                    self.started.elapsed().as_millis().min(u64::MAX as u128) as u64
                ),
            ),
            EventField::new(
                "dispatch_returned",
                FieldValue::Count(self.dispatch_returned),
            ),
            EventField::new("run_saved", FieldValue::Count(self.run_saved)),
            EventField::new("lease_claimed", FieldValue::Count(self.lease_claimed)),
            EventField::new("lease_released", FieldValue::Count(self.lease_released)),
            EventField::new("retry_enqueued", FieldValue::Count(self.retry_enqueued)),
        ];
        if let Some(cause) = cause {
            fields.push(EventField::new("cause_reason", FieldValue::Code(cause)));
        }
        if let Some(cause) = self.prior_cause {
            fields.push(EventField::new("prior_cause", FieldValue::Code(cause)));
        }
        let _ = self.trace.emit(&Event::new(descriptor, &fields));
    }
}

pub(crate) fn cause(error: &JobsError) -> &'static str {
    match error {
        JobsError::InvalidSchedule(_) => "invalid_schedule",
        JobsError::NotFound(_) => "not_found",
        JobsError::Backend(_) => "backend_failed",
        JobsError::Dispatch(_) => "dispatch_failed",
        JobsError::QueueFull(_) => "queue_full",
        JobsError::DuplicateSubmission(_) => "duplicate_submission",
    }
}

impl Drop for Observation {
    fn drop(&mut self) {
        if self.finished {
            return;
        }
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            if std::thread::panicking() {
                self.emit(&events::PANICKED, "panic_unwind", "unconfirmed",
                    "The scheduler operation unwound. Inspect leases, execution and persisted state before retrying.", None);
            } else {
                self.emit(&events::INTERRUPTED, "result_unobserved", "unconfirmed",
                    "The scheduler operation ended before returning. Inspect leases and persisted state before retrying.", None);
            }
        }));
    }
}
