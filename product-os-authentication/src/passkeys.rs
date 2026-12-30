//! WebAuthn-compatible passkey authentication.
//!
//! This relying-party implementation accepts only COSE algorithm -49 and the
//! AKP COSE key shape. It validates WebAuthn client data, RP binding, user
//! presence/verification, and authenticator signatures through
//! `product-os-security`. ES256 is available only with the explicit
//! `browser_es256_passkeys` feature for browser compatibility.

use std::{
    collections::HashMap,
    fs::{self, OpenOptions},
    io::Cursor,
    path::{Path, PathBuf},
    sync::{atomic::AtomicI64, Arc},
    time::Duration,
};

use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use chrono::Utc;
use ciborium::value::Value as CborValue;
use hmac::{Hmac, Mac};
use parking_lot::Mutex;
use product_os_log_trace::LogTrace;
use product_os_router::shared::{
    Body, Extension, HeaderMap, HeaderName, HeaderValue, IntoResponse, Json, Path as RouterPath,
    Response, ResponseBuilder, StatusCode,
};
use product_os_router::{ProductOSRouter, SourceRateLimitLayer};
use product_os_store::ProductOSRelationalStore;
#[cfg(feature = "email_code_auth")]
use rand::Rng;
use rand::{rngs::OsRng, RngCore};
use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use url::Url;
use uuid::Uuid;

use crate::email_allowlist::EmailAllowlistSettings;
use crate::rate_limit::{allow_attempt, setup_rate_limit_store};

#[cfg(feature = "email_code_auth")]
use crate::{EmailMessage, OutboundMessage, OutboundProvider};

const SESSION_COOKIE: &str = "product_os_session";
const MAX_PENDING_CEREMONIES: usize = 256;
const MAX_CEREMONY_SECONDS: u64 = 600;
const SESSION_IDLE_SECONDS: i64 = 12 * 60 * 60;
const SESSION_ABSOLUTE_SECONDS: i64 = 30 * 24 * 60 * 60;
const RECENT_AUTH_SECONDS: i64 = 5 * 60;
const COSE_ML_DSA_65: i64 = -49;
const ML_DSA_65_PUBLIC_KEY_LEN: usize = 1952;
const ML_DSA_65_SIGNATURE_LEN: usize = 3309;
const MAX_CREDENTIAL_ID_LEN: usize = 1024;
const MAX_CLIENT_DATA_LEN: usize = 16 * 1024;
const MAX_ATTESTATION_LEN: usize = 64 * 1024;

#[cfg(feature = "email_code_auth")]
const EMAIL_CODE_TTL_SECONDS: i64 = 10 * 60;
#[cfg(feature = "email_code_auth")]
const EMAIL_CODE_REQUEST_WINDOW_SECONDS: u64 = 30;

type PasskeyResponse = Response;

/// Configuration for an application using quantum passkeys.
#[derive(Debug, Clone)]
pub struct PasskeyConfig {
    pub rp_id: String,
    pub rp_name: String,
    pub origins: Vec<String>,
    pub allowed_emails: Vec<String>,
    /// Optional route prefix for applications mounted behind a reverse proxy.
    pub base_path: String,
    pub ceremony_lifetime: Duration,
    pub session_idle_lifetime: Duration,
    pub session_absolute_lifetime: Duration,
}

/// One WebAuthn relying-party identity and its allowed HTTPS origins.
#[derive(Debug, Clone)]
pub struct PasskeyRelyingParty {
    pub rp_id: String,
    pub origins: Vec<String>,
}

impl PasskeyRelyingParty {
    /// Creates a validated relying-party identity.
    pub fn new(rp_id: impl Into<String>, origins: Vec<String>) -> Result<Self, PasskeyError> {
        let party = Self {
            rp_id: rp_id.into().trim().to_ascii_lowercase(),
            origins: normalize_origins(origins)?,
        };
        validate_relying_party(&party.rp_id, &party.origins)?;
        Ok(party)
    }
}

impl PasskeyConfig {
    /// Creates a passkey configuration with secure defaults.
    pub fn new(
        rp_id: impl Into<String>,
        rp_name: impl Into<String>,
        origins: Vec<String>,
        allowed_emails: Vec<String>,
    ) -> Result<Self, PasskeyError> {
        let origins = normalize_origins(origins)?;
        let config = Self {
            rp_id: rp_id.into().trim().to_ascii_lowercase(),
            rp_name: rp_name.into().trim().to_string(),
            origins,
            allowed_emails,
            base_path: String::new(),
            ceremony_lifetime: Duration::from_secs(300),
            session_idle_lifetime: Duration::from_secs(SESSION_IDLE_SECONDS as u64),
            session_absolute_lifetime: Duration::from_secs(SESSION_ABSOLUTE_SECONDS as u64),
        };
        config.validate()?;
        Ok(config)
    }

    /// Mounts authentication routes below a fixed URL path.
    pub fn with_base_path(mut self, base_path: impl Into<String>) -> Result<Self, PasskeyError> {
        self.base_path = base_path.into();
        self.validate()?;
        Ok(self)
    }

    fn validate(&self) -> Result<(), PasskeyError> {
        if self.rp_id.is_empty()
            || self.rp_name.is_empty()
            || self.origins.is_empty()
            || self.allowed_emails.is_empty()
            || self.ceremony_lifetime.is_zero()
            || self.ceremony_lifetime > Duration::from_secs(MAX_CEREMONY_SECONDS)
            || self.session_idle_lifetime.is_zero()
            || self.session_absolute_lifetime < self.session_idle_lifetime
            || !valid_base_path(&self.base_path)
        {
            return Err(PasskeyError::Configuration);
        }
        EmailAllowlistSettings {
            enabled: true,
            emails: self.allowed_emails.clone(),
        }
        .validate()
        .map_err(|_| PasskeyError::Configuration)?;
        for email in &self.allowed_emails {
            if !valid_email(email) {
                return Err(PasskeyError::Configuration);
            }
        }
        validate_relying_party(&self.rp_id, &self.origins)?;
        Ok(())
    }

    fn allowed(&self, email: &str) -> bool {
        EmailAllowlistSettings {
            enabled: true,
            emails: self.allowed_emails.clone(),
        }
        .allows(email)
    }

    fn cookie_max_age(&self) -> u64 {
        self.session_absolute_lifetime.as_secs()
    }
}

fn normalize_origins(origins: Vec<String>) -> Result<Vec<String>, PasskeyError> {
    origins
        .iter()
        .map(|origin| normalize_origin(origin).map_err(|_| PasskeyError::Configuration))
        .collect()
}

fn normalize_origin(origin: &str) -> Result<String, PasskeyError> {
    let parsed = Url::parse(origin).map_err(|_| PasskeyError::Configuration)?;
    if parsed.scheme() != "https"
        || parsed.host_str().is_none()
        || parsed.path() != "/"
        || parsed.query().is_some()
        || parsed.fragment().is_some()
        || !parsed.username().is_empty()
        || parsed.password().is_some()
    {
        return Err(PasskeyError::Configuration);
    }
    Ok(parsed.origin().ascii_serialization())
}

fn validate_relying_party(rp_id: &str, origins: &[String]) -> Result<(), PasskeyError> {
    if rp_id.is_empty() || origins.is_empty() {
        return Err(PasskeyError::Configuration);
    }
    for origin in origins {
        let parsed = Url::parse(origin).map_err(|_| PasskeyError::Configuration)?;
        let host = parsed.host_str().unwrap_or_default().to_ascii_lowercase();
        if parsed.scheme() != "https" || (host != rp_id && !host.ends_with(&format!(".{}", rp_id)))
        {
            return Err(PasskeyError::Configuration);
        }
    }
    Ok(())
}

/// Coarse passkey failures used by the HTTP handlers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PasskeyError {
    Configuration,
    Storage,
    Invalid,
    RateLimited,
    Unavailable,
}

impl std::fmt::Display for PasskeyError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(match self {
            Self::Configuration => "invalid passkey configuration",
            Self::Storage => "passkey storage operation failed",
            Self::Invalid => "authentication failed",
            Self::RateLimited => "request rate limit exceeded",
            Self::Unavailable => "passkey service unavailable",
        })
    }
}

impl std::error::Error for PasskeyError {}

/// Allowlisted operator identity returned by the request guard.
#[derive(Debug, Clone)]
pub struct PasskeyIdentity {
    pub email: String,
    pub user_handle: String,
    pub authenticated_at: i64,
}

struct PendingRecord {
    expires_at: i64,
    ceremony: PendingCeremony,
}

enum PendingCeremony {
    Registration {
        challenge: Vec<u8>,
        rp_id: String,
        email: String,
        user_handle: String,
        bootstrap_grant_hash: Option<Vec<u8>>,
        session_hash: Option<Vec<u8>>,
    },
}

#[cfg(feature = "email_code_auth")]
struct PendingEmailCode {
    code_hash: Vec<u8>,
    expires_at: i64,
    attempts: u8,
}

/// Shared passkey service. Keep one instance for the lifetime of the server.
pub struct PasskeyAuth {
    log_trace: LogTrace,
    config: PasskeyConfig,
    relying_parties: Vec<PasskeyRelyingParty>,
    database_path: PathBuf,
    connection: Mutex<Connection>,
    rate_limit_store: Arc<ProductOSRelationalStore>,
    rate_limit_sweep_at: AtomicI64,
    pending: Mutex<HashMap<String, PendingRecord>>,
    // Ephemeral per-instance key. Restarting the service invalidates outstanding
    // login challenges, while completed sessions remain valid.
    login_challenge_key: Vec<u8>,
    #[cfg(feature = "email_code_auth")]
    pending_email_codes: Mutex<HashMap<String, PendingEmailCode>>,
    #[cfg(feature = "email_code_auth")]
    email_code_provider: Option<Arc<dyn OutboundProvider>>,
}

impl PasskeyAuth {
    fn observe_result<T>(
        &self,
        operation: &'static str,
        result: Result<T, PasskeyError>,
    ) -> Result<T, PasskeyError> {
        if let Err(error) = &result {
            let (reason, rejected) = match error {
                PasskeyError::Invalid => ("passkey_invalid", true),
                PasskeyError::RateLimited => ("passkey_rate_limited", true),
                PasskeyError::Storage => ("passkey_storage", false),
                PasskeyError::Configuration => ("passkey_configuration", false),
                PasskeyError::Unavailable => ("passkey_unavailable", false),
            };
            if rejected {
                crate::events::emit_rejected(&self.log_trace, operation, reason);
            } else {
                crate::events::emit_failed(&self.log_trace, operation, reason);
            }
        }
        result
    }

    fn observe_sync<T>(
        &self,
        operation: &'static str,
        run: impl FnOnce() -> Result<T, PasskeyError>,
    ) -> Result<T, PasskeyError> {
        crate::events::observe_sync(&self.log_trace, operation, || {
            self.observe_result(operation, run())
        })
    }

    async fn observe_async<T>(
        &self,
        operation: &'static str,
        run: impl core::future::Future<Output = Result<T, PasskeyError>>,
    ) -> Result<T, PasskeyError> {
        crate::events::observe(&self.log_trace, operation, async {
            self.observe_result(operation, run.await)
        })
        .await
    }

    /// Creates a one-time enrollment grant through the local administration path.
    #[cfg(not(feature = "email_verified_enrollment"))]
    pub fn create_bootstrap_grant(
        &self,
        address: &str,
        lifetime: Duration,
    ) -> Result<String, PasskeyError> {
        self.observe_sync("passkey_bootstrap_create", || {
            self.create_bootstrap_grant_inner(address, lifetime)
        })
    }

    /// Invalidates credentials and sessions before local recovery enrollment.
    #[cfg(not(feature = "email_verified_enrollment"))]
    pub fn reset_bootstrap_for_recovery(&self) -> Result<(), PasskeyError> {
        self.observe_sync("passkey_bootstrap_reset", || {
            self.reset_bootstrap_for_recovery_inner()
        })
    }

    /// Returns whether bootstrap enrollment is enabled.
    #[cfg(not(feature = "email_verified_enrollment"))]
    pub fn bootstrap_enabled(&self) -> Result<bool, PasskeyError> {
        self.observe_sync("passkey_bootstrap_status", || {
            self.bootstrap_enabled_inner()
        })
    }

    /// Starts one-time bootstrap enrollment.
    #[cfg(not(feature = "email_verified_enrollment"))]
    pub async fn begin_enrollment(&self, grant: &str) -> Result<RegistrationOptions, PasskeyError> {
        self.observe_async(
            "passkey_enrollment_begin",
            self.begin_enrollment_inner(grant, self.config.rp_id.clone()),
        )
        .await
    }

    /// Starts bootstrap enrollment for the relying party that owns `origin`.
    #[cfg(not(feature = "email_verified_enrollment"))]
    pub async fn begin_enrollment_for_origin(
        &self,
        grant: &str,
        origin: &str,
    ) -> Result<RegistrationOptions, PasskeyError> {
        let (rp_id, _) = self
            .relying_party_for_origin(origin)
            .ok_or(PasskeyError::Invalid)?;
        self.observe_async(
            "passkey_enrollment_begin",
            self.begin_enrollment_inner(grant, rp_id.to_owned()),
        )
        .await
    }

    /// Completes bootstrap enrollment and creates a session.
    #[cfg(not(feature = "email_verified_enrollment"))]
    pub async fn complete_enrollment(
        &self,
        ceremony_id: &str,
        response: serde_json::Value,
    ) -> Result<SessionIssue, PasskeyError> {
        self.observe_async(
            "passkey_enrollment_complete",
            self.complete_enrollment_inner(ceremony_id, response),
        )
        .await
    }

    /// Starts discoverable sign-in.
    pub fn begin_login(&self) -> Result<LoginOptions, PasskeyError> {
        self.observe_sync("passkey_login_begin", || {
            self.begin_login_inner(&self.config.rp_id)
        })
    }

    /// Starts sign-in with the relying-party ID associated with `origin`.
    pub fn begin_login_for_origin(&self, origin: &str) -> Result<LoginOptions, PasskeyError> {
        let (rp_id, _) = self
            .relying_party_for_origin(origin)
            .ok_or(PasskeyError::Invalid)?;
        self.observe_sync("passkey_login_begin", || self.begin_login_inner(rp_id))
    }

