//! Adapter from validated analytics events to Product OS Store's outbox.

use crate::{
    capture_events::{self, CaptureOperation},
    AnalyticsEvent,
};
use async_trait::async_trait;
use chrono::Duration;
use product_os_log_trace::LogTrace;
use product_os_store::analytics_outbox::{AnalyticsEventRecord, AnalyticsOutbox};
use std::sync::Arc;
use thiserror::Error;

/// Errors returned by the storage-backed analytics capture facade.
#[derive(Clone, Copy, Debug, Error, Eq, PartialEq)]
pub enum AnalyticsCaptureError {
    /// The event did not satisfy the canonical envelope and privacy rules.
    #[error("analytics event is invalid")]
    InvalidEvent,
    /// Durable storage did not accept the event.
    #[error("analytics persistence failed")]
    Persistence,
}

/// Capture facade that validates and writes canonical events to a Product OS outbox.
#[derive(Clone)]
pub struct StoreAnalyticsCapture {
    outbox: Arc<dyn AnalyticsOutbox>,
    retention: Duration,
    log_trace: LogTrace,
}

impl StoreAnalyticsCapture {
    /// Create a capture facade with a caller-selected retention period.
    pub fn new(outbox: Arc<dyn AnalyticsOutbox>, retention: Duration) -> Self {
        Self {
            outbox,
            retention,
            log_trace: LogTrace::noop(),
        }
    }

    /// Attach diagnostics for validation and durable append outcomes.
    pub fn with_log_trace(mut self, log_trace: LogTrace) -> Self {
        self.log_trace = log_trace;
        self
    }

    /// Validate, serialize, and persist an event with its destination rows.
    pub async fn capture(
        &self,
        event: &AnalyticsEvent,
        destinations: &[String],
    ) -> Result<(), AnalyticsCaptureError> {
        self.capture_in_transaction(&[], event, destinations).await
    }

    /// Capture an event in the same Product OS Store transaction as application statements.
    ///
    /// Use this only when the product write and analytics outbox share the same
    /// relational database. The statement strings use the storage crate's
    /// backend-neutral transaction boundary; this crate does not depend on a
    /// concrete database driver.
    pub async fn capture_in_transaction(
        &self,
        application_statements: &[String],
        event: &AnalyticsEvent,
        destinations: &[String],
    ) -> Result<(), AnalyticsCaptureError> {
        let mut operation = CaptureOperation::new(
            &self.log_trace,
            destinations.len(),
            application_statements.len(),
        );
        event.validate().map_err(|error| {
            operation.finish(&capture_events::REJECTED, error.diagnostic_reason(), "rejected", "The event failed the named local contract requirement; nothing was appended. Check schema, consent, source, context, and allowed properties without logging event content.");
            AnalyticsCaptureError::InvalidEvent
        })?;
        operation.stage = "retention";
        let retention_until = event.received_at.checked_add_signed(self.retention).ok_or_else(|| {
            operation.finish(&capture_events::REJECTED, "retention_out_of_range", "rejected", "The retention timestamp exceeds the supported date range; check configured retention and event receipt time. Nothing was appended.");
            AnalyticsCaptureError::InvalidEvent
        })?;
        operation.stage = "serialize";
        let payload = serde_json::to_string(event).map_err(|_| {
            operation.finish(&capture_events::FAILED, "serialization_failed", "failed", "The validated event could not be serialized; nothing was appended. Check envelope serialization compatibility.");
            AnalyticsCaptureError::InvalidEvent
        })?;
        let record = AnalyticsEventRecord {
            event_id: event.event_id.to_string(),
            event_name: event.event_name.as_str().to_owned(),
            schema_version: i64::from(event.schema_version),
            occurred_at: event.occurred_at.to_rfc3339(),
            received_at: event.received_at.to_rfc3339(),
            source: match event.source {
                crate::EventSource::Web => "web",
                crate::EventSource::Api => "api",
                crate::EventSource::System => "system",
            }
            .to_owned(),
            payload,
            retention_until: Some(retention_until.to_rfc3339()),
        };
        operation.stage = "append";
        self.outbox
            .append_in_transaction(application_statements, &record, destinations)
            .await
            .map_err(|error| {
                let (reason, cause) = error.diagnostic_detail();
                operation.finish(&capture_events::FAILED, reason, "failed", &format!("The outbox append failed; capture was not confirmed. Consult the storage transaction outcome before retrying. {cause}"));
                AnalyticsCaptureError::Persistence
            })?;
        operation.finish(&capture_events::COMPLETED, if destinations.is_empty() { "no_destinations" } else { "append_accepted" }, "accepted", if destinations.is_empty() {
            "The outbox accepted the event with no requested delivery destinations; no delivery was scheduled by this capture call."
        } else {
            "The outbox accepted the append request; counts describe requested entries, which may already exist. Provider delivery and downstream processing are not confirmed."
        });
        Ok(())
    }
}

