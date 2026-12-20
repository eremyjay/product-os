//! Destination-neutral leased delivery orchestration.

use crate::{AnalyticsDestination, AnalyticsEvent, DestinationError};
use chrono::{DateTime, Duration, Utc};
use product_os_store::analytics_outbox::AnalyticsOutbox;
use serde::Serialize;
use std::{sync::Arc, time::Instant};
use thiserror::Error;

/// Bounded delivery policy for one invocation of the dispatcher.
#[derive(Clone, Copy, Debug)]
pub struct DispatcherConfig {
    /// Maximum number of events claimed per invocation (clamped to 500).
    pub batch_size: usize,
    /// How long a claimed item stays leased.
    pub lease_duration: Duration,
    /// Maximum number of delivery attempts before dead-lettering.
    pub max_attempts: u32,
    /// Initial retry delay.
    pub base_backoff: Duration,
    /// Maximum exponential retry delay before jitter.
    pub max_backoff: Duration,
    /// Maximum deterministic per-event jitter added to the retry delay.
    pub max_jitter: Duration,
}

impl Default for DispatcherConfig {
    fn default() -> Self {
        Self {
            batch_size: 8,
            lease_duration: Duration::seconds(60),
            max_attempts: 8,
            base_backoff: Duration::seconds(30),
            max_backoff: Duration::hours(6),
            max_jitter: Duration::seconds(29),
        }
    }
}

/// Payload-free result of one delivery invocation, suitable for status logs.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct DispatchReport {
    /// Destination that was processed.
    pub destination: &'static str,
    /// Rows claimed by this invocation.
    pub claimed: u64,
    /// Rows acknowledged as delivered.
    pub delivered: u64,
    /// Transient failures returned to the retry queue.
    pub retried: u64,
    /// Invalid or exhausted events moved to the dead-letter state.
    pub dead_letter: u64,
    /// Rows whose lease was no longer current when state was updated.
    pub lease_lost: u64,
    /// Total time spent calling the destination, in milliseconds.
    pub destination_latency_ms_total: u64,
    /// Longest individual destination call, in milliseconds.
    pub destination_latency_ms_max: u64,
}

/// A sanitized dispatcher failure that does not expose provider or database data.
#[derive(Clone, Copy, Debug, Error, PartialEq, Eq)]
#[error("analytics dispatcher storage operation failed")]
pub struct DispatchError;

/// Delivers leased outbox events to one provider without tying producers to it.
pub struct AnalyticsDispatcher {
    outbox: Arc<dyn AnalyticsOutbox>,
    destination: Arc<dyn AnalyticsDestination>,
    config: DispatcherConfig,
    log_trace: product_os_log_trace::LogTrace,
}

struct DispatchObservation<'a> {
    trace: &'a product_os_log_trace::LogTrace,
    started: Instant,
    operation: &'static str,
    confirmed: DispatchReport,
    finished: bool,
}

impl DispatchObservation<'_> {
    fn observe(&mut self, operation: &'static str, report: &DispatchReport) {
        self.operation = operation;
        self.confirmed = report.clone();
    }
}

impl Drop for DispatchObservation<'_> {
    fn drop(&mut self) {
        if !self.finished {
            let duration = self.started.elapsed().as_millis().min(u64::MAX as u128) as u64;
            let emit = || {
                crate::outbox_events::interrupted(self.trace, self.operation, &self.confirmed, duration)
            };
            if std::thread::panicking() {
                let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(emit));
            } else {
                emit();
            }
        }
    }
}

impl AnalyticsDispatcher {
    /// Build a dispatcher for one configured destination.
    pub fn new(
        outbox: Arc<dyn AnalyticsOutbox>,
        destination: Arc<dyn AnalyticsDestination>,
        config: DispatcherConfig,
    ) -> Self {
        Self {
            outbox,
            destination,
            config,
            log_trace: product_os_log_trace::LogTrace::noop(),
        }
    }

    /// Attach the host hook for outbox transitions and partial-failure summaries.
    pub fn with_log_trace(mut self, trace: product_os_log_trace::LogTrace) -> Self {
        self.log_trace = trace;
        self
    }