    /// Verifies an assertion and creates a revocable session.
    pub async fn complete_login(
        &self,
        ceremony_id: &str,
        response: serde_json::Value,
    ) -> Result<SessionIssue, PasskeyError> {
        self.observe_async(
            "passkey_login_complete",
            self.complete_login_inner(ceremony_id, response),
        )
        .await
    }

    /// Starts adding a credential after recent authentication.
    pub async fn begin_add_credential(
        &self,
        cookie: &str,
    ) -> Result<RegistrationOptions, PasskeyError> {
        self.observe_async(
            "passkey_credential_add_begin",
            self.begin_add_credential_inner(cookie, self.config.rp_id.clone()),
        )
        .await
    }

    /// Starts credential registration for the relying party that owns `origin`.
    pub async fn begin_add_credential_for_origin(
        &self,
        cookie: &str,
        origin: &str,
    ) -> Result<RegistrationOptions, PasskeyError> {
        let (rp_id, _) = self
            .relying_party_for_origin(origin)
            .ok_or(PasskeyError::Invalid)?;
        self.observe_async(
            "passkey_credential_add_begin",
            self.begin_add_credential_inner(cookie, rp_id.to_owned()),
        )
        .await
    }

    /// Completes adding a credential.
    pub async fn complete_add_credential(
        &self,
        ceremony_id: &str,
        response: serde_json::Value,
    ) -> Result<(), PasskeyError> {
        self.observe_async(
            "passkey_credential_add_complete",
            self.complete_add_credential_inner(ceremony_id, response),
        )
        .await
    }

    /// Lists credentials for a recently authenticated session.
    pub fn list_credentials(&self, cookie: &str) -> Result<Vec<CredentialSummary>, PasskeyError> {
        self.observe_sync("passkey_credential_list", || {
            self.list_credentials_inner(cookie)
        })
    }

    /// Renames or revokes a credential.
    pub async fn update_credential(
        &self,
        cookie: &str,
        credential_id_hex: &str,
        label: Option<&str>,
        revoke: bool,
    ) -> Result<(), PasskeyError> {
        self.observe_async(
            "passkey_credential_update",
            self.update_credential_inner(cookie, credential_id_hex, label, revoke),
        )
        .await
    }

    /// Revokes a session by cookie.
    pub fn revoke_session(&self, cookie: &str) -> Result<bool, PasskeyError> {
        self.observe_sync("passkey_session_revoke", || {
            self.revoke_session_inner(cookie)
        })
    }

    /// Validates a session and extends its idle lifetime.
    pub fn authenticate_cookie(
        &self,
        cookie: &str,
        require_recent: bool,
    ) -> Result<PasskeyIdentity, PasskeyError> {
        self.observe_sync("passkey_session_authenticate", || {
            self.authenticate_cookie_inner(cookie, require_recent)
        })
    }

    /// Authenticates a browser request after checking its origin and cookie.
    pub fn authenticate_request(
        &self,
        headers: &HeaderMap,
        require_recent: bool,
    ) -> Result<PasskeyIdentity, PasskeyError> {
        self.observe_sync("passkey_request_authenticate", || {
            self.authenticate_request_inner(headers, require_recent)
        })
    }

    /// Requests a short-lived email code without disclosing account existence.
    #[cfg(feature = "email_code_auth")]
    pub async fn request_email_code(&self, address: &str) -> Result<(), PasskeyError> {
        self.observe_async(
            "passkey_email_code_request",
            self.request_email_code_inner(address),
        )
        .await
    }

    /// Verifies and consumes an email code.
    #[cfg(feature = "email_code_auth")]
    pub async fn complete_email_code(
        &self,
        address: &str,
        supplied_code: &str,
    ) -> Result<SessionIssue, PasskeyError> {
        self.observe_async(
            "passkey_email_code_complete",
            self.complete_email_code_inner(address, supplied_code),
        )
        .await
    }

    /// Opens the passkey database and creates the shared limiter schema in an
    /// already-connected Product OS relational store.
    pub async fn open(
        path: impl AsRef<Path>,
        config: PasskeyConfig,
        rate_limit_store: Arc<ProductOSRelationalStore>,
    ) -> Result<Self, PasskeyError> {
        Self::open_with_relying_parties(path, config, Vec::new(), rate_limit_store).await
    }