/// Generic event capture interface for application-specific capture adapters.
#[async_trait]
pub trait AnalyticsCapture: Send + Sync {
    /// Validate and durably capture an event for the requested destinations.
    async fn capture_event(
        &self,
        event: &AnalyticsEvent,
        destinations: &[String],
    ) -> Result<(), AnalyticsCaptureError>;
}

#[async_trait]
impl AnalyticsCapture for StoreAnalyticsCapture {
    async fn capture_event(
        &self,
        event: &AnalyticsEvent,
        destinations: &[String],
    ) -> Result<(), AnalyticsCaptureError> {
        self.capture(event, destinations).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Environment, EventName, EventSource};
    use chrono::Utc;
    use product_os_store::analytics_outbox::{AnalyticsOutbox, MemoryAnalyticsOutbox};
    use serde_json::json;
    use std::collections::BTreeMap;

    fn valid_event() -> AnalyticsEvent {
        let now = Utc::now();
        AnalyticsEvent::new(
            EventName::EventCreated,
            EventSource::Api,
            Environment::Production,
            now,
            now,
            None,
            BTreeMap::from([("event_type".into(), json!("wedding"))]),
        )
        .unwrap()
    }

    #[tokio::test]
    async fn capture_persists_event_and_destination_with_retention() {
        let outbox = MemoryAnalyticsOutbox::default();
        let capture = StoreAnalyticsCapture::new(Arc::new(outbox.clone()), Duration::days(90));
        let event = valid_event();

        capture.capture(&event, &["ga4".into()]).await.unwrap();

        let status = outbox.status("ga4").await.unwrap();
        assert_eq!(status.pending, 1);
        let claims = outbox
            .claim(
                "ga4",
                &(event.received_at + Duration::seconds(1)).to_rfc3339(),
                &(event.received_at + Duration::seconds(61)).to_rfc3339(),
                1,
            )
            .await
            .unwrap();
        assert_eq!(claims.len(), 1);
        assert_eq!(claims[0].event.event_name, "event_created");
        let retention = claims[0].event.retention_until.as_deref().unwrap();
        assert_eq!(
            retention,
            (event.received_at + Duration::days(90)).to_rfc3339()
        );
    }

