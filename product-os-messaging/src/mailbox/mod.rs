//! API mailbox service, route registry, local Postfix adapters, and durable storage.

mod api;
mod blob;
mod mime;
#[cfg(feature = "observability")]
mod observability;
mod postfix;
mod repository;
mod server;
mod webhook;

pub use api::{health_router, router, AppState};
pub use blob::{BlobStore, BlobStream, FileBlobStore};
pub use postfix::{run_policy_listener, PostfixPolicy};
pub use repository::{
    ChangePage, ChangeRecord, HealthMetrics, MailboxRepository, MessagePage, MessageRecord,
    MessageSummary, NewAttachment, NewOutboundMessage, NewRoute, OutboundJob, RecipientStatus,
    RoutePage, RouteRecord, SqliteMailboxRepository, WebhookJob,
};
pub use server::{run_health_server, run_https_server, validate_tls_identity};
pub use webhook::{run_outbound_worker, run_webhook_worker, WebhookDispatcher};
#[cfg(feature = "observability")]
pub use webhook::{run_outbound_worker_with_log_trace, run_webhook_worker_with_log_trace};

use std::{collections::BTreeMap, env, net::SocketAddr, path::PathBuf};

/// Runtime configuration for the API mailbox service.
#[derive(Clone)]
pub struct MailboxConfig {
    pub database_path: PathBuf,
    pub blob_directory: PathBuf,
    pub bind_address: SocketAddr,
    /// Loopback-only plain HTTP health endpoint for local service monitors.
    pub health_bind_address: SocketAddr,
    pub policy_bind_address: SocketAddr,
    pub tls_certificate_path: PathBuf,
    pub tls_private_key_path: PathBuf,
    pub webhook_signing_key_path: PathBuf,
    pub webhook_allowed_hosts: Vec<String>,
    /// Consumer ID to one or more rotatable bearer credentials.
    pub consumer_tokens: BTreeMap<String, Vec<String>>,
    pub default_retention_seconds: i64,
    pub maximum_message_bytes: usize,
    pub maximum_attachment_bytes: usize,
    pub maximum_storage_bytes: u64,
    pub maximum_route_storage_bytes: u64,
    pub maximum_route_messages_per_day: u64,
    pub cursor_ttl_seconds: i64,
}

impl MailboxConfig {
    /// Loads configuration from the service environment.
    ///
    /// `MAILBOX_CONSUMERS` is JSON in the form
    /// `{"wedding-planner":["<rotatable-token>"]}`. Secrets remain in the
    /// host environment or root-owned service configuration.
    pub fn from_env() -> Result<Self, MailboxError> {
        Self::load(true)
    }

    /// Loads only persistent storage and quota settings for the restricted Postfix pipe process.
    ///
    /// This process does not receive API bearer tokens, the HTTPS certificate key, or the
    /// webhook signing key.
    pub fn from_ingest_env() -> Result<Self, MailboxError> {
        Self::load(false)
    }

    fn load(api_service: bool) -> Result<Self, MailboxError> {
        let consumer_tokens = if api_service {
            let tokens: BTreeMap<String, Vec<String>> = serde_json::from_str(
                &env::var("MAILBOX_CONSUMERS").map_err(|_| MailboxError::Configuration)?,
            )
            .map_err(|_| MailboxError::Configuration)?;
            if tokens.is_empty()
                || tokens.iter().any(|(consumer, values)| {
                    consumer.trim().is_empty()
                        || values.is_empty()
                        || values.iter().any(|token| token.trim().len() < 32)
                })
            {
                return Err(MailboxError::Configuration);
            }
            tokens
        } else {
            BTreeMap::new()
        };
        let bind_address = if api_service {
            required("MAILBOX_BIND")?
        } else {
            "127.0.0.1:0"
                .parse()
                .map_err(|_| MailboxError::Configuration)?
        };
        let health_bind_address = if api_service {
            env::var("MAILBOX_HEALTH_BIND")
                .unwrap_or_else(|_| "127.0.0.1:9456".to_owned())
                .parse::<SocketAddr>()
                .map_err(|_| MailboxError::Configuration)?
        } else {
            "127.0.0.1:0"
                .parse()
                .map_err(|_| MailboxError::Configuration)?
        };
        let policy_bind_address = if api_service {
            env::var("MAILBOX_POLICY_BIND")
                .unwrap_or_else(|_| "127.0.0.1:10040".to_owned())
                .parse::<SocketAddr>()
                .map_err(|_| MailboxError::Configuration)?
        } else {
            "127.0.0.1:0"
                .parse()
                .map_err(|_| MailboxError::Configuration)?
        };
        if !policy_bind_address.ip().is_loopback() || !health_bind_address.ip().is_loopback() {
            return Err(MailboxError::Configuration);
        }
        let webhook_allowed_hosts = env::var("MAILBOX_WEBHOOK_ALLOWED_HOSTS")
            .unwrap_or_default()
            .split(',')
            .map(str::trim)
            .filter(|host| !host.is_empty())
            .map(str::to_ascii_lowercase)
            .collect();

        Ok(Self {
            database_path: required_path("MAILBOX_DATABASE_PATH")?,
            blob_directory: required_path("MAILBOX_BLOB_DIRECTORY")?,
            bind_address,
            health_bind_address,
            policy_bind_address,
            tls_certificate_path: api_path("MAILBOX_TLS_CERTIFICATE", api_service)?,
            tls_private_key_path: api_path("MAILBOX_TLS_PRIVATE_KEY", api_service)?,
            webhook_signing_key_path: api_path("MAILBOX_WEBHOOK_SIGNING_KEY", api_service)?,
            webhook_allowed_hosts,
            consumer_tokens,
            default_retention_seconds: positive_i64(
                "MAILBOX_RETENTION_SECONDS",
                30 * 24 * 60 * 60,
            )?,
            maximum_message_bytes: positive_usize("MAILBOX_MAX_MESSAGE_BYTES", 25 * 1024 * 1024)?,
            maximum_attachment_bytes: positive_usize(
                "MAILBOX_MAX_ATTACHMENT_BYTES",
                10 * 1024 * 1024,
            )?,
            maximum_storage_bytes: positive_u64(
                "MAILBOX_MAX_STORAGE_BYTES",
                2 * 1024 * 1024 * 1024,
            )?,
            maximum_route_storage_bytes: positive_u64(
                "MAILBOX_MAX_ROUTE_STORAGE_BYTES",
                512 * 1024 * 1024,
            )?,
            maximum_route_messages_per_day: positive_u64(
                "MAILBOX_MAX_ROUTE_MESSAGES_PER_DAY",
                500,
            )?,
            cursor_ttl_seconds: positive_i64("MAILBOX_CURSOR_TTL_SECONDS", 30 * 24 * 60 * 60)?,
        })
    }
}

