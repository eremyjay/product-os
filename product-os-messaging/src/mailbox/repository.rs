use std::{
    path::PathBuf,
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};

use rusqlite::{
    params, Connection, OpenFlags, OptionalExtension, Transaction, TransactionBehavior,
};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::{
    blob::{BlobStore, BlobStream},
    mime::{self, AttachmentMetadata},
    MailboxConfig, MailboxError,
};

/// Repository boundary for mailbox metadata, routes, cursors, and durable work queues.
pub trait MailboxRepository: Send + Sync {
    fn database_health(&self) -> Result<(), MailboxError>;
    fn find_active_route(&self, recipient: &str) -> Result<Option<RouteRecord>, MailboxError>;
    fn recipient_status(&self, recipient: &str) -> Result<RecipientStatus, MailboxError>;
    fn create_route(&self, request: NewRoute) -> Result<RouteRecord, MailboxError>;
    fn update_route(
        &self,
        consumer_id: &str,
        route_id: &str,
        retention_seconds: Option<i64>,
        webhook_url: Option<Option<&str>>,
    ) -> Result<RouteRecord, MailboxError>;
    fn disable_route(&self, consumer_id: &str, route_id: &str) -> Result<(), MailboxError>;
    fn add_alias(&self, consumer_id: &str, route_id: &str, alias: &str)
        -> Result<(), MailboxError>;
    fn remove_alias(
        &self,
        consumer_id: &str,
        route_id: &str,
        alias: &str,
    ) -> Result<(), MailboxError>;
    fn list_routes(
        &self,
        consumer_id: &str,
        after: Option<&str>,
        page_size: usize,
    ) -> Result<RoutePage, MailboxError>;
    fn address_belongs_to_route(
        &self,
        consumer_id: &str,
        route_id: &str,
        address: &str,
    ) -> Result<bool, MailboxError>;
    fn get_route(&self, consumer_id: &str, route_id: &str) -> Result<RouteRecord, MailboxError>;
    fn ingest(&self, recipient: &str, raw_message: &[u8]) -> Result<MessageSummary, MailboxError>;
    fn get_message(
        &self,
        consumer_id: &str,
        message_id: &str,
    ) -> Result<MessageRecord, MailboxError>;
    fn list_messages(
        &self,
        consumer_id: &str,
        route_id: &str,
        from_timestamp: i64,
        to_timestamp: i64,
        cursor: Option<&str>,
        page_size: usize,
    ) -> Result<MessagePage, MailboxError>;
    fn read_raw(&self, consumer_id: &str, message_id: &str) -> Result<Vec<u8>, MailboxError>;
    fn read_attachment(
        &self,
        consumer_id: &str,
        message_id: &str,
        attachment_id: &str,
    ) -> Result<(AttachmentMetadata, BlobStream), MailboxError>;
    fn list_changes(
        &self,
        consumer_id: &str,
        cursor: Option<&str>,
        page_size: usize,
    ) -> Result<ChangePage, MailboxError>;
    fn acknowledge_cursor(&self, consumer_id: &str, cursor: &str) -> Result<i64, MailboxError>;
    fn queue_outbound(
        &self,
        request: NewOutboundMessage,
    ) -> Result<(MessageSummary, bool), MailboxError>;
    fn claim_outbound(&self) -> Result<Option<OutboundJob>, MailboxError>;
    fn finish_outbound(&self, message_id: &str, accepted: bool) -> Result<(), MailboxError>;
    fn set_delivery_state(
        &self,
        consumer_id: &str,
        message_id: &str,
        state: &str,
    ) -> Result<(), MailboxError>;
    fn claim_webhook(&self) -> Result<Option<WebhookJob>, MailboxError>;
    fn finish_webhook(&self, job: &WebhookJob, delivered: bool) -> Result<(), MailboxError>;
    fn cleanup_expired(&self) -> Result<u64, MailboxError>;
    fn health_metrics(&self) -> Result<HealthMetrics, MailboxError>;
}

/// SQLite-backed mailbox metadata and durable queues.
pub struct SqliteMailboxRepository {
    database_path: PathBuf,
    blobs: Arc<dyn BlobStore>,
    config: MailboxConfig,
    #[cfg(feature = "observability")]
    pub(super) log_trace: Option<product_os_log_trace::LogTrace>,
}

const CURRENT_SCHEMA_VERSION: i64 = 1;

#[derive(Clone, Debug, Serialize)]
pub struct RouteRecord {
    pub id: String,
    pub consumer_id: String,
    pub application_id: String,
    pub event_id: Option<String>,
    pub address: String,
    pub enabled: bool,
    pub retention_seconds: i64,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Clone, Debug, Serialize)]
pub struct RoutePage {
    pub routes: Vec<RouteRecord>,
    pub next_after: Option<String>,
    pub has_more: bool,
}

