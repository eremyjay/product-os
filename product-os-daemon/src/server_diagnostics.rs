//! Daemon server lifecycle and transport observations without addresses or payloads.

use crate::{error::DaemonError, events, store_diagnostics::cause};
use product_os_log_trace::{Event, EventDescriptor, EventField, Explanation, FieldValue, LogTrace};
use std::time::Instant;

pub(crate) struct Observation {
    trace: LogTrace,
    started: Instant,
    transport: &'static str,
    pub stage: &'static str,
    pub drain: &'static str,
    finished: bool,
}

impl Observation {
    pub fn new(trace: &LogTrace, transport: &'static str) -> Self {
        Self {
            trace: trace.clone(),
            started: Instant::now(),
            transport,
            stage: "pid_check",
            drain: "not_started",
            finished: false,
        }
    }

    pub fn ready(&self) {
        self.emit(&events::SERVER_READY, "ready", "ready",
            "The listener and PID file are ready. Job execution depends on the registered handlers.", None);
    }

    pub fn degraded(
        &mut self,
        stage: &'static str,
        reason: &'static str,
        detail: &'static str,
        error: Option<&DaemonError>,
    ) {
        let previous = std::mem::replace(&mut self.stage, stage);
        self.emit(
            &events::SERVER_DEGRADED,
            reason,
            "degraded",
            detail,
            error.and_then(cause),
        );
        self.stage = previous;
    }

    pub fn finish(&mut self, result: &Result<(), DaemonError>) {
        self.finished = true;
        match result {
            Ok(()) => self.emit(&events::SERVER_STOPPED, "shutdown_returned", "stopped",
                "The server returned after shutdown. The drain field records whether job completion was confirmed.", None),
            Err(error) => self.emit(&events::SERVER_FAILED, "stage_failed", "failed",
                "The recorded server stage failed. Inspect local state and transport configuration before restarting.", cause(error)),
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
            EventField::new("stage", FieldValue::Code(self.stage)),
            EventField::new("transport", FieldValue::Code(self.transport)),
            EventField::new("reason", FieldValue::Code(reason)),
            EventField::new(
                "explanation",
                FieldValue::Explanation(Explanation::from_reviewed(explanation).unwrap()),
            ),
            EventField::new("outcome", FieldValue::Code(outcome)),
            EventField::new("drain", FieldValue::Code(self.drain)),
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

impl Drop for Observation {
    fn drop(&mut self) {
        if self.finished {
            return;
        }
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            if std::thread::panicking() {
                self.emit(&events::SERVER_PANICKED, "panic_unwind", "unconfirmed",
                    "The server unwound before shutdown was confirmed. Inspect listener and job state.", None);
            } else {
                self.emit(&events::SERVER_INTERRUPTED, "future_dropped", "unconfirmed",
                    "The server future ended before shutdown was confirmed. Inspect listener and job state.", None);
            }
        }));
    }
}

/// Report a transport failure with the elapsed time of the affected stage.
pub(crate) fn transport_failed(
    trace: &LogTrace,
    transport: &'static str,
    stage: &'static str,
    started: Instant,
    error: &DaemonError,
) {
    let mut observation = Observation::new(trace, transport);
    observation.started = started;
    observation.stage = stage;
    observation.finished = true;
    let (descriptor, reason, outcome, explanation) = if stage == "request_read"
        && matches!(error, DaemonError::SerializationError(_))
    {
        (
            &events::SERVER_REJECTED,
            "invalid_frame",
            "rejected",
            "The request frame could not be decoded. No request was dispatched.",
        )
    } else if stage == "request_read"
        && matches!(error, DaemonError::IoError(error) if error.kind() == std::io::ErrorKind::UnexpectedEof)
    {
        (
            &events::SERVER_REJECTED,
            "truncated_frame",
            "rejected",
            "The request frame ended before it was complete. No request was dispatched.",
        )
    } else if stage == "accept" {
        (
            &events::SERVER_FAILED,
            "accept_failed",
            "failed",
            "The listener failed to accept a connection. Inspect transport health.",
        )
    } else {
        (
            &events::SERVER_CONNECTION_FAILED,
            "connection_failed",
            "failed",
            "The connection stage failed. A response may not have reached the peer.",
        )
    };
    observation.emit(descriptor, reason, outcome, explanation, cause(error));
}