    /// Opens the passkey service with additional relying-party identities.
    /// Each identity owns its own RP ID and allowed HTTPS origins.
    pub async fn open_with_relying_parties(
        path: impl AsRef<Path>,
        config: PasskeyConfig,
        additional_relying_parties: Vec<PasskeyRelyingParty>,
        rate_limit_store: Arc<ProductOSRelationalStore>,
    ) -> Result<Self, PasskeyError> {
        config.validate()?;
        let mut relying_parties = vec![PasskeyRelyingParty {
            rp_id: config.rp_id.clone(),
            origins: config.origins.clone(),
        }];
        for mut party in additional_relying_parties {
            party.rp_id = party.rp_id.trim().to_ascii_lowercase();
            party.origins = normalize_origins(party.origins)?;
            validate_relying_party(&party.rp_id, &party.origins)?;
            if relying_parties.iter().any(|existing| {
                existing.rp_id == party.rp_id
                    || party
                        .origins
                        .iter()
                        .any(|origin| existing.origins.contains(origin))
            }) {
                return Err(PasskeyError::Configuration);
            }
            relying_parties.push(party);
        }
        setup_rate_limit_store(&rate_limit_store)
            .await
            .map_err(|_| PasskeyError::Storage)?;
        let path = path.as_ref().to_path_buf();
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|_| PasskeyError::Storage)?;
        }
        secure_database_file(&path)?;

        let connection = Connection::open(&path).map_err(|_| PasskeyError::Storage)?;
        connection
            .busy_timeout(Duration::from_secs(5))
            .map_err(|_| PasskeyError::Storage)?;
        connection
            .execute_batch(
                "PRAGMA foreign_keys = ON;
                 PRAGMA journal_mode = DELETE;
                 PRAGMA synchronous = FULL;
                 CREATE TABLE IF NOT EXISTS passkey_meta (
                    key TEXT PRIMARY KEY,
                    value TEXT NOT NULL
                 );
                 INSERT OR IGNORE INTO passkey_meta (key, value) VALUES ('schema_version', '2');
                 INSERT OR IGNORE INTO passkey_meta (key, value) VALUES ('bootstrap_enabled', 'true');
                 CREATE TABLE IF NOT EXISTS passkey_users (
                    user_handle TEXT PRIMARY KEY,
                    email TEXT NOT NULL UNIQUE,
                    created_at INTEGER NOT NULL
                 );
                 CREATE TABLE IF NOT EXISTS passkey_credentials (
                    credential_id BLOB PRIMARY KEY,
                    user_handle TEXT NOT NULL REFERENCES passkey_users(user_handle),
                    public_key BLOB NOT NULL,
                    signature_count INTEGER NOT NULL DEFAULT 0,
                    label TEXT NOT NULL,
                    created_at INTEGER NOT NULL,
                    last_used_at INTEGER,
                    revoked_at INTEGER
                 );
                 CREATE INDEX IF NOT EXISTS passkey_credentials_user
                    ON passkey_credentials(user_handle, revoked_at);
                 CREATE TABLE IF NOT EXISTS passkey_used_login_challenges (
                    challenge_hash BLOB PRIMARY KEY,
                    expires_at INTEGER NOT NULL
                 );
                 CREATE INDEX IF NOT EXISTS passkey_used_login_expiry
                    ON passkey_used_login_challenges(expires_at);
                 CREATE TABLE IF NOT EXISTS passkey_sessions (
                    session_hash BLOB PRIMARY KEY,
                    user_handle TEXT NOT NULL REFERENCES passkey_users(user_handle),
                    issued_at INTEGER NOT NULL,
                    authenticated_at INTEGER NOT NULL,
                    last_used_at INTEGER NOT NULL,
                    revoked_at INTEGER
                 );
                 CREATE INDEX IF NOT EXISTS passkey_sessions_user
                    ON passkey_sessions(user_handle, revoked_at);
                 CREATE TABLE IF NOT EXISTS passkey_bootstrap_grants (
                    grant_hash BLOB PRIMARY KEY,
                    email TEXT NOT NULL,
                    created_at INTEGER NOT NULL,
                    expires_at INTEGER NOT NULL,
                    consumed_at INTEGER,
                    revoked_at INTEGER
                 );",
            )
            .map_err(|_| PasskeyError::Storage)?;
        let schema_version: String = connection
            .query_row(
                "SELECT value FROM passkey_meta WHERE key = 'schema_version'",
                [],
                |row| row.get(0),
            )
            .map_err(|_| PasskeyError::Storage)?;
        if schema_version == "1" {
            connection
                .execute_batch(
                    "BEGIN IMMEDIATE;
                     DROP TABLE IF EXISTS passkey_credentials;
                     CREATE TABLE passkey_credentials (
                        credential_id BLOB PRIMARY KEY,
                        user_handle TEXT NOT NULL REFERENCES passkey_users(user_handle),
                        public_key BLOB NOT NULL,
                        signature_count INTEGER NOT NULL DEFAULT 0,
                        label TEXT NOT NULL,
                        created_at INTEGER NOT NULL,
                        last_used_at INTEGER,
                        revoked_at INTEGER
                     );
                     CREATE INDEX passkey_credentials_user
                        ON passkey_credentials(user_handle, revoked_at);
                     UPDATE passkey_sessions SET revoked_at = COALESCE(revoked_at, strftime('%s','now'));
                     UPDATE passkey_bootstrap_grants SET revoked_at = COALESCE(revoked_at, strftime('%s','now'));
                     UPDATE passkey_meta SET value = 'true' WHERE key = 'bootstrap_enabled';
                     UPDATE passkey_meta SET value = '2' WHERE key = 'schema_version';
                     COMMIT;",
                )
                .map_err(|_| PasskeyError::Storage)?;
        } else if schema_version != "2" {
            return Err(PasskeyError::Configuration);
        }
        secure_database_file(&path)?;

        Ok(Self {
            log_trace: LogTrace::noop(),
            config,
            relying_parties,
            database_path: path,
            connection: Mutex::new(connection),
            rate_limit_store,
            rate_limit_sweep_at: AtomicI64::new(Utc::now().timestamp()),
            pending: Mutex::new(HashMap::new()),
            login_challenge_key: random_bytes(32),
            #[cfg(feature = "email_code_auth")]
            pending_email_codes: Mutex::new(HashMap::new()),
            #[cfg(feature = "email_code_auth")]
            email_code_provider: None,
        })
    }

    fn relying_party_for_origin(&self, origin: &str) -> Option<(&str, &[String])> {
        let origin = normalize_origin(origin).ok()?;
        self.relying_parties
            .iter()
            .find(|party| party.origins.iter().any(|allowed| allowed == &origin))
            .map(|party| (party.rp_id.as_str(), party.origins.as_slice()))
    }

    fn origins_for_rp_id(&self, rp_id: &str) -> Option<&[String]> {
        self.relying_parties
            .iter()
            .find(|party| party.rp_id == rp_id)
            .map(|party| party.origins.as_slice())
    }

    fn origin_allowed(&self, origin: &str) -> bool {
        self.relying_party_for_origin(origin).is_some()
    }

    /// Sets the consumer-owned event hook used for authentication events.
    pub fn with_log_trace(mut self, log_trace: LogTrace) -> Self {
        self.log_trace = log_trace;
        self
    }

    /// Enables allowlisted email-code login through an injected delivery provider.
    #[cfg(feature = "email_code_auth")]
    pub fn with_email_code_provider(mut self, provider: Arc<dyn OutboundProvider>) -> Self {
        self.email_code_provider = Some(provider);
        self
    }

    /// Sends a short-lived email code. Unknown addresses receive the same response.
    #[cfg(feature = "email_code_auth")]
    async fn request_email_code_inner(&self, address: &str) -> Result<(), PasskeyError> {
        let email = normalize_email(address);
        self.rate_limit(
            &format!("passkey:email-code-request:{email}"),
            1,
            EMAIL_CODE_REQUEST_WINDOW_SECONDS,
        )
        .await?;
        if !self.config.allowed(&email) {
            return Ok(());
        }
        let Some(provider) = self.email_code_provider.as_ref() else {
            return Ok(());
        };
        let code = format!("{:06}", OsRng.gen_range(0..1_000_000u32));
        if provider
            .send(OutboundMessage::Email(EmailMessage::text(
                email.clone(),
                "Your Product OS sign-in code",
                format!("Your sign-in code is: {code}\n\nIt expires in 10 minutes. If you did not request this, you can ignore this email."),
            )))
            .await
            .is_err()
        {
            crate::events::emit_failed(&self.log_trace, "email_code_delivery", "provider_error");
            return Ok(());
        }
        self.pending_email_codes.lock().insert(
            email.clone(),
            PendingEmailCode {
                code_hash: email_code_hash(&email, &code),
                expires_at: Utc::now().timestamp() + EMAIL_CODE_TTL_SECONDS,
                attempts: 0,
            },
        );
        Ok(())
    }

    /// Verifies and consumes an email code, then issues a revocable session.
    #[cfg(feature = "email_code_auth")]
    async fn complete_email_code_inner(
        &self,
        address: &str,
        supplied_code: &str,
    ) -> Result<SessionIssue, PasskeyError> {
        let email = normalize_email(address);
        self.rate_limit(&format!("passkey:email-code-verify:{email}"), 10, 300)
            .await?;
        if !self.config.allowed(&email)
            || supplied_code.len() != 6
            || !supplied_code.bytes().all(|byte| byte.is_ascii_digit())
        {
            return Err(PasskeyError::Invalid);
        }
        let expected_hash = email_code_hash(&email, supplied_code);
        {
            let mut pending = self.pending_email_codes.lock();
            let record = pending.get_mut(&email).ok_or(PasskeyError::Invalid)?;
            if record.expires_at < Utc::now().timestamp() {
                pending.remove(&email);
                return Err(PasskeyError::Invalid);
            }
            if !constant_time_equal(&record.code_hash, &expected_hash) {
                record.attempts = record.attempts.saturating_add(1);
                if record.attempts >= 5 {
                    pending.remove(&email);
                }
                return Err(PasskeyError::Invalid);
            }
            pending.remove(&email);
        }
        let mut connection = self.connection.lock();
        let transaction = connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|_| PasskeyError::Storage)?;
        let user_handle: Option<String> = transaction
            .query_row(
                "SELECT user_handle FROM passkey_users WHERE email = ?1",
                [&email],
                |row| row.get(0),
            )
            .optional()
            .map_err(|_| PasskeyError::Storage)?;
        let user_handle = match user_handle {
            Some(handle) => handle,
            None => {
                let handle = Uuid::new_v4().to_string();
                transaction.execute(
                    "INSERT INTO passkey_users (user_handle, email, created_at) VALUES (?1, ?2, ?3)",
                    params![handle, email, Utc::now().timestamp()],
                ).map_err(|_| PasskeyError::Storage)?;
                handle
            }
        };
        let issue = issue_session(&transaction, &user_handle, email)?;
        transaction.commit().map_err(|_| PasskeyError::Storage)?;
        Ok(issue)
    }

    /// Path of the isolated passkey database.
    pub fn database_path(&self) -> &Path {
        &self.database_path
    }

    /// Creates a one-time enrollment grant for a local administration command.
    #[cfg(not(feature = "email_verified_enrollment"))]
    fn create_bootstrap_grant_inner(
        &self,
        address: &str,
        lifetime: Duration,
    ) -> Result<String, PasskeyError> {
        let email = normalize_email(address);
        if !self.config.allowed(&email)
            || lifetime.is_zero()
            || lifetime > Duration::from_secs(3600)
        {
            return Err(PasskeyError::Invalid);
        }
        let mut connection = self.connection.lock();
        let transaction = connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|_| PasskeyError::Storage)?;
        let enabled: String = transaction
            .query_row(
                "SELECT value FROM passkey_meta WHERE key = 'bootstrap_enabled'",
                [],
                |row| row.get(0),
            )
            .map_err(|_| PasskeyError::Storage)?;
        let credential_count: i64 = transaction
            .query_row(
                "SELECT COUNT(*) FROM passkey_credentials WHERE revoked_at IS NULL",
                [],
                |row| row.get(0),
            )
            .map_err(|_| PasskeyError::Storage)?;
        if enabled != "true" || credential_count != 0 {
            return Err(PasskeyError::Invalid);
        }
        let user_handle: Option<String> = transaction
            .query_row(
                "SELECT user_handle FROM passkey_users WHERE email = ?1",
                [&email],
                |row| row.get(0),
            )
            .optional()
            .map_err(|_| PasskeyError::Storage)?;
        if user_handle.is_none() {
            transaction.execute(
                "INSERT INTO passkey_users (user_handle, email, created_at) VALUES (?1, ?2, ?3)",
                params![Uuid::new_v4().to_string(), email, Utc::now().timestamp()],
            ).map_err(|_| PasskeyError::Storage)?;
        }
        let now = Utc::now().timestamp();
        transaction.execute(
            "UPDATE passkey_bootstrap_grants SET revoked_at = ?1 WHERE consumed_at IS NULL AND revoked_at IS NULL",
            [now],
        ).map_err(|_| PasskeyError::Storage)?;
        let grant = opaque_token();
        transaction.execute(
            "INSERT INTO passkey_bootstrap_grants (grant_hash, email, created_at, expires_at) VALUES (?1, ?2, ?3, ?4)",
            params![digest(grant.as_bytes()), email, now, now + lifetime.as_secs() as i64],
        ).map_err(|_| PasskeyError::Storage)?;
        transaction.commit().map_err(|_| PasskeyError::Storage)?;
        Ok(grant)
    }

    /// Invalidates all credentials and sessions before local recovery enrollment.
    #[cfg(not(feature = "email_verified_enrollment"))]
    fn reset_bootstrap_for_recovery_inner(&self) -> Result<(), PasskeyError> {
        let now = Utc::now().timestamp();
        let connection = self.connection.lock();
        connection
            .execute_batch("BEGIN IMMEDIATE;")
            .map_err(|_| PasskeyError::Storage)?;
        let result = (|| {
            connection.execute(
                "UPDATE passkey_credentials SET revoked_at = COALESCE(revoked_at, ?1)",
                [now],
            )?;
            connection.execute(
                "UPDATE passkey_sessions SET revoked_at = COALESCE(revoked_at, ?1)",
                [now],
            )?;
            connection.execute(
                "UPDATE passkey_bootstrap_grants SET revoked_at = COALESCE(revoked_at, ?1)",
                [now],
            )?;
            connection.execute(
                "UPDATE passkey_meta SET value = 'true' WHERE key = 'bootstrap_enabled'",
                [],
            )?;
            Ok::<(), rusqlite::Error>(())
        })();
        match result {
            Ok(()) => connection
                .execute_batch("COMMIT;")
                .map_err(|_| PasskeyError::Storage),
            Err(_) => {
                let _ = connection.execute_batch("ROLLBACK;");
                Err(PasskeyError::Storage)
            }
        }
    }

    /// Returns whether bootstrap enrollment is currently enabled.
    #[cfg(not(feature = "email_verified_enrollment"))]
    fn bootstrap_enabled_inner(&self) -> Result<bool, PasskeyError> {
        let value: String = self
            .connection
            .lock()
            .query_row(
                "SELECT value FROM passkey_meta WHERE key = 'bootstrap_enabled'",
                [],
                |row| row.get(0),
            )
            .map_err(|_| PasskeyError::Storage)?;
        Ok(value == "true")
    }

    /// Registers the authentication routes on ProductOSRouter.
    pub fn register_routes<S>(self: &Arc<Self>, router: &mut ProductOSRouter<S>)
    where
        S: Clone + Send + Sync + 'static,
    {
        let path = |suffix: &str| format!("{}{}", self.config.base_path, suffix);
        router.add_get(&path("/auth/login"), login_page);
        router.add_get(&path("/api/auth/session"), current_session);
        router.add_get(&path("/api/auth/passkeys"), list_credentials);
        router.add_post(
            &path("/api/auth/passkeys/:credential_id"),
            update_or_revoke_credential,
        );
        router.add_post(&path("/api/auth/passkey/login/options"), begin_login);
        router.add_post(&path("/api/auth/passkey/login/complete"), complete_login);
        #[cfg(feature = "email_code_auth")]
        {
            router.add_post(&path("/api/auth/email-code/request"), request_email_code);
            router.add_post(&path("/api/auth/email-code/complete"), complete_email_code);
        }
        #[cfg(not(feature = "email_verified_enrollment"))]
        {
            router.add_post(&path("/api/auth/passkey/enroll/options"), begin_enrollment);
            router.add_post(
                &path("/api/auth/passkey/enroll/complete"),
                complete_registration,
            );
        }
        router.add_post(&path("/api/auth/passkey/add/options"), begin_add_credential);
        router.add_post(
            &path("/api/auth/passkey/add/complete"),
            complete_add_credential,
        );
        router.add_post(&path("/api/auth/logout"), logout);
        crate::auth_handler::install_source_limiter(
            router,
            SourceRateLimitLayer::authentication(vec![path("/api/auth/")]),
        );
        router.add_extension(Arc::clone(self));
        for (name, value) in [
            ("Cache-Control", "no-store"),
            ("X-Content-Type-Options", "nosniff"),
            ("Referrer-Policy", "no-referrer"),
            ("X-Frame-Options", "DENY"),
            ("Strict-Transport-Security", "max-age=31536000"),
            ("Content-Security-Policy", "default-src 'self'; script-src 'self' 'unsafe-inline'; style-src 'self' 'unsafe-inline'; connect-src 'self'; img-src 'self' data:; form-action 'self'; frame-ancestors 'none'; base-uri 'none'; object-src 'none'"),
        ] {
            router.add_default_header(name, value);
        }
    }

    /// Authenticates a browser request from its session cookie.
    fn authenticate_request_inner(
        &self,
        headers: &HeaderMap,
        require_recent: bool,
    ) -> Result<PasskeyIdentity, PasskeyError> {
        if headers
            .get("sec-fetch-site")
            .and_then(|value| value.to_str().ok())
            .is_some_and(|value| value == "cross-site")
        {
            return Err(PasskeyError::Invalid);
        }
        if let Some(origin) = headers.get("origin") {
            let origin = origin.to_str().map_err(|_| PasskeyError::Invalid)?;
            if !self.origin_allowed(origin) {
                return Err(PasskeyError::Invalid);
            }
        }
        let cookie = cookie_value(headers, SESSION_COOKIE).ok_or(PasskeyError::Invalid)?;
        self.authenticate_cookie(&cookie, require_recent)
    }

    /// Starts one-time bootstrap registration for an allowlisted address.
    #[cfg(not(feature = "email_verified_enrollment"))]
    async fn begin_enrollment_inner(
        &self,
        grant: &str,
        rp_id: String,
    ) -> Result<RegistrationOptions, PasskeyError> {
        let grant_hash = digest(grant.as_bytes());
        let connection = self.connection.lock();
        let grant_data: Option<(String, i64)> = connection.query_row(
            "SELECT email, expires_at FROM passkey_bootstrap_grants WHERE grant_hash = ?1 AND consumed_at IS NULL AND revoked_at IS NULL",
            [&grant_hash], |row| Ok((row.get(0)?, row.get(1)?)),
        ).optional().map_err(|_| PasskeyError::Storage)?;
        drop(connection);
        let (email, expires_at) = grant_data.ok_or(PasskeyError::Invalid)?;
        if expires_at < Utc::now().timestamp() || !self.config.allowed(&email) {
            return Err(PasskeyError::Invalid);
        }
        self.rate_limit(&format!("passkey:enrollment:{email}"), 20, 60)
            .await?;
        let user_handle = self.user_handle(&email)?;
        self.begin_registration(email, user_handle, Some(grant_hash), None, rp_id)
    }

    /// Completes bootstrap enrollment and creates the first revocable session.
    #[cfg(not(feature = "email_verified_enrollment"))]
    async fn complete_enrollment_inner(
        &self,
        ceremony_id: &str,
        response: serde_json::Value,
    ) -> Result<SessionIssue, PasskeyError> {
        self.finish_registration(ceremony_id, response)
            .await?
            .ok_or(PasskeyError::Invalid)
    }

    /// Starts discoverable sign-in with mandatory user verification.
    fn begin_login_inner(&self, rp_id: &str) -> Result<LoginOptions, PasskeyError> {
        let challenge = random_bytes(32);
        let ceremony_id = self.make_login_challenge(&challenge, rp_id)?;
        Ok(LoginOptions {
            ceremony_id,
            public_key: serde_json::json!({
                "challenge": URL_SAFE_NO_PAD.encode(challenge),
                "rpId": rp_id,
                "timeout": self.config.ceremony_lifetime.as_millis() as u64,
                "userVerification": "required"
            }),
        })
    }

    /// Verifies an assertion with the stored ML-DSA-65 credential key.
    async fn complete_login_inner(
        &self,
        ceremony_id: &str,
        response: serde_json::Value,
    ) -> Result<SessionIssue, PasskeyError> {
        let (challenge, expires_at, rp_id) = self.read_login_challenge(ceremony_id)?;
        let origins = self
            .origins_for_rp_id(&rp_id)
            .ok_or(PasskeyError::Invalid)?;
        let assertion = parse_assertion(&response)?;
        let user_handle: Option<String> = self
            .connection
            .lock()
            .query_row(
                "SELECT user_handle FROM passkey_credentials WHERE credential_id = ?1 AND revoked_at IS NULL",
                [&assertion.credential_id],
                |row| row.get(0),
            )
            .optional()
            .map_err(|_| PasskeyError::Storage)?;
        let user_handle = user_handle.ok_or(PasskeyError::Invalid)?;
        self.rate_limit(&format!("passkey:login-complete:{user_handle}"), 30, 60)
            .await?;
        validate_client_data(
            &assertion.client_data_json,
            "webauthn.get",
            &challenge,
            origins,
        )?;
        let (counter, mut signed_data) =
            validate_authenticator_data(&assertion.authenticator_data, &rp_id, false)?;
        signed_data.extend_from_slice(&Sha256::digest(&assertion.client_data_json));

        let mut connection = self.connection.lock();
        let transaction = connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|_| PasskeyError::Storage)?;
        let record: Option<(String, String, Vec<u8>, i64)> = transaction
            .query_row(
                "SELECT c.user_handle, u.email, c.public_key, c.signature_count
               FROM passkey_credentials c JOIN passkey_users u USING(user_handle)
              WHERE c.credential_id = ?1 AND c.revoked_at IS NULL",
                [&assertion.credential_id],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
            )
            .optional()
            .map_err(|_| PasskeyError::Storage)?;
        let (user_handle, email, public_key, previous_counter) =
            record.ok_or(PasskeyError::Invalid)?;
        let expected_handle = Uuid::parse_str(&user_handle).map_err(|_| PasskeyError::Storage)?;
        if !self.config.allowed(&email)
            || assertion.user_handle.as_slice() != expected_handle.as_bytes()
            || (previous_counter > 0 && i64::from(counter) <= previous_counter)
        {
            return Err(PasskeyError::Invalid);
        }
        if !verify_passkey_signature(&public_key, &assertion.signature, &signed_data) {
            return Err(PasskeyError::Invalid);
        }
        let now = Utc::now().timestamp();
        if now >= expires_at {
            return Err(PasskeyError::Invalid);
        }
        // Only verified assertions consume database space. The unique key and
        // session issuance share a transaction, including across instances.
        transaction
            .execute(
                "DELETE FROM passkey_used_login_challenges WHERE expires_at <= ?1",
                [now],
            )
            .map_err(|_| PasskeyError::Storage)?;
        let inserted = transaction.execute(
            "INSERT OR IGNORE INTO passkey_used_login_challenges (challenge_hash, expires_at) VALUES (?1, ?2)",
            params![digest(&challenge), expires_at],
        ).map_err(|_| PasskeyError::Storage)?;
        if inserted != 1 {
            return Err(PasskeyError::Invalid);
        }
        transaction.execute(
            "UPDATE passkey_credentials SET signature_count = ?1, last_used_at = ?2 WHERE credential_id = ?3 AND revoked_at IS NULL",
            params![std::cmp::max(previous_counter, i64::from(counter)), now, assertion.credential_id],
        ).map_err(|_| PasskeyError::Storage)?;
        let issue = issue_session(&transaction, &user_handle, email)?;
        transaction.commit().map_err(|_| PasskeyError::Storage)?;
        Ok(issue)
    }

    /// Starts adding a credential after recent passkey authentication.
    async fn begin_add_credential_inner(
        &self,
        cookie: &str,
        rp_id: String,
    ) -> Result<RegistrationOptions, PasskeyError> {
        let identity = self.authenticate_cookie(cookie, true)?;
        self.rate_limit(
            &format!("passkey:credential-add:{}", identity.user_handle),
            20,
            60,
        )
        .await?;
        self.begin_registration(
            identity.email,
            identity.user_handle,
            None,
            Some(digest(cookie.as_bytes())),
            rp_id,
        )
    }

    /// Completes adding a credential after recent passkey authentication.
    async fn complete_add_credential_inner(
        &self,
        ceremony_id: &str,
        response: serde_json::Value,
    ) -> Result<(), PasskeyError> {
        self.finish_registration(ceremony_id, response)
            .await
            .map(|_| ())
    }

    /// Lists credentials for a recently authenticated session.
    fn list_credentials_inner(&self, cookie: &str) -> Result<Vec<CredentialSummary>, PasskeyError> {
        let identity = self.authenticate_cookie(cookie, true)?;
        let connection = self.connection.lock();
        let mut statement = connection
            .prepare(
                "SELECT credential_id, label, created_at, last_used_at
               FROM passkey_credentials WHERE user_handle = ?1 AND revoked_at IS NULL
              ORDER BY created_at ASC",
            )
            .map_err(|_| PasskeyError::Storage)?;
        let rows = statement
            .query_map([identity.user_handle], |row| {
                let id: Vec<u8> = row.get(0)?;
                Ok(CredentialSummary {
                    credential_id: hex::encode(id),
                    label: row.get(1)?,
                    created_at: row.get(2)?,
                    last_used_at: row.get(3)?,
                })
            })
            .map_err(|_| PasskeyError::Storage)?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(|_| PasskeyError::Storage)
    }

    /// Renames or revokes a credential and revokes sessions on credential removal.
    async fn update_credential_inner(
        &self,
        cookie: &str,
        credential_id_hex: &str,
        label: Option<&str>,
        revoke: bool,
    ) -> Result<(), PasskeyError> {
        let identity = self.authenticate_cookie(cookie, true)?;
        self.rate_limit(
            &format!("passkey:credential-change:{}", identity.user_handle),
            20,
            60,
        )
        .await?;
        let credential_id = hex::decode(credential_id_hex).map_err(|_| PasskeyError::Invalid)?;
        if credential_id.is_empty() || credential_id.len() > MAX_CREDENTIAL_ID_LEN {
            return Err(PasskeyError::Invalid);
        }
        let mut connection = self.connection.lock();
        let transaction = connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|_| PasskeyError::Storage)?;
        let exists: bool = transaction.query_row(
            "SELECT EXISTS(SELECT 1 FROM passkey_credentials WHERE credential_id = ?1 AND user_handle = ?2 AND revoked_at IS NULL)",
            params![credential_id, identity.user_handle], |row| row.get(0),
        ).map_err(|_| PasskeyError::Storage)?;
        if !exists {
            return Err(PasskeyError::Invalid);
        }
        if let Some(label) = label {
            let label = label.trim();
            if label.is_empty() || label.len() > 80 || label.chars().any(char::is_control) {
                return Err(PasskeyError::Invalid);
            }
            transaction.execute(
                "UPDATE passkey_credentials SET label = ?1 WHERE credential_id = ?2 AND user_handle = ?3 AND revoked_at IS NULL",
                params![label, credential_id, identity.user_handle],
            ).map_err(|_| PasskeyError::Storage)?;
        }
        if revoke {
            let now = Utc::now().timestamp();
            transaction.execute(
                "UPDATE passkey_credentials SET revoked_at = ?1 WHERE credential_id = ?2 AND user_handle = ?3 AND revoked_at IS NULL",
                params![now, credential_id, identity.user_handle],
            ).map_err(|_| PasskeyError::Storage)?;
            transaction.execute(
                "UPDATE passkey_sessions SET revoked_at = ?1 WHERE user_handle = ?2 AND revoked_at IS NULL",
                params![now, identity.user_handle],
            ).map_err(|_| PasskeyError::Storage)?;
        }
        transaction.commit().map_err(|_| PasskeyError::Storage)
    }

    /// Revokes a session by cookie.
    fn revoke_session_inner(&self, cookie: &str) -> Result<bool, PasskeyError> {
        let count = self.connection.lock().execute(
            "UPDATE passkey_sessions SET revoked_at = ?1 WHERE session_hash = ?2 AND revoked_at IS NULL",
            params![Utc::now().timestamp(), digest(cookie.as_bytes())],
        ).map_err(|_| PasskeyError::Storage)?;
        Ok(count == 1)
    }

    /// Validates and extends an opaque session's idle lifetime.
    fn authenticate_cookie_inner(
        &self,
        cookie: &str,
        require_recent: bool,
    ) -> Result<PasskeyIdentity, PasskeyError> {
        if cookie.len() < 32 || cookie.len() > 128 {
            return Err(PasskeyError::Invalid);
        }
        let now = Utc::now().timestamp();
        let hash = digest(cookie.as_bytes());
        let mut connection = self.connection.lock();
        let transaction = connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|_| PasskeyError::Storage)?;
        let row: Option<(String, String, i64, i64, i64)> = transaction
            .query_row(
                "SELECT s.user_handle, u.email, s.issued_at, s.last_used_at, s.authenticated_at
               FROM passkey_sessions s JOIN passkey_users u USING(user_handle)
              WHERE s.session_hash = ?1 AND s.revoked_at IS NULL",
                [&hash],
                |row| {
                    Ok((
                        row.get(0)?,
                        row.get(1)?,
                        row.get(2)?,
                        row.get(3)?,
                        row.get(4)?,
                    ))
                },
            )
            .optional()
            .map_err(|_| PasskeyError::Storage)?;
        let (user_handle, email, issued_at, last_used_at, authenticated_at) =
            row.ok_or(PasskeyError::Invalid)?;
        let idle = self.config.session_idle_lifetime.as_secs() as i64;
        let absolute = self.config.session_absolute_lifetime.as_secs() as i64;
        if now.saturating_sub(last_used_at) >= idle
            || now.saturating_sub(issued_at) >= absolute
            || (require_recent && now.saturating_sub(authenticated_at) >= RECENT_AUTH_SECONDS)
            || issued_at > now
            || authenticated_at > now
            || !self.config.allowed(&email)
        {
            transaction.execute(
                "UPDATE passkey_sessions SET revoked_at = ?1 WHERE session_hash = ?2 AND revoked_at IS NULL",
                params![now, hash],
            ).map_err(|_| PasskeyError::Storage)?;
            transaction.commit().map_err(|_| PasskeyError::Storage)?;
            return Err(PasskeyError::Invalid);
        }
        transaction.execute(
            "UPDATE passkey_sessions SET last_used_at = ?1 WHERE session_hash = ?2 AND revoked_at IS NULL",
            params![now, hash],
        ).map_err(|_| PasskeyError::Storage)?;
        transaction.commit().map_err(|_| PasskeyError::Storage)?;
        Ok(PasskeyIdentity {
            email,
            user_handle,
            authenticated_at,
        })
    }

    fn begin_registration(
        &self,
        email: String,
        user_handle: String,
        bootstrap_grant_hash: Option<Vec<u8>>,
        session_hash: Option<Vec<u8>>,
        rp_id: String,
    ) -> Result<RegistrationOptions, PasskeyError> {
        let user_id = Uuid::parse_str(&user_handle).map_err(|_| PasskeyError::Storage)?;
        let challenge = random_bytes(32);
        let ceremony_id = self.store_ceremony(PendingCeremony::Registration {
            challenge: challenge.clone(),
            rp_id: rp_id.clone(),
            email: email.clone(),
            user_handle,
            bootstrap_grant_hash,
            session_hash,
        })?;
        let connection = self.connection.lock();
        let mut statement = connection.prepare(
            "SELECT credential_id FROM passkey_credentials WHERE user_handle = ?1 AND revoked_at IS NULL",
        ).map_err(|_| PasskeyError::Storage)?;
        let rows = statement
            .query_map([user_id.to_string()], |row| row.get::<_, Vec<u8>>(0))
            .map_err(|_| PasskeyError::Storage)?;
        let exclude = rows
            .map(|row| {
                row.map(
                    |id| serde_json::json!({"type":"public-key", "id":URL_SAFE_NO_PAD.encode(id)}),
                )
                .map_err(|_| PasskeyError::Storage)
            })
            .collect::<Result<Vec<_>, _>>()?;
        Ok(RegistrationOptions {
            ceremony_id,
            public_key: serde_json::json!({
                "challenge": URL_SAFE_NO_PAD.encode(challenge),
                "rp": {"id": rp_id, "name": self.config.rp_name},
                "user": {"id": URL_SAFE_NO_PAD.encode(user_id.as_bytes()), "name": email, "displayName": email},
                "pubKeyCredParams": passkey_algorithms(),
                "timeout": self.config.ceremony_lifetime.as_millis() as u64,
                "attestation": "none",
                "authenticatorSelection": {
                    "residentKey":"required", "requireResidentKey":true, "userVerification":"required"
                },
                "excludeCredentials": exclude
            }),
        })
    }

    async fn finish_registration(
        &self,
        ceremony_id: &str,
        response: serde_json::Value,
    ) -> Result<Option<SessionIssue>, PasskeyError> {
        let PendingCeremony::Registration {
            challenge,
            rp_id,
            email,
            user_handle,
            bootstrap_grant_hash,
            session_hash,
        } = self.take_ceremony(ceremony_id)?;
        self.rate_limit(
            &format!("passkey:registration-complete:{user_handle}"),
            20,
            60,
        )
        .await?;
        if !self.config.allowed(&email) {
            return Err(PasskeyError::Invalid);
        }
        let origins = self
            .origins_for_rp_id(&rp_id)
            .ok_or(PasskeyError::Invalid)?;
        let registration = parse_registration(&response)?;
        validate_client_data(
            &registration.client_data_json,
            "webauthn.create",
            &challenge,
            origins,
        )?;
        let (credential_id, public_key, signature_count) = parse_attestation_object(
            &registration.attestation_object,
            &rp_id,
            &registration.credential_id,
        )?;
        let mut connection = self.connection.lock();
        let transaction = connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|_| PasskeyError::Storage)?;
        let now = Utc::now().timestamp();
        let is_bootstrap = bootstrap_grant_hash.is_some();
        if let Some(grant_hash) = bootstrap_grant_hash {
            let valid: bool = transaction.query_row(
                "SELECT EXISTS(SELECT 1 FROM passkey_bootstrap_grants WHERE grant_hash = ?1 AND email = ?2 AND consumed_at IS NULL AND revoked_at IS NULL AND expires_at >= ?3)",
                params![grant_hash, email, now], |row| row.get(0),
            ).map_err(|_| PasskeyError::Storage)?;
            let count: i64 = transaction
                .query_row(
                    "SELECT COUNT(*) FROM passkey_credentials WHERE revoked_at IS NULL",
                    [],
                    |row| row.get(0),
                )
                .map_err(|_| PasskeyError::Storage)?;
            if !valid || count != 0 {
                return Err(PasskeyError::Invalid);
            }
            transaction.execute(
                "UPDATE passkey_bootstrap_grants SET consumed_at = ?1 WHERE grant_hash = ?2 AND consumed_at IS NULL AND revoked_at IS NULL",
                params![now, grant_hash],
            ).map_err(|_| PasskeyError::Storage)?;
        } else {
            let hash = session_hash.as_ref().ok_or(PasskeyError::Invalid)?;
            let valid: bool = transaction
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM passkey_sessions
                    WHERE session_hash = ?1 AND user_handle = ?2 AND revoked_at IS NULL
                      AND authenticated_at >= ?3 AND issued_at >= ?4 AND last_used_at >= ?5)",
                    params![
                        hash,
                        user_handle,
                        now - RECENT_AUTH_SECONDS,
                        now - self.config.session_absolute_lifetime.as_secs() as i64,
                        now - self.config.session_idle_lifetime.as_secs() as i64,
                    ],
                    |row| row.get(0),
                )
                .map_err(|_| PasskeyError::Storage)?;
            if !valid {
                return Err(PasskeyError::Invalid);
            }
        }
        transaction.execute(
            "INSERT INTO passkey_credentials (credential_id, user_handle, public_key, signature_count, label, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![credential_id, user_handle, public_key, i64::from(signature_count), "Passkey", now],
        ).map_err(|_| PasskeyError::Invalid)?;
        transaction
            .execute(
                "UPDATE passkey_meta SET value = 'false' WHERE key = 'bootstrap_enabled'",
                [],
            )
            .map_err(|_| PasskeyError::Storage)?;
        transaction.execute(
            "UPDATE passkey_bootstrap_grants SET revoked_at = ?1 WHERE consumed_at IS NULL AND revoked_at IS NULL", [now],
        ).map_err(|_| PasskeyError::Storage)?;
        let issue = if is_bootstrap {
            Some(issue_session(&transaction, &user_handle, email)?)
        } else {
            None
        };
        transaction.commit().map_err(|_| PasskeyError::Storage)?;
        Ok(issue)
    }

    #[cfg(not(feature = "email_verified_enrollment"))]
    fn user_handle(&self, email: &str) -> Result<String, PasskeyError> {
        self.connection
            .lock()
            .query_row(
                "SELECT user_handle FROM passkey_users WHERE email = ?1",
                [email],
                |row| row.get(0),
            )
            .optional()
            .map_err(|_| PasskeyError::Storage)?
            .ok_or(PasskeyError::Invalid)
    }

    // Login options need no pending record. Authenticate the random challenge,
    // its relying-party ID, and expiry so callers cannot choose any of them.
    fn make_login_challenge(&self, challenge: &[u8], rp_id: &str) -> Result<String, PasskeyError> {
        if challenge.len() != 32 || rp_id.is_empty() || rp_id.len() > 253 {
            return Err(PasskeyError::Invalid);
        }
        let mut payload = Utc::now().timestamp().to_be_bytes().to_vec();
        payload.extend_from_slice(challenge);
        payload.extend_from_slice(&(rp_id.len() as u16).to_be_bytes());
        payload.extend_from_slice(rp_id.as_bytes());
        let mut mac = Hmac::<Sha256>::new_from_slice(&self.login_challenge_key)
            .map_err(|_| PasskeyError::Unavailable)?;
        mac.update(b"product-os-passkey-login-v2:");
        mac.update(&payload);
        payload.extend_from_slice(&mac.finalize().into_bytes());
        Ok(URL_SAFE_NO_PAD.encode(payload))
    }

    fn read_login_challenge(&self, id: &str) -> Result<(Vec<u8>, i64, String), PasskeyError> {
        // 8 bytes of time, 32 of challenge, a two-byte RP ID length, the RP
        // ID, and a 32-byte MAC.
        if id.is_empty() || id.len() > 512 {
            return Err(PasskeyError::Invalid);
        }
        let payload = URL_SAFE_NO_PAD
            .decode(id)
            .map_err(|_| PasskeyError::Invalid)?;
        if payload.len() < 75 {
            return Err(PasskeyError::Invalid);
        }
        let rp_id_len = u16::from_be_bytes(
            payload[40..42]
                .try_into()
                .map_err(|_| PasskeyError::Invalid)?,
        ) as usize;
        if rp_id_len == 0 || rp_id_len > 253 || payload.len() != 42 + rp_id_len + 32 {
            return Err(PasskeyError::Invalid);
        }
        let authenticated_len = 42 + rp_id_len;
        let mut mac = Hmac::<Sha256>::new_from_slice(&self.login_challenge_key)
            .map_err(|_| PasskeyError::Unavailable)?;
        mac.update(b"product-os-passkey-login-v2:");
        mac.update(&payload[..authenticated_len]);
        mac.verify_slice(&payload[authenticated_len..])
            .map_err(|_| PasskeyError::Invalid)?;
        let issued_at =
            i64::from_be_bytes(payload[..8].try_into().map_err(|_| PasskeyError::Invalid)?);
        let expires_at = issued_at
            .checked_add(self.config.ceremony_lifetime.as_secs() as i64)
            .ok_or(PasskeyError::Invalid)?;
        let now = Utc::now().timestamp();
        if issued_at > now || now >= expires_at {
            return Err(PasskeyError::Invalid);
        }
        let rp_id = std::str::from_utf8(&payload[42..authenticated_len])
            .map_err(|_| PasskeyError::Invalid)?
            .to_owned();
        Ok((payload[8..40].to_vec(), expires_at, rp_id))
    }

    fn store_ceremony(&self, ceremony: PendingCeremony) -> Result<String, PasskeyError> {
        let now = Utc::now().timestamp();
        let mut pending = self.pending.lock();
        pending.retain(|_, record| record.expires_at >= now);
        if pending.len() >= MAX_PENDING_CEREMONIES {
            return Err(PasskeyError::RateLimited);
        }
        let id = opaque_token();
        pending.insert(
            id.clone(),
            PendingRecord {
                expires_at: now + self.config.ceremony_lifetime.as_secs() as i64,
                ceremony,
            },
        );
        Ok(id)
    }

    fn take_ceremony(&self, ceremony_id: &str) -> Result<PendingCeremony, PasskeyError> {
        let now = Utc::now().timestamp();
        let mut pending = self.pending.lock();
        let record = pending.remove(ceremony_id).ok_or(PasskeyError::Invalid)?;
        if record.expires_at < now {
            return Err(PasskeyError::Invalid);
        }
        Ok(record.ceremony)
    }

    async fn rate_limit(
        &self,
        scope: &str,
        max: u16,
        window_seconds: u64,
    ) -> Result<(), PasskeyError> {
        let scope = format!("passkey:{}:{scope}", self.config.rp_id);
        match allow_attempt(
            &self.rate_limit_store,
            &self.rate_limit_sweep_at,
            &scope,
            max,
            window_seconds,
        )
        .await
        {
            Ok(true) => Ok(()),
            Ok(false) => Err(PasskeyError::RateLimited),
            Err(_) => Err(PasskeyError::Storage),
        }
    }
}