#[derive(Clone)]
pub struct NewRoute {
    pub consumer_id: String,
    pub application_id: String,
    pub event_id: Option<String>,
    pub address: String,
    pub aliases: Vec<String>,
    pub retention_seconds: Option<i64>,
    pub webhook_url: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RecipientStatus {
    Accept,
    Reject,
    Defer,
}

#[derive(Clone, Serialize)]
pub struct MessageSummary {
    pub id: String,
    pub route_id: String,
    pub direction: String,
    /// Envelope recipient selected by Postfix, including a registered alias.
    pub recipient: String,
    pub from: Option<String>,
    pub to: Vec<String>,
    pub subject: Option<String>,
    pub message_id: Option<String>,
    pub in_reply_to: Option<String>,
    pub references: Vec<String>,
    pub state: String,
    pub created_at: i64,
    pub expires_at: i64,
    pub body_expired: bool,
    pub attachments: Vec<AttachmentMetadata>,
}

#[derive(Clone, Serialize)]
pub struct MessageRecord {
    pub summary: MessageSummary,
    pub text_body: String,
    pub html_body: Option<String>,
    pub headers: std::collections::BTreeMap<String, String>,
}

#[derive(Clone, Serialize)]
pub struct MessagePage {
    pub messages: Vec<MessageSummary>,
    pub next_cursor: Option<String>,
    pub has_more: bool,
}

#[derive(Clone, Debug, Serialize)]
pub struct ChangeRecord {
    pub sequence: i64,
    pub message_id: String,
    pub route_id: String,
    pub kind: String,
    pub state: String,
    pub occurred_at: i64,
}

#[derive(Clone, Debug, Serialize)]
pub struct ChangePage {
    pub changes: Vec<ChangeRecord>,
    pub next_cursor: String,
    pub has_more: bool,
}

#[derive(Clone)]
pub struct NewAttachment {
    pub id: String,
    pub filename: String,
    pub content_type: String,
    pub bytes: Vec<u8>,
}

#[derive(Clone)]
pub struct NewOutboundMessage {
    pub consumer_id: String,
    pub route_id: String,
    pub idempotency_key: String,
    pub request_hash: String,
    pub from_address: String,
    pub recipients: Vec<String>,
    pub reply_to: Option<String>,
    pub subject: String,
    pub message_id_header: String,
    pub in_reply_to: Option<String>,
    pub references: Vec<String>,
    pub text_body: String,
    pub html_body: Option<String>,
    pub raw_message: Vec<u8>,
    pub attachments: Vec<NewAttachment>,
}

#[derive(Clone)]
pub struct OutboundJob {
    pub message_id: String,
    pub from_address: String,
    pub recipients: Vec<String>,
    pub raw_message: Vec<u8>,
}

#[derive(Clone)]
pub struct WebhookJob {
    pub id: String,
    pub url: String,
    pub payload: String,
    pub attempts: u32,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct HealthMetrics {
    pub pending_outbound: u64,
    pub pending_webhooks: u64,
    pub failed_webhooks: u64,
    pub unacknowledged_near_expiry: u64,
    pub storage_bytes: u64,
}

#[derive(Clone, Deserialize)]
struct StoredRoute {
    id: String,
    consumer_id: String,
    application_id: String,
    event_id: Option<String>,
    address: String,
    enabled: bool,
    retention_seconds: i64,
    webhook_url: Option<String>,
    created_at: i64,
    updated_at: i64,
}

impl SqliteMailboxRepository {
    pub fn open(
        database_path: PathBuf,
        blobs: Arc<dyn BlobStore>,
        config: MailboxConfig,
    ) -> Result<Self, MailboxError> {
        if let Some(parent) = database_path.parent() {
            std::fs::create_dir_all(parent).map_err(|_| MailboxError::StorageUnavailable)?;
        }
        let repository = Self {
            database_path,
            blobs,
            config,
            #[cfg(feature = "observability")]
            log_trace: None,
        };
        let connection = repository.connection()?;
        connection
            .execute_batch(
                "PRAGMA journal_mode = WAL;
             PRAGMA synchronous = FULL;
             PRAGMA foreign_keys = ON;
             PRAGMA busy_timeout = 5000;",
            )
            .map_err(|_| MailboxError::DatabaseUnavailable)?;
        let schema_version: i64 = connection
            .pragma_query_value(None, "user_version", |row| row.get(0))
            .map_err(|_| MailboxError::DatabaseUnavailable)?;
        if schema_version > CURRENT_SCHEMA_VERSION {
            return Err(MailboxError::Configuration);
        }
        connection.execute_batch(
            "CREATE TABLE IF NOT EXISTS routes (
                id TEXT PRIMARY KEY,
                consumer_id TEXT NOT NULL,
                application_id TEXT NOT NULL,
                event_id TEXT,
                address TEXT NOT NULL UNIQUE,
                enabled INTEGER NOT NULL,
                retention_seconds INTEGER NOT NULL,
                webhook_url TEXT,
                created_at INTEGER NOT NULL,
                updated_at INTEGER NOT NULL
             );
             CREATE TABLE IF NOT EXISTS route_aliases (
                address TEXT PRIMARY KEY,
                route_id TEXT NOT NULL REFERENCES routes(id),
                created_at INTEGER NOT NULL
             );
             CREATE INDEX IF NOT EXISTS route_aliases_route_idx ON route_aliases(route_id);
             CREATE TRIGGER IF NOT EXISTS route_address_unique_before_insert
             BEFORE INSERT ON routes
             WHEN EXISTS (SELECT 1 FROM route_aliases WHERE address=NEW.address)
             BEGIN SELECT RAISE(ABORT, 'address already assigned'); END;
             CREATE TRIGGER IF NOT EXISTS alias_address_unique_before_insert
             BEFORE INSERT ON route_aliases
             WHEN EXISTS (SELECT 1 FROM routes WHERE address=NEW.address)
             BEGIN SELECT RAISE(ABORT, 'address already assigned'); END;
             CREATE TABLE IF NOT EXISTS messages (
                id TEXT PRIMARY KEY,
                consumer_id TEXT NOT NULL,
                route_id TEXT NOT NULL REFERENCES routes(id),
                direction TEXT NOT NULL,
                recipient TEXT NOT NULL,
                from_header TEXT,
                to_headers_json TEXT NOT NULL,
                subject TEXT,
                message_id_header TEXT,
                in_reply_to TEXT,
                references_json TEXT NOT NULL,
                text_body TEXT NOT NULL,
                html_body TEXT,
                headers_json TEXT NOT NULL,
                raw_path TEXT NOT NULL,
                raw_size INTEGER NOT NULL,
                body_deleted INTEGER NOT NULL DEFAULT 0,
                state TEXT NOT NULL,
                created_at INTEGER NOT NULL,
                expires_at INTEGER NOT NULL
             );
             CREATE INDEX IF NOT EXISTS messages_owner_time_idx ON messages(consumer_id, created_at);
             CREATE INDEX IF NOT EXISTS messages_route_time_idx ON messages(consumer_id, route_id, created_at DESC, id DESC);
             CREATE INDEX IF NOT EXISTS messages_retention_idx ON messages(expires_at, body_deleted);
             CREATE TABLE IF NOT EXISTS attachments (
                id TEXT PRIMARY KEY,
                message_id TEXT NOT NULL REFERENCES messages(id),
                filename TEXT NOT NULL,
                content_type TEXT NOT NULL,
                size_bytes INTEGER NOT NULL,
                blob_path TEXT NOT NULL
             );
             CREATE INDEX IF NOT EXISTS attachments_message_idx ON attachments(message_id);
             CREATE TABLE IF NOT EXISTS changes (
                sequence INTEGER PRIMARY KEY AUTOINCREMENT,
                consumer_id TEXT NOT NULL,
                route_id TEXT NOT NULL,
                message_id TEXT NOT NULL,
                kind TEXT NOT NULL,
                state TEXT NOT NULL,
                occurred_at INTEGER NOT NULL
             );
             CREATE INDEX IF NOT EXISTS changes_owner_sequence_idx ON changes(consumer_id, sequence);
             CREATE TABLE IF NOT EXISTS idempotency (
                consumer_id TEXT NOT NULL,
                idempotency_key TEXT NOT NULL,
                request_hash TEXT NOT NULL,
                message_id TEXT NOT NULL REFERENCES messages(id),
                created_at INTEGER NOT NULL,
                PRIMARY KEY(consumer_id, idempotency_key)
             );
             CREATE TABLE IF NOT EXISTS ingress_dedup (
                consumer_id TEXT NOT NULL,
                recipient TEXT NOT NULL,
                dedupe_key TEXT NOT NULL,
                message_id TEXT NOT NULL REFERENCES messages(id),
                PRIMARY KEY(consumer_id, recipient, dedupe_key)
             );
             CREATE TABLE IF NOT EXISTS cursor_tokens (
                token TEXT PRIMARY KEY,
                consumer_id TEXT NOT NULL,
                sequence INTEGER NOT NULL,
                expires_at INTEGER NOT NULL
             );
             CREATE INDEX IF NOT EXISTS cursor_expiry_idx ON cursor_tokens(expires_at);
             CREATE TABLE IF NOT EXISTS message_page_cursors (
                token TEXT PRIMARY KEY,
                consumer_id TEXT NOT NULL,
                route_id TEXT NOT NULL,
                from_timestamp INTEGER NOT NULL,
                to_timestamp INTEGER NOT NULL,
                last_created_at INTEGER NOT NULL,
                last_message_id TEXT NOT NULL,
                expires_at INTEGER NOT NULL
             );
             CREATE INDEX IF NOT EXISTS message_page_cursor_expiry_idx ON message_page_cursors(expires_at);
             CREATE TABLE IF NOT EXISTS consumer_cursors (
                consumer_id TEXT PRIMARY KEY,
                acknowledged_sequence INTEGER NOT NULL,
                updated_at INTEGER NOT NULL
             );
             CREATE TABLE IF NOT EXISTS outbound_jobs (
                message_id TEXT PRIMARY KEY REFERENCES messages(id),
                attempts INTEGER NOT NULL DEFAULT 0,
                next_attempt_at INTEGER NOT NULL,
                locked_until INTEGER NOT NULL DEFAULT 0
             );
             CREATE TABLE IF NOT EXISTS webhook_outbox (
                id TEXT PRIMARY KEY,
                consumer_id TEXT NOT NULL,
                message_id TEXT NOT NULL,
                url TEXT NOT NULL,
                payload_json TEXT NOT NULL,
                attempts INTEGER NOT NULL DEFAULT 0,
                next_attempt_at INTEGER NOT NULL,
                locked_until INTEGER NOT NULL DEFAULT 0,
                delivered_at INTEGER,
                dead_at INTEGER
             );
             CREATE INDEX IF NOT EXISTS webhook_due_idx ON webhook_outbox(delivered_at, dead_at, next_attempt_at);
             CREATE TABLE IF NOT EXISTS audit_log (
                sequence INTEGER PRIMARY KEY AUTOINCREMENT,
                consumer_id TEXT NOT NULL,
                action TEXT NOT NULL,
                target_id TEXT NOT NULL,
                occurred_at INTEGER NOT NULL
             );
             CREATE TABLE IF NOT EXISTS health_probes (
                sequence INTEGER PRIMARY KEY AUTOINCREMENT,
                probed_at INTEGER NOT NULL
             );
             PRAGMA user_version = 1;",
        ).map_err(|_| MailboxError::DatabaseUnavailable)?;
        Ok(repository)
    }

    /// Checks the existing SQLite schema without creating the database or applying migrations.
    pub fn check_schema_compatible(database_path: &std::path::Path) -> Result<(), MailboxError> {
        if !database_path.exists() {
            return Ok(());
        }
        let connection =
            Connection::open_with_flags(database_path, OpenFlags::SQLITE_OPEN_READ_ONLY)
                .map_err(|_| MailboxError::DatabaseUnavailable)?;
        let schema_version: i64 = connection
            .pragma_query_value(None, "user_version", |row| row.get(0))
            .map_err(|_| MailboxError::DatabaseUnavailable)?;
        if schema_version > CURRENT_SCHEMA_VERSION {
            return Err(MailboxError::Configuration);
        }
        Ok(())
    }

    fn connection(&self) -> Result<Connection, MailboxError> {
        let connection =
            Connection::open(&self.database_path).map_err(|_| MailboxError::DatabaseUnavailable)?;
        connection
            .busy_timeout(std::time::Duration::from_secs(5))
            .map_err(|_| MailboxError::DatabaseUnavailable)?;
        connection
            .pragma_update(None, "foreign_keys", "ON")
            .map_err(|_| MailboxError::DatabaseUnavailable)?;
        connection
            .pragma_update(None, "synchronous", "FULL")
            .map_err(|_| MailboxError::DatabaseUnavailable)?;
        Ok(connection)
    }

    pub fn database_health(&self) -> Result<(), MailboxError> {
        let mut connection = self.connection()?;
        let transaction = connection
            .transaction()
            .map_err(|_| MailboxError::DatabaseUnavailable)?;
        transaction
            .query_row("SELECT 1 FROM routes LIMIT 1", [], |_| Ok(()))
            .optional()
            .map_err(|_| MailboxError::DatabaseUnavailable)?;
        transaction
            .execute(
                "INSERT INTO health_probes(probed_at) VALUES(?1)",
                params![now_seconds()],
            )
            .map_err(|_| MailboxError::DatabaseUnavailable)?;
        transaction
            .execute(
                "DELETE FROM health_probes WHERE sequence < last_insert_rowid()",
                [],
            )
            .map_err(|_| MailboxError::DatabaseUnavailable)?;
        transaction
            .commit()
            .map_err(|_| MailboxError::DatabaseUnavailable)
    }

    pub fn create_route(&self, request: NewRoute) -> Result<RouteRecord, MailboxError> {
        let address = normalize_address(&request.address)?;
        let retention = request
            .retention_seconds
            .unwrap_or(self.config.default_retention_seconds);
        if retention <= 0 {
            return Err(MailboxError::InvalidRequest);
        }
        let id = Uuid::new_v4().to_string();
        let now = now_seconds();
        let connection = self.connection()?;
        let transaction = connection
            .unchecked_transaction()
            .map_err(|_| MailboxError::DatabaseUnavailable)?;
        transaction.execute(
            "INSERT INTO routes (id,consumer_id,application_id,event_id,address,enabled,retention_seconds,webhook_url,created_at,updated_at)
             VALUES (?1,?2,?3,?4,?5,1,?6,?7,?8,?8)",
            params![id, request.consumer_id, request.application_id, request.event_id, address, retention, request.webhook_url, now],
        ).map_err(map_write_error)?;
        for alias in &request.aliases {
            transaction
                .execute(
                    "INSERT INTO route_aliases(address,route_id,created_at) VALUES(?1,?2,?3)",
                    params![normalize_address(alias)?, id, now],
                )
                .map_err(map_write_error)?;
        }
        audit(
            &transaction,
            &request.consumer_id,
            "route_created",
            &id,
            now,
        )?;
        transaction
            .commit()
            .map_err(|_| MailboxError::DatabaseUnavailable)?;
        self.get_route(&request.consumer_id, &id)
    }