    /// Claim and process one bounded batch at the supplied UTC time.
    pub async fn dispatch_once(&self, now: DateTime<Utc>) -> Result<DispatchReport, DispatchError> {
        let mut observation = DispatchObservation {
            trace: &self.log_trace,
            started: Instant::now(),
            operation: "claim",
            confirmed: DispatchReport {
                destination: self.destination.name(),
                ..DispatchReport::default()
            },
            finished: false,
        };
        let result = self.dispatch_inner(now, &mut observation).await;
        observation.finished = true;
        result
    }

    async fn dispatch_inner(
        &self,
        now: DateTime<Utc>,
        observation: &mut DispatchObservation<'_>,
    ) -> Result<DispatchReport, DispatchError> {
        let started = Instant::now();
        let elapsed = || started.elapsed().as_millis().min(u64::MAX as u128) as u64;
        let name = self.destination.name();
        let mut report = DispatchReport {
            destination: name,
            ..DispatchReport::default()
        };
        let now_text = now.to_rfc3339();
        let lease_until = (now + self.config.lease_duration).to_rfc3339();
        observation.observe("claim", &report);
        let claims = self
            .outbox
            .claim(
                name,
                &now_text,
                &lease_until,
                self.config.batch_size.min(500),
            )
            .await
            .map_err(|error| {
                crate::outbox_events::storage_failed(
                    &self.log_trace,
                    "claim",
                    &error,
                    &report,
                    elapsed(),
                );
                DispatchError
            })?;
        report.claimed = claims.len() as u64;

        for claim in claims {
            let Some(lease_token) = claim.delivery.lease_token.as_deref() else {
                report.lease_lost += 1;
                crate::outbox_events::transition(
                    &self.log_trace,
                    "lease",
                    "token_missing",
                    &report,
                    elapsed(),
                    claim.delivery.attempt_count,
                    None,
                    None,
                );
                continue;
            };
            let event = serde_json::from_str::<AnalyticsEvent>(&claim.event.payload)
                .map_err(|error| {
                    let reason = match error.classify() {
                        serde_json::error::Category::Io => "payload_read_failed",
                        serde_json::error::Category::Syntax => "payload_syntax",
                        serde_json::error::Category::Data => "payload_shape",
                        serde_json::error::Category::Eof => "payload_truncated",
                    };
                    ("event_decode", reason)
                })
                .and_then(|event| {
                    event
                        .validate()
                        .map_err(|error| ("event_validate", error.diagnostic_reason()))?;
                    Ok(event)
                });
            let input_failure = event.as_ref().err().copied();
            let outcome = match event {
                Ok(event) => {
                    observation.observe("destination", &report);
                    let delivery_started = Instant::now();
                    let result = self.destination.deliver(&event).await;
                    let latency_ms =
                        delivery_started.elapsed().as_millis().min(u64::MAX as u128) as u64;
                    report.destination_latency_ms_total = report
                        .destination_latency_ms_total
                        .saturating_add(latency_ms);
                    report.destination_latency_ms_max =
                        report.destination_latency_ms_max.max(latency_ms);
                    result
                }
                Err(_) => Err(DestinationError {
                    code: "event_invalid",
                    retryable: false,
                }),
            };

            if let Err(error) = &outcome {
                crate::outbox_events::transition(
                    &self.log_trace,
                    input_failure.map_or("destination", |(stage, _)| stage),
                    input_failure.map_or(
                        if error.retryable {
                            "retryable_failure"
                        } else {
                            "permanent_failure"
                        },
                        |(_, reason)| reason,
                    ),
                    &report,
                    elapsed(),
                    claim.delivery.attempt_count,
                    None,
                    Some(error.code),
                );
            }
            match outcome {
                Ok(()) => {
                    observation.observe("acknowledge", &report);
                    if self
                        .outbox
                        .acknowledge(
                            &claim.event.event_id,
                            name,
                            lease_token,
                            &Utc::now().to_rfc3339(),
                        )
                        .await
                        .map_err(|error| {
                            crate::outbox_events::storage_failed(
                                &self.log_trace,
                                "acknowledge",
                                &error,
                                &report,
                                elapsed(),
                            );
                            DispatchError
                        })?
                    {
                        report.delivered += 1;
                        crate::outbox_events::transition(
                            &self.log_trace,
                            "acknowledge",
                            "acknowledged",
                            &report,
                            elapsed(),
                            claim.delivery.attempt_count,
                            None,
                            None,
                        );
                    } else {
                        report.lease_lost += 1;
                        crate::outbox_events::transition(
                            &self.log_trace,
                            "acknowledge_lease",
                            "lease_stale",
                            &report,
                            elapsed(),
                            claim.delivery.attempt_count,
                            None,
                            None,
                        );
                    }
                }
                Err(error)
                    if !error.retryable
                        || claim.delivery.attempt_count >= self.config.max_attempts.max(1) =>
                {
                    observation.observe("dead_letter", &report);
                    if self
                        .outbox
                        .dead_letter(&claim.event.event_id, name, lease_token, error.code)
                        .await
                        .map_err(|error| {
                            crate::outbox_events::storage_failed(
                                &self.log_trace,
                                "dead_letter",
                                &error,
                                &report,
                                elapsed(),
                            );
                            DispatchError
                        })?
                    {
                        report.dead_letter += 1;
                        crate::outbox_events::transition(
                            &self.log_trace,
                            "dead_letter",
                            if error.retryable {
                                "attempts_exhausted"
                            } else {
                                "permanent_failure"
                            },
                            &report,
                            elapsed(),
                            claim.delivery.attempt_count,
                            None,
                            Some(error.code),
                        );
                    } else {
                        report.lease_lost += 1;
                        crate::outbox_events::transition(
                            &self.log_trace,
                            "dead_letter_lease",
                            "lease_stale",
                            &report,
                            elapsed(),
                            claim.delivery.attempt_count,
                            None,
                            None,
                        );
                    }
                }
                Err(error) => {
                    observation.observe("retry", &report);
                    let next_attempt_at = retry_time(
                        now,
                        claim.delivery.attempt_count,
                        &claim.event.event_id,
                        self.config,
                    );
                    if self
                        .outbox
                        .retry(
                            &claim.event.event_id,
                            name,
                            lease_token,
                            &next_attempt_at.to_rfc3339(),
                            error.code,
                        )
                        .await
                        .map_err(|error| {
                            crate::outbox_events::storage_failed(
                                &self.log_trace,
                                "retry",
                                &error,
                                &report,
                                elapsed(),
                            );
                            DispatchError
                        })?
                    {
                        report.retried += 1;
                        crate::outbox_events::transition(
                            &self.log_trace,
                            "retry",
                            "retryable_failure",
                            &report,
                            elapsed(),
                            claim.delivery.attempt_count,
                            Some((next_attempt_at - now).num_milliseconds().max(0) as u64),
                            Some(error.code),
                        );
                    } else {
                        report.lease_lost += 1;
                        crate::outbox_events::transition(
                            &self.log_trace,
                            "retry_lease",
                            "lease_stale",
                            &report,
                            elapsed(),
                            claim.delivery.attempt_count,
                            None,
                            None,
                        );
                    }
                }
            }
        }
        crate::outbox_events::completed(&self.log_trace, &report, elapsed());
        Ok(report)
    }
}