fn api_path(name: &str, required_by_service: bool) -> Result<PathBuf, MailboxError> {
    if required_by_service {
        required_path(name)
    } else {
        Ok(PathBuf::new())
    }
}

fn required(name: &str) -> Result<SocketAddr, MailboxError> {
    env::var(name)
        .map_err(|_| MailboxError::Configuration)?
        .parse()
        .map_err(|_| MailboxError::Configuration)
}

fn required_path(name: &str) -> Result<PathBuf, MailboxError> {
    env::var_os(name)
        .map(PathBuf::from)
        .filter(|path| !path.as_os_str().is_empty())
        .ok_or(MailboxError::Configuration)
}

fn positive_i64(name: &str, default: i64) -> Result<i64, MailboxError> {
    match env::var(name) {
        Ok(value) => value
            .parse::<i64>()
            .ok()
            .filter(|value| *value > 0)
            .ok_or(MailboxError::Configuration),
        Err(_) => Ok(default),
    }
}

fn positive_usize(name: &str, default: usize) -> Result<usize, MailboxError> {
    match env::var(name) {
        Ok(value) => value
            .parse::<usize>()
            .ok()
            .filter(|value| *value > 0)
            .ok_or(MailboxError::Configuration),
        Err(_) => Ok(default),
    }
}

fn positive_u64(name: &str, default: u64) -> Result<u64, MailboxError> {
    match env::var(name) {
        Ok(value) => value
            .parse::<u64>()
            .ok()
            .filter(|value| *value > 0)
            .ok_or(MailboxError::Configuration),
        Err(_) => Ok(default),
    }
}

/// Mailbox errors are intentionally content-free for safe logging and API responses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MailboxError {
    Configuration,
    InvalidRequest,
    Unauthorized,
    NotFound,
    Conflict,
    CursorExpired,
    PayloadExpired,
    MessageTooLarge,
    CapacityExceeded,
    StorageUnavailable,
    DatabaseUnavailable,
    DeliveryUnavailable,
}

impl std::fmt::Display for MailboxError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(match self {
            Self::Configuration => "mailbox service configuration is invalid",
            Self::InvalidRequest => "mailbox request is invalid",
            Self::Unauthorized => "mailbox authorization failed",
            Self::NotFound => "mailbox resource was not found",
            Self::Conflict => "mailbox resource conflicts with an existing resource",
            Self::CursorExpired => "mailbox cursor has expired",
            Self::PayloadExpired => "mailbox payload has expired",
            Self::MessageTooLarge => "mailbox message exceeds its configured size limit",
            Self::CapacityExceeded => "mailbox storage capacity has been reached",
            Self::StorageUnavailable => "mailbox storage is unavailable",
            Self::DatabaseUnavailable => "mailbox database is unavailable",
            Self::DeliveryUnavailable => "mailbox delivery is unavailable",
        })
    }
}

impl std::error::Error for MailboxError {}

/// A running mailbox service with an initialized local repository.
pub struct MailboxService {
    pub config: MailboxConfig,
    pub repository: std::sync::Arc<SqliteMailboxRepository>,
    pub blobs: std::sync::Arc<dyn BlobStore>,
}

impl MailboxService {
    /// Open storage with a consumer-owned repository observation hook.
    #[cfg(feature = "observability")]
    pub fn open_with_log_trace(
        config: MailboxConfig,
        trace: product_os_log_trace::LogTrace,
    ) -> Result<Self, MailboxError> {
        let mut service = Self::open(config)?;
        std::sync::Arc::get_mut(&mut service.repository)
            .expect("new repository has a single owner")
            .log_trace = Some(trace);
        Ok(service)
    }

    /// Opens storage and applies forward-compatible SQLite schema initialization.
    pub fn open(config: MailboxConfig) -> Result<Self, MailboxError> {
        let blobs = std::sync::Arc::new(FileBlobStore::new(
            config.blob_directory.clone(),
            config.maximum_storage_bytes,
        )?);
        let repository = std::sync::Arc::new(SqliteMailboxRepository::open(
            config.database_path.clone(),
            blobs.clone(),
            config.clone(),
        )?);
        Ok(Self {
            config,
            repository,
            blobs,
        })
    }
}