    pub fn update_route(
        &self,
        consumer_id: &str,
        route_id: &str,
        retention_seconds: Option<i64>,
        webhook_url: Option<Option<&str>>,
    ) -> Result<RouteRecord, MailboxError> {
        if retention_seconds.is_some_and(|value| value <= 0) {
            return Err(MailboxError::InvalidRequest);
        }
        let connection = self.connection()?;
        let transaction = connection
            .unchecked_transaction()
            .map_err(|_| MailboxError::DatabaseUnavailable)?;
        let route =
            select_route(&transaction, consumer_id, route_id)?.ok_or(MailboxError::NotFound)?;
        transaction.execute(
            "UPDATE routes SET retention_seconds=?1, webhook_url=?2, updated_at=?3 WHERE id=?4 AND consumer_id=?5",
            params![retention_seconds.unwrap_or(route.retention_seconds), webhook_url.unwrap_or(route.webhook_url.as_deref()).map(str::to_owned), now_seconds(), route_id, consumer_id],
        ).map_err(|_| MailboxError::DatabaseUnavailable)?;
        audit(
            &transaction,
            consumer_id,
            "route_updated",
            route_id,
            now_seconds(),
        )?;
        transaction
            .commit()
            .map_err(|_| MailboxError::DatabaseUnavailable)?;
        self.get_route(consumer_id, route_id)
    }

    pub fn disable_route(&self, consumer_id: &str, route_id: &str) -> Result<(), MailboxError> {
        let connection = self.connection()?;
        let transaction = connection
            .unchecked_transaction()
            .map_err(|_| MailboxError::DatabaseUnavailable)?;
        let updated = transaction
            .execute(
                "UPDATE routes SET enabled=0,updated_at=?1 WHERE id=?2 AND consumer_id=?3",
                params![now_seconds(), route_id, consumer_id],
            )
            .map_err(|_| MailboxError::DatabaseUnavailable)?;
        if updated == 0 {
            return Err(MailboxError::NotFound);
        }
        audit(
            &transaction,
            consumer_id,
            "route_disabled",
            route_id,
            now_seconds(),
        )?;
        transaction
            .commit()
            .map_err(|_| MailboxError::DatabaseUnavailable)
    }

    pub fn add_alias(
        &self,
        consumer_id: &str,
        route_id: &str,
        alias: &str,
    ) -> Result<(), MailboxError> {
        let alias = normalize_address(alias)?;
        let connection = self.connection()?;
        let transaction = connection
            .unchecked_transaction()
            .map_err(|_| MailboxError::DatabaseUnavailable)?;
        if select_route(&transaction, consumer_id, route_id)?.is_none() {
            return Err(MailboxError::NotFound);
        }
        transaction
            .execute(
                "INSERT INTO route_aliases(address,route_id,created_at) VALUES(?1,?2,?3)",
                params![alias, route_id, now_seconds()],
            )
            .map_err(map_write_error)?;
        audit(
            &transaction,
            consumer_id,
            "route_alias_created",
            route_id,
            now_seconds(),
        )?;
        transaction
            .commit()
            .map_err(|_| MailboxError::DatabaseUnavailable)
    }

    pub fn remove_alias(
        &self,
        consumer_id: &str,
        route_id: &str,
        alias: &str,
    ) -> Result<(), MailboxError> {
        let alias = normalize_address(alias)?;
        let connection = self.connection()?;
        let transaction = connection
            .unchecked_transaction()
            .map_err(|_| MailboxError::DatabaseUnavailable)?;
        if select_route(&transaction, consumer_id, route_id)?.is_none() {
            return Err(MailboxError::NotFound);
        }
        let removed = transaction
            .execute(
                "DELETE FROM route_aliases WHERE route_id=?1 AND address=?2",
                params![route_id, alias],
            )
            .map_err(|_| MailboxError::DatabaseUnavailable)?;
        if removed == 0 {
            return Err(MailboxError::NotFound);
        }
        audit(
            &transaction,
            consumer_id,
            "route_alias_disabled",
            route_id,
            now_seconds(),
        )?;
        transaction
            .commit()
            .map_err(|_| MailboxError::DatabaseUnavailable)
    }

    pub fn address_belongs_to_route(
        &self,
        consumer_id: &str,
        route_id: &str,
        address: &str,
    ) -> Result<bool, MailboxError> {
        let address = normalize_address(address)?;
        let connection = self.connection()?;
        let exists = connection
            .query_row(
                "SELECT 1 FROM routes WHERE id=?1 AND consumer_id=?2 AND address=?3
             UNION ALL
             SELECT 1 FROM route_aliases a JOIN routes r ON r.id=a.route_id
             WHERE a.route_id=?1 AND r.consumer_id=?2 AND a.address=?3 LIMIT 1",
                params![route_id, consumer_id, address],
                |_| Ok(true),
            )
            .optional()
            .map_err(|_| MailboxError::DatabaseUnavailable)?;
        Ok(exists.unwrap_or(false))
    }

    pub fn get_route(
        &self,
        consumer_id: &str,
        route_id: &str,
    ) -> Result<RouteRecord, MailboxError> {
        let connection = self.connection()?;
        select_route(&connection, consumer_id, route_id)?
            .map(Into::into)
            .ok_or(MailboxError::NotFound)
    }

    pub fn list_routes(
        &self,
        consumer_id: &str,
        after: Option<&str>,
        page_size: usize,
    ) -> Result<RoutePage, MailboxError> {
        let page_size = page_size.clamp(1, 100);
        let connection = self.connection()?;
        let mut statement = connection
            .prepare(
                "SELECT id,consumer_id,application_id,event_id,address,enabled,retention_seconds,webhook_url,created_at,updated_at
                 FROM routes WHERE consumer_id=?1 AND (?2 IS NULL OR id>?2) ORDER BY id LIMIT ?3",
            )
            .map_err(|_| MailboxError::DatabaseUnavailable)?;
        let rows = statement
            .query_map(
                params![consumer_id, after, (page_size + 1) as i64],
                row_to_route,
            )
            .map_err(|_| MailboxError::DatabaseUnavailable)?;
        let mut routes = rows
            .collect::<Result<Vec<_>, _>>()
            .map_err(|_| MailboxError::DatabaseUnavailable)?
            .into_iter()
            .map(RouteRecord::from)
            .collect::<Vec<_>>();
        let has_more = routes.len() > page_size;
        if has_more {
            routes.pop();
        }
        let next_after = has_more
            .then(|| routes.last().map(|route| route.id.clone()))
            .flatten();
        Ok(RoutePage {
            routes,
            next_after,
            has_more,
        })
    }

    pub fn find_active_route(&self, recipient: &str) -> Result<Option<RouteRecord>, MailboxError> {
        let recipient = normalize_address(recipient)?;
        let connection = self.connection()?;
        let route = select_active_route_for_recipient(&connection, &recipient)?;
        Ok(route.map(Into::into))
    }

    pub fn recipient_status(&self, recipient: &str) -> Result<RecipientStatus, MailboxError> {
        let recipient = match normalize_address(recipient) {
            Ok(recipient) => recipient,
            Err(MailboxError::InvalidRequest) => return Ok(RecipientStatus::Reject),
            Err(error) => return Err(error),
        };
        let connection = self.connection()?;
        let Some(route) = select_active_route_for_recipient(&connection, &recipient)? else {
            return Ok(RecipientStatus::Reject);
        };
        let now = now_seconds();
        let daily_count: u64 = connection
            .query_row(
                "SELECT COUNT(*) FROM messages WHERE route_id=?1 AND created_at>=?2",
                params![route.id, now.saturating_sub(24 * 60 * 60)],
                |row| row.get(0),
            )
            .map_err(|_| MailboxError::DatabaseUnavailable)?;
        let stored_bytes = stored_route_bytes(&connection, &route.id)?;
        let global_bytes = stored_mailbox_bytes(&connection)?;
        if daily_count >= self.config.maximum_route_messages_per_day
            || stored_bytes >= self.config.maximum_route_storage_bytes
            || global_bytes >= self.config.maximum_storage_bytes
        {
            return Ok(RecipientStatus::Defer);
        }
        Ok(RecipientStatus::Accept)
    }

    pub fn ingest(
        &self,
        recipient: &str,
        raw_message: &[u8],
    ) -> Result<MessageSummary, MailboxError> {
        #[cfg(feature = "observability")]
        if let Some(trace) = &self.log_trace {
            return self.ingest_with_log_trace(recipient, raw_message, trace);
        }
        self.ingest_inner(recipient, raw_message)
    }

    pub(super) fn ingest_inner(
        &self,
        recipient: &str,
        raw_message: &[u8],
    ) -> Result<MessageSummary, MailboxError> {
        if raw_message.is_empty() || raw_message.len() > self.config.maximum_message_bytes {
            return Err(MailboxError::MessageTooLarge);
        }
        let recipient = normalize_address(recipient)?;
        let parsed = mime::parse(raw_message, self.config.maximum_attachment_bytes)?;
        let mut connection = self.connection()?;
        let transaction = connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|_| MailboxError::DatabaseUnavailable)?;
        let route = select_active_route_for_recipient(&transaction, &recipient)?
            .ok_or(MailboxError::NotFound)?;
        let mut digest_input = recipient.as_bytes().to_vec();
        digest_input.extend_from_slice(raw_message);
        let dedupe_key = hex(&product_os_security::create_hash(&digest_input, None));
        let existing = transaction
            .query_row(
                "SELECT message_id FROM ingress_dedup WHERE consumer_id=?1 AND recipient=?2 AND dedupe_key=?3",
                params![route.consumer_id, recipient, dedupe_key],
                |row| row.get::<_, String>(0),
            )
            .optional()
            .map_err(|_| MailboxError::DatabaseUnavailable)?;
        if let Some(existing) = existing {
            transaction
                .commit()
                .map_err(|_| MailboxError::DatabaseUnavailable)?;
            return self.get_message_summary(&route.consumer_id, &existing);
        }
        let incoming_size = raw_message.len().saturating_add(
            parsed.attachments.iter().fold(0usize, |total, attachment| {
                total.saturating_add(attachment.bytes.len())
            }),
        ) as u64;
        enforce_route_quota(&transaction, &self.config, &route.id, incoming_size)?;
        enforce_total_storage_quota(&transaction, &self.config, incoming_size)?;