fn retry_time(
    now: DateTime<Utc>,
    attempt_count: u32,
    event_id: &str,
    config: DispatcherConfig,
) -> DateTime<Utc> {
    let exponent = attempt_count.saturating_sub(1).min(10);
    let base_seconds = config.base_backoff.num_seconds().max(0);
    let max_seconds = config.max_backoff.num_seconds().max(base_seconds);
    let backoff_seconds = base_seconds
        .saturating_mul(1_i64 << exponent)
        .min(max_seconds);
    let jitter_limit = config.max_jitter.num_seconds().max(0);
    let jitter_seconds = if jitter_limit == 0 {
        0
    } else {
        i64::from(event_id.as_bytes().first().copied().unwrap_or_default())
            % jitter_limit.saturating_add(1)
    };
    now + Duration::seconds(backoff_seconds.saturating_add(jitter_seconds))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{diagnostic_trace, has, FaultOutbox};
    use crate::{AnalyticsEvent, Environment, EventName, EventSource};
    use chrono::Utc;
    use product_os_store::analytics_outbox::{
        AnalyticsEventRecord, AnalyticsOutbox, MemoryAnalyticsOutbox,
    };
    use std::{collections::VecDeque, sync::Mutex};

    struct TestDestination {
        outcomes: Mutex<VecDeque<Result<(), DestinationError>>>,
        calls: std::sync::atomic::AtomicUsize,
    }

    impl TestDestination {
        fn new(outcomes: impl IntoIterator<Item = Result<(), DestinationError>>) -> Self {
            Self {
                outcomes: Mutex::new(outcomes.into_iter().collect()),
                calls: std::sync::atomic::AtomicUsize::new(0),
            }
        }
    }

    #[async_trait::async_trait]
    impl AnalyticsDestination for TestDestination {
        fn name(&self) -> &'static str {
            "test"
        }

        async fn deliver(&self, _event: &AnalyticsEvent) -> Result<(), DestinationError> {
            self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            self.outcomes.lock().unwrap().pop_front().unwrap_or(Ok(()))
        }
    }

    struct PendingDestination;
    #[async_trait::async_trait]
    impl AnalyticsDestination for PendingDestination {
        fn name(&self) -> &'static str {
            "test"
        }
        async fn deliver(&self, _: &AnalyticsEvent) -> Result<(), DestinationError> {
            std::future::pending().await
        }
    }

    struct OnceThenPending(std::sync::atomic::AtomicUsize);
    #[async_trait::async_trait]
    impl AnalyticsDestination for OnceThenPending {
        fn name(&self) -> &'static str {
            "test"
        }
        async fn deliver(&self, _: &AnalyticsEvent) -> Result<(), DestinationError> {
            if self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst) == 0 {
                Ok(())
            } else {
                std::future::pending().await
            }
        }
    }

    fn record(event_id: &str, payload: String, now: DateTime<Utc>) -> AnalyticsEventRecord {
        AnalyticsEventRecord {
            event_id: event_id.into(),
            event_name: "event_created".into(),
            schema_version: 1,
            occurred_at: now.to_rfc3339(),
            received_at: now.to_rfc3339(),
            source: "api".into(),
            payload,
            retention_until: Some((now + Duration::days(90)).to_rfc3339()),
        }
    }

    fn valid_payload(now: DateTime<Utc>) -> String {
        let event = AnalyticsEvent::new(
            EventName::EventCreated,
            EventSource::Api,
            Environment::Production,
            now,
            now,
            None,
            Default::default(),
        )
        .unwrap();
        serde_json::to_string(&event).unwrap()
    }

    async fn outbox_with_event(now: DateTime<Utc>, payload: String) -> MemoryAnalyticsOutbox {
        let outbox = MemoryAnalyticsOutbox::default();
        outbox.initialize().await.unwrap();
        outbox
            .append(&record("event-1", payload, now), &["test".into()])
            .await
            .unwrap();
        outbox
    }

    #[tokio::test]
    async fn dispatcher_acknowledges_valid_delivery() {
        let now = Utc::now();
        let outbox = outbox_with_event(now, valid_payload(now)).await;
        let destination = Arc::new(TestDestination::new([Ok(())]));
        let dispatcher = AnalyticsDispatcher::new(
            Arc::new(outbox.clone()),
            destination.clone(),
            DispatcherConfig::default(),
        );

        let report = dispatcher.dispatch_once(now).await.unwrap();
        assert_eq!(report.destination, "test");
        assert_eq!(report.claimed, 1);
        assert_eq!(report.delivered, 1);
        assert_eq!(report.dead_letter, 0);
        assert_eq!(
            destination.calls.load(std::sync::atomic::Ordering::SeqCst),
            1
        );
        assert_eq!(outbox.status("test").await.unwrap().delivered, 1);
    }

    #[tokio::test]
    async fn interrupted_dispatch_reports_in_flight_stage_and_confirmed_counts() {
        use std::future::Future;
        use std::task::Poll;

        for (fault, stage, outcome) in [
            ("claim_pending", "claim", Ok(())),
            ("destination", "destination", Ok(())),
            ("acknowledge_pending", "acknowledge", Ok(())),
            (
                "retry_pending",
                "retry",
                Err(DestinationError { code: "PRIVATE_PROVIDER", retryable: true }),
            ),
            (
                "dead_letter_pending",
                "dead_letter",
                Err(DestinationError { code: "PRIVATE_PROVIDER", retryable: false }),
            ),
        ] {
            let now = Utc::now();
            let inner = outbox_with_event(now, valid_payload(now)).await;
            let outbox = Arc::new(FaultOutbox { inner, fail: fault });
            let destination: Arc<dyn AnalyticsDestination> = if fault == "destination" {
                Arc::new(PendingDestination)
            } else {
                Arc::new(TestDestination::new([outcome]))
            };
            let (trace, capture) = diagnostic_trace();
            let dispatcher = AnalyticsDispatcher::new(outbox, destination, DispatcherConfig::default())
                .with_log_trace(trace);
            let mut dispatch = Box::pin(dispatcher.dispatch_once(now));
            std::future::poll_fn(|cx| {
                assert!(dispatch.as_mut().poll(cx).is_pending());
                Poll::Ready(())
            })
            .await;
            drop(dispatch);
            let events = capture.0.lock().unwrap();
            let interrupted: Vec<_> = events.iter().filter(|(code, _)| {
                code == crate::outbox_events::BATCH_INTERRUPTED.code.as_str()
            }).collect();
            assert_eq!(interrupted.len(), 1);
            let fields = &interrupted[0].1;
            assert!(has(fields, "operation", stage));
            assert!(has(fields, "outcome", "unconfirmed"));
            assert!(has(fields, "claimed", if stage == "claim" { "0" } else { "1" }));
            assert!(has(fields, "delivered", "0"));
            assert!(!format!("{events:?}").contains("PRIVATE_"));
        }
    }

    #[tokio::test]
    async fn interrupted_dispatch_retains_prior_acknowledgements() {
        use std::future::Future;
        use std::task::Poll;

        let now = Utc::now();
        let outbox = outbox_with_event(now, valid_payload(now)).await;
        outbox
            .append(&record("event-2", valid_payload(now), now), &["test".into()])
            .await
            .unwrap();
        let (trace, capture) = diagnostic_trace();
        let dispatcher = AnalyticsDispatcher::new(
            Arc::new(outbox.clone()),
            Arc::new(OnceThenPending(std::sync::atomic::AtomicUsize::new(0))),
            DispatcherConfig::default(),
        )
        .with_log_trace(trace);
        let mut dispatch = Box::pin(dispatcher.dispatch_once(now));
        std::future::poll_fn(|cx| {
            assert!(dispatch.as_mut().poll(cx).is_pending());
            Poll::Ready(())
        })
        .await;
        drop(dispatch);
        let events = capture.0.lock().unwrap();
        let (_, fields) = events
            .iter()
            .find(|(code, _)| code == crate::outbox_events::BATCH_INTERRUPTED.code.as_str())
            .unwrap();
        assert!(has(fields, "operation", "destination"));
        assert!(has(fields, "claimed", "2"));
        assert!(has(fields, "delivered", "1"));
        assert!(has(fields, "outcome", "unconfirmed"));
        assert_eq!(outbox.status("test").await.unwrap().delivered, 1);
    }

    #[tokio::test]
    async fn dispatcher_retries_then_dead_letters_exhausted_attempts() {
        let now = Utc::now();
        let outbox = outbox_with_event(now, valid_payload(now)).await;
        let transient = DestinationError {
            code: "temporary",
            retryable: true,
        };
        let destination = Arc::new(TestDestination::new([
            Err(transient.clone()),
            Err(transient),
        ]));
        let dispatcher = AnalyticsDispatcher::new(
            Arc::new(outbox.clone()),
            destination,
            DispatcherConfig {
                max_attempts: 2,
                ..DispatcherConfig::default()
            },
        );

        let first = dispatcher.dispatch_once(now).await.unwrap();
        assert_eq!(first.retried, 1);
        assert_eq!(outbox.status("test").await.unwrap().pending, 1);

        let second = dispatcher
            .dispatch_once(now + Duration::days(1))
            .await
            .unwrap();
        assert_eq!(second.dead_letter, 1);
        assert_eq!(outbox.status("test").await.unwrap().dead_letter, 1);
    }

    #[tokio::test]
    async fn dispatcher_dead_letters_invalid_payload_without_calling_destination() {
        let now = Utc::now();
        let outbox = outbox_with_event(now, "not-json".into()).await;
        let destination = Arc::new(TestDestination::new([]));
        let (trace, capture) = diagnostic_trace();
        let dispatcher = AnalyticsDispatcher::new(
            Arc::new(outbox.clone()),
            destination.clone(),
            DispatcherConfig::default(),
        )
        .with_log_trace(trace);

        let report = dispatcher.dispatch_once(now).await.unwrap();
        assert_eq!(report.dead_letter, 1);
        let events = capture.0.lock().unwrap();
        assert!(events.iter().any(|(code, fields)| {
            code == crate::outbox_events::ATTEMPT_FAILED.code.as_str()
                && has(fields, "operation", "event_decode")
                && has(fields, "reason", "payload_syntax")
                && has(fields, "outcome", "rejected")
                && has(fields, "destination_reason", "event_invalid")
        }));
        assert!(!events
            .iter()
            .any(|(_, fields)| has(fields, "operation", "destination")));
        assert_eq!(
            destination.calls.load(std::sync::atomic::Ordering::SeqCst),
            0
        );
    }
    #[tokio::test]
    async fn diagnostic_dispatch_distinguishes_decode_and_validation_causes() {
        let now = Utc::now();
        let mut wrong_schema: serde_json::Value =
            serde_json::from_str(&valid_payload(now)).unwrap();
        wrong_schema["schema_version"] = serde_json::json!(999);
        let mut private_property: serde_json::Value =
            serde_json::from_str(&valid_payload(now)).unwrap();
        private_property["properties"]["email"] = serde_json::json!("PRIVATE_PAYLOAD");
        for (payload, stage, reason) in [
            ("{".to_owned(), "event_decode", "payload_truncated"),
            ("{}".to_owned(), "event_decode", "payload_shape"),
            ("not-json".to_owned(), "event_decode", "payload_syntax"),
            (wrong_schema.to_string(), "event_validate", "schema_version"),
            (
                private_property.to_string(),
                "event_validate",
                "property_not_allowed",
            ),
        ] {
            let outbox = outbox_with_event(now, payload).await;
            let destination = Arc::new(TestDestination::new([]));
            let (trace, capture) = diagnostic_trace();
            let dispatcher = AnalyticsDispatcher::new(
                Arc::new(outbox),
                destination.clone(),
                DispatcherConfig::default(),
            )
            .with_log_trace(trace);
            let report = dispatcher.dispatch_once(now).await.unwrap();
            assert_eq!(report.dead_letter, 1);
            assert_eq!(report.destination_latency_ms_total, 0);
            assert_eq!(report.destination_latency_ms_max, 0);
            assert_eq!(
                destination.calls.load(std::sync::atomic::Ordering::SeqCst),
                0
            );
            let events = capture.0.lock().unwrap();
            assert!(events.iter().any(|(code, fields)| code
                == crate::outbox_events::ATTEMPT_FAILED.code.as_str()
                && has(fields, "operation", stage)
                && has(fields, "reason", reason)
                && has(fields, "outcome", "rejected")));
            assert!(!format!("{events:?}").contains("PRIVATE_PAYLOAD"));
        }
    }

    #[tokio::test]
    async fn diagnostic_dispatch_transitions_counts_and_private_reason() {
        let now = Utc::now();
        let outbox = outbox_with_event(now, valid_payload(now)).await;
        let destination = Arc::new(TestDestination::new([
            Err(DestinationError {
                code: "PRIVATE_PROVIDER_CODE",
                retryable: true,
            }),
            Err(DestinationError {
                code: "PRIVATE_PROVIDER_CODE",
                retryable: true,
            }),
        ]));
        let (trace, capture) = diagnostic_trace();
        let dispatcher = AnalyticsDispatcher::new(
            Arc::new(outbox),
            destination,
            DispatcherConfig {
                max_attempts: 2,
                ..DispatcherConfig::default()
            },
        )
        .with_log_trace(trace);
        assert_eq!(dispatcher.dispatch_once(now).await.unwrap().retried, 1);
        assert_eq!(
            dispatcher
                .dispatch_once(now + Duration::days(1))
                .await
                .unwrap()
                .dead_letter,
            1
        );
        dispatcher
            .dispatch_once(now + Duration::days(2))
            .await
            .unwrap();
        let records = capture.0.lock().unwrap();
        assert!(records
            .iter()
            .any(|(_, f)| has(f, "outcome", "scheduled") && has(f, "attempt_count", "1")));
        assert!(records
            .iter()
            .any(|(_, f)| has(f, "reason", "attempts_exhausted") && has(f, "dead_letter", "1")));
        assert!(records
            .iter()
            .any(|(code, _)| code == crate::outbox_events::BATCH_IDLE.code.as_str()));
        assert!(!format!("{records:?}").contains("PRIVATE_"));
        for descriptor in crate::outbox_events::ALL {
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
    async fn diagnostic_dispatch_storage_errors_preserve_boundary_and_partial_counts() {
        for stage in ["claim", "acknowledge", "retry", "dead_letter"] {
            let now = Utc::now();
            let inner = outbox_with_event(now, valid_payload(now)).await;
            let outcome = if stage == "retry" || stage == "dead_letter" {
                Err(DestinationError {
                    code: "PRIVATE_PROVIDER_CODE",
                    retryable: stage == "retry",
                })
            } else {
                Ok(())
            };
            let (trace, capture) = diagnostic_trace();
            let dispatcher = AnalyticsDispatcher::new(
                Arc::new(FaultOutbox { inner, fail: stage }),
                Arc::new(TestDestination::new([outcome])),
                DispatcherConfig::default(),
            )
            .with_log_trace(trace);
            assert_eq!(
                dispatcher.dispatch_once(now).await.unwrap_err(),
                DispatchError
            );
            let records = capture.0.lock().unwrap();
            let last = records.last().unwrap();
            assert_eq!(last.0, crate::outbox_events::STORAGE_FAILED.code.as_str());
            assert!(has(&last.1, "operation", stage));
            assert!(has(&last.1, "delivered", "0"));
            assert!(has(
                &last.1,
                "claimed",
                if stage == "claim" { "0" } else { "1" }
            ));
            if stage == "retry" || stage == "dead_letter" {
                assert_eq!(
                    records[0].0,
                    crate::outbox_events::ATTEMPT_FAILED.code.as_str()
                );
            }
            assert!(!format!("{records:?}").contains("PRIVATE_"));
        }
    }
    #[tokio::test]
    async fn diagnostic_dispatch_lease_loss_does_not_claim_state_updates() {
        for stage in [
            "token_missing",
            "acknowledge_stale",
            "retry_stale",
            "dead_letter_stale",
        ] {
            let now = Utc::now();
            let inner = outbox_with_event(now, valid_payload(now)).await;
            let outcome = if stage == "retry_stale" || stage == "dead_letter_stale" {
                Err(DestinationError {
                    code: "PRIVATE_ERROR",
                    retryable: stage == "retry_stale",
                })
            } else {
                Ok(())
            };
            let destination = Arc::new(TestDestination::new([outcome]));
            let (trace, capture) = diagnostic_trace();
            let dispatcher = AnalyticsDispatcher::new(
                Arc::new(FaultOutbox { inner, fail: stage }),
                destination.clone(),
                DispatcherConfig::default(),
            )
            .with_log_trace(trace);
            let report = dispatcher.dispatch_once(now).await.unwrap();
            assert_eq!(report.lease_lost, 1);
            assert_eq!(report.delivered + report.retried + report.dead_letter, 0);
            if stage == "token_missing" {
                assert_eq!(
                    destination.calls.load(std::sync::atomic::Ordering::SeqCst),
                    0
                );
            }
            let records = capture.0.lock().unwrap();
            assert!(records.iter().any(|(code, fields)| code
                == crate::outbox_events::LEASE_LOST.code.as_str()
                && has(fields, "outcome", "not_updated")));
            assert!(!records.iter().any(|(code, _)| code
                == crate::outbox_events::DELIVERED.code.as_str()
                || code == crate::outbox_events::RETRY_SCHEDULED.code.as_str()
                || code == crate::outbox_events::DEAD_LETTERED.code.as_str()));
        }
    }
}
