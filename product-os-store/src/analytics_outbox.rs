//! Durable analytics events and destination delivery state.
//!
//! This is a delivery outbox, not an event-sourcing API. The relational adapter
//! uses the application's already-connected Product OS relational store; the
//! memory adapter is intended for deterministic development use.

use crate::{ProductOSRelationalStore, ProductOSStoreError};
use async_trait::async_trait;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

/// Provider-neutral immutable event row stored by the outbox.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AnalyticsEventRecord {
    /// Stable event UUID or equivalent deduplication key.
    pub event_id: String,
    /// Canonical event name.
    pub event_name: String,
    /// Event contract version.
    pub schema_version: i64,
    /// Source occurrence time in RFC 3339 UTC form.
    pub occurred_at: String,
    /// Durable acceptance time in RFC 3339 UTC form.
    pub received_at: String,
    /// Trusted event source (`web`, `api`, or `system`).
    pub source: String,
    /// Sanitized serialized envelope.
    pub payload: String,
    /// Optional retention deadline in RFC 3339 UTC form.
    pub retention_until: Option<String>,
}

/// Current state of an event's delivery to one destination.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AnalyticsDeliveryRecord {
    /// Event identifier.
    pub event_id: String,
    /// Destination identifier, such as `ga4`.
    pub destination: String,
    /// `pending`, `delivered`, or `dead_letter`.
    pub state: String,
    /// Number of attempts started.
    pub attempt_count: u32,
    /// Earliest eligible retry time in RFC 3339 UTC form.
    pub next_attempt_at: String,
    /// Current lease expiry, if claimed by a dispatcher.
    pub lease_until: Option<String>,
    /// Token identifying the current claim, if leased.
    pub lease_token: Option<String>,
    /// Successful delivery time, if delivered.
    pub delivered_at: Option<String>,
    /// Sanitized and bounded last error summary.
    pub last_error: Option<String>,
}

/// Event and delivery pair returned by a successful claim.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AnalyticsClaim {
    /// Canonical event payload and metadata.
    pub event: AnalyticsEventRecord,
    /// Delivery state with the active lease token.
    pub delivery: AnalyticsDeliveryRecord,
}

/// Bounded operational counters for one destination.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AnalyticsOutboxStatus {
    /// Events waiting for delivery.
    pub pending: u64,
    /// Events held by an active lease.
    pub leased: u64,
    /// Successfully delivered events.
    pub delivered: u64,
    /// Events requiring operator review.
    pub dead_letter: u64,
    /// Oldest pending/leased event's acceptance timestamp.
    pub oldest_pending_at: Option<String>,
}

/// Durable analytics outbox operations shared by relational and memory stores.
#[async_trait]
pub trait AnalyticsOutbox: Send + Sync {
    /// Create the provider-neutral outbox tables if they do not exist.
    async fn initialize(&self) -> Result<(), ProductOSStoreError>;

    /// Record an ingress request in a shared, fixed-window rate counter.
    ///
    /// `client_key` must be a pseudonymous key, not a raw IP address or other
    /// direct identifier. The returned count includes this request and is
    /// capped at `max_attempts + 1` so repeated denied requests stay bounded.
    async fn record_ingress_attempt(
        &self,
        client_key: &str,
        now_epoch_seconds: i64,
        window_seconds: i64,
        max_attempts: u64,
    ) -> Result<u64, ProductOSStoreError>;

    /// Append an immutable event and initial destination rows idempotently.
    async fn append(
        &self,
        event: &AnalyticsEventRecord,
        destinations: &[String],
    ) -> Result<(), ProductOSStoreError> {
        self.append_in_transaction(&[], event, destinations).await
    }

    /// Append an event in the same storage transaction as application statements.
    ///
    /// Relational implementations execute both sets atomically. In-memory
    /// implementations reject non-empty application statements because they
    /// cannot provide a durable shared transaction.
    async fn append_in_transaction(
        &self,
        application_statements: &[String],
        event: &AnalyticsEventRecord,
        destinations: &[String],
    ) -> Result<(), ProductOSStoreError>;

    /// Atomically lease an ordered, bounded set of eligible destination rows.
    async fn claim(
        &self,
        destination: &str,
        now: &str,
        lease_until: &str,
        limit: usize,
    ) -> Result<Vec<AnalyticsClaim>, ProductOSStoreError>;

    /// Mark a claimed row delivered. Stale lease tokens are ignored.
    async fn acknowledge(
        &self,
        event_id: &str,
        destination: &str,
        lease_token: &str,
        delivered_at: &str,
    ) -> Result<bool, ProductOSStoreError>;

    /// Return a claimed row to pending state at the supplied retry time.
    async fn retry(
        &self,
        event_id: &str,
        destination: &str,
        lease_token: &str,
        next_attempt_at: &str,
        error: &str,
    ) -> Result<bool, ProductOSStoreError>;