        let now = now_seconds();
        let expires_at = now.saturating_add(route.retention_seconds);
        let to_json = serde_json::to_string(&parsed.to_headers)
            .map_err(|_| MailboxError::StorageUnavailable)?;
        let references_json = serde_json::to_string(&parsed.references)
            .map_err(|_| MailboxError::StorageUnavailable)?;
        let headers_json =
            serde_json::to_string(&parsed.headers).map_err(|_| MailboxError::StorageUnavailable)?;

        let message_id = Uuid::new_v4().to_string();
        let raw_path = format!("raw/{message_id}.eml");
        let mut written_blobs = Vec::new();
        let attachments = parsed
            .attachments
            .iter()
            .map(|attachment| (format!("attachments/{}.bin", attachment.id), attachment))
            .collect::<Vec<_>>();
        let mut blob_batch = vec![(raw_path.as_str(), raw_message)];
        blob_batch.extend(
            attachments
                .iter()
                .map(|(path, attachment)| (path.as_str(), attachment.bytes.as_slice())),
        );
        self.blobs.put_many(&blob_batch)?;
        written_blobs.extend(blob_batch.iter().map(|(path, _)| (*path).to_owned()));
        let attachments = attachments
            .iter()
            .map(|(path, attachment)| (*attachment, path.clone()))
            .collect::<Vec<_>>();

        let write = (|| {
            let still_active = select_active_route_for_recipient(&transaction, &recipient)?
                .filter(|active| active.id == route.id)
                .ok_or(MailboxError::NotFound)?;
            enforce_route_quota(&transaction, &self.config, &route.id, incoming_size)?;
            transaction.execute(
                "INSERT INTO messages(id,consumer_id,route_id,direction,recipient,from_header,to_headers_json,subject,message_id_header,in_reply_to,references_json,text_body,html_body,headers_json,raw_path,raw_size,state,created_at,expires_at)
                 VALUES(?1,?2,?3,'inbound',?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,'received',?16,?17)",
                params![message_id, route.consumer_id, route.id, recipient, parsed.from_header, to_json, parsed.subject, parsed.message_id, parsed.in_reply_to, references_json, parsed.text_body, parsed.html_body, headers_json, raw_path, raw_message.len() as i64, now, expires_at],
            ).map_err(|_| MailboxError::DatabaseUnavailable)?;
            transaction.execute(
                "INSERT INTO ingress_dedup(consumer_id,recipient,dedupe_key,message_id) VALUES(?1,?2,?3,?4)",
                params![route.consumer_id, recipient, dedupe_key, message_id],
            ).map_err(map_write_error)?;
            for (attachment, blob_path) in &attachments {
                transaction.execute(
                    "INSERT INTO attachments(id,message_id,filename,content_type,size_bytes,blob_path) VALUES(?1,?2,?3,?4,?5,?6)",
                    params![attachment.id, message_id, attachment.filename, attachment.content_type, attachment.bytes.len() as i64, blob_path],
                ).map_err(|_| MailboxError::DatabaseUnavailable)?;
            }
            insert_change(
                &transaction,
                &still_active,
                &message_id,
                "message",
                "received",
                now,
            )?;
            audit(
                &transaction,
                &route.consumer_id,
                "inbound_received",
                &message_id,
                now,
            )?;
            Ok(())
        })();
        if let Err(error) = write {
            for path in written_blobs {
                let _ = self.blobs.remove(&path);
            }
            return Err(error);
        }
        if transaction.commit().is_err() {
            for path in written_blobs {
                let _ = self.blobs.remove(&path);
            }
            return Err(MailboxError::DatabaseUnavailable);
        }
        self.get_message_summary(&route.consumer_id, &message_id)
    }

    pub fn get_message(
        &self,
        consumer_id: &str,
        message_id: &str,
    ) -> Result<MessageRecord, MailboxError> {
        let connection = self.connection()?;
        let (mut summary, text_body, html_body, headers_json): (MessageSummary, String, Option<String>, String) = connection.query_row(
                "SELECT id,route_id,direction,recipient,from_header,to_headers_json,subject,message_id_header,in_reply_to,references_json,state,created_at,expires_at,body_deleted,text_body,html_body,headers_json
                 FROM messages WHERE id=?1 AND consumer_id=?2",
                params![message_id, consumer_id],
                |row| {
                    let summary = summary_from_row(row)?;
                    Ok((summary, row.get(14)?, row.get(15)?, row.get(16)?))
                },
            ).optional().map_err(|_| MailboxError::DatabaseUnavailable)?
                .ok_or(MailboxError::NotFound)?;
        summary.attachments = load_attachments(&connection, message_id)?;
        let headers =
            serde_json::from_str(&headers_json).map_err(|_| MailboxError::DatabaseUnavailable)?;
        Ok(MessageRecord {
            summary,
            text_body,
            html_body,
            headers,
        })
    }

    pub fn list_messages(
        &self,
        consumer_id: &str,
        route_id: &str,
        from_timestamp: i64,
        to_timestamp: i64,
        cursor: Option<&str>,
        page_size: usize,
    ) -> Result<MessagePage, MailboxError> {
        if from_timestamp >= to_timestamp {
            return Err(MailboxError::InvalidRequest);
        }

        let connection = self.connection()?;
        let route_exists = connection
            .query_row(
                "SELECT 1 FROM routes WHERE id=?1 AND consumer_id=?2",
                params![route_id, consumer_id],
                |_| Ok(()),
            )
            .optional()
            .map_err(|_| MailboxError::DatabaseUnavailable)?
            .is_some();
        if !route_exists {
            return Err(MailboxError::NotFound);
        }

        let (last_created_at, last_message_id) = if let Some(cursor) = cursor {
            let page_cursor = connection
                .query_row(
                    "SELECT route_id,from_timestamp,to_timestamp,last_created_at,last_message_id,expires_at
                     FROM message_page_cursors WHERE token=?1 AND consumer_id=?2",
                    params![cursor, consumer_id],
                    |row| {
                        Ok((
                            row.get::<_, String>(0)?,
                            row.get::<_, i64>(1)?,
                            row.get::<_, i64>(2)?,
                            row.get::<_, i64>(3)?,
                            row.get::<_, String>(4)?,
                            row.get::<_, i64>(5)?,
                        ))
                    },
                )
                .optional()
                .map_err(|_| MailboxError::DatabaseUnavailable)?
                .ok_or(MailboxError::CursorExpired)?;
            if page_cursor.5 <= now_seconds() {
                return Err(MailboxError::CursorExpired);
            }
            if page_cursor.0 != route_id
                || page_cursor.1 != from_timestamp
                || page_cursor.2 != to_timestamp
            {
                return Err(MailboxError::InvalidRequest);
            }
            (Some(page_cursor.3), Some(page_cursor.4))
        } else {
            (None, None)
        };

        let page_size = page_size.clamp(1, 100);
        let mut statement = connection
            .prepare(
                "SELECT id,route_id,direction,recipient,from_header,to_headers_json,subject,message_id_header,in_reply_to,references_json,state,created_at,expires_at,body_deleted
                 FROM messages
                 WHERE consumer_id=?1 AND route_id=?2 AND created_at>=?3 AND created_at<?4
                   AND (?5 IS NULL OR created_at<?5 OR (created_at=?5 AND id<?6))
                 ORDER BY created_at DESC,id DESC LIMIT ?7",
            )
            .map_err(|_| MailboxError::DatabaseUnavailable)?;
        let rows = statement
            .query_map(
                params![
                    consumer_id,
                    route_id,
                    from_timestamp,
                    to_timestamp,
                    last_created_at,
                    last_message_id,
                    (page_size + 1) as i64,
                ],
                summary_from_row,
            )
            .map_err(|_| MailboxError::DatabaseUnavailable)?;
        let mut messages = rows
            .collect::<Result<Vec<_>, _>>()
            .map_err(|_| MailboxError::DatabaseUnavailable)?;
        let has_more = messages.len() > page_size;
        if has_more {
            messages.pop();
        }
        drop(statement);

        let next_cursor = if has_more {
            let last = messages.last().ok_or(MailboxError::DatabaseUnavailable)?;
            let token = Uuid::new_v4().to_string();
            connection
                .execute(
                    "INSERT INTO message_page_cursors(token,consumer_id,route_id,from_timestamp,to_timestamp,last_created_at,last_message_id,expires_at)
                     VALUES(?1,?2,?3,?4,?5,?6,?7,?8)",
                    params![
                        token,
                        consumer_id,
                        route_id,
                        from_timestamp,
                        to_timestamp,
                        last.created_at,
                        last.id,
                        now_seconds().saturating_add(self.config.cursor_ttl_seconds),
                    ],
                )
                .map_err(|_| MailboxError::DatabaseUnavailable)?;
            Some(token)
        } else {
            None
        };

        for message in &mut messages {
            message.attachments = load_attachments(&connection, &message.id)?;
        }
        Ok(MessagePage {
            messages,
            next_cursor,
            has_more,
        })
    }

