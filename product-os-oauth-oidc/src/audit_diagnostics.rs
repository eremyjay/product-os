//! Observe the configured audit writer without exposing decision identifiers or payloads.

use crate::events;
use crate::security_audit::{SecurityAuditError, SecurityDecisionAuditor, SecurityDecisionRecord};
use product_os_log_trace::{
    Event, EventContext, EventDescriptor, EventField, Explanation, FieldValue, LogTrace,
};
use std::time::Instant;

struct Observation<'a> {
    trace: &'a LogTrace,
    context: EventContext,
    operation: &'static str,
    decision_outcome: &'static str,
    started: Instant,
    active: bool,
}

impl Observation<'_> {
    fn emit(
        &mut self,
        descriptor: &'static EventDescriptor,
        reason: &'static str,
        detail: &'static str,
    ) {
        self.active = false;
        let fields = [
            EventField::new("operation", FieldValue::Code(self.operation)),
            EventField::new("decision_outcome", FieldValue::Code(self.decision_outcome)),
            EventField::new("reason", FieldValue::Code(reason)),
            EventField::new(
                "explanation",
                FieldValue::Explanation(
                    Explanation::from_reviewed(detail).expect("reviewed audit guidance"),
                ),
            ),
            EventField::new(
                "duration_ms",
                FieldValue::DurationMs(
                    self.started.elapsed().as_millis().min(u64::MAX as u128) as u64
                ),
            ),
        ];
        let _ = self
            .trace
            .emit(&Event::new(descriptor, &fields).with_context(self.context));
    }
}

impl Drop for Observation<'_> {
    fn drop(&mut self) {
        if !self.active {
            return;
        }
        if std::thread::panicking() {
            // A host hook must not cause a second panic while the writer unwinds.
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                self.emit(&events::AUDIT_PANICKED, "audit_panicked",
                    "Audit observation ended during stack unwinding before a result was recorded. The writer or caller may have panicked, and a write may have occurred. Check the audit store before retrying.");
            }));
        } else {
            self.emit(&events::AUDIT_INTERRUPTED, "audit_interrupted",
                "The audit future was dropped before a result was observed. The writer may have committed the decision; check the audit store before retrying.");
        }
    }
}

pub(crate) async fn record(
    trace: &LogTrace,
    auditor: Option<&dyn SecurityDecisionAuditor>,
    record: SecurityDecisionRecord,
) -> Result<(), SecurityAuditError> {
    let mut observation = Observation {
        trace,
        context: EventContext {
            request_id: record.request_id,
            trace_id: None,
            span_id: None,
            operation_id: None,
        },
        operation: safe_operation(record.operation),
        decision_outcome: record.outcome.as_str(),
        started: Instant::now(),
        active: true,
    };
    let Some(auditor) = auditor else {
        observation.emit(&events::AUDIT_UNCONFIGURED, "auditor_unconfigured",
            "The host has no audit writer configured. No audit write was attempted; check host configuration if durable auditing is required.");
        return Ok(());
    };
    let result = auditor.record_decision(record).await;
    match result {
        Ok(()) => observation.emit(&events::AUDIT_ACKNOWLEDGED, "audit_acknowledged",
            "The configured audit writer acknowledged the decision. Durability depends on the host writer's implementation."),
        Err(_) => observation.emit(&events::AUDIT_FAILED, "audit_not_acknowledged",
            "The audit writer did not acknowledge the decision. A partial or completed write may exist; inspect the audit store before retrying."),
    }
    result
}

fn safe_operation(operation: &'static str) -> &'static str {
    if events::AUDIT_OPERATIONS.contains(&operation) {
        operation
    } else {
        "other"
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::security_audit::SecurityDecisionOutcome;
    use product_os_log_trace::{EmitError, EventHook, Identifier};
    use std::future::Future;
    use std::sync::{Arc, Mutex};
    use std::task::{Context, Waker};

    #[derive(Clone, Default)]
    struct Capture(Arc<Mutex<Vec<(String, EventContext)>>>);
    impl EventHook for Capture {
        fn emit(&self, event: &Event<'_>) -> Result<(), EmitError> {
            event.validate().unwrap();
            assert!(event.fields.iter().all(|field| {
                matches!(
                    field.key,
                    "operation" | "decision_outcome" | "reason" | "explanation" | "duration_ms"
                )
            }));
            self.0
                .lock()
                .unwrap()
                .push((event.descriptor.code.as_str().into(), event.context));
            Ok(())
        }
    }

    enum Writer {
        Ack,
        Fail,
        Pending,
        Panic,
    }
    #[async_trait::async_trait]
    impl SecurityDecisionAuditor for Writer {
        async fn record_decision(
            &self,
            _: SecurityDecisionRecord,
        ) -> Result<(), SecurityAuditError> {
            match self {
                Self::Ack => Ok(()),
                Self::Fail => Err(SecurityAuditError),
                Self::Pending => std::future::pending().await,
                Self::Panic => panic!("private writer failure"),
            }
        }
    }

    #[test]
    fn audit_observes_ack_failure_cancellation_unconfigured_and_unwind() {
        assert_eq!(safe_operation("token"), "token");
        assert_eq!(safe_operation("private_operation"), "other");
        let capture = Capture::default();
        let trace = LogTrace::new(capture.clone());
        let id = Identifier([7; 16]);
        let record_value = SecurityDecisionRecord::new(
            "private_operation",
            SecurityDecisionOutcome::Allowed,
            "private_reason",
            "private_auth",
            Some(200),
            Some(id),
        )
        .with_internal_identifiers(Some(Identifier([8; 16])), Some(Identifier([9; 16])));
        let mut context = Context::from_waker(Waker::noop());
        for (writer, expected) in [
            (Some(Writer::Ack), "product_os.oauth.audit.acknowledged"),
            (Some(Writer::Fail), "product_os.oauth.audit.failed"),
            (Some(Writer::Pending), "product_os.oauth.audit.interrupted"),
            (None, "product_os.oauth.audit.unconfigured"),
            (Some(Writer::Panic), "product_os.oauth.audit.panicked"),
        ] {
            let mut future = Box::pin(record(
                &trace,
                writer.as_ref().map(|w| w as &dyn SecurityDecisionAuditor),
                record_value,
            ));
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                future.as_mut().poll(&mut context)
            }));
            match &writer {
                Some(Writer::Pending) => assert!(result.unwrap().is_pending()),
                Some(Writer::Panic) => assert!(result.is_err()),
                Some(Writer::Fail) => assert_eq!(
                    result.unwrap(),
                    std::task::Poll::Ready(Err(SecurityAuditError))
                ),
                _ => assert_eq!(result.unwrap(), std::task::Poll::Ready(Ok(()))),
            }
            drop(future);
            let events = capture.0.lock().unwrap();
            let (code, context) = events.last().unwrap();
            assert_eq!(code, expected);
            assert_eq!(context.request_id, Some(id));
        }
        assert_eq!(capture.0.lock().unwrap().len(), 5);
    }
}