/// WebAuthn creation options returned to the browser.
#[derive(Debug, Clone, Serialize)]
pub struct RegistrationOptions {
    pub ceremony_id: String,
    pub public_key: serde_json::Value,
}

/// WebAuthn assertion options returned to the browser.
#[derive(Debug, Clone, Serialize)]
pub struct LoginOptions {
    pub ceremony_id: String,
    pub public_key: serde_json::Value,
}

/// Non-sensitive credential metadata.
#[derive(Debug, Clone, Serialize)]
pub struct CredentialSummary {
    pub credential_id: String,
    pub label: String,
    pub created_at: i64,
    pub last_used_at: Option<i64>,
}

/// Newly issued opaque session. The session secret is omitted from Debug output.
#[derive(Clone)]
pub struct SessionIssue {
    pub token: String,
    pub email: String,
}

impl std::fmt::Debug for SessionIssue {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("SessionIssue")
            .field("token", &"[REDACTED]")
            .field("email", &self.email)
            .finish()
    }
}

/// Requires a valid Product OS passkey session for an application request.
pub fn require_passkey_session(
    auth: &PasskeyAuth,
    headers: &HeaderMap,
    require_recent: bool,
) -> Result<PasskeyIdentity, PasskeyError> {
    auth.authenticate_request(headers, require_recent)
}