    pub fn read_raw(&self, consumer_id: &str, message_id: &str) -> Result<Vec<u8>, MailboxError> {
        let connection = self.connection()?;
        let (raw_path, expired) = connection
            .query_row(
                "SELECT raw_path,body_deleted FROM messages WHERE id=?1 AND consumer_id=?2",
                params![message_id, consumer_id],
                |row| Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)? != 0)),
            )
            .optional()
            .map_err(|_| MailboxError::DatabaseUnavailable)?
            .ok_or(MailboxError::NotFound)?;
        if expired {
            return Err(MailboxError::PayloadExpired);
        }
        self.blobs.read(&raw_path)
    }

    pub fn read_attachment(
        &self,
        consumer_id: &str,
        message_id: &str,
        attachment_id: &str,
    ) -> Result<(AttachmentMetadata, BlobStream), MailboxError> {
        let connection = self.connection()?;
        let (filename, content_type, size, path, expired) = connection
            .query_row(
                "SELECT a.filename,a.content_type,a.size_bytes,a.blob_path,m.body_deleted
             FROM attachments a JOIN messages m ON m.id=a.message_id
             WHERE a.id=?1 AND a.message_id=?2 AND m.consumer_id=?3",
                params![attachment_id, message_id, consumer_id],
                |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, i64>(2)?,
                        row.get::<_, String>(3)?,
                        row.get::<_, i64>(4)? != 0,
                    ))
                },
            )
            .optional()
            .map_err(|_| MailboxError::DatabaseUnavailable)?
            .ok_or(MailboxError::NotFound)?;
        if expired {
            return Err(MailboxError::PayloadExpired);
        }
        let stream = self.blobs.stream(&path)?;
        Ok((
            AttachmentMetadata {
                id: attachment_id.to_owned(),
                filename,
                content_type,
                size_bytes: size as usize,
            },
            stream,
        ))
    }

    pub fn list_changes(
        &self,
        consumer_id: &str,
        cursor: Option<&str>,
        page_size: usize,
    ) -> Result<ChangePage, MailboxError> {
        let connection = self.connection()?;
        let after = match cursor.filter(|cursor| !cursor.is_empty()) {
            Some(token) => cursor_sequence(&connection, consumer_id, token)?,
            None => 0,
        };
        let bounded_page_size = page_size.clamp(1, 100);
        let mut statement = connection
            .prepare(
                "SELECT sequence,message_id,route_id,kind,state,occurred_at FROM changes
             WHERE consumer_id=?1 AND sequence>?2 ORDER BY sequence LIMIT ?3",
            )
            .map_err(|_| MailboxError::DatabaseUnavailable)?;
        let rows = statement
            .query_map(
                params![consumer_id, after, (bounded_page_size + 1) as i64],
                |row| {
                    Ok(ChangeRecord {
                        sequence: row.get(0)?,
                        message_id: row.get(1)?,
                        route_id: row.get(2)?,
                        kind: row.get(3)?,
                        state: row.get(4)?,
                        occurred_at: row.get(5)?,
                    })
                },
            )
            .map_err(|_| MailboxError::DatabaseUnavailable)?;
        let mut changes = rows
            .collect::<Result<Vec<_>, _>>()
            .map_err(|_| MailboxError::DatabaseUnavailable)?;
        let has_more = changes.len() > bounded_page_size;
        if has_more {
            changes.pop();
        }
        let sequence = changes.last().map(|item| item.sequence).unwrap_or(after);
        let next_cursor = Uuid::new_v4().to_string();
        connection.execute(
            "INSERT INTO cursor_tokens(token,consumer_id,sequence,expires_at) VALUES(?1,?2,?3,?4)",
            params![next_cursor, consumer_id, sequence, now_seconds().saturating_add(self.config.cursor_ttl_seconds)],
        ).map_err(|_| MailboxError::DatabaseUnavailable)?;
        Ok(ChangePage {
            changes,
            next_cursor,
            has_more,
        })
    }

    pub fn acknowledge_cursor(&self, consumer_id: &str, cursor: &str) -> Result<i64, MailboxError> {
        let connection = self.connection()?;
        let transaction = connection
            .unchecked_transaction()
            .map_err(|_| MailboxError::DatabaseUnavailable)?;
        let sequence = cursor_sequence(&transaction, consumer_id, cursor)?;
        transaction.execute(
            "INSERT INTO consumer_cursors(consumer_id,acknowledged_sequence,updated_at) VALUES(?1,?2,?3)
             ON CONFLICT(consumer_id) DO UPDATE SET acknowledged_sequence=MAX(acknowledged_sequence,excluded.acknowledged_sequence),updated_at=excluded.updated_at",
            params![consumer_id, sequence, now_seconds()],
        ).map_err(|_| MailboxError::DatabaseUnavailable)?;
        audit(
            &transaction,
            consumer_id,
            "cursor_acknowledged",
            cursor,
            now_seconds(),
        )?;
        transaction
            .commit()
            .map_err(|_| MailboxError::DatabaseUnavailable)?;
        Ok(sequence)
    }

    fn get_message_summary(
        &self,
        consumer_id: &str,
        message_id: &str,
    ) -> Result<MessageSummary, MailboxError> {
        let connection = self.connection()?;
        let mut summary = connection.query_row(
            "SELECT id,route_id,direction,recipient,from_header,to_headers_json,subject,message_id_header,in_reply_to,references_json,state,created_at,expires_at,body_deleted
             FROM messages WHERE id=?1 AND consumer_id=?2",
            params![message_id, consumer_id], summary_from_row,
        ).optional().map_err(|_| MailboxError::DatabaseUnavailable)?
            .ok_or(MailboxError::NotFound)?;
        summary.attachments = load_attachments(&connection, message_id)?;
        Ok(summary)
    }
}

impl MailboxRepository for SqliteMailboxRepository {
    fn database_health(&self) -> Result<(), MailboxError> {
        SqliteMailboxRepository::database_health(self)
    }
    fn find_active_route(&self, recipient: &str) -> Result<Option<RouteRecord>, MailboxError> {
        SqliteMailboxRepository::find_active_route(self, recipient)
    }
    fn recipient_status(&self, recipient: &str) -> Result<RecipientStatus, MailboxError> {
        SqliteMailboxRepository::recipient_status(self, recipient)
    }
    fn create_route(&self, request: NewRoute) -> Result<RouteRecord, MailboxError> {
        SqliteMailboxRepository::create_route(self, request)
    }
    fn update_route(
        &self,
        consumer_id: &str,
        route_id: &str,
        retention_seconds: Option<i64>,
        webhook_url: Option<Option<&str>>,
    ) -> Result<RouteRecord, MailboxError> {
        SqliteMailboxRepository::update_route(
            self,
            consumer_id,
            route_id,
            retention_seconds,
            webhook_url,
        )
    }
    fn disable_route(&self, consumer_id: &str, route_id: &str) -> Result<(), MailboxError> {
        SqliteMailboxRepository::disable_route(self, consumer_id, route_id)
    }
    fn add_alias(
        &self,
        consumer_id: &str,
        route_id: &str,
        alias: &str,
    ) -> Result<(), MailboxError> {
        SqliteMailboxRepository::add_alias(self, consumer_id, route_id, alias)
    }
    fn remove_alias(
        &self,
        consumer_id: &str,
        route_id: &str,
        alias: &str,
    ) -> Result<(), MailboxError> {
        SqliteMailboxRepository::remove_alias(self, consumer_id, route_id, alias)
    }
    fn list_routes(
        &self,
        consumer_id: &str,
        after: Option<&str>,
        page_size: usize,
    ) -> Result<RoutePage, MailboxError> {
        SqliteMailboxRepository::list_routes(self, consumer_id, after, page_size)
    }
    fn address_belongs_to_route(
        &self,
        consumer_id: &str,
        route_id: &str,
        address: &str,
    ) -> Result<bool, MailboxError> {
        SqliteMailboxRepository::address_belongs_to_route(self, consumer_id, route_id, address)
    }
    fn get_route(&self, consumer_id: &str, route_id: &str) -> Result<RouteRecord, MailboxError> {
        SqliteMailboxRepository::get_route(self, consumer_id, route_id)
    }
    fn ingest(&self, recipient: &str, raw_message: &[u8]) -> Result<MessageSummary, MailboxError> {
        SqliteMailboxRepository::ingest(self, recipient, raw_message)
    }
    fn get_message(
        &self,
        consumer_id: &str,
        message_id: &str,
    ) -> Result<MessageRecord, MailboxError> {
        SqliteMailboxRepository::get_message(self, consumer_id, message_id)
    }
    fn list_messages(
        &self,
        consumer_id: &str,
        route_id: &str,
        from_timestamp: i64,
        to_timestamp: i64,
        cursor: Option<&str>,
        page_size: usize,
    ) -> Result<MessagePage, MailboxError> {
        SqliteMailboxRepository::list_messages(
            self,
            consumer_id,
            route_id,
            from_timestamp,
            to_timestamp,
            cursor,
            page_size,
        )
    }
    fn read_raw(&self, consumer_id: &str, message_id: &str) -> Result<Vec<u8>, MailboxError> {
        SqliteMailboxRepository::read_raw(self, consumer_id, message_id)
    }
    fn read_attachment(
        &self,
        consumer_id: &str,
        message_id: &str,
        attachment_id: &str,
    ) -> Result<(AttachmentMetadata, BlobStream), MailboxError> {
        SqliteMailboxRepository::read_attachment(self, consumer_id, message_id, attachment_id)
    }
    fn list_changes(
        &self,
        consumer_id: &str,
        cursor: Option<&str>,
        page_size: usize,
    ) -> Result<ChangePage, MailboxError> {
        SqliteMailboxRepository::list_changes(self, consumer_id, cursor, page_size)
    }
    fn acknowledge_cursor(&self, consumer_id: &str, cursor: &str) -> Result<i64, MailboxError> {
        SqliteMailboxRepository::acknowledge_cursor(self, consumer_id, cursor)
    }
    fn queue_outbound(
        &self,
        request: NewOutboundMessage,
    ) -> Result<(MessageSummary, bool), MailboxError> {
        SqliteMailboxRepository::queue_outbound(self, request)
    }
    fn claim_outbound(&self) -> Result<Option<OutboundJob>, MailboxError> {
        SqliteMailboxRepository::claim_outbound(self)
    }
    fn finish_outbound(&self, message_id: &str, accepted: bool) -> Result<(), MailboxError> {
        SqliteMailboxRepository::finish_outbound(self, message_id, accepted)
    }
    fn set_delivery_state(
        &self,
        consumer_id: &str,
        message_id: &str,
        state: &str,
    ) -> Result<(), MailboxError> {
        SqliteMailboxRepository::set_delivery_state(self, consumer_id, message_id, state)
    }
    fn claim_webhook(&self) -> Result<Option<WebhookJob>, MailboxError> {
        SqliteMailboxRepository::claim_webhook(self)
    }
    fn finish_webhook(&self, job: &WebhookJob, delivered: bool) -> Result<(), MailboxError> {
        SqliteMailboxRepository::finish_webhook(self, job, delivered)
    }
    fn cleanup_expired(&self) -> Result<u64, MailboxError> {
        SqliteMailboxRepository::cleanup_expired(self)
    }
    fn health_metrics(&self) -> Result<HealthMetrics, MailboxError> {
        SqliteMailboxRepository::health_metrics(self)
    }
}

