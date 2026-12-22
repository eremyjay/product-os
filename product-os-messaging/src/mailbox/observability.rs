//! Content-free observations for mailbox ingestion and delivery workers.

use product_os_log_trace::{
    DetailLevel, Event, EventCode, EventContext, EventDescriptor, EventField, EventOutcome,
    FieldDescriptor, FieldValue, Identifier, LogTrace,
};
use std::time::Instant;

const FIELDS: &[FieldDescriptor] = &[
    FieldDescriptor::code_with_values(
        "kind",
        &["ingress", "outbound", "webhook"],
        "Mailbox operation family.",
    )
    .required(),
    FieldDescriptor::code_with_values(
        "stage",
        &["ingest", "enqueue", "claim", "delivery", "commit"],
        "Observed boundary.",
    )
    .required(),
    FieldDescriptor::code_with_values(
        "reason",
        &["stored", "accepted", "unconfirmed", "failed"],
        "Observed outcome.",
    )
    .required(),
    FieldDescriptor::duration_ms("duration_ms", "Elapsed local operation time.").required(),
    FieldDescriptor::count("attempt", "Delivery attempt number when known."),
];
static COMPLETED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.messaging.mailbox.completed"),
    "Mailbox operation returned",
    "The indicated local boundary returned successfully.",
    FIELDS,
)
.with_outcome(EventOutcome::Completed);
static FAILED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.messaging.mailbox.failed"),
    "Mailbox operation failed",
    "The indicated boundary did not confirm success. A remote side effect may still have occurred.",
    FIELDS,
)
.with_outcome(EventOutcome::Failed);

#[derive(Default)]
pub(crate) struct Observer(Option<LogTrace>);

impl Observer {
    pub(crate) fn new(trace: LogTrace) -> Self {
        Self(Some(trace))
    }

    pub(crate) fn report(
        &self,
        kind: &'static str,
        stage: &'static str,
        reason: &'static str,
        started: Instant,
        attempt: Option<u32>,
        id: Option<&str>,
    ) {
        let Some(trace) = &self.0 else {
            return;
        };
        let descriptor = if matches!(reason, "failed" | "unconfirmed") {
            &FAILED
        } else {
            &COMPLETED
        };
        if !trace.enabled(descriptor, DetailLevel::Standard) {
            return;
        }
        let mut fields = vec![
            EventField::new("kind", FieldValue::Code(kind)),
            EventField::new("stage", FieldValue::Code(stage)),
            EventField::new("reason", FieldValue::Code(reason)),
            EventField::new(
                "duration_ms",
                FieldValue::DurationMs(started.elapsed().as_millis().min(u64::MAX as u128) as u64),
            ),
        ];
        if let Some(attempt) = attempt {
            fields.push(EventField::new(
                "attempt",
                FieldValue::Count(attempt as u64),
            ));
        }
        let context = EventContext {
            operation_id: id
                .and_then(|id| uuid::Uuid::parse_str(id).ok())
                .map(|id| Identifier(*id.as_bytes())),
            ..Default::default()
        };
        let _ = trace.emit(&Event::new(descriptor, &fields).with_context(context));
    }
}

impl super::SqliteMailboxRepository {
    /// Install a hook for repository ingestion observations.
    pub fn with_log_trace(mut self, trace: LogTrace) -> Self {
        self.log_trace = Some(trace);
        self
    }

    /// Ingest a message with a content-free observation of the repository result.
    pub fn ingest_with_log_trace(
        &self,
        recipient: &str,
        raw_message: &[u8],
        trace: &LogTrace,
    ) -> Result<super::MessageSummary, super::MailboxError> {
        let started = Instant::now();
        let result = self.ingest_inner(recipient, raw_message);
        let observer = Observer::new(trace.clone());
        observer.report(
            "ingress",
            "ingest",
            if result.is_ok() { "accepted" } else { "failed" },
            started,
            None,
            result.as_ref().ok().map(|summary| summary.id.as_str()),
        );
        result
    }

    /// Queue an outbound message with a content-free repository observation.
    pub fn queue_outbound_with_log_trace(
        &self,
        request: super::NewOutboundMessage,
        trace: &LogTrace,
    ) -> Result<(super::MessageSummary, bool), super::MailboxError> {
        let started = Instant::now();
        let result = self.queue_outbound_inner(request);
        let observer = Observer::new(trace.clone());
        observer.report(
            "outbound",
            "enqueue",
            if result.is_ok() { "accepted" } else { "failed" },
            started,
            None,
            result.as_ref().ok().map(|(summary, _)| summary.id.as_str()),
        );
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use product_os_log_trace::{
        tracing::{product_os_server_default_policy, validate_policy_coverage},
        EmitError, EventHook,
    };
    use std::sync::{Arc, Mutex};

    #[derive(Default)]
    struct Capture(Mutex<Vec<EventContext>>);
    impl EventHook for Capture {
        fn emit(&self, event: &Event<'_>) -> Result<(), EmitError> {
            event.validate().unwrap();
            self.0.lock().unwrap().push(event.context);
            Ok(())
        }
    }

    #[test]
    fn mailbox_policy_and_operation_correlation() {
        for descriptor in [&COMPLETED, &FAILED] {
            validate_policy_coverage(
                descriptor,
                product_os_server_default_policy(descriptor.code.as_str()),
                &[],
            )
            .unwrap();
        }
        let capture = Arc::new(Capture::default());
        let observer = Observer::new(LogTrace::from_arc(capture.clone()));
        observer.report(
            "webhook",
            "delivery",
            "unconfirmed",
            Instant::now(),
            Some(2),
            Some("00000000-0000-0000-0000-000000000001"),
        );
        assert!(capture.0.lock().unwrap()[0].operation_id.is_some());
    }
}