    #[tokio::test]
    async fn capture_revalidates_mutated_events_before_storage() {
        let outbox = MemoryAnalyticsOutbox::default();
        let capture = StoreAnalyticsCapture::new(Arc::new(outbox.clone()), Duration::days(90));
        let mut event = valid_event();
        event
            .properties
            .insert("email".into(), json!("visitor@example.test"));

        assert_eq!(
            capture.capture(&event, &["ga4".into()]).await,
            Err(AnalyticsCaptureError::InvalidEvent)
        );
        assert_eq!(outbox.status("ga4").await.unwrap().pending, 0);
    }
    #[tokio::test]
    async fn diagnostic_capture_reports_actual_boundaries_and_excludes_values() {
        use crate::test_support::{diagnostic_trace, has, FaultOutbox};
        let (trace, events) = diagnostic_trace();
        let outbox = MemoryAnalyticsOutbox::default();
        let capture = StoreAnalyticsCapture::new(Arc::new(outbox.clone()), Duration::days(90))
            .with_log_trace(trace.clone());
        let event = valid_event();
        capture
            .capture(
                &event,
                &["PRIVATE_DESTINATION".into(), "PRIVATE_DESTINATION".into()],
            )
            .await
            .unwrap();
        // Repeated destination entries are requests, not two confirmed insertions.
        assert_eq!(
            outbox.status("PRIVATE_DESTINATION").await.unwrap().pending,
            1
        );
        capture.capture(&event, &[]).await.unwrap();
        let mut invalid = event.clone();
        invalid
            .properties
            .insert("email".into(), json!("PRIVATE_EMAIL"));
        assert_eq!(
            capture.capture(&invalid, &[]).await,
            Err(AnalyticsCaptureError::InvalidEvent)
        );
        let failing = StoreAnalyticsCapture::new(
            Arc::new(FaultOutbox {
                inner: outbox,
                fail: "append",
            }),
            Duration::days(90),
        )
        .with_log_trace(trace.clone());
        assert_eq!(
            failing
                .capture_in_transaction(
                    &["PRIVATE_SQL".into()],
                    &event,
                    &["PRIVATE_DESTINATION".into()]
                )
                .await,
            Err(AnalyticsCaptureError::Persistence)
        );
        let overflow =
            StoreAnalyticsCapture::new(Arc::new(MemoryAnalyticsOutbox::default()), Duration::MAX)
                .with_log_trace(trace);
        assert_eq!(
            overflow.capture(&event, &[]).await,
            Err(AnalyticsCaptureError::InvalidEvent)
        );
        let records = events.0.lock().unwrap();
        assert_eq!(records.len(), 5);
        assert_eq!(records[0].0, capture_events::COMPLETED.code.as_str());
        assert!(has(&records[0].1, "destination_count", "2"));
        assert!(has(&records[1].1, "reason", "no_destinations"));
        assert_eq!(records[2].0, capture_events::REJECTED.code.as_str());
        assert!(has(&records[2].1, "stage", "event_validate"));
        assert!(has(&records[2].1, "reason", "property_not_allowed"));
        assert_eq!(records[3].0, capture_events::FAILED.code.as_str());
        assert!(has(&records[3].1, "stage", "append"));
        assert!(has(&records[3].1, "statement_count", "1"));
        assert!(has(
            &records[3].1,
            "reason",
            product_os_store::ProductOSStoreError::ConnectionError(String::new())
                .diagnostic_detail()
                .0
        ));
        assert!(has(&records[4].1, "reason", "retention_out_of_range"));
        assert!(!format!("{records:?}").contains("PRIVATE_"));
        for descriptor in capture_events::ALL {
            assert_eq!(
                product_os_log_trace::tracing::validate_policy_coverage(
                    descriptor,
                    product_os_log_trace::tracing::product_os_server_default_policy(
                        descriptor.code.as_str()
                    ),
                    &[]
                ),
                Ok(())
            );
        }
    }

    #[tokio::test]
    async fn diagnostic_capture_drop_does_not_claim_commit_or_rollback() {
        use crate::test_support::{diagnostic_trace, has, FaultOutbox};
        use std::{future::Future, task::Poll};
        let (trace, events) = diagnostic_trace();
        let capture = StoreAnalyticsCapture::new(
            Arc::new(FaultOutbox {
                inner: MemoryAnalyticsOutbox::default(),
                fail: "append_pending",
            }),
            Duration::days(90),
        )
        .with_log_trace(trace);
        let event = valid_event();
        let destinations = ["PRIVATE_DESTINATION".into()];
        let mut future = Box::pin(capture.capture(&event, &destinations));
        std::future::poll_fn(|cx| {
            assert!(future.as_mut().poll(cx).is_pending());
            Poll::Ready(())
        })
        .await;
        assert!(events.0.lock().unwrap().is_empty());
        drop(future);
        let records = events.0.lock().unwrap();
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].0, capture_events::INTERRUPTED.code.as_str());
        assert!(has(&records[0].1, "stage", "append"));
        assert!(has(&records[0].1, "outcome", "unconfirmed"));
        assert!(!format!("{records:?}").contains("PRIVATE_"));
    }
}