impl SqliteMailboxRepository {
    /// Persists an outbound message and its idempotency key before returning to the caller.
    pub fn queue_outbound(
        &self,
        request: NewOutboundMessage,
    ) -> Result<(MessageSummary, bool), MailboxError> {
        #[cfg(feature = "observability")]
        if let Some(trace) = &self.log_trace {
            return self.queue_outbound_with_log_trace(request, trace);
        }
        self.queue_outbound_inner(request)
    }

    pub(super) fn queue_outbound_inner(
        &self,
        request: NewOutboundMessage,
    ) -> Result<(MessageSummary, bool), MailboxError> {
        if request.idempotency_key.trim().is_empty() || request.idempotency_key.len() > 128 {
            return Err(MailboxError::InvalidRequest);
        }
        let mut connection = self.connection()?;
        let transaction = connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|_| MailboxError::DatabaseUnavailable)?;
        if let Some((existing, request_hash)) = transaction
            .query_row(
                "SELECT message_id,request_hash FROM idempotency WHERE consumer_id=?1 AND idempotency_key=?2",
                params![request.consumer_id, request.idempotency_key],
                |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)),
            )
            .optional()
            .map_err(|_| MailboxError::DatabaseUnavailable)?
        {
            if request_hash != request.request_hash {
                return Err(MailboxError::Conflict);
            }
            transaction
                .commit()
                .map_err(|_| MailboxError::DatabaseUnavailable)?;
            return Ok((
                self.get_message_summary(&request.consumer_id, &existing)?,
                false,
            ));
        }
        let owned_route = select_route(&transaction, &request.consumer_id, &request.route_id)?
            .filter(|route| route.enabled)
            .ok_or(MailboxError::NotFound)?;
        let route = RouteRecord::from(owned_route.clone());
        if !route.enabled
            || normalize_address(&request.from_address)? != route.address
            || request.recipients.is_empty()
            || request.recipients.len() > 25
            || request.raw_message.is_empty()
            || request.raw_message.len() > self.config.maximum_message_bytes
        {
            return Err(MailboxError::InvalidRequest);
        }
        let recipients = request
            .recipients
            .iter()
            .map(|recipient| normalize_address(recipient))
            .collect::<Result<Vec<_>, _>>()?;
        if let Some(reply_to) = &request.reply_to {
            let normalized = normalize_address(reply_to)?;
            let valid = normalized == route.address
                || transaction
                    .query_row(
                        "SELECT 1 FROM route_aliases WHERE route_id=?1 AND address=?2",
                        params![route.id, normalized],
                        |_| Ok(true),
                    )
                    .optional()
                    .map_err(|_| MailboxError::DatabaseUnavailable)?
                    .unwrap_or(false);
            if !valid {
                return Err(MailboxError::InvalidRequest);
            }
        }
        for attachment in &request.attachments {
            if attachment.bytes.len() > self.config.maximum_attachment_bytes {
                return Err(MailboxError::CapacityExceeded);
            }
        }
        let incoming_size = request.raw_message.len().saturating_add(
            request
                .attachments
                .iter()
                .fold(0usize, |total, attachment| {
                    total.saturating_add(attachment.bytes.len())
                }),
        ) as u64;
        enforce_route_quota(&transaction, &self.config, &route.id, incoming_size)?;
        enforce_total_storage_quota(&transaction, &self.config, incoming_size)?;

        let recipients_json =
            serde_json::to_string(&recipients).map_err(|_| MailboxError::StorageUnavailable)?;
        let references_json = serde_json::to_string(&request.references)
            .map_err(|_| MailboxError::StorageUnavailable)?;
        let headers_json =
            serde_json::to_string(&std::collections::BTreeMap::<String, String>::new())
                .map_err(|_| MailboxError::StorageUnavailable)?;

        let message_id = Uuid::new_v4().to_string();
        let raw_path = format!("raw/{message_id}.eml");
        let mut written_blobs = Vec::new();
        let attachment_paths = request
            .attachments
            .iter()
            .map(|attachment| format!("attachments/{}.bin", attachment.id))
            .collect::<Vec<_>>();
        let mut blob_batch = vec![(raw_path.as_str(), request.raw_message.as_slice())];
        blob_batch.extend(
            request
                .attachments
                .iter()
                .zip(attachment_paths.iter())
                .map(|(attachment, path)| (path.as_str(), attachment.bytes.as_slice())),
        );
        self.blobs.put_many(&blob_batch)?;
        written_blobs.extend(blob_batch.iter().map(|(path, _)| (*path).to_owned()));

        let now = now_seconds();
        let expires_at = now.saturating_add(route.retention_seconds);
        let write = (|| {
            transaction.execute(
                "INSERT INTO messages(id,consumer_id,route_id,direction,recipient,from_header,to_headers_json,subject,message_id_header,in_reply_to,references_json,text_body,html_body,headers_json,raw_path,raw_size,state,created_at,expires_at)
                 VALUES(?1,?2,?3,'outbound',?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,'pending',?16,?17)",
                params![message_id, request.consumer_id, route.id, request.recipients.first().cloned().unwrap_or_default(), request.from_address, recipients_json, request.subject, request.message_id_header, request.in_reply_to, references_json, request.text_body, request.html_body, headers_json, raw_path, request.raw_message.len() as i64, now, expires_at],
            ).map_err(|_| MailboxError::DatabaseUnavailable)?;
            transaction.execute(
                "INSERT INTO idempotency(consumer_id,idempotency_key,request_hash,message_id,created_at) VALUES(?1,?2,?3,?4,?5)",
                params![request.consumer_id, request.idempotency_key, request.request_hash, message_id, now],
            ).map_err(map_write_error)?;
            transaction.execute(
                "INSERT INTO outbound_jobs(message_id,attempts,next_attempt_at) VALUES(?1,0,?2)",
                params![message_id, now],
            ).map_err(|_| MailboxError::DatabaseUnavailable)?;
            for (attachment, path) in request.attachments.iter().zip(attachment_paths.iter()) {
                transaction.execute(
                    "INSERT INTO attachments(id,message_id,filename,content_type,size_bytes,blob_path) VALUES(?1,?2,?3,?4,?5,?6)",
                    params![attachment.id, message_id, attachment.filename, attachment.content_type, attachment.bytes.len() as i64, path],
                ).map_err(|_| MailboxError::DatabaseUnavailable)?;
            }
            audit(
                &transaction,
                &request.consumer_id,
                "outbound_queued",
                &message_id,
                now,
            )?;
            insert_change(
                &transaction,
                &owned_route,
                &message_id,
                "delivery",
                "pending",
                now,
            )?;
            Ok(())
        })();
        if let Err(error) = write {
            for path in written_blobs {
                let _ = self.blobs.remove(&path);
            }
            return Err(error);
        }
        if transaction.commit().is_err() {
            for path in written_blobs {
                let _ = self.blobs.remove(&path);
            }
            return Err(MailboxError::DatabaseUnavailable);
        }
        Ok((
            self.get_message_summary(&request.consumer_id, &message_id)?,
            true,
        ))
    }

    /// Claims one due outbound row for a bounded retry interval.
    pub fn claim_outbound(&self) -> Result<Option<OutboundJob>, MailboxError> {
        let connection = self.connection()?;
        let transaction = connection
            .unchecked_transaction()
            .map_err(|_| MailboxError::DatabaseUnavailable)?;
        let now = now_seconds();
        let message_id = transaction
            .query_row(
                "SELECT j.message_id FROM outbound_jobs j JOIN messages m ON m.id=j.message_id
             WHERE j.next_attempt_at<=?1 AND j.locked_until<?1 AND m.body_deleted=0
             ORDER BY j.next_attempt_at LIMIT 1",
                params![now],
                |row| row.get::<_, String>(0),
            )
            .optional()
            .map_err(|_| MailboxError::DatabaseUnavailable)?;
        let Some(message_id) = message_id else {
            transaction
                .commit()
                .map_err(|_| MailboxError::DatabaseUnavailable)?;
            return Ok(None);
        };
        transaction
            .execute(
                "UPDATE outbound_jobs SET locked_until=?1 WHERE message_id=?2",
                params![now.saturating_add(120), message_id],
            )
            .map_err(|_| MailboxError::DatabaseUnavailable)?;
        let (from_address, recipients, raw_path) = transaction
            .query_row(
                "SELECT from_header,to_headers_json,raw_path FROM messages WHERE id=?1",
                params![message_id],
                |row| {
                    Ok((
                        row.get::<_, Option<String>>(0)?.unwrap_or_default(),
                        row.get::<_, String>(1)?,
                        row.get::<_, String>(2)?,
                    ))
                },
            )
            .map_err(|_| MailboxError::DatabaseUnavailable)?;
        transaction
            .commit()
            .map_err(|_| MailboxError::DatabaseUnavailable)?;
        let recipients: Vec<String> =
            serde_json::from_str(&recipients).map_err(|_| MailboxError::DatabaseUnavailable)?;
        let raw_message = self.blobs.read(&raw_path)?;
        Ok(Some(OutboundJob {
            message_id,
            from_address,
            recipients,
            raw_message,
        }))
    }

    /// Records MTA acceptance or schedules a bounded retry with exponential backoff.
    pub fn finish_outbound(&self, message_id: &str, accepted: bool) -> Result<(), MailboxError> {
        let connection = self.connection()?;
        let transaction = connection
            .unchecked_transaction()
            .map_err(|_| MailboxError::DatabaseUnavailable)?;
        let (consumer_id, route_id, attempts): (String, String, u32) = transaction.query_row(
            "SELECT m.consumer_id,m.route_id,j.attempts FROM messages m JOIN outbound_jobs j ON j.message_id=m.id WHERE m.id=?1",
            params![message_id], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        ).optional().map_err(|_| MailboxError::DatabaseUnavailable)?.ok_or(MailboxError::NotFound)?;
        let next_attempt = attempts.saturating_add(1);
        let terminal = !accepted && next_attempt >= 12;
        let state = if accepted {
            "queued"
        } else if terminal {
            "failed"
        } else {
            "deferred"
        };
        if accepted || terminal {
            transaction
                .execute(
                    "DELETE FROM outbound_jobs WHERE message_id=?1",
                    params![message_id],
                )
                .map_err(|_| MailboxError::DatabaseUnavailable)?;
        } else {
            let delay = 30_i64
                .saturating_mul(2_i64.saturating_pow(next_attempt.min(10)))
                .min(6 * 60 * 60);
            transaction.execute(
                "UPDATE outbound_jobs SET attempts=?1,next_attempt_at=?2,locked_until=0 WHERE message_id=?3",
                params![next_attempt, now_seconds().saturating_add(delay), message_id],
            ).map_err(|_| MailboxError::DatabaseUnavailable)?;
        }
        transaction
            .execute(
                "UPDATE messages SET state=?1 WHERE id=?2",
                params![state, message_id],
            )
            .map_err(|_| MailboxError::DatabaseUnavailable)?;
        let route =
            select_route(&transaction, &consumer_id, &route_id)?.ok_or(MailboxError::NotFound)?;
        insert_change(
            &transaction,
            &route,
            message_id,
            "delivery",
            state,
            now_seconds(),
        )?;
        audit(
            &transaction,
            &consumer_id,
            "outbound_state_changed",
            message_id,
            now_seconds(),
        )?;
        transaction
            .commit()
            .map_err(|_| MailboxError::DatabaseUnavailable)
    }

    pub fn set_delivery_state(
        &self,
        consumer_id: &str,
        message_id: &str,
        state: &str,
    ) -> Result<(), MailboxError> {
        if !matches!(state, "delivered" | "deferred" | "failed") {
            return Err(MailboxError::InvalidRequest);
        }
        let connection = self.connection()?;
        let transaction = connection
            .unchecked_transaction()
            .map_err(|_| MailboxError::DatabaseUnavailable)?;
        let route_id = transaction.query_row(
            "SELECT route_id FROM messages WHERE id=?1 AND consumer_id=?2 AND direction='outbound'",
            params![message_id, consumer_id], |row| row.get::<_, String>(0),
        ).optional().map_err(|_| MailboxError::DatabaseUnavailable)?.ok_or(MailboxError::NotFound)?;
        transaction
            .execute(
                "UPDATE messages SET state=?1 WHERE id=?2",
                params![state, message_id],
            )
            .map_err(|_| MailboxError::DatabaseUnavailable)?;
        let route =
            select_route(&transaction, consumer_id, &route_id)?.ok_or(MailboxError::NotFound)?;
        insert_change(
            &transaction,
            &route,
            message_id,
            "delivery",
            state,
            now_seconds(),
        )?;
        audit(
            &transaction,
            consumer_id,
            "delivery_state_reported",
            message_id,
            now_seconds(),
        )?;
        transaction
            .commit()
            .map_err(|_| MailboxError::DatabaseUnavailable)
    }

    /// Claims due webhook hints. Message bodies are never included in their payloads.
    pub fn claim_webhook(&self) -> Result<Option<WebhookJob>, MailboxError> {
        let connection = self.connection()?;
        let transaction = connection
            .unchecked_transaction()
            .map_err(|_| MailboxError::DatabaseUnavailable)?;
        let now = now_seconds();
        let job = transaction.query_row(
            "SELECT id,url,payload_json,attempts FROM webhook_outbox
             WHERE delivered_at IS NULL AND dead_at IS NULL AND next_attempt_at<=?1 AND locked_until<?1
             ORDER BY next_attempt_at LIMIT 1",
            params![now], |row| Ok(WebhookJob { id: row.get(0)?, url: row.get(1)?, payload: row.get(2)?, attempts: row.get(3)? }),
        ).optional().map_err(|_| MailboxError::DatabaseUnavailable)?;
        if let Some(job) = &job {
            transaction
                .execute(
                    "UPDATE webhook_outbox SET locked_until=?1 WHERE id=?2",
                    params![now.saturating_add(60), job.id],
                )
                .map_err(|_| MailboxError::DatabaseUnavailable)?;
        }
        transaction
            .commit()
            .map_err(|_| MailboxError::DatabaseUnavailable)?;
        Ok(job)
    }

    pub fn finish_webhook(&self, job: &WebhookJob, delivered: bool) -> Result<(), MailboxError> {
        let connection = self.connection()?;
        let now = now_seconds();
        if delivered {
            connection
                .execute(
                    "UPDATE webhook_outbox SET delivered_at=?1,locked_until=0 WHERE id=?2",
                    params![now, job.id],
                )
                .map_err(|_| MailboxError::DatabaseUnavailable)?;
        } else {
            let attempts = job.attempts.saturating_add(1);
            if attempts >= 20 {
                connection.execute("UPDATE webhook_outbox SET attempts=?1,dead_at=?2,locked_until=0 WHERE id=?3", params![attempts, now, job.id])
                    .map_err(|_| MailboxError::DatabaseUnavailable)?;
            } else {
                let delay = 15_i64
                    .saturating_mul(2_i64.saturating_pow(attempts.min(12)))
                    .min(24 * 60 * 60);
                connection.execute("UPDATE webhook_outbox SET attempts=?1,next_attempt_at=?2,locked_until=0 WHERE id=?3", params![attempts, now.saturating_add(delay), job.id])
                    .map_err(|_| MailboxError::DatabaseUnavailable)?;
            }
        }
        Ok(())
    }

    /// Expires payloads only at the route's retention deadline; metadata stays replayable.
    pub fn cleanup_expired(&self) -> Result<u64, MailboxError> {
        let mut connection = self.connection()?;
        let transaction = connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|_| MailboxError::DatabaseUnavailable)?;
        let now = now_seconds();
        let mut statement = transaction
            .prepare("SELECT id,consumer_id,route_id,raw_path,direction FROM messages WHERE body_deleted=0 AND expires_at<=?1")
            .map_err(|_| MailboxError::DatabaseUnavailable)?;
        let rows = statement
            .query_map(params![now], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, String>(4)?,
                ))
            })
            .map_err(|_| MailboxError::DatabaseUnavailable)?;
        let expired = rows
            .collect::<Result<Vec<_>, _>>()
            .map_err(|_| MailboxError::DatabaseUnavailable)?;
        drop(statement);
        for (message_id, consumer_id, route_id, raw_path, direction) in &expired {
            let attachment_paths = {
                let mut statement = transaction
                    .prepare("SELECT blob_path FROM attachments WHERE message_id=?1")
                    .map_err(|_| MailboxError::DatabaseUnavailable)?;
                let paths = statement
                    .query_map(params![message_id], |row| row.get::<_, String>(0))
                    .map_err(|_| MailboxError::DatabaseUnavailable)?
                    .collect::<Result<Vec<_>, _>>()
                    .map_err(|_| MailboxError::DatabaseUnavailable)?;
                paths
            };
            self.blobs.remove(raw_path)?;
            for path in attachment_paths {
                self.blobs.remove(&path)?;
            }
            let expired_outbound = transaction
                .execute(
                    "DELETE FROM outbound_jobs WHERE message_id=?1",
                    params![message_id],
                )
                .map_err(|_| MailboxError::DatabaseUnavailable)?
                > 0;
            transaction.execute(
                "UPDATE messages SET body_deleted=1,text_body='',html_body=NULL WHERE id=?1 AND body_deleted=0",
                params![message_id],
            ).map_err(|_| MailboxError::DatabaseUnavailable)?;
            if expired_outbound {
                transaction
                    .execute(
                        "UPDATE messages SET state='failed' WHERE id=?1 AND direction='outbound' AND state IN ('pending','deferred')",
                        params![message_id],
                    )
                    .map_err(|_| MailboxError::DatabaseUnavailable)?;
            }
            audit(
                &transaction,
                consumer_id,
                "payload_expired",
                message_id,
                now,
            )?;
            let route = select_route(&transaction, consumer_id, route_id)?
                .ok_or(MailboxError::DatabaseUnavailable)?;
            insert_change(
                &transaction,
                &route,
                message_id,
                "retention",
                "expired",
                now,
            )?;
            if expired_outbound && direction == "outbound" {
                insert_change(&transaction, &route, message_id, "delivery", "failed", now)?;
            }
        }
        transaction
            .execute(
                "DELETE FROM cursor_tokens WHERE expires_at<=?1",
                params![now],
            )
            .map_err(|_| MailboxError::DatabaseUnavailable)?;
        transaction
            .execute(
                "DELETE FROM message_page_cursors WHERE expires_at<=?1",
                params![now],
            )
            .map_err(|_| MailboxError::DatabaseUnavailable)?;
        transaction
            .commit()
            .map_err(|_| MailboxError::DatabaseUnavailable)?;
        Ok(expired.len() as u64)
    }

    pub fn health_metrics(&self) -> Result<HealthMetrics, MailboxError> {
        let connection = self.connection()?;
        let pending_outbound = connection
            .query_row("SELECT COUNT(*) FROM outbound_jobs", [], |row| {
                row.get::<_, u64>(0)
            })
            .map_err(|_| MailboxError::DatabaseUnavailable)?;
        let pending_webhooks = connection.query_row("SELECT COUNT(*) FROM webhook_outbox WHERE delivered_at IS NULL AND dead_at IS NULL", [], |row| row.get::<_, u64>(0))
            .map_err(|_| MailboxError::DatabaseUnavailable)?;
        let failed_webhooks = connection
            .query_row(
                "SELECT COUNT(*) FROM webhook_outbox WHERE dead_at IS NOT NULL",
                [],
                |row| row.get::<_, u64>(0),
            )
            .map_err(|_| MailboxError::DatabaseUnavailable)?;
        let unacknowledged_near_expiry = connection.query_row(
            "SELECT COUNT(DISTINCT m.id) FROM messages m
             LEFT JOIN consumer_cursors c ON c.consumer_id=m.consumer_id
             WHERE m.body_deleted=0 AND m.expires_at<=?1 AND EXISTS(
                 SELECT 1 FROM changes ch WHERE ch.message_id=m.id AND ch.sequence>COALESCE(c.acknowledged_sequence,0)
             )",
            params![now_seconds().saturating_add(24*60*60)], |row| row.get::<_, u64>(0),
        ).map_err(|_| MailboxError::DatabaseUnavailable)?;
        Ok(HealthMetrics {
            pending_outbound,
            pending_webhooks,
            failed_webhooks,
            unacknowledged_near_expiry,
            storage_bytes: self.blobs.total_bytes()?,
        })
    }
}