struct ParsedRegistration {
    credential_id: Vec<u8>,
    client_data_json: Vec<u8>,
    attestation_object: Vec<u8>,
}

struct ParsedAssertion {
    credential_id: Vec<u8>,
    client_data_json: Vec<u8>,
    authenticator_data: Vec<u8>,
    signature: Vec<u8>,
    user_handle: Vec<u8>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ClientData {
    #[serde(rename = "type")]
    ceremony_type: String,
    challenge: String,
    origin: String,
    #[serde(default)]
    cross_origin: bool,
    #[serde(default)]
    top_origin: Option<String>,
}

fn parse_registration(value: &serde_json::Value) -> Result<ParsedRegistration, PasskeyError> {
    let object = value.as_object().ok_or(PasskeyError::Invalid)?;
    if object.get("type").and_then(serde_json::Value::as_str) != Some("public-key") {
        return Err(PasskeyError::Invalid);
    }
    let raw_id = decode_field(object.get("rawId"), 1, MAX_CREDENTIAL_ID_LEN)?;
    let id = object
        .get("id")
        .and_then(serde_json::Value::as_str)
        .ok_or(PasskeyError::Invalid)?;
    if URL_SAFE_NO_PAD.encode(&raw_id) != id {
        return Err(PasskeyError::Invalid);
    }
    let response = object
        .get("response")
        .and_then(serde_json::Value::as_object)
        .ok_or(PasskeyError::Invalid)?;
    Ok(ParsedRegistration {
        credential_id: raw_id,
        client_data_json: decode_field(response.get("clientDataJSON"), 1, MAX_CLIENT_DATA_LEN)?,
        attestation_object: decode_field(
            response.get("attestationObject"),
            1,
            MAX_ATTESTATION_LEN,
        )?,
    })
}

fn parse_assertion(value: &serde_json::Value) -> Result<ParsedAssertion, PasskeyError> {
    let object = value.as_object().ok_or(PasskeyError::Invalid)?;
    if object.get("type").and_then(serde_json::Value::as_str) != Some("public-key") {
        return Err(PasskeyError::Invalid);
    }
    let credential_id = decode_field(object.get("rawId"), 1, MAX_CREDENTIAL_ID_LEN)?;
    let id = object
        .get("id")
        .and_then(serde_json::Value::as_str)
        .ok_or(PasskeyError::Invalid)?;
    if URL_SAFE_NO_PAD.encode(&credential_id) != id {
        return Err(PasskeyError::Invalid);
    }
    let response = object
        .get("response")
        .and_then(serde_json::Value::as_object)
        .ok_or(PasskeyError::Invalid)?;
    #[cfg(feature = "browser_es256_passkeys")]
    let signature = decode_field(response.get("signature"), 8, ML_DSA_65_SIGNATURE_LEN)?;
    #[cfg(not(feature = "browser_es256_passkeys"))]
    let signature = decode_field(
        response.get("signature"),
        ML_DSA_65_SIGNATURE_LEN,
        ML_DSA_65_SIGNATURE_LEN,
    )?;
    let user_handle = decode_field(response.get("userHandle"), 16, 64)?;
    Ok(ParsedAssertion {
        credential_id,
        client_data_json: decode_field(response.get("clientDataJSON"), 1, MAX_CLIENT_DATA_LEN)?,
        authenticator_data: decode_field(
            response.get("authenticatorData"),
            37,
            MAX_ATTESTATION_LEN,
        )?,
        signature,
        user_handle,
    })
}

fn decode_field(
    value: Option<&serde_json::Value>,
    minimum: usize,
    maximum: usize,
) -> Result<Vec<u8>, PasskeyError> {
    let encoded = value
        .and_then(serde_json::Value::as_str)
        .ok_or(PasskeyError::Invalid)?;
    if encoded.is_empty() || encoded.len() > maximum.saturating_mul(2) {
        return Err(PasskeyError::Invalid);
    }
    let decoded = URL_SAFE_NO_PAD
        .decode(encoded)
        .map_err(|_| PasskeyError::Invalid)?;
    if decoded.len() < minimum || decoded.len() > maximum {
        return Err(PasskeyError::Invalid);
    }
    Ok(decoded)
}

fn validate_client_data(
    raw: &[u8],
    expected_type: &str,
    expected_challenge: &[u8],
    origins: &[String],
) -> Result<(), PasskeyError> {
    let data: ClientData = serde_json::from_slice(raw).map_err(|_| PasskeyError::Invalid)?;
    let challenge = URL_SAFE_NO_PAD
        .decode(data.challenge)
        .map_err(|_| PasskeyError::Invalid)?;
    if data.ceremony_type != expected_type
        || !constant_time_equal(&challenge, expected_challenge)
        || !origins.iter().any(|origin| origin == &data.origin)
        || data.cross_origin
        || data.top_origin.is_some()
    {
        return Err(PasskeyError::Invalid);
    }
    Ok(())
}

fn validate_authenticator_data(
    data: &[u8],
    rp_id: &str,
    registration: bool,
) -> Result<(u32, Vec<u8>), PasskeyError> {
    if data.len() < 37 {
        return Err(PasskeyError::Invalid);
    }
    let expected_rp_hash = Sha256::digest(rp_id.as_bytes());
    if !constant_time_equal(&data[..32], &expected_rp_hash) {
        return Err(PasskeyError::Invalid);
    }
    let flags = data[32];
    let has_attested_data = flags & 0x40 != 0;
    let has_extensions = flags & 0x80 != 0;
    if flags & 0x01 == 0
        || flags & 0x04 == 0
        || flags & 0x22 != 0
        || (flags & 0x10 != 0 && flags & 0x08 == 0)
        || has_attested_data != registration
        || has_extensions
    {
        return Err(PasskeyError::Invalid);
    }
    let counter = u32::from_be_bytes([data[33], data[34], data[35], data[36]]);
    Ok((counter, data.to_vec()))
}

fn parse_attestation_object(
    attestation_object: &[u8],
    rp_id: &str,
    expected_credential_id: &[u8],
) -> Result<(Vec<u8>, Vec<u8>, u32), PasskeyError> {
    if attestation_object.is_empty() || attestation_object.len() > MAX_ATTESTATION_LEN {
        return Err(PasskeyError::Invalid);
    }
    let mut outer_cursor = Cursor::new(attestation_object);
    let decoded: CborValue =
        ciborium::de::from_reader(&mut outer_cursor).map_err(|_| PasskeyError::Invalid)?;
    if outer_cursor.position() as usize != attestation_object.len() {
        return Err(PasskeyError::Invalid);
    }
    let format = cbor_text_value(&decoded, "fmt").and_then(CborValue::as_text);
    if format != Some("none") {
        return Err(PasskeyError::Invalid);
    }
    let statement = cbor_text_value(&decoded, "attStmt").ok_or(PasskeyError::Invalid)?;
    if !matches!(statement, CborValue::Map(entries) if entries.is_empty()) {
        return Err(PasskeyError::Invalid);
    }
    let auth_data = match cbor_text_value(&decoded, "authData") {
        Some(CborValue::Bytes(value)) if value.len() <= MAX_ATTESTATION_LEN => value,
        _ => return Err(PasskeyError::Invalid),
    };
    let (signature_count, _) = validate_authenticator_data(auth_data, rp_id, true)?;
    if auth_data.len() < 55 {
        return Err(PasskeyError::Invalid);
    }
    let credential_id_length = u16::from_be_bytes([auth_data[53], auth_data[54]]) as usize;
    if credential_id_length == 0 || credential_id_length > MAX_CREDENTIAL_ID_LEN {
        return Err(PasskeyError::Invalid);
    }
    let key_offset = 55usize
        .checked_add(credential_id_length)
        .ok_or(PasskeyError::Invalid)?;
    if key_offset >= auth_data.len() {
        return Err(PasskeyError::Invalid);
    }
    let credential_id = auth_data[55..key_offset].to_vec();
    if credential_id != expected_credential_id {
        return Err(PasskeyError::Invalid);
    }
    let mut cursor = Cursor::new(&auth_data[key_offset..]);
    let cose_key: CborValue =
        ciborium::de::from_reader(&mut cursor).map_err(|_| PasskeyError::Invalid)?;
    if cursor.position() as usize != auth_data.len() - key_offset {
        return Err(PasskeyError::Invalid);
    }
    #[cfg(feature = "browser_es256_passkeys")]
    let public_key =
        parse_es256_cose_key(&cose_key).or_else(|_| parse_mldsa_cose_key(&cose_key))?;
    #[cfg(not(feature = "browser_es256_passkeys"))]
    let public_key = parse_mldsa_cose_key(&cose_key)?;
    Ok((credential_id, public_key, signature_count))
}

fn passkey_algorithms() -> serde_json::Value {
    #[cfg(feature = "browser_es256_passkeys")]
    {
        serde_json::json!([{"type":"public-key", "alg":-7}, {"type":"public-key", "alg":COSE_ML_DSA_65}])
    }
    #[cfg(not(feature = "browser_es256_passkeys"))]
    {
        serde_json::json!([{"type":"public-key", "alg":COSE_ML_DSA_65}])
    }
}

fn verify_passkey_signature(key: &[u8], signature: &[u8], message: &[u8]) -> bool {
    if key.len() == ML_DSA_65_PUBLIC_KEY_LEN && signature.len() == ML_DSA_65_SIGNATURE_LEN {
        return product_os_security::public_key_verify(key, signature, message);
    }
    #[cfg(feature = "browser_es256_passkeys")]
    if key.len() == 65 && key[0] == 4 && (8..=72).contains(&signature.len()) {
        use aws_lc_rs::signature::{UnparsedPublicKey, ECDSA_P256_SHA256_ASN1};
        return UnparsedPublicKey::new(&ECDSA_P256_SHA256_ASN1, key)
            .verify(message, signature)
            .is_ok();
    }
    false
}

#[cfg(feature = "browser_es256_passkeys")]
fn parse_es256_cose_key(value: &CborValue) -> Result<Vec<u8>, PasskeyError> {
    let entries = match value {
        CborValue::Map(entries) if entries.len() == 5 => entries,
        _ => return Err(PasskeyError::Invalid),
    };
    let mut seen = std::collections::HashSet::new();
    let (mut kty, mut alg, mut curve, mut x, mut y) = (None, None, None, None, None);
    for (key, value) in entries {
        let label = cbor_integer(key).ok_or(PasskeyError::Invalid)?;
        if !seen.insert(label) {
            return Err(PasskeyError::Invalid);
        }
        match (label, value) {
            (1, CborValue::Integer(_)) => kty = cbor_integer(value),
            (3, CborValue::Integer(_)) => alg = cbor_integer(value),
            (-1, CborValue::Integer(_)) => curve = cbor_integer(value),
            (-2, CborValue::Bytes(bytes)) if bytes.len() == 32 => x = Some(bytes),
            (-3, CborValue::Bytes(bytes)) if bytes.len() == 32 => y = Some(bytes),
            _ => return Err(PasskeyError::Invalid),
        }
    }
    if (kty, alg, curve) != (Some(2), Some(-7), Some(1)) {
        return Err(PasskeyError::Invalid);
    }
    let mut key = vec![4];
    key.extend_from_slice(x.ok_or(PasskeyError::Invalid)?);
    key.extend_from_slice(y.ok_or(PasskeyError::Invalid)?);
    Ok(key)
}

fn parse_mldsa_cose_key(value: &CborValue) -> Result<Vec<u8>, PasskeyError> {
    let entries = match value {
        CborValue::Map(entries) if entries.len() == 3 => entries,
        _ => return Err(PasskeyError::Invalid),
    };
    let mut kty = None;
    let mut alg = None;
    let mut public_key = None;
    for (key, value) in entries {
        match (cbor_integer(key), value) {
            (Some(1), CborValue::Integer(value)) => kty = i64::try_from(*value).ok(),
            (Some(3), CborValue::Integer(value)) => alg = i64::try_from(*value).ok(),
            (Some(-1), CborValue::Bytes(bytes)) => public_key = Some(bytes.clone()),
            _ => return Err(PasskeyError::Invalid),
        }
    }
    let public_key = public_key.ok_or(PasskeyError::Invalid)?;
    if kty != Some(7) || alg != Some(COSE_ML_DSA_65) || public_key.len() != ML_DSA_65_PUBLIC_KEY_LEN
    {
        return Err(PasskeyError::Invalid);
    }
    Ok(public_key)
}

fn cbor_text_value<'a>(value: &'a CborValue, key: &str) -> Option<&'a CborValue> {
    match value {
        CborValue::Map(entries) => entries
            .iter()
            .find_map(|(candidate, value)| (candidate.as_text() == Some(key)).then_some(value)),
        _ => None,
    }
}