    /// Move a claimed row to dead-letter state.
    async fn dead_letter(
        &self,
        event_id: &str,
        destination: &str,
        lease_token: &str,
        error: &str,
    ) -> Result<bool, ProductOSStoreError>;

    /// Requeue a caller-bounded list of dead-letter/delivered rows.
    async fn replay(
        &self,
        destination: &str,
        event_ids: &[String],
        next_attempt_at: &str,
    ) -> Result<u64, ProductOSStoreError>;

    /// Delete a bounded batch of events whose retention deadline has passed.
    async fn purge_expired(&self, now: &str, limit: usize) -> Result<u64, ProductOSStoreError>;

    /// Return delivery counters without event payloads.
    async fn status(&self, destination: &str)
        -> Result<AnalyticsOutboxStatus, ProductOSStoreError>;
}

/// Relational outbox backed by the same Product OS database as application state.
#[derive(Clone)]
pub struct RelationalAnalyticsOutbox {
    store: Arc<ProductOSRelationalStore>,
}

impl RelationalAnalyticsOutbox {
    /// Create an adapter around an already connected relational store.
    pub fn new(store: Arc<ProductOSRelationalStore>) -> Self {
        Self { store }
    }

    /// Atomically execute application statements and append the event/outbox rows.
    ///
    /// Use this when the app mutation and analytics outbox share the same
    /// relational database. Product OS Store owns the transaction boundary and
    /// the analytics crate does not depend on a database driver.
    pub async fn append_in_transaction(
        &self,
        application_statements: &[String],
        event: &AnalyticsEventRecord,
        destinations: &[String],
    ) -> Result<(), ProductOSStoreError> {
        <Self as AnalyticsOutbox>::append_in_transaction(
            self,
            application_statements,
            event,
            destinations,
        )
        .await
    }
}

#[async_trait]
impl AnalyticsOutbox for RelationalAnalyticsOutbox {
    async fn initialize(&self) -> Result<(), ProductOSStoreError> {
        self.store
            .execute_raw(
                "CREATE TABLE IF NOT EXISTS analytics_events (\
                    event_id TEXT PRIMARY KEY NOT NULL,\
                    event_name TEXT NOT NULL,\
                    schema_version INTEGER NOT NULL,\
                    occurred_at TEXT NOT NULL,\
                    received_at TEXT NOT NULL,\
                    source TEXT NOT NULL,\
                    payload TEXT NOT NULL,\
                    retention_until TEXT\
                )",
            )
            .await?;
        self.store
            .execute_raw(
                "CREATE INDEX IF NOT EXISTS analytics_events_retention \
                 ON analytics_events (retention_until, event_id)",
            )
            .await?;
        self.store
            .execute_raw(
                "CREATE TABLE IF NOT EXISTS analytics_deliveries (\
                    event_id TEXT NOT NULL,\
                    destination TEXT NOT NULL,\
                    state TEXT NOT NULL DEFAULT 'pending',\
                    attempt_count INTEGER NOT NULL DEFAULT 0,\
                    next_attempt_at TEXT NOT NULL,\
                    lease_until TEXT,\
                    lease_token TEXT,\
                    delivered_at TEXT,\
                    last_error TEXT,\
                    PRIMARY KEY (event_id, destination),\
                    FOREIGN KEY (event_id) REFERENCES analytics_events(event_id) ON DELETE CASCADE\
                )",
            )
            .await?;
        self.store
            .execute_raw(
                "CREATE INDEX IF NOT EXISTS analytics_deliveries_ready \
                 ON analytics_deliveries (destination, state, next_attempt_at, lease_until)",
            )
            .await?;
        self.store
            .execute_raw(
                "CREATE TABLE IF NOT EXISTS analytics_ingress_windows (\
                    client_key TEXT PRIMARY KEY NOT NULL,\
                    window_started_at BIGINT NOT NULL,\
                    request_count INTEGER NOT NULL,\
                    expires_at BIGINT NOT NULL\
                )",
            )
            .await?;
        self.store
            .execute_raw(
                "CREATE INDEX IF NOT EXISTS analytics_ingress_windows_expiry \
                 ON analytics_ingress_windows (expires_at)",
            )
            .await?;
        Ok(())
    }