impl From<StoredRoute> for RouteRecord {
    fn from(route: StoredRoute) -> Self {
        Self {
            id: route.id,
            consumer_id: route.consumer_id,
            application_id: route.application_id,
            event_id: route.event_id,
            address: route.address,
            enabled: route.enabled,
            retention_seconds: route.retention_seconds,
            created_at: route.created_at,
            updated_at: route.updated_at,
        }
    }
}

fn row_to_route(row: &rusqlite::Row<'_>) -> rusqlite::Result<StoredRoute> {
    Ok(StoredRoute {
        id: row.get(0)?,
        consumer_id: row.get(1)?,
        application_id: row.get(2)?,
        event_id: row.get(3)?,
        address: row.get(4)?,
        enabled: row.get::<_, i64>(5)? != 0,
        retention_seconds: row.get(6)?,
        webhook_url: row.get(7)?,
        created_at: row.get(8)?,
        updated_at: row.get(9)?,
    })
}

fn select_route(
    connection: &Connection,
    consumer_id: &str,
    route_id: &str,
) -> Result<Option<StoredRoute>, MailboxError> {
    connection.query_row(
        "SELECT id,consumer_id,application_id,event_id,address,enabled,retention_seconds,webhook_url,created_at,updated_at FROM routes WHERE id=?1 AND consumer_id=?2",
        params![route_id, consumer_id], row_to_route,
    ).optional().map_err(|_| MailboxError::DatabaseUnavailable)
}