fn cbor_integer(value: &CborValue) -> Option<i64> {
    match value {
        CborValue::Integer(value) => i64::try_from(*value).ok(),
        _ => None,
    }
}

fn issue_session(
    transaction: &rusqlite::Transaction<'_>,
    user_handle: &str,
    email: String,
) -> Result<SessionIssue, PasskeyError> {
    let token = opaque_token();
    let now = Utc::now().timestamp();
    transaction.execute(
        "INSERT INTO passkey_sessions (session_hash, user_handle, issued_at, authenticated_at, last_used_at) VALUES (?1, ?2, ?3, ?3, ?3)",
        params![digest(token.as_bytes()), user_handle, now],
    ).map_err(|_| PasskeyError::Storage)?;
    Ok(SessionIssue { token, email })
}

fn random_bytes(length: usize) -> Vec<u8> {
    let mut bytes = vec![0u8; length];
    OsRng.fill_bytes(&mut bytes);
    bytes
}

fn opaque_token() -> String {
    URL_SAFE_NO_PAD.encode(random_bytes(32))
}

fn digest(value: &[u8]) -> Vec<u8> {
    Sha256::digest(value).to_vec()
}

#[cfg(feature = "email_code_auth")]
fn email_code_hash(email: &str, code: &str) -> Vec<u8> {
    let mut hasher = Sha256::new();
    hasher.update(email.as_bytes());
    hasher.update([0]);
    hasher.update(code.as_bytes());
    hasher.finalize().to_vec()
}

fn constant_time_equal(left: &[u8], right: &[u8]) -> bool {
    if left.len() != right.len() {
        return false;
    }
    left.iter()
        .zip(right)
        .fold(0u8, |difference, (a, b)| difference | (a ^ b))
        == 0
}

fn normalize_email(email: &str) -> String {
    email.trim().to_ascii_lowercase()
}

fn valid_email(email: &str) -> bool {
    let email = normalize_email(email);
    !email.is_empty() && email.len() <= 320 && email.contains('@')
}

fn valid_base_path(path: &str) -> bool {
    path.is_empty()
        || (path.starts_with('/')
            && !path.ends_with('/')
            && !path.contains("//")
            && path.split('/').skip(1).all(|part| {
                !part.is_empty()
                    && part != "."
                    && part != ".."
                    && part.bytes().all(|byte| {
                        byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'~' | b'.')
                    })
            }))
}

fn cookie_path(base_path: &str) -> String {
    if base_path.is_empty() {
        "/".to_string()
    } else {
        format!("{base_path}/")
    }
}

fn cookie_value(headers: &HeaderMap, name: &str) -> Option<String> {
    let cookie = headers.get("cookie")?.to_str().ok()?;
    cookie.split(';').find_map(|pair| {
        let (key, value) = pair.trim().split_once('=')?;
        (key == name && !value.is_empty()).then(|| value.to_string())
    })
}

fn secure_database_file(path: &Path) -> Result<(), PasskeyError> {
    if let Ok(metadata) = fs::symlink_metadata(path) {
        if metadata.file_type().is_symlink() || !metadata.is_file() {
            return Err(PasskeyError::Storage);
        }
    } else {
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        options.open(path).map_err(|_| PasskeyError::Storage)?;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o600))
            .map_err(|_| PasskeyError::Storage)?;
    }
    Ok(())
}

async fn login_page(Extension(auth): Extension<Arc<PasskeyAuth>>) -> PasskeyResponse {
    #[cfg(feature = "email_code_auth")]
    let email_display = if auth.email_code_provider.is_some() {
        "block"
    } else {
        "none"
    };
    #[cfg(not(feature = "email_code_auth"))]
    let email_display = "none";
    let encoded_base =
        serde_json::to_string(&auth.config.base_path).unwrap_or_else(|_| "\"\"".to_string());
    let html = LOGIN_HTML
        .replace("__BASE_PATH__", &encoded_base)
        .replace("__EMAIL_CODE_DISPLAY__", email_display)
        .replace(
            "__PASSKEY_DESCRIPTION__",
            if cfg!(feature = "browser_es256_passkeys") {
                "Use a passkey from your browser or authenticator."
            } else {
                "Use an ML-DSA-65 passkey on a compatible browser and authenticator."
            },
        )
        .replace(
            "__PASSKEY_ERROR__",
            if cfg!(feature = "browser_es256_passkeys") {
                "Sign-in failed. Check your passkey and try again."
            } else {
                "Sign-in failed. This browser or authenticator may not support ML-DSA-65 passkeys."
            },
        )
        .replace(
            "__EMAIL_VERIFIED__",
            if cfg!(feature = "email_verified_enrollment") {
                "true"
            } else {
                "false"
            },
        )
        .replace(
            "__BOOTSTRAP_SECTION__",
            if cfg!(feature = "email_verified_enrollment") {
                ""
            } else {
                LEGACY_BOOTSTRAP_SECTION
            },
        )
        .replace(
            "__BOOTSTRAP_HANDLER__",
            if cfg!(feature = "email_verified_enrollment") {
                ""
            } else {
                LEGACY_BOOTSTRAP_HANDLER
            },
        );
    ResponseBuilder::new()
        .status(StatusCode::OK)
        .header("content-type", "text/html; charset=utf-8")
        .header("cache-control", "no-store")
        .body(Body::from(html))
        .unwrap_or_default()
}

#[cfg(feature = "email_code_auth")]
#[derive(Deserialize)]
struct EmailCodeRequest {
    email: String,
}

#[cfg(feature = "email_code_auth")]
#[derive(Deserialize)]
struct EmailCodeCompletion {
    email: String,
    code: String,
}

#[cfg(feature = "email_code_auth")]
async fn request_email_code(
    Extension(auth): Extension<Arc<PasskeyAuth>>,
    headers: HeaderMap,
    Json(body): Json<EmailCodeRequest>,
) -> PasskeyResponse {
    if !valid_origin(&auth, &headers) {
        return generic_failure(StatusCode::FORBIDDEN);
    }
    match auth.request_email_code(&body.email).await {
        Ok(()) => Json(serde_json::json!({
            "status": "ok",
            "retry_after_seconds": EMAIL_CODE_REQUEST_WINDOW_SECONDS
        }))
        .into_response(),
        Err(PasskeyError::RateLimited) => {
            let mut response = error_response(PasskeyError::RateLimited);
            response.headers_mut().insert(
                "retry-after",
                HeaderValue::from_str(&EMAIL_CODE_REQUEST_WINDOW_SECONDS.to_string())
                    .expect("valid retry interval"),
            );
            response
        }
        Err(error) => error_response(error),
    }
}

#[cfg(feature = "email_code_auth")]
async fn complete_email_code(
    Extension(auth): Extension<Arc<PasskeyAuth>>,
    headers: HeaderMap,
    Json(body): Json<EmailCodeCompletion>,
) -> PasskeyResponse {
    if !valid_origin(&auth, &headers) {
        return generic_failure(StatusCode::FORBIDDEN);
    }
    match auth.complete_email_code(&body.email, &body.code).await {
        Ok(issue) => session_response(&auth, issue),
        Err(error) => error_response(error),
    }
}

#[derive(Deserialize)]
struct CeremonyResponse {
    ceremony_id: String,
    response: serde_json::Value,
}

async fn begin_login(
    Extension(auth): Extension<Arc<PasskeyAuth>>,
    headers: HeaderMap,
) -> PasskeyResponse {
    if !valid_origin(&auth, &headers) {
        return generic_failure(StatusCode::FORBIDDEN);
    }
    let origin = headers
        .get("origin")
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default();
    match auth.begin_login_for_origin(origin) {
        Ok(options) => Json(serde_json::to_value(options).unwrap_or_default()).into_response(),
        Err(error) => error_response(error),
    }
}

async fn complete_login(
    Extension(auth): Extension<Arc<PasskeyAuth>>,
    headers: HeaderMap,
    Json(body): Json<CeremonyResponse>,
) -> PasskeyResponse {
    if !valid_origin(&auth, &headers) {
        return generic_failure(StatusCode::FORBIDDEN);
    }
    match auth.complete_login(&body.ceremony_id, body.response).await {
        Ok(issue) => session_response(&auth, issue),
        Err(error) => error_response(error),
    }
}

#[cfg(not(feature = "email_verified_enrollment"))]
#[derive(Deserialize)]
struct GrantRequest {
    grant: String,
}

#[cfg(not(feature = "email_verified_enrollment"))]
async fn begin_enrollment(
    Extension(auth): Extension<Arc<PasskeyAuth>>,
    headers: HeaderMap,
    Json(body): Json<GrantRequest>,
) -> PasskeyResponse {
    if !valid_origin(&auth, &headers) {
        return generic_failure(StatusCode::FORBIDDEN);
    }
    let origin = headers
        .get("origin")
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default();
    match auth.begin_enrollment_for_origin(&body.grant, origin).await {
        Ok(options) => Json(serde_json::to_value(options).unwrap_or_default()).into_response(),
        Err(error) => error_response(error),
    }
}

#[cfg(not(feature = "email_verified_enrollment"))]
async fn complete_registration(
    Extension(auth): Extension<Arc<PasskeyAuth>>,
    headers: HeaderMap,
    Json(body): Json<CeremonyResponse>,
) -> PasskeyResponse {
    if !valid_origin(&auth, &headers) {
        return generic_failure(StatusCode::FORBIDDEN);
    }
    match auth
        .complete_enrollment(&body.ceremony_id, body.response)
        .await
    {
        Ok(issue) => session_response(&auth, issue),
        Err(error) => error_response(error),
    }
}

async fn begin_add_credential(
    Extension(auth): Extension<Arc<PasskeyAuth>>,
    headers: HeaderMap,
) -> PasskeyResponse {
    if !valid_origin(&auth, &headers) {
        return generic_failure(StatusCode::FORBIDDEN);
    }
    let Some(cookie) = cookie_value(&headers, SESSION_COOKIE) else {
        return generic_failure(StatusCode::UNAUTHORIZED);
    };
    let origin = headers
        .get("origin")
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default();
    match auth.begin_add_credential_for_origin(&cookie, origin).await {
        Ok(options) => Json(serde_json::to_value(options).unwrap_or_default()).into_response(),
        Err(error) => error_response(error),
    }
}

async fn complete_add_credential(
    Extension(auth): Extension<Arc<PasskeyAuth>>,
    headers: HeaderMap,
    Json(body): Json<CeremonyResponse>,
) -> PasskeyResponse {
    if !valid_origin(&auth, &headers) {
        return generic_failure(StatusCode::FORBIDDEN);
    }
    match auth
        .complete_add_credential(&body.ceremony_id, body.response)
        .await
    {
        Ok(()) => (StatusCode::OK, Json(serde_json::json!({"status":"ok"}))).into_response(),
        Err(error) => error_response(error),
    }
}

