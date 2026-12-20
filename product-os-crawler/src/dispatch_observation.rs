//! Observes a single pass over browser instances and queue requests.
use product_os_log_trace::{Event, EventField, Explanation, FieldValue, Identifier, LogTrace};
use std::time::Instant;

pub(crate) struct DispatchObservation {
    trace: LogTrace,
    started: Instant,
    finished: bool,
    pub(crate) id: Identifier,
    pub(crate) browsers: u64,
    pub(crate) visited: u64,
    pub(crate) idle: u64,
    pub(crate) busy: u64,
    pub(crate) lock_timeouts: u64,
    pub(crate) status_failed: u64,
    pub(crate) queue_decoded: u64,
    pub(crate) queue_empty: u64,
    pub(crate) queue_invalid: u64,
    pub(crate) queue_failed: u64,
    pub(crate) state_failed: u64,
    pub(crate) revisit_skipped: u64,
    pub(crate) requeue_returned: u64,
    pub(crate) requeue_failed: u64,
    pub(crate) selected: u64,
    pub(crate) submitted: u64,
    pub(crate) no_request: u64,
}

impl DispatchObservation {
    pub(crate) fn new(trace: LogTrace, browsers: usize) -> Self {
        Self {
            trace,
            started: Instant::now(),
            finished: false,
            id: Identifier(*uuid::Uuid::new_v4().as_bytes()),
            browsers: browsers as u64,
            visited: 0,
            idle: 0,
            busy: 0,
            lock_timeouts: 0,
            status_failed: 0,
            queue_decoded: 0,
            queue_empty: 0,
            queue_invalid: 0,
            queue_failed: 0,
            state_failed: 0,
            revisit_skipped: 0,
            requeue_returned: 0,
            requeue_failed: 0,
            selected: 0,
            submitted: 0,
            no_request: 0,
        }
    }

    pub(crate) fn returned(&mut self) {
        self.finished = true;
        let degraded = self.lock_timeouts
            + self.status_failed
            + self.queue_invalid
            + self.queue_failed
            + self.state_failed
            + self.requeue_failed
            > 0;
        self.emit(
            if degraded { &crate::events::DISPATCH_DEGRADED } else { &crate::events::DISPATCH_RETURNED },
            if degraded { "dispatch_partial" } else { "dispatch_returned" },
            if degraded { "degraded" } else { "returned" },
            "Counts describe this pass over browser instances and queue calls. Submitted tasks may still be running or may fail. A successful requeue call may skip insertion or use a sink backend; no durable queue, download or crawl completion is confirmed.",
        );
    }

    fn emit(
        &self,
        descriptor: &'static product_os_log_trace::EventDescriptor,
        reason: &'static str,
        outcome: &'static str,
        explanation: &'static str,
    ) {
        let counts = [
            ("browser_count", self.browsers),
            ("visited_count", self.visited),
            ("idle_count", self.idle),
            ("busy_count", self.busy),
            ("lock_timeout_count", self.lock_timeouts),
            ("status_failed_count", self.status_failed),
            ("queue_decoded_count", self.queue_decoded),
            ("queue_empty_count", self.queue_empty),
            ("queue_invalid_count", self.queue_invalid),
            ("queue_failed_count", self.queue_failed),
            ("state_failed_count", self.state_failed),
            ("revisit_skipped_count", self.revisit_skipped),
            ("requeue_returned_count", self.requeue_returned),
            ("requeue_failed_count", self.requeue_failed),
            ("selected_count", self.selected),
            ("submitted_count", self.submitted),
            ("no_request_count", self.no_request),
        ];
        let mut fields: Vec<_> = counts
            .iter()
            .map(|(key, count)| EventField::new(key, FieldValue::Count(*count)))
            .collect();
        fields.extend([
            EventField::new("dispatch_id", FieldValue::Identifier(self.id)),
            EventField::new(
                "duration_ms",
                FieldValue::DurationMs(
                    self.started.elapsed().as_millis().min(u64::MAX as u128) as u64
                ),
            ),
            EventField::new("reason", FieldValue::Code(reason)),
            EventField::new("outcome", FieldValue::Code(outcome)),
            EventField::new(
                "explanation",
                FieldValue::Explanation(
                    Explanation::from_reviewed(explanation).expect("reviewed dispatch explanation"),
                ),
            ),
        ]);
        let _ = self.trace.emit(&Event::new(descriptor, &fields));
    }
}

impl Drop for DispatchObservation {
    fn drop(&mut self) {
        if !self.finished {
            self.emit(&crate::events::DISPATCH_INTERRUPTED, "outcome_unconfirmed", "unconfirmed",
                "The dispatch pass was dropped before returning. Counts include only observed calls. A removed request or previously submitted task may still have effects; interruption does not establish rollback or safe replay.");
        }
    }
}