    async fn record_ingress_attempt(
        &self,
        client_key: &str,
        now_epoch_seconds: i64,
        window_seconds: i64,
        max_attempts: u64,
    ) -> Result<u64, ProductOSStoreError> {
        validate_ingress_limit(client_key, now_epoch_seconds, window_seconds, max_attempts)?;
        let expires_at = now_epoch_seconds.saturating_add(window_seconds);
        let maximum_with_denial = max_attempts.saturating_add(1).min(i64::MAX as u64);
        let row = self
            .store
            .get_one_raw(&format!(
                "INSERT INTO analytics_ingress_windows \
                 (client_key, window_started_at, request_count, expires_at) \
                 VALUES ({}, {}, 1, {}) \
                 ON CONFLICT(client_key) DO UPDATE SET \
                 window_started_at = CASE \
                     WHEN analytics_ingress_windows.window_started_at + {} <= {} THEN {} \
                     ELSE analytics_ingress_windows.window_started_at END, \
                 request_count = CASE \
                     WHEN analytics_ingress_windows.window_started_at + {} <= {} THEN 1 \
                     WHEN analytics_ingress_windows.request_count < {} \
                         THEN analytics_ingress_windows.request_count + 1 \
                     ELSE analytics_ingress_windows.request_count END, \
                 expires_at = {} \
                 RETURNING CAST(request_count AS BIGINT) AS request_count",
                literal(client_key),
                now_epoch_seconds,
                expires_at,
                window_seconds,
                now_epoch_seconds,
                now_epoch_seconds,
                window_seconds,
                now_epoch_seconds,
                maximum_with_denial,
                expires_at,
            ))
            .await?
            .ok_or_else(|| {
                ProductOSStoreError::ReadError("analytics ingress counter returned no row".into())
            })?;
        let request_count = row.try_get::<i64>("request_count")?.max(0) as u64;

        // Keep only a bounded amount of maintenance work on a public request.
        // Entries expire after an idle rate window and contain no raw address.
        self.store
            .execute_raw(&format!(
                "DELETE FROM analytics_ingress_windows WHERE client_key IN (\
                    SELECT client_key FROM analytics_ingress_windows \
                    WHERE expires_at <= {} ORDER BY expires_at LIMIT 500\
                )",
                now_epoch_seconds
            ))
            .await?;

        Ok(request_count)
    }

    async fn append(
        &self,
        event: &AnalyticsEventRecord,
        destinations: &[String],
    ) -> Result<(), ProductOSStoreError> {
        self.append_in_transaction(&[], event, destinations).await
    }

    async fn append_in_transaction(
        &self,
        application_statements: &[String],
        event: &AnalyticsEventRecord,
        destinations: &[String],
    ) -> Result<(), ProductOSStoreError> {
        let mut statements = application_statements.to_vec();
        statements.extend(analytics_append_statements(event, destinations));
        self.store.transaction_raw(&statements).await?;
        Ok(())
    }

    async fn claim(
        &self,
        destination: &str,
        now: &str,
        lease_until: &str,
        limit: usize,
    ) -> Result<Vec<AnalyticsClaim>, ProductOSStoreError> {
        if limit == 0 {
            return Ok(Vec::new());
        }
        let limit = limit.min(500);
        let token = uuid::Uuid::new_v4().to_string();
        let destination_sql = literal(destination);
        let now_sql = literal(now);
        let token_sql = literal(&token);
        let lease_sql = literal(lease_until);
        let update = format!(
            "UPDATE analytics_deliveries SET lease_token = {token_sql}, lease_until = {lease_sql}, \
             attempt_count = attempt_count + 1 \
             WHERE destination = {destination_sql} AND state = 'pending' \
             AND next_attempt_at <= {now_sql} AND (lease_until IS NULL OR lease_until <= {now_sql}) \
             AND event_id IN (SELECT event_id FROM analytics_deliveries \
                 WHERE destination = {destination_sql} AND state = 'pending' \
                 AND next_attempt_at <= {now_sql} AND (lease_until IS NULL OR lease_until <= {now_sql}) \
                 ORDER BY next_attempt_at, event_id LIMIT {limit})"
        );
        self.store.execute_raw(&update).await?;
        let rows = self
            .store
            .get_all_raw(&format!(
                "SELECT e.event_id, e.event_name, e.schema_version, e.occurred_at, e.received_at, \
                 e.source, e.payload, e.retention_until, d.destination, d.state, d.attempt_count, \
                 d.next_attempt_at, d.lease_until, d.lease_token, d.delivered_at, d.last_error \
                 FROM analytics_events e JOIN analytics_deliveries d ON d.event_id = e.event_id \
                 WHERE d.destination = {} AND d.lease_token = {} ORDER BY d.next_attempt_at, e.event_id",
                destination_sql, token_sql
            ))
            .await?;
        rows.into_iter().map(claim_from_row).collect()
    }

    async fn acknowledge(
        &self,
        event_id: &str,
        destination: &str,
        lease_token: &str,
        delivered_at: &str,
    ) -> Result<bool, ProductOSStoreError> {
        let result = self
            .store
            .execute_raw(&format!(
                "UPDATE analytics_deliveries SET state = 'delivered', delivered_at = {}, \
                 lease_until = NULL, lease_token = NULL, last_error = NULL \
                 WHERE event_id = {} AND destination = {} AND lease_token = {}",
                literal(delivered_at),
                literal(event_id),
                literal(destination),
                literal(lease_token)
            ))
            .await?;
        Ok(result.rows_affected > 0)
    }

