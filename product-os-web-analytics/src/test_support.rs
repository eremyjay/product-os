//! Shared diagnostic capture and outbox fault fixtures.
use product_os_store::analytics_outbox::{
    AnalyticsEventRecord, AnalyticsOutbox, MemoryAnalyticsOutbox,
};
use std::sync::{Arc, Mutex};
#[derive(Default)]
pub(crate) struct Capture(pub(crate) Mutex<Vec<(String, Vec<(String, String)>)>>);
impl product_os_log_trace::EventHook for Capture {
    fn emit(
        &self,
        event: &product_os_log_trace::Event<'_>,
    ) -> Result<(), product_os_log_trace::EmitError> {
        use product_os_log_trace::FieldValue;
        event.validate().unwrap();
        let fields = event
            .fields
            .iter()
            .map(|f| {
                (
                    f.key.into(),
                    match f.value {
                        FieldValue::Code(v) => v.into(),
                        FieldValue::Explanation(v) => v.as_str().into(),
                        FieldValue::Count(v) | FieldValue::DurationMs(v) => v.to_string(),
                        _ => panic!("unexpected value"),
                    },
                )
            })
            .collect();
        self.0
            .lock()
            .unwrap()
            .push((event.descriptor.code.as_str().into(), fields));
        Ok(())
    }
}
pub(crate) fn diagnostic_trace() -> (product_os_log_trace::LogTrace, Arc<Capture>) {
    let capture = Arc::new(Capture::default());
    (
        product_os_log_trace::LogTrace::from_arc(capture.clone()),
        capture,
    )
}
pub(crate) fn has(fields: &[(String, String)], key: &str, value: &str) -> bool {
    fields.iter().any(|(k, v)| k == key && v == value)
}

pub(crate) struct FaultOutbox {
    pub(crate) inner: MemoryAnalyticsOutbox,
    pub(crate) fail: &'static str,
}
#[async_trait::async_trait]
impl AnalyticsOutbox for FaultOutbox {
    async fn initialize(&self) -> Result<(), product_os_store::ProductOSStoreError> {
        self.inner.initialize().await
    }
    async fn record_ingress_attempt(
        &self,
        client_key: &str,
        now_epoch_seconds: i64,
        window_seconds: i64,
        max_attempts: u64,
    ) -> Result<u64, product_os_store::ProductOSStoreError> {
        self.inner
            .record_ingress_attempt(client_key, now_epoch_seconds, window_seconds, max_attempts)
            .await
    }
    async fn append_in_transaction(
        &self,
        application_statements: &[String],
        event: &AnalyticsEventRecord,
        destinations: &[String],
    ) -> Result<(), product_os_store::ProductOSStoreError> {
        if self.fail == "append_pending" {
            return std::future::pending().await;
        }
        if self.fail == "append" {
            return Err(product_os_store::ProductOSStoreError::ConnectionError(
                "PRIVATE_DATABASE_ERROR".into(),
            ));
        }
        self.inner
            .append_in_transaction(application_statements, event, destinations)
            .await
    }
    async fn claim(
        &self,
        destination: &str,
        now: &str,
        lease_until: &str,
        limit: usize,
    ) -> Result<
        Vec<product_os_store::analytics_outbox::AnalyticsClaim>,
        product_os_store::ProductOSStoreError,
    > {
        if self.fail == "claim_pending" {
            return std::future::pending().await;
        }
        if self.fail == "claim" {
            return Err(product_os_store::ProductOSStoreError::ConnectionError(
                "PRIVATE_DATABASE_ERROR".into(),
            ));
        }
        let mut claims = self
            .inner
            .claim(destination, now, lease_until, limit)
            .await?;
        if self.fail == "token_missing" {
            for claim in &mut claims {
                claim.delivery.lease_token = None;
            }
        }
        Ok(claims)
    }
    async fn acknowledge(
        &self,
        event_id: &str,
        destination: &str,
        lease_token: &str,
        delivered_at: &str,
    ) -> Result<bool, product_os_store::ProductOSStoreError> {
        if self.fail == "acknowledge_pending" {
            return std::future::pending().await;
        }
        if self.fail == "acknowledge_stale" {
            return Ok(false);
        }
        if self.fail == "acknowledge" {
            return Err(product_os_store::ProductOSStoreError::ConnectionError(
                "PRIVATE_DATABASE_ERROR".into(),
            ));
        }
        self.inner
            .acknowledge(event_id, destination, lease_token, delivered_at)
            .await
    }
    async fn retry(
        &self,
        event_id: &str,
        destination: &str,
        lease_token: &str,
        next_attempt_at: &str,
        error: &str,
    ) -> Result<bool, product_os_store::ProductOSStoreError> {
        if self.fail == "retry_pending" {
            return std::future::pending().await;
        }
        if self.fail == "retry_stale" {
            return Ok(false);
        }
        if self.fail == "retry" {
            return Err(product_os_store::ProductOSStoreError::ConnectionError(
                "PRIVATE_DATABASE_ERROR".into(),
            ));
        }
        self.inner
            .retry(event_id, destination, lease_token, next_attempt_at, error)
            .await
    }
    async fn dead_letter(
        &self,
        event_id: &str,
        destination: &str,
        lease_token: &str,
        error: &str,
    ) -> Result<bool, product_os_store::ProductOSStoreError> {
        if self.fail == "dead_letter_pending" {
            return std::future::pending().await;
        }
        if self.fail == "dead_letter_stale" {
            return Ok(false);
        }
        if self.fail == "dead_letter" {
            return Err(product_os_store::ProductOSStoreError::ConnectionError(
                "PRIVATE_DATABASE_ERROR".into(),
            ));
        }
        self.inner
            .dead_letter(event_id, destination, lease_token, error)
            .await
    }
    async fn replay(
        &self,
        destination: &str,
        event_ids: &[String],
        next_attempt_at: &str,
    ) -> Result<u64, product_os_store::ProductOSStoreError> {
        self.inner
            .replay(destination, event_ids, next_attempt_at)
            .await
    }
    async fn purge_expired(
        &self,
        now: &str,
        limit: usize,
    ) -> Result<u64, product_os_store::ProductOSStoreError> {
        self.inner.purge_expired(now, limit).await
    }
    async fn status(
        &self,
        destination: &str,
    ) -> Result<
        product_os_store::analytics_outbox::AnalyticsOutboxStatus,
        product_os_store::ProductOSStoreError,
    > {
        self.inner.status(destination).await
    }
}