async fn current_session(
    Extension(auth): Extension<Arc<PasskeyAuth>>,
    headers: HeaderMap,
) -> PasskeyResponse {
    let Some(cookie) = cookie_value(&headers, SESSION_COOKIE) else {
        return generic_failure(StatusCode::UNAUTHORIZED);
    };
    match auth.authenticate_cookie(&cookie, false) {
        Ok(identity) => Json(serde_json::json!({"email":identity.email})).into_response(),
        Err(error) => error_response(error),
    }
}

async fn list_credentials(
    Extension(auth): Extension<Arc<PasskeyAuth>>,
    headers: HeaderMap,
) -> PasskeyResponse {
    let Some(cookie) = cookie_value(&headers, SESSION_COOKIE) else {
        return generic_failure(StatusCode::UNAUTHORIZED);
    };
    match auth.list_credentials(&cookie) {
        Ok(credentials) => Json(serde_json::json!({"credentials":credentials})).into_response(),
        Err(error) => error_response(error),
    }
}

#[derive(Deserialize)]
struct CredentialMutation {
    #[serde(default)]
    label: Option<String>,
    #[serde(default)]
    revoke: bool,
}

async fn update_or_revoke_credential(
    Extension(auth): Extension<Arc<PasskeyAuth>>,
    RouterPath(credential_id): RouterPath<String>,
    headers: HeaderMap,
    Json(body): Json<CredentialMutation>,
) -> PasskeyResponse {
    if !valid_origin(&auth, &headers) {
        return generic_failure(StatusCode::FORBIDDEN);
    }
    let Some(cookie) = cookie_value(&headers, SESSION_COOKIE) else {
        return generic_failure(StatusCode::UNAUTHORIZED);
    };
    match auth
        .update_credential(&cookie, &credential_id, body.label.as_deref(), body.revoke)
        .await
    {
        Ok(()) if body.revoke => session_cookie_clear(&auth),
        Ok(()) => (StatusCode::OK, Json(serde_json::json!({"status":"ok"}))).into_response(),
        Err(error) => error_response(error),
    }
}

async fn logout(
    Extension(auth): Extension<Arc<PasskeyAuth>>,
    headers: HeaderMap,
) -> PasskeyResponse {
    if !valid_origin(&auth, &headers) {
        return generic_failure(StatusCode::FORBIDDEN);
    }
    if let Some(cookie) = cookie_value(&headers, SESSION_COOKIE) {
        if auth.revoke_session(&cookie).is_err() {
            return generic_failure(StatusCode::SERVICE_UNAVAILABLE);
        }
    }
    session_cookie_clear(&auth)
}

fn session_response(auth: &PasskeyAuth, issue: SessionIssue) -> PasskeyResponse {
    let mut response = Json(serde_json::json!({"email":issue.email})).into_response();
    let value = format!(
        "{SESSION_COOKIE}={}; Secure; HttpOnly; SameSite=Lax; Path={}; Max-Age={}",
        issue.token,
        cookie_path(&auth.config.base_path),
        auth.config.cookie_max_age(),
    );
    if let Ok(header_value) = HeaderValue::from_str(&value) {
        response
            .headers_mut()
            .insert(HeaderName::from_static("set-cookie"), header_value);
    }
    response
}

fn session_cookie_clear(auth: &PasskeyAuth) -> PasskeyResponse {
    let mut response = (StatusCode::OK, Json(serde_json::json!({"status":"ok"}))).into_response();
    if let Ok(value) = HeaderValue::from_str(&format!(
        "{SESSION_COOKIE}=; Secure; HttpOnly; SameSite=Lax; Path={}; Max-Age=0",
        cookie_path(&auth.config.base_path),
    )) {
        response
            .headers_mut()
            .insert(HeaderName::from_static("set-cookie"), value);
    }
    response
}

fn valid_origin(auth: &PasskeyAuth, headers: &HeaderMap) -> bool {
    let Some(origin) = headers.get("origin").and_then(|value| value.to_str().ok()) else {
        return false;
    };
    auth.origin_allowed(origin)
        && headers
            .get("sec-fetch-site")
            .and_then(|value| value.to_str().ok())
            .map_or(true, |value| value == "same-origin" || value == "none")
}

fn generic_failure(status: StatusCode) -> PasskeyResponse {
    (
        status,
        Json(serde_json::json!({"error":"authentication failed"})),
    )
        .into_response()
}

fn error_response(error: PasskeyError) -> PasskeyResponse {
    match error {
        PasskeyError::RateLimited => generic_failure(StatusCode::TOO_MANY_REQUESTS),
        PasskeyError::Storage | PasskeyError::Unavailable => {
            generic_failure(StatusCode::SERVICE_UNAVAILABLE)
        }
        PasskeyError::Configuration => generic_failure(StatusCode::INTERNAL_SERVER_ERROR),
        PasskeyError::Invalid => generic_failure(StatusCode::UNAUTHORIZED),
    }
}

const LEGACY_BOOTSTRAP_SECTION: &str = r#"<section id="bootstrap"><h2>First-time enrollment</h2><p class="muted">Paste the one-time grant created by an administrator.</p><input id="grant" autocomplete="off" spellcheck="false" aria-label="Enrollment grant"><button id="enroll">Register first passkey</button></section>"#;
const LEGACY_BOOTSTRAP_HANDLER: &str = r#"$('#enroll').onclick=async()=>{try{err('');await ceremony('/api/auth/passkey/enroll/options','/api/auth/passkey/enroll/complete',{grant:$('#grant').value},true);location.href=path('/')}catch(_){err('Enrollment failed. Check the one-time grant and quantum passkey support.')}};"#;