    async fn retry(
        &self,
        event_id: &str,
        destination: &str,
        lease_token: &str,
        next_attempt_at: &str,
        error: &str,
    ) -> Result<bool, ProductOSStoreError> {
        let result = self
            .store
            .execute_raw(&format!(
                "UPDATE analytics_deliveries SET state = 'pending', next_attempt_at = {}, \
                 lease_until = NULL, lease_token = NULL, last_error = {} \
                 WHERE event_id = {} AND destination = {} AND lease_token = {}",
                literal(next_attempt_at),
                literal(&bounded_error(error)),
                literal(event_id),
                literal(destination),
                literal(lease_token)
            ))
            .await?;
        Ok(result.rows_affected > 0)
    }

    async fn dead_letter(
        &self,
        event_id: &str,
        destination: &str,
        lease_token: &str,
        error: &str,
    ) -> Result<bool, ProductOSStoreError> {
        let result = self
            .store
            .execute_raw(&format!(
                "UPDATE analytics_deliveries SET state = 'dead_letter', lease_until = NULL, \
                 lease_token = NULL, last_error = {} \
                 WHERE event_id = {} AND destination = {} AND lease_token = {}",
                literal(&bounded_error(error)),
                literal(event_id),
                literal(destination),
                literal(lease_token)
            ))
            .await?;
        Ok(result.rows_affected > 0)
    }

    async fn replay(
        &self,
        destination: &str,
        event_ids: &[String],
        next_attempt_at: &str,
    ) -> Result<u64, ProductOSStoreError> {
        if event_ids.is_empty() {
            return Ok(0);
        }
        if event_ids.len() > 100 {
            return Err(ProductOSStoreError::WriteError(
                "analytics replay is limited to 100 event IDs".into(),
            ));
        }
        let ids = event_ids
            .iter()
            .map(|id| literal(id))
            .collect::<Vec<_>>()
            .join(", ");
        let result = self
            .store
            .execute_raw(&format!(
                "UPDATE analytics_deliveries SET state = 'pending', attempt_count = 0, \
                 next_attempt_at = {}, lease_until = NULL, lease_token = NULL, delivered_at = NULL, last_error = NULL \
                 WHERE destination = {} AND event_id IN ({}) AND state IN ('dead_letter', 'delivered')",
                literal(next_attempt_at), literal(destination), ids
            ))
            .await?;
        Ok(result.rows_affected)
    }

    async fn purge_expired(&self, now: &str, limit: usize) -> Result<u64, ProductOSStoreError> {
        if limit == 0 {
            return Ok(0);
        }
        let limit = limit.min(500);
        let ids = format!(
            "SELECT event_id FROM analytics_events \
             WHERE retention_until IS NOT NULL AND retention_until <= {} \
             ORDER BY retention_until, event_id LIMIT {}",
            literal(now),
            limit
        );
        let delete_deliveries =
            format!("DELETE FROM analytics_deliveries WHERE event_id IN ({ids})");
        let delete_events = format!("DELETE FROM analytics_events WHERE event_id IN ({ids})");
        let results = self
            .store
            .transaction_raw(&[delete_deliveries, delete_events])
            .await?;
        Ok(results
            .last()
            .map(|result| result.rows_affected)
            .unwrap_or_default())
    }

    async fn status(
        &self,
        destination: &str,
    ) -> Result<AnalyticsOutboxStatus, ProductOSStoreError> {
        let row = self
            .store
            .get_one_raw(&format!(
                "SELECT \
                 COALESCE(SUM(CASE WHEN state = 'pending' AND lease_token IS NULL THEN 1 ELSE 0 END), 0) AS pending, \
                 COALESCE(SUM(CASE WHEN state = 'pending' AND lease_token IS NOT NULL THEN 1 ELSE 0 END), 0) AS leased, \
                 COALESCE(SUM(CASE WHEN state = 'delivered' THEN 1 ELSE 0 END), 0) AS delivered, \
                 COALESCE(SUM(CASE WHEN state = 'dead_letter' THEN 1 ELSE 0 END), 0) AS dead_letter, \
                 MIN(CASE WHEN state = 'pending' THEN received_at ELSE NULL END) AS oldest_pending_at \
                 FROM analytics_deliveries d JOIN analytics_events e ON e.event_id = d.event_id \
                 WHERE d.destination = {}",
                literal(destination)
            ))
            .await?
            .ok_or_else(|| ProductOSStoreError::ReadError("analytics status query returned no row".into()))?;
        Ok(AnalyticsOutboxStatus {
            pending: row.try_get::<i64>("pending")?.max(0) as u64,
            leased: row.try_get::<i64>("leased")?.max(0) as u64,
            delivered: row.try_get::<i64>("delivered")?.max(0) as u64,
            dead_letter: row.try_get::<i64>("dead_letter")?.max(0) as u64,
            oldest_pending_at: row.try_get::<Option<String>>("oldest_pending_at")?,
        })
    }
}

/// In-process outbox for local deterministic development.
#[derive(Clone, Default)]
pub struct MemoryAnalyticsOutbox {
    inner: Arc<Mutex<MemoryState>>,
}