fn select_active_route_for_recipient(
    connection: &Connection,
    recipient: &str,
) -> Result<Option<StoredRoute>, MailboxError> {
    if let Some(route) = select_active_route_for_address(connection, recipient)? {
        return Ok(Some(route));
    }
    if let Some(base_address) = plus_base_address(recipient) {
        return select_active_route_for_address(connection, &base_address);
    }
    Ok(None)
}

fn select_active_route_for_address(
    connection: &Connection,
    address: &str,
) -> Result<Option<StoredRoute>, MailboxError> {
    connection.query_row(
        "SELECT r.id,r.consumer_id,r.application_id,r.event_id,r.address,r.enabled,r.retention_seconds,r.webhook_url,r.created_at,r.updated_at
         FROM routes r WHERE r.address=?1 AND r.enabled=1
         UNION ALL
         SELECT r.id,r.consumer_id,r.application_id,r.event_id,r.address,r.enabled,r.retention_seconds,r.webhook_url,r.created_at,r.updated_at
         FROM route_aliases a JOIN routes r ON r.id=a.route_id WHERE a.address=?1 AND r.enabled=1 LIMIT 1",
        params![address], row_to_route,
    ).optional().map_err(|_| MailboxError::DatabaseUnavailable)
}

fn plus_base_address(address: &str) -> Option<String> {
    let (local_part, domain) = address.split_once('@')?;
    let (base, tag) = local_part.split_once('+')?;
    if base.is_empty() || tag.is_empty() {
        return None;
    }
    Some(format!("{base}@{domain}"))
}

fn summary_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<MessageSummary> {
    Ok(MessageSummary {
        id: row.get(0)?,
        route_id: row.get(1)?,
        direction: row.get(2)?,
        recipient: row.get(3)?,
        from: row.get(4)?,
        to: serde_json::from_str(&row.get::<_, String>(5)?).unwrap_or_default(),
        subject: row.get(6)?,
        message_id: row.get(7)?,
        in_reply_to: row.get(8)?,
        references: serde_json::from_str(&row.get::<_, String>(9)?).unwrap_or_default(),
        state: row.get(10)?,
        created_at: row.get(11)?,
        expires_at: row.get(12)?,
        body_expired: row.get::<_, i64>(13)? != 0,
        attachments: Vec::new(),
    })
}

fn load_attachments(
    connection: &Connection,
    message_id: &str,
) -> Result<Vec<AttachmentMetadata>, MailboxError> {
    let mut statement = connection.prepare("SELECT id,filename,content_type,size_bytes FROM attachments WHERE message_id=?1 ORDER BY id")
        .map_err(|_| MailboxError::DatabaseUnavailable)?;
    let attachments = statement
        .query_map(params![message_id], |row| {
            Ok(AttachmentMetadata {
                id: row.get(0)?,
                filename: row.get(1)?,
                content_type: row.get(2)?,
                size_bytes: row.get::<_, i64>(3)? as usize,
            })
        })
        .map_err(|_| MailboxError::DatabaseUnavailable)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|_| MailboxError::DatabaseUnavailable)?;
    Ok(attachments)
}

fn cursor_sequence(
    connection: &Connection,
    consumer_id: &str,
    token: &str,
) -> Result<i64, MailboxError> {
    connection.query_row(
        "SELECT sequence FROM cursor_tokens WHERE token=?1 AND consumer_id=?2 AND expires_at>?3",
        params![token, consumer_id, now_seconds()], |row| row.get(0),
    ).optional().map_err(|_| MailboxError::DatabaseUnavailable)?
        .ok_or(MailboxError::CursorExpired)
}

fn insert_change(
    transaction: &Transaction<'_>,
    route: &StoredRoute,
    message_id: &str,
    kind: &str,
    state: &str,
    occurred_at: i64,
) -> Result<(), MailboxError> {
    transaction.execute(
        "INSERT INTO changes(consumer_id,route_id,message_id,kind,state,occurred_at) VALUES(?1,?2,?3,?4,?5,?6)",
        params![route.consumer_id, route.id, message_id, kind, state, occurred_at],
    ).map_err(|_| MailboxError::DatabaseUnavailable)?;
    if let Some(url) = &route.webhook_url {
        let id = Uuid::new_v4().to_string();
        let payload = serde_json::json!({
            "version": "v1",
            "delivery_id": id,
            "type": kind,
            "message_id": message_id,
            "route_id": route.id,
            "state": state,
            "occurred_at": occurred_at,
        })
        .to_string();
        transaction.execute(
            "INSERT INTO webhook_outbox(id,consumer_id,message_id,url,payload_json,next_attempt_at) VALUES(?1,?2,?3,?4,?5,?6)",
            params![id, route.consumer_id, message_id, url, payload, occurred_at],
        ).map_err(|_| MailboxError::DatabaseUnavailable)?;
    }
    Ok(())
}

fn audit(
    transaction: &Transaction<'_>,
    consumer_id: &str,
    action: &str,
    target_id: &str,
    now: i64,
) -> Result<(), MailboxError> {
    transaction
        .execute(
            "INSERT INTO audit_log(consumer_id,action,target_id,occurred_at) VALUES(?1,?2,?3,?4)",
            params![consumer_id, action, target_id, now],
        )
        .map(|_| ())
        .map_err(|_| MailboxError::DatabaseUnavailable)
}

pub fn normalize_address(address: &str) -> Result<String, MailboxError> {
    let trimmed = address.trim();
    if trimmed.is_empty()
        || trimmed.len() > 320
        || trimmed
            .chars()
            .any(|character| matches!(character, '<' | '>' | '\r' | '\n'))
    {
        return Err(MailboxError::InvalidRequest);
    }
    let parsed = trimmed
        .parse::<lettre::Address>()
        .map_err(|_| MailboxError::InvalidRequest)?;
    Ok(parsed.to_string().to_ascii_lowercase())
}

fn map_write_error(error: rusqlite::Error) -> MailboxError {
    match error {
        rusqlite::Error::SqliteFailure(code, _)
            if code.code == rusqlite::ErrorCode::ConstraintViolation =>
        {
            MailboxError::Conflict
        }
        _ => MailboxError::DatabaseUnavailable,
    }
}

fn now_seconds() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|value| value.as_secs() as i64)
        .unwrap_or(0)
}

fn enforce_route_quota(
    connection: &Connection,
    config: &MailboxConfig,
    route_id: &str,
    additional_bytes: u64,
) -> Result<(), MailboxError> {
    let now = now_seconds();
    let daily_count: u64 = connection
        .query_row(
            "SELECT COUNT(*) FROM messages WHERE route_id=?1 AND created_at>=?2",
            params![route_id, now.saturating_sub(24 * 60 * 60)],
            |row| row.get(0),
        )
        .map_err(|_| MailboxError::DatabaseUnavailable)?;
    let stored_bytes = stored_route_bytes(connection, route_id)?;
    if daily_count >= config.maximum_route_messages_per_day
        || stored_bytes.saturating_add(additional_bytes) > config.maximum_route_storage_bytes
    {
        return Err(MailboxError::CapacityExceeded);
    }
    Ok(())
}

fn enforce_total_storage_quota(
    connection: &Connection,
    config: &MailboxConfig,
    additional_bytes: u64,
) -> Result<(), MailboxError> {
    let current_bytes = stored_mailbox_bytes(connection)?;
    if current_bytes
        .checked_add(additional_bytes)
        .map_or(true, |total| total > config.maximum_storage_bytes)
    {
        return Err(MailboxError::CapacityExceeded);
    }
    Ok(())
}

fn stored_route_bytes(connection: &Connection, route_id: &str) -> Result<u64, MailboxError> {
    connection
        .query_row(
            "SELECT COALESCE(SUM(m.raw_size + COALESCE((SELECT SUM(a.size_bytes) FROM attachments a WHERE a.message_id=m.id),0)),0)
             FROM messages m WHERE m.route_id=?1 AND m.body_deleted=0",
            params![route_id],
            |row| row.get(0),
        )
        .map_err(|_| MailboxError::DatabaseUnavailable)
}

fn stored_mailbox_bytes(connection: &Connection) -> Result<u64, MailboxError> {
    connection
        .query_row(
            "SELECT COALESCE(SUM(m.raw_size + COALESCE((SELECT SUM(a.size_bytes) FROM attachments a WHERE a.message_id=m.id),0)),0)
             FROM messages m WHERE m.body_deleted=0",
            [],
            |row| row.get(0),
        )
        .map_err(|_| MailboxError::DatabaseUnavailable)
}

fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut result = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        result.push(DIGITS[(byte >> 4) as usize] as char);
        result.push(DIGITS[(byte & 0xf) as usize] as char);
    }
    result
}