const LOGIN_HTML: &str = r#"<!doctype html>
<html lang="en"><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">
<title>Sign in · Product OS</title>
<style>body{font:16px system-ui;background:#0b1015;color:#eaf0f6;max-width:540px;margin:12vh auto;padding:24px}main{background:#121a22;border:1px solid #283644;border-radius:16px;padding:28px}button,input{font:inherit;padding:12px;border-radius:8px}button{cursor:pointer;background:#92baff;border:0;color:#09111a;font-weight:700}input{width:100%;box-sizing:border-box;background:#0b1015;color:#fff;border:1px solid #354858;margin:8px 0}section{border-top:1px solid #283644;margin-top:22px;padding-top:18px}.muted{color:#91a1b1}li{margin:10px 0}#account{display:none}#error{color:#ff8585;min-height:1.5em}</style>
<main><h1>Product OS sign-in</h1><p class="muted">__PASSKEY_DESCRIPTION__</p><p id="error" role="status"></p>
<button id="login">Sign in with a passkey</button>
<section id="email-login" style="display:__EMAIL_CODE_DISPLAY__"><h2>Email code</h2><input id="email-address" type="email" autocomplete="email" aria-label="Email address" placeholder="Email address"><button id="send-code">Send sign-in code</button><p id="send-countdown" class="muted" aria-live="off" hidden></p><input id="email-code" inputmode="numeric" autocomplete="one-time-code" aria-label="Email code" placeholder="6-digit code" style="display:none"><button id="verify-code" style="display:none">Verify code</button></section>
__BOOTSTRAP_SECTION__
<section id="account"><p id="email"></p><h2>Registered passkeys</h2><ul id="credentials"></ul><button id="add">Add passkey</button> <button id="logout">Sign out</button><p><a id="dashboard">Continue to dashboard</a></p></section></main>
<script>
const BASE=__BASE_PATH__,EMAIL_VERIFIED=__EMAIL_VERIFIED__,path=p=>BASE+p,$=s=>document.querySelector(s),err=m=>$('#error').textContent=m||'';
const decode=s=>Uint8Array.from(atob(s.replace(/-/g,'+').replace(/_/g,'/').padEnd(Math.ceil(s.length/4)*4,'=')),c=>c.charCodeAt(0));
const encode=b=>btoa(String.fromCharCode(...new Uint8Array(b))).replace(/\+/g,'-').replace(/\//g,'_').replace(/=+$/,'');
function credentialJSON(c){if(c.toJSON)return c.toJSON();const r=c.response,out={id:c.id,rawId:encode(c.rawId),type:c.type,clientExtensionResults:c.getClientExtensionResults(),response:{}};for(const k of ['clientDataJSON','authenticatorData','signature','userHandle','attestationObject'])if(r[k])out.response[k]=encode(r[k]);if(r.getTransports)out.response.transports=r.getTransports();return out}
function publicKey(o,creation=false){const p=o.public_key;p.challenge=decode(p.challenge);if(creation&&p.user)p.user.id=decode(p.user.id);for(const c of p.excludeCredentials||[])c.id=decode(c.id);for(const c of p.allowCredentials||[])c.id=decode(c.id);return p}
async function api(endpoint,body,method=body?'POST':'GET'){const r=await fetch(path(endpoint),{method,credentials:'same-origin',headers:body?{'Content-Type':'application/json'}:{},body:body?JSON.stringify(body):undefined});const v=await r.json().catch(()=>({}));if(!r.ok){const e=Error(v.error||'Request failed');e.status=r.status;e.retryAfter=Number(r.headers.get('Retry-After'));throw e}return v}
async function ceremony(beginPath,finishPath,body,creation){const o=await api(beginPath,body,'POST');const c=creation?await navigator.credentials.create({publicKey:publicKey(o,true)}):await navigator.credentials.get({publicKey:publicKey(o)});return api(finishPath,{ceremony_id:o.ceremony_id,response:credentialJSON(c)},'POST')}
async function refresh(){
  try {
    const s=await api('/api/auth/session');
    if($('#bootstrap'))$('#bootstrap').style.display='none';
    $('#login').style.display='none';$('#email-login').style.display='none';
    $('#account').style.display='block';$('#email').textContent=s.email;$('#dashboard').href=path('/');
    const list=await api('/api/auth/passkeys');$('#credentials').replaceChildren();
    $('#add').textContent=list.credentials.length?'Add backup passkey':'Register first passkey';
    for(const c of list.credentials){
      const li=document.createElement('li');li.textContent=c.label+' · added '+new Date(c.created_at*1000).toLocaleString()+' ';
      const b=document.createElement('button');b.textContent='Revoke';
      b.onclick=async()=>{try{await api('/api/auth/passkeys/'+c.credential_id,{revoke:true});location.reload()}catch(_){err('Request failed')}};
      li.append(b);$('#credentials').append(li);
    }
  }catch(_){}
}
$('#login').onclick=async()=>{try{err('');await ceremony('/api/auth/passkey/login/options','/api/auth/passkey/login/complete',null,false);location.href=path('/')}catch(_){err('__PASSKEY_ERROR__')}};
__BOOTSTRAP_HANDLER__
$('#add').onclick=async()=>{try{err('');await ceremony('/api/auth/passkey/add/options','/api/auth/passkey/add/complete',null,true);await refresh()}catch(_){err('Could not register the passkey. Sign in again and check browser and authenticator support.')}};
$('#logout').onclick=async()=>{try{await fetch(path('/api/auth/logout'),{method:'POST',credentials:'same-origin'});location.reload()}catch(_){err('Sign-out failed')}};
let sendTimer;
function startSendCountdown(seconds){
  const button=$('#send-code'),label=$('#send-countdown'),end=Date.now()+seconds*1000;
  clearInterval(sendTimer);
  function update(){const remaining=Math.max(0,Math.ceil((end-Date.now())/1000));button.disabled=remaining>0;label.hidden=remaining===0;label.textContent=remaining?'Request another code in '+remaining+'s.':'';if(!remaining)clearInterval(sendTimer)}
  update();sendTimer=setInterval(update,250);
}
$('#send-code').onclick=async()=>{
  const button=$('#send-code');button.disabled=true;
  try{err('');const result=await api('/api/auth/email-code/request',{email:$('#email-address').value},'POST');$('#email-code').style.display='block';$('#verify-code').style.display='inline-block';err('If the address is allowed, a sign-in code will arrive shortly.');startSendCountdown(result.retry_after_seconds||30)}
  catch(e){if(e.status===429){err('Please wait before requesting another code.');startSendCountdown(e.retryAfter||30)}else{err('Could not send a sign-in code. Try again shortly.');button.disabled=false}}
};
$('#verify-code').onclick=async()=>{try{err('');await api('/api/auth/email-code/complete',{email:$('#email-address').value,code:$('#email-code').value},'POST');location.href=path(EMAIL_VERIFIED?'/auth/login':'/')}catch(_){err('The sign-in code is invalid or expired. Request a new one.')}};
refresh();
</script></html>"#;

#[cfg(test)]
mod observation_tests {
    use super::*;
    use product_os_log_trace::{EmitError, Event, EventHook, FieldValue};
    use std::future::Future;
    use std::sync::Mutex as CaptureMutex;

    #[derive(Default)]
    struct Capture(CaptureMutex<Vec<(String, String, String)>>);

    impl EventHook for Capture {
        fn emit(&self, event: &Event<'_>) -> Result<(), EmitError> {
            event.validate().unwrap();
            let mut operation = String::new();
            let mut reason = String::new();
            for field in event.fields {
                match (field.key, field.value) {
                    ("operation", FieldValue::Code(value)) => operation = value.into(),
                    ("reason", FieldValue::Code(value)) => reason = value.into(),
                    _ => {}
                }
            }
            self.0
                .lock()
                .unwrap()
                .push((event.descriptor.code.as_str().into(), operation, reason));
            Ok(())
        }
    }

    fn fixture(capture: Arc<Capture>) -> PasskeyAuth {
        let store_config = product_os_store::RelationalStore {
            enabled: true,
            kind: product_os_store::RelationalKind::Sink,
            host: "PRIVATE_HOST".into(),
            port: 5432,
            secure: false,
            db_name: "PRIVATE_DB".into(),
            username: None,
            password: None,
            pool_size: 1,
            default_limit: 100,
            default_offset: 0,
            prefix: None,
            connection_url: None,
        };
        PasskeyAuth {
            log_trace: LogTrace::from_arc(capture),
            config: PasskeyConfig::new(
                "example.com",
                "Example",
                vec!["https://example.com".into()],
                vec!["allowed@example.com".into()],
            )
            .unwrap(),
            database_path: PathBuf::from(":memory:"),
            // Deliberately omit the credential schema to exercise a storage failure.
            connection: Mutex::new(Connection::open_in_memory().unwrap()),
            rate_limit_store: Arc::new(ProductOSRelationalStore::try_new(&store_config).unwrap()),
            rate_limit_sweep_at: AtomicI64::new(0),
            pending: Mutex::new(HashMap::new()),
            login_challenge_key: random_bytes(32),
            #[cfg(feature = "email_code_auth")]
            pending_email_codes: Mutex::new(HashMap::new()),
            #[cfg(feature = "email_code_auth")]
            email_code_provider: None,
        }
    }

    #[test]
    fn anonymous_login_options_do_not_fill_pending_ceremonies() {
        let auth = fixture(Arc::new(Capture::default()));
        let other_instance = fixture(Arc::new(Capture::default()));
        let first = auth.begin_login().unwrap();
        for _ in 0..(MAX_PENDING_CEREMONIES + 1) {
            auth.begin_login().unwrap();
        }
        assert!(auth.pending.lock().is_empty());
        assert!(auth.read_login_challenge(&first.ceremony_id).is_ok());
        assert!(other_instance
            .read_login_challenge(&first.ceremony_id)
            .is_err());
        let mut altered = first.ceremony_id.into_bytes();
        altered[20] = if altered[20] == b'A' { b'B' } else { b'A' };
        assert!(auth
            .read_login_challenge(std::str::from_utf8(&altered).unwrap())
            .is_err());
    }

    #[cfg(feature = "browser_es256_passkeys")]
    #[test]
    fn browser_es256_cose_key_and_signature_are_verified() {
        use aws_lc_rs::{
            rand::SystemRandom,
            signature::{EcdsaKeyPair, KeyPair, ECDSA_P256_SHA256_ASN1_SIGNING},
        };
        let key = EcdsaKeyPair::generate(&ECDSA_P256_SHA256_ASN1_SIGNING).unwrap();
        let public = key.public_key().as_ref();
        assert_eq!(public.len(), 65);
        let integer = |n: i32| CborValue::Integer(n.into());
        let cose = CborValue::Map(vec![
            (integer(1), integer(2)),
            (integer(3), integer(-7)),
            (integer(-1), integer(1)),
            (integer(-2), CborValue::Bytes(public[1..33].to_vec())),
            (integer(-3), CborValue::Bytes(public[33..65].to_vec())),
        ]);
        let parsed = parse_es256_cose_key(&cose).unwrap();
        assert_eq!(parsed, public);
        let signature = key.sign(&SystemRandom::new(), b"assertion").unwrap();
        assert!(verify_passkey_signature(
            &parsed,
            signature.as_ref(),
            b"assertion"
        ));
        assert!(!verify_passkey_signature(
            &parsed,
            signature.as_ref(),
            b"altered"
        ));
        assert!(parse_es256_cose_key(&CborValue::Map(vec![(integer(1), integer(2)); 5])).is_err());
    }

    #[cfg(feature = "email_verified_enrollment")]
    #[tokio::test]
    async fn email_verification_issues_one_session_only_for_an_allowed_address() {
        let mut auth = fixture(Arc::new(Capture::default()));
        let mut store = ProductOSRelationalStore::try_new(&product_os_store::RelationalStore {
            enabled: true,
            kind: product_os_store::RelationalKind::Sqlite,
            db_name: ":memory:".into(),
            ..Default::default()
        })
        .unwrap();
        store.connect().await.unwrap();
        auth.rate_limit_store = Arc::new(store);
        setup_rate_limit_store(&auth.rate_limit_store)
            .await
            .unwrap();
        auth.connection.lock().execute_batch(
            "CREATE TABLE passkey_users (user_handle TEXT PRIMARY KEY, email TEXT, created_at INTEGER);
             CREATE TABLE passkey_sessions (session_hash BLOB PRIMARY KEY, user_handle TEXT,
                issued_at INTEGER, authenticated_at INTEGER, last_used_at INTEGER, revoked_at INTEGER);
             CREATE TABLE passkey_credentials (credential_id BLOB PRIMARY KEY, user_handle TEXT,
                public_key BLOB, signature_count INTEGER, label TEXT, created_at INTEGER,
                last_used_at INTEGER, revoked_at INTEGER);
             CREATE TABLE passkey_meta (key TEXT PRIMARY KEY, value TEXT);
             CREATE TABLE passkey_bootstrap_grants (consumed_at INTEGER, revoked_at INTEGER);
             CREATE TABLE passkey_used_login_challenges (challenge_hash BLOB PRIMARY KEY, expires_at INTEGER);"
        ).unwrap();
        let code = "123456";
        for email in ["allowed@example.com", "other@example.com"] {
            auth.pending_email_codes.lock().insert(
                email.into(),
                PendingEmailCode {
                    code_hash: email_code_hash(email, code),
                    expires_at: Utc::now().timestamp() + 60,
                    attempts: 0,
                },
            );
        }
        assert!(auth
            .complete_email_code("other@example.com", code)
            .await
            .is_err());
        assert!(auth
            .complete_email_code("allowed@example.com", "000000")
            .await
            .is_err());
        let session = auth
            .complete_email_code("allowed@example.com", code)
            .await
            .unwrap();
        assert_eq!(session.email, "allowed@example.com");
        assert!(auth.authenticate_cookie(&session.token, true).is_ok());
        let registration = auth.begin_add_credential(&session.token).await.unwrap();
        #[cfg(feature = "browser_es256_passkeys")]
        {
            use aws_lc_rs::{
                rand::SystemRandom,
                signature::{EcdsaKeyPair, KeyPair, ECDSA_P256_SHA256_ASN1_SIGNING},
            };
            let key = EcdsaKeyPair::generate(&ECDSA_P256_SHA256_ASN1_SIGNING).unwrap();
            let public = key.public_key().as_ref();
            let integer = |n: i32| CborValue::Integer(n.into());
            let cose = CborValue::Map(vec![
                (integer(1), integer(2)),
                (integer(3), integer(-7)),
                (integer(-1), integer(1)),
                (integer(-2), CborValue::Bytes(public[1..33].to_vec())),
                (integer(-3), CborValue::Bytes(public[33..65].to_vec())),
            ]);
            let credential = vec![9u8; 32];
            let mut data = Sha256::digest(b"example.com").to_vec();
            data.extend_from_slice(&[0x45, 0, 0, 0, 0]);
            data.extend_from_slice(&[0; 16]);
            data.extend_from_slice(&(credential.len() as u16).to_be_bytes());
            data.extend_from_slice(&credential);
            ciborium::ser::into_writer(&cose, &mut data).unwrap();
            let attestation = CborValue::Map(vec![
                (
                    CborValue::Text("fmt".into()),
                    CborValue::Text("none".into()),
                ),
                (CborValue::Text("attStmt".into()), CborValue::Map(vec![])),
                (CborValue::Text("authData".into()), CborValue::Bytes(data)),
            ]);
            let mut encoded = Vec::new();
            ciborium::ser::into_writer(&attestation, &mut encoded).unwrap();
            let client = serde_json::to_vec(&serde_json::json!({
                "type": "webauthn.create", "challenge": registration.public_key["challenge"],
                "origin": "https://example.com"
            }))
            .unwrap();
            let id = URL_SAFE_NO_PAD.encode(&credential);
            auth.complete_add_credential(
                &registration.ceremony_id,
                serde_json::json!({
                    "type": "public-key", "id": id, "rawId": id,
                    "response": {"clientDataJSON": URL_SAFE_NO_PAD.encode(client),
                        "attestationObject": URL_SAFE_NO_PAD.encode(encoded)}
                }),
            )
            .await
            .unwrap();
            assert_eq!(auth.list_credentials(&session.token).unwrap().len(), 1);
            let login = auth.begin_login().unwrap();
            let client = serde_json::to_vec(&serde_json::json!({
                "type": "webauthn.get", "challenge": login.public_key["challenge"],
                "origin": "https://example.com"
            }))
            .unwrap();
            let mut data = Sha256::digest(b"example.com").to_vec();
            data.extend_from_slice(&[0x05, 0, 0, 0, 0]);
            let mut signed = data.clone();
            signed.extend_from_slice(&Sha256::digest(&client));
            let signature = key.sign(&SystemRandom::new(), &signed).unwrap();
            let response = serde_json::json!({
                "type": "public-key", "id": id, "rawId": id,
                "response": {"clientDataJSON": URL_SAFE_NO_PAD.encode(client),
                    "authenticatorData": URL_SAFE_NO_PAD.encode(data),
                    "signature": URL_SAFE_NO_PAD.encode(signature.as_ref()),
                    "userHandle": registration.public_key["user"]["id"]}
            });
            assert_eq!(
                auth.complete_login(&login.ceremony_id, response)
                    .await
                    .unwrap()
                    .email,
                "allowed@example.com"
            );
        }
        #[cfg(not(feature = "browser_es256_passkeys"))]
        let _ = registration;
        assert!(auth
            .complete_email_code("allowed@example.com", code)
            .await
            .is_err());
    }

    #[tokio::test]
    async fn verified_login_challenge_cannot_be_replayed_with_zero_counter() {
        let mut auth = fixture(Arc::new(Capture::default()));
        let mut store = ProductOSRelationalStore::try_new(&product_os_store::RelationalStore {
            enabled: true,
            kind: product_os_store::RelationalKind::Sqlite,
            db_name: ":memory:".into(),
            ..Default::default()
        })
        .unwrap();
        store.connect().await.unwrap();
        auth.rate_limit_store = Arc::new(store);
        setup_rate_limit_store(&auth.rate_limit_store)
            .await
            .unwrap();
        auth.connection.lock().execute_batch(
            "CREATE TABLE passkey_users (user_handle TEXT PRIMARY KEY, email TEXT);
             CREATE TABLE passkey_credentials (credential_id BLOB PRIMARY KEY, user_handle TEXT,
                public_key BLOB, signature_count INTEGER, last_used_at INTEGER, revoked_at INTEGER);
             CREATE TABLE passkey_used_login_challenges (challenge_hash BLOB PRIMARY KEY, expires_at INTEGER);
             CREATE TABLE passkey_sessions (session_hash BLOB PRIMARY KEY, user_handle TEXT,
                issued_at INTEGER, authenticated_at INTEGER, last_used_at INTEGER);"
        ).unwrap();
        let key = product_os_security::keys::generate_public_private_keys().unwrap();
        let public = product_os_security::keys::get_public_key(&key).unwrap();
        let user = Uuid::new_v4();
        let credential = vec![1u8; 32];
        {
            let connection = auth.connection.lock();
            connection
                .execute(
                    "INSERT INTO passkey_users VALUES (?1, ?2)",
                    params![user.to_string(), "allowed@example.com"],
                )
                .unwrap();
            connection
                .execute(
                    "INSERT INTO passkey_credentials VALUES (?1, ?2, ?3, 0, NULL, NULL)",
                    params![credential, user.to_string(), public],
                )
                .unwrap();
        }
        let options = auth.begin_login().unwrap();
        let client_data = serde_json::to_vec(&serde_json::json!({
            "type": "webauthn.get", "challenge": options.public_key["challenge"],
            "origin": "https://example.com"
        }))
        .unwrap();
        let mut auth_data = Sha256::digest(b"example.com").to_vec();
        auth_data.extend_from_slice(&[0x05, 0, 0, 0, 0]);
        let mut signed = auth_data.clone();
        signed.extend_from_slice(&Sha256::digest(&client_data));
        let signature = product_os_security::keys::private_key_sign(&key, &signed).unwrap();
        let id = URL_SAFE_NO_PAD.encode(&credential);
        let response = serde_json::json!({
            "type": "public-key", "id": id, "rawId": id,
            "response": {
                "clientDataJSON": URL_SAFE_NO_PAD.encode(client_data),
                "authenticatorData": URL_SAFE_NO_PAD.encode(auth_data),
                "signature": URL_SAFE_NO_PAD.encode(signature),
                "userHandle": URL_SAFE_NO_PAD.encode(user.as_bytes())
            }
        });
        assert!(auth
            .complete_login(&options.ceremony_id, response.clone())
            .await
            .is_ok());
        assert!(matches!(
            auth.complete_login(&options.ceremony_id, response).await,
            Err(PasskeyError::Invalid)
        ));
    }

    #[tokio::test]
    async fn passkey_operations_report_return_rejection_storage_and_drop() {
        let capture = Arc::new(Capture::default());
        let auth = fixture(capture.clone());
        assert!(auth.begin_login().is_ok());
        assert!(matches!(
            auth.authenticate_cookie("PRIVATE_COOKIE", true),
            Err(PasskeyError::Invalid)
        ));
        let mut headers = HeaderMap::new();
        headers.insert("sec-fetch-site", HeaderValue::from_static("cross-site"));
        assert!(matches!(
            auth.authenticate_request(&headers, true),
            Err(PasskeyError::Invalid)
        ));
        assert!(matches!(
            auth.revoke_session("PRIVATE_COOKIE"),
            Err(PasskeyError::Storage)
        ));
        assert!(matches!(
            auth.complete_login(
                "PRIVATE_CEREMONY",
                serde_json::json!({"private": "PRIVATE_RESPONSE"})
            )
            .await,
            Err(PasskeyError::Invalid)
        ));
        let mut pending = Box::pin(auth.observe_async(
            "passkey_test_wait",
            std::future::pending::<Result<(), PasskeyError>>(),
        ));
        std::future::poll_fn(|cx| {
            assert!(pending.as_mut().poll(cx).is_pending());
            std::task::Poll::Ready(())
        })
        .await;
        drop(pending);
        let events = capture.0.lock().unwrap();
        let has = |code: &str, operation: &str, reason: &str| {
            events
                .iter()
                .any(|(c, o, r)| c == code && o == operation && r == reason)
        };
        assert!(has(
            "product_os.authentication.operation.returned",
            "passkey_login_begin",
            "returned_ok"
        ));
        assert!(has(
            "product_os.authentication.operation.rejected",
            "passkey_session_authenticate",
            "passkey_invalid"
        ));
        assert!(has(
            "product_os.authentication.operation.rejected",
            "passkey_request_authenticate",
            "passkey_invalid"
        ));
        assert!(has(
            "product_os.authentication.operation.failed",
            "passkey_session_revoke",
            "passkey_storage"
        ));
        assert!(has(
            "product_os.authentication.operation.rejected",
            "passkey_login_complete",
            "passkey_invalid"
        ));
        assert!(has(
            "product_os.authentication.operation.interrupted",
            "passkey_test_wait",
            "operation_unconfirmed"
        ));
        assert!(!format!("{events:?}").contains("PRIVATE"));
    }
}