#[derive(Default)]
struct MemoryState {
    events: BTreeMap<String, AnalyticsEventRecord>,
    deliveries: BTreeMap<(String, String), AnalyticsDeliveryRecord>,
    ingress_windows: BTreeMap<String, MemoryIngressWindow>,
}

#[derive(Clone, Copy)]
struct MemoryIngressWindow {
    started_at: i64,
    request_count: u64,
    expires_at: i64,
}

#[async_trait]
impl AnalyticsOutbox for MemoryAnalyticsOutbox {
    async fn initialize(&self) -> Result<(), ProductOSStoreError> {
        Ok(())
    }

    async fn record_ingress_attempt(
        &self,
        client_key: &str,
        now_epoch_seconds: i64,
        window_seconds: i64,
        max_attempts: u64,
    ) -> Result<u64, ProductOSStoreError> {
        validate_ingress_limit(client_key, now_epoch_seconds, window_seconds, max_attempts)?;
        let mut state = self.lock()?;
        let expires_at = now_epoch_seconds.saturating_add(window_seconds);
        let limit_with_denial = max_attempts.saturating_add(1);
        let counter = state
            .ingress_windows
            .entry(client_key.to_owned())
            .or_insert(MemoryIngressWindow {
                started_at: now_epoch_seconds,
                request_count: 0,
                expires_at,
            });
        if counter.started_at.saturating_add(window_seconds) <= now_epoch_seconds {
            counter.started_at = now_epoch_seconds;
            counter.request_count = 0;
        }
        counter.request_count = counter
            .request_count
            .saturating_add(1)
            .min(limit_with_denial);
        counter.expires_at = expires_at;
        let request_count = counter.request_count;
        let mut expired = state
            .ingress_windows
            .iter()
            .filter(|(_, window)| window.expires_at <= now_epoch_seconds)
            .map(|(key, window)| (key.clone(), window.expires_at))
            .collect::<Vec<_>>();
        expired.sort_by_key(|(_, expiry)| *expiry);
        for (key, _) in expired.into_iter().take(500) {
            state.ingress_windows.remove(&key);
        }
        Ok(request_count)
    }

    async fn append(
        &self,
        event: &AnalyticsEventRecord,
        destinations: &[String],
    ) -> Result<(), ProductOSStoreError> {
        self.append_in_transaction(&[], event, destinations).await
    }

    async fn append_in_transaction(
        &self,
        application_statements: &[String],
        event: &AnalyticsEventRecord,
        destinations: &[String],
    ) -> Result<(), ProductOSStoreError> {
        if !application_statements.is_empty() {
            return Err(ProductOSStoreError::WriteError(
                "memory analytics outbox cannot join relational application transactions".into(),
            ));
        }
        let mut state = self.lock()?;
        state
            .events
            .entry(event.event_id.clone())
            .or_insert_with(|| event.clone());
        for destination in destinations {
            state
                .deliveries
                .entry((event.event_id.clone(), destination.clone()))
                .or_insert_with(|| AnalyticsDeliveryRecord {
                    event_id: event.event_id.clone(),
                    destination: destination.clone(),
                    state: "pending".into(),
                    attempt_count: 0,
                    next_attempt_at: event.received_at.clone(),
                    lease_until: None,
                    lease_token: None,
                    delivered_at: None,
                    last_error: None,
                });
        }
        Ok(())
    }

    async fn claim(
        &self,
        destination: &str,
        now: &str,
        lease_until: &str,
        limit: usize,
    ) -> Result<Vec<AnalyticsClaim>, ProductOSStoreError> {
        let mut state = self.lock()?;
        let mut candidates = state
            .deliveries
            .iter()
            .filter(|((_, target), delivery)| {
                target == destination
                    && delivery.state == "pending"
                    && delivery.next_attempt_at.as_str() <= now
                    && delivery
                        .lease_until
                        .as_deref()
                        .map_or(true, |expiry| expiry <= now)
            })
            .map(|(key, delivery)| (key.clone(), delivery.next_attempt_at.clone()))
            .collect::<Vec<_>>();
        candidates.sort_by(|a, b| a.1.cmp(&b.1).then_with(|| a.0.cmp(&b.0)));
        let token = uuid::Uuid::new_v4().to_string();
        let mut claims = Vec::new();
        for (key, _) in candidates.into_iter().take(limit.min(500)) {
            let event = state.events.get(&key.0).cloned();
            let delivery = {
                let delivery = state.deliveries.get_mut(&key).expect("candidate exists");
                delivery.lease_token = Some(token.clone());
                delivery.lease_until = Some(lease_until.to_owned());
                delivery.attempt_count = delivery.attempt_count.saturating_add(1);
                delivery.clone()
            };
            if let Some(event) = event {
                claims.push(AnalyticsClaim { event, delivery });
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
    ) -> Result<bool, ProductOSStoreError> {
        let mut state = self.lock()?;
        let Some(delivery) = state
            .deliveries
            .get_mut(&(event_id.to_owned(), destination.to_owned()))
        else {
            return Ok(false);
        };
        if delivery.lease_token.as_deref() != Some(lease_token) {
            return Ok(false);
        }
        delivery.state = "delivered".into();
        delivery.delivered_at = Some(delivered_at.to_owned());
        delivery.lease_until = None;
        delivery.lease_token = None;
        delivery.last_error = None;
        Ok(true)
    }

    async fn retry(
        &self,
        event_id: &str,
        destination: &str,
        lease_token: &str,
        next_attempt_at: &str,
        error: &str,
    ) -> Result<bool, ProductOSStoreError> {
        let mut state = self.lock()?;
        let Some(delivery) = state
            .deliveries
            .get_mut(&(event_id.to_owned(), destination.to_owned()))
        else {
            return Ok(false);
        };
        if delivery.lease_token.as_deref() != Some(lease_token) {
            return Ok(false);
        }
        delivery.state = "pending".into();
        delivery.next_attempt_at = next_attempt_at.to_owned();
        delivery.lease_until = None;
        delivery.lease_token = None;
        delivery.last_error = Some(bounded_error(error));
        Ok(true)
    }

    async fn dead_letter(
        &self,
        event_id: &str,
        destination: &str,
        lease_token: &str,
        error: &str,
    ) -> Result<bool, ProductOSStoreError> {
        let mut state = self.lock()?;
        let Some(delivery) = state
            .deliveries
            .get_mut(&(event_id.to_owned(), destination.to_owned()))
        else {
            return Ok(false);
        };
        if delivery.lease_token.as_deref() != Some(lease_token) {
            return Ok(false);
        }
        delivery.state = "dead_letter".into();
        delivery.lease_until = None;
        delivery.lease_token = None;
        delivery.last_error = Some(bounded_error(error));
        Ok(true)
    }

    async fn replay(
        &self,
        destination: &str,
        event_ids: &[String],
        next_attempt_at: &str,
    ) -> Result<u64, ProductOSStoreError> {
        if event_ids.len() > 100 {
            return Err(ProductOSStoreError::WriteError(
                "analytics replay is limited to 100 event IDs".into(),
            ));
        }
        let mut state = self.lock()?;
        let mut count = 0;
        for event_id in event_ids {
            if let Some(delivery) = state
                .deliveries
                .get_mut(&(event_id.clone(), destination.to_owned()))
            {
                if delivery.state == "dead_letter" || delivery.state == "delivered" {
                    delivery.state = "pending".into();
                    delivery.attempt_count = 0;
                    delivery.next_attempt_at = next_attempt_at.to_owned();
                    delivery.lease_until = None;
                    delivery.lease_token = None;
                    delivery.delivered_at = None;
                    delivery.last_error = None;
                    count += 1;
                }
            }
        }
        Ok(count)
    }

    async fn purge_expired(&self, now: &str, limit: usize) -> Result<u64, ProductOSStoreError> {
        let mut state = self.lock()?;
        let expired = state
            .events
            .iter()
            .filter(|(_, event)| {
                event
                    .retention_until
                    .as_deref()
                    .is_some_and(|deadline| deadline <= now)
            })
            .map(|(event_id, _)| event_id.clone())
            .take(limit.min(500))
            .collect::<Vec<_>>();
        for event_id in &expired {
            state.events.remove(event_id);
            state
                .deliveries
                .retain(|(delivery_event_id, _), _| delivery_event_id != event_id);
        }
        Ok(expired.len() as u64)
    }

    async fn status(
        &self,
        destination: &str,
    ) -> Result<AnalyticsOutboxStatus, ProductOSStoreError> {
        let state = self.lock()?;
        let mut result = AnalyticsOutboxStatus::default();
        for ((event_id, target), delivery) in &state.deliveries {
            if target != destination {
                continue;
            }
            match delivery.state.as_str() {
                "pending" if delivery.lease_until.is_some() => result.leased += 1,
                "pending" => result.pending += 1,
                "delivered" => result.delivered += 1,
                "dead_letter" => result.dead_letter += 1,
                _ => {}
            }
            if delivery.state == "pending" {
                if let Some(event) = state.events.get(event_id) {
                    let oldest = result
                        .oldest_pending_at
                        .get_or_insert_with(|| event.received_at.clone());
                    if event.received_at < *oldest {
                        *oldest = event.received_at.clone();
                    }
                }
            }
        }
        Ok(result)
    }
}

impl MemoryAnalyticsOutbox {
    fn lock(&self) -> Result<std::sync::MutexGuard<'_, MemoryState>, ProductOSStoreError> {
        self.inner.lock().map_err(|_| {
            ProductOSStoreError::WriteError("analytics memory outbox lock poisoned".into())
        })
    }
}

fn claim_from_row(row: crate::Row) -> Result<AnalyticsClaim, ProductOSStoreError> {
    let event = AnalyticsEventRecord {
        event_id: row.try_get("event_id")?,
        event_name: row.try_get("event_name")?,
        schema_version: row.try_get("schema_version")?,
        occurred_at: row.try_get("occurred_at")?,
        received_at: row.try_get("received_at")?,
        source: row.try_get("source")?,
        payload: row.try_get("payload")?,
        retention_until: row.try_get("retention_until")?,
    };
    let delivery = AnalyticsDeliveryRecord {
        event_id: event.event_id.clone(),
        destination: row.try_get("destination")?,
        state: row.try_get("state")?,
        attempt_count: row.try_get::<i64>("attempt_count")?.max(0) as u32,
        next_attempt_at: row.try_get("next_attempt_at")?,
        lease_until: row.try_get("lease_until")?,
        lease_token: row.try_get("lease_token")?,
        delivered_at: row.try_get("delivered_at")?,
        last_error: row.try_get("last_error")?,
    };
    Ok(AnalyticsClaim { event, delivery })
}

fn analytics_append_statements(
    event: &AnalyticsEventRecord,
    destinations: &[String],
) -> Vec<String> {
    let mut statements = vec![format!(
        "INSERT INTO analytics_events \
         (event_id, event_name, schema_version, occurred_at, received_at, source, payload, retention_until) \
         VALUES ({}, {}, {}, {}, {}, {}, {}, {}) ON CONFLICT(event_id) DO NOTHING",
        literal(&event.event_id),
        literal(&event.event_name),
        event.schema_version,
        literal(&event.occurred_at),
        literal(&event.received_at),
        literal(&event.source),
        literal(&event.payload),
        optional_literal(event.retention_until.as_deref()),
    )];
    for destination in destinations {
        statements.push(format!(
            "INSERT INTO analytics_deliveries (event_id, destination, state, attempt_count, next_attempt_at) \
             VALUES ({}, {}, 'pending', 0, {}) ON CONFLICT(event_id, destination) DO NOTHING",
            literal(&event.event_id),
            literal(destination),
            literal(&event.received_at),
        ));
    }
    statements
}

fn literal(value: &str) -> String {
    format!("'{}'", value.replace('\'', "''"))
}

fn validate_ingress_limit(
    client_key: &str,
    now_epoch_seconds: i64,
    window_seconds: i64,
    max_attempts: u64,
) -> Result<(), ProductOSStoreError> {
    if client_key.is_empty()
        || client_key.len() > 256
        || now_epoch_seconds < 0
        || window_seconds <= 0
        || max_attempts == 0
    {
        return Err(ProductOSStoreError::WriteError(
            "analytics ingress limit arguments are invalid".into(),
        ));
    }
    Ok(())
}

fn optional_literal(value: Option<&str>) -> String {
    value.map(literal).unwrap_or_else(|| "NULL".into())
}

fn bounded_error(value: &str) -> String {
    value.chars().take(256).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(event_id: &str, received_at: &str, retention_until: &str) -> AnalyticsEventRecord {
        AnalyticsEventRecord {
            event_id: event_id.into(),
            event_name: "page_viewed".into(),
            schema_version: 1,
            occurred_at: received_at.into(),
            received_at: received_at.into(),
            source: "web".into(),
            payload: "{\"safe\":true}".into(),
            retention_until: Some(retention_until.into()),
        }
    }

    fn delivery_row(claim: &AnalyticsClaim) -> &AnalyticsDeliveryRecord {
        &claim.delivery
    }

    #[tokio::test]
    async fn memory_outbox_append_is_idempotent_by_event_id() {
        let outbox = MemoryAnalyticsOutbox::default();
        let first = record("event-1", "2026-01-01T00:00:00Z", "2026-04-01T00:00:00Z");
        let mut conflicting_retry = first.clone();
        conflicting_retry.received_at = "2026-01-01T00:01:00Z".into();
        conflicting_retry.payload = "{\"different\":true}".into();

        outbox.append(&first, &["ga4".into()]).await.unwrap();
        outbox
            .append(&conflicting_retry, &["ga4".into()])
            .await
            .unwrap();

        let claims = outbox
            .claim("ga4", "2026-01-01T00:02:00Z", "2026-01-01T00:03:00Z", 10)
            .await
            .unwrap();
        assert_eq!(claims.len(), 1);
        assert_eq!(claims[0].event.payload, first.payload);
    }

    #[tokio::test]
    async fn memory_ingress_counter_caps_denied_requests_and_resets_after_window() {
        let outbox = MemoryAnalyticsOutbox::default();
        let key = "pseudonymous-client-key";
        assert_eq!(
            outbox
                .record_ingress_attempt(key, 100, 60, 2)
                .await
                .unwrap(),
            1
        );
        assert_eq!(
            outbox
                .record_ingress_attempt(key, 101, 60, 2)
                .await
                .unwrap(),
            2
        );
        assert_eq!(
            outbox
                .record_ingress_attempt(key, 102, 60, 2)
                .await
                .unwrap(),
            3
        );
        assert_eq!(
            outbox
                .record_ingress_attempt(key, 103, 60, 2)
                .await
                .unwrap(),
            3
        );
        assert_eq!(
            outbox
                .record_ingress_attempt(key, 160, 60, 2)
                .await
                .unwrap(),
            1
        );
    }

    #[tokio::test]
    async fn memory_outbox_claims_are_bounded_leased_and_token_checked() {
        let outbox = MemoryAnalyticsOutbox::default();
        let record = record("event-1", "2026-01-01T00:00:00Z", "2026-04-01T00:00:00Z");
        outbox.append(&record, &["ga4".into()]).await.unwrap();

        let first = outbox
            .claim("ga4", "2026-01-01T00:01:00Z", "2026-01-01T00:02:00Z", 1)
            .await
            .unwrap();
        assert_eq!(first.len(), 1);
        assert_eq!(delivery_row(&first[0]).attempt_count, 1);
        assert!(outbox
            .claim("ga4", "2026-01-01T00:01:30Z", "2026-01-01T00:02:30Z", 1,)
            .await
            .unwrap()
            .is_empty());

        let second = outbox
            .claim("ga4", "2026-01-01T00:02:01Z", "2026-01-01T00:03:00Z", 1)
            .await
            .unwrap();
        let old_token = delivery_row(&first[0]).lease_token.as_deref().unwrap();
        let new_token = delivery_row(&second[0]).lease_token.as_deref().unwrap();
        assert_ne!(old_token, new_token);
        assert!(!outbox
            .acknowledge("event-1", "ga4", old_token, "2026-01-01T00:02:02Z",)
            .await
            .unwrap());
        assert!(outbox
            .acknowledge("event-1", "ga4", new_token, "2026-01-01T00:02:02Z",)
            .await
            .unwrap());
        assert_eq!(outbox.status("ga4").await.unwrap().delivered, 1);
    }

    #[tokio::test]
    async fn memory_outbox_retries_dead_letters_replays_and_purges() {
        let outbox = MemoryAnalyticsOutbox::default();
        let record = record("event-1", "2026-01-01T00:00:00Z", "2026-01-02T00:00:00Z");
        outbox.append(&record, &["ga4".into()]).await.unwrap();
        let first = outbox
            .claim("ga4", "2026-01-01T00:01:00Z", "2026-01-01T00:02:00Z", 1)
            .await
            .unwrap()
            .remove(0);
        assert!(outbox
            .retry(
                "event-1",
                "ga4",
                first.delivery.lease_token.as_deref().unwrap(),
                "2026-01-01T00:05:00Z",
                "transient",
            )
            .await
            .unwrap());
        assert!(outbox
            .claim("ga4", "2026-01-01T00:04:59Z", "2026-01-01T00:06:00Z", 1,)
            .await
            .unwrap()
            .is_empty());

        let second = outbox
            .claim("ga4", "2026-01-01T00:05:00Z", "2026-01-01T00:06:00Z", 1)
            .await
            .unwrap()
            .remove(0);
        assert_eq!(second.delivery.attempt_count, 2);
        assert!(outbox
            .dead_letter(
                "event-1",
                "ga4",
                second.delivery.lease_token.as_deref().unwrap(),
                "permanent",
            )
            .await
            .unwrap());
        assert_eq!(outbox.status("ga4").await.unwrap().dead_letter, 1);
        assert_eq!(
            outbox
                .replay("ga4", &["event-1".into()], "2026-01-01T00:07:00Z",)
                .await
                .unwrap(),
            1
        );
        assert_eq!(outbox.status("ga4").await.unwrap().pending, 1);
        assert_eq!(
            outbox
                .purge_expired("2026-01-03T00:00:00Z", 20)
                .await
                .unwrap(),
            1
        );
        assert_eq!(outbox.status("ga4").await.unwrap().pending, 0);
    }

    #[tokio::test]
    async fn memory_outbox_redacts_and_bounds_delivery_errors() {
        let outbox = MemoryAnalyticsOutbox::default();
        let record = record("event-1", "2026-01-01T00:00:00Z", "2026-04-01T00:00:00Z");
        outbox.append(&record, &["ga4".into()]).await.unwrap();
        let claim = outbox
            .claim("ga4", "2026-01-01T00:01:00Z", "2026-01-01T00:02:00Z", 1)
            .await
            .unwrap()
            .remove(0);
        let long_error = "x".repeat(300);
        outbox
            .retry(
                "event-1",
                "ga4",
                claim.delivery.lease_token.as_deref().unwrap(),
                "2026-01-01T00:05:00Z",
                &long_error,
            )
            .await
            .unwrap();
        let pending = outbox
            .claim("ga4", "2026-01-01T00:05:00Z", "2026-01-01T00:06:00Z", 1)
            .await
            .unwrap()
            .remove(0);
        assert_eq!(pending.delivery.last_error.as_deref().unwrap().len(), 256);
    }
}
