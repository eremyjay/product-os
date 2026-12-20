//! Redacting evidence-capture contracts.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::sync::Mutex;

use crate::error::{RelayError, RelayErrorCode};

/// How a named header should be treated during capture.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum HeaderCapture {
    /// Keep the value.
    Keep,
    /// Replace the value with a fixed marker.
    Redact,
    /// Omit the header.
    Drop,
}

/// Redaction rules for metadata and body capture.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CapturePolicy {
    /// Header names to redact, case-insensitively.
    pub redacted_headers: BTreeSet<String>,
    /// Header names to omit, case-insensitively.
    pub dropped_headers: BTreeSet<String>,
    /// Whether request bodies may be captured.
    pub capture_request_body: bool,
    /// Whether response bodies may be captured.
    pub capture_response_body: bool,
    /// Maximum captured body bytes, after which truncation is required.
    pub max_body_bytes: usize,
}

impl Default for CapturePolicy {
    fn default() -> Self {
        Self {
            redacted_headers: [
                "authorization",
                "cookie",
                "set-cookie",
                "proxy-authorization",
            ]
            .into_iter()
            .map(String::from)
            .collect(),
            dropped_headers: BTreeSet::new(),
            capture_request_body: false,
            capture_response_body: false,
            max_body_bytes: 0,
        }
    }
}

impl CapturePolicy {
    /// Returns the capture action for a header name.
    pub fn header_action(&self, name: &str) -> HeaderCapture {
        let name = name.to_ascii_lowercase();
        if self.dropped_headers.contains(&name) {
            HeaderCapture::Drop
        } else if self.redacted_headers.contains(&name) {
            HeaderCapture::Redact
        } else {
            HeaderCapture::Keep
        }
    }
}

/// Immutable, already-redacted evidence ready for persistence.
#[derive(Clone, Debug, Eq, PartialEq, serde::Deserialize, serde::Serialize)]
pub struct EvidenceRecord {
    /// Tenant scope.
    pub tenant_id: String,
    /// Optional test-run scope.
    pub test_run_id: Option<String>,
    /// Associated dispatch identifier.
    pub dispatch_id: String,
    /// Redacted metadata encoded by the gateway.
    pub metadata_json: String,
    /// Optional redacted/truncated body bytes.
    pub body: Option<Vec<u8>>,
}

/// Persistence boundary for relay evidence; no storage implementation is supplied in phase one.
pub trait EvidenceStore: Send + Sync {
    /// Persists an already-redacted record.
    fn put(&self, record: EvidenceRecord) -> Result<(), RelayError>;
    /// Returns evidence only within the requested tenant/test-run scope.
    fn get(
        &self,
        tenant_id: &str,
        test_run_id: Option<&str>,
        dispatch_id: &str,
    ) -> Result<Option<EvidenceRecord>, RelayError>;
}

/// Retention required for all relay evidence (seven days in milliseconds).
pub const EVIDENCE_RETENTION_MS: u64 = 7 * 24 * 60 * 60 * 1000;

/// Classification used to ensure opaque TLS is never treated as inspectable content.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CaptureClassification {
    /// HTTP or WebSocket content that can be redacted before capture.
    Parseable,
    /// TLS bytes for which the gateway has no plaintext; metadata only is permitted.
    OpaqueTls,
}

/// Actor attempting to access or export evidence.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct EvidenceActor {
    /// Actor identifier recorded in the audit trail.
    pub actor_id: String,
    /// Tenant the actor is authorized for.
    pub tenant_id: String,
    /// Optional test-run restriction. `None` grants all runs in the tenant.
    pub test_run_id: Option<String>,
}

/// An immutable audit event for evidence access or export.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct EvidenceAuditEvent {
    /// Event timestamp in Unix milliseconds.
    pub at_ms: u64,
    /// Actor identifier.
    pub actor_id: String,
    /// Action, either `access` or `export`.
    pub action: String,
    /// Scope of the record.
    pub tenant_id: String,
    /// Optional test run.
    pub test_run_id: Option<String>,
    /// Dispatch accessed.
    pub dispatch_id: String,
}

/// Evidence operation that a deployment identity may authorize.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum EvidenceAccessAction {
    /// Read a record for operator review.
    Access,
    /// Read a record for an export workflow.
    Export,
}

impl EvidenceAccessAction {
    fn as_str(self) -> &'static str {
        match self {
            Self::Access => "access",
            Self::Export => "export",
        }
    }
}

/// Host-provided deployment identity boundary for evidence access.
///
/// The relay never accepts a tenant or test-run grant from an HTTP request as proof of access.
/// A deployment host must resolve the caller's authenticated identity and make the scoped policy
/// decision at this boundary.
pub trait DeploymentEvidenceAuthorizer: Send + Sync {
    /// Authorizes an actor to perform one operation in the exact evidence scope.
    fn authorize(
        &self,
        actor_id: &str,
        action: EvidenceAccessAction,
        tenant_id: &str,
        test_run_id: Option<&str>,
    ) -> Result<(), RelayError>;
}

/// Immutable persistence boundary for evidence access audit events.
///
/// Implementations should append to an append-only deployment audit service. Failures are
/// returned to the caller so an authorized evidence read is never silently unaudited.
pub trait EvidenceAuditStore: Send + Sync {
    /// Appends one immutable evidence access event.
    fn append(&self, event: EvidenceAuditEvent) -> Result<(), RelayError>;
}

/// Deployment-authorized access facade over any evidence store.
///
/// This type deliberately has no method that accepts an [`EvidenceActor`]: callers supply only
/// their authenticated actor ID, while the deployment identity service owns scope authorization.
pub struct AuthorizedEvidenceStore {
    store: Arc<dyn EvidenceStore>,
    authorizer: Arc<dyn DeploymentEvidenceAuthorizer>,
    audits: Arc<dyn EvidenceAuditStore>,
}

impl AuthorizedEvidenceStore {
    /// Creates an access facade backed by deployment identity and immutable auditing services.
    #[must_use]
    pub fn new(
        store: Arc<dyn EvidenceStore>,
        authorizer: Arc<dyn DeploymentEvidenceAuthorizer>,
        audits: Arc<dyn EvidenceAuditStore>,
    ) -> Self {
        Self {
            store,
            authorizer,
            audits,
        }
    }

    /// Authorizes, audits, and returns an evidence record for review.
    pub fn access(
        &self,
        actor_id: &str,
        tenant_id: &str,
        test_run_id: Option<&str>,
        dispatch_id: &str,
        now_ms: u64,
    ) -> Result<Option<EvidenceRecord>, RelayError> {
        self.get(
            actor_id,
            EvidenceAccessAction::Access,
            tenant_id,
            test_run_id,
            dispatch_id,
            now_ms,
        )
    }

    /// Authorizes, audits, and returns an evidence record for export.
    pub fn export(
        &self,
        actor_id: &str,
        tenant_id: &str,
        test_run_id: Option<&str>,
        dispatch_id: &str,
        now_ms: u64,
    ) -> Result<Option<EvidenceRecord>, RelayError> {
        self.get(
            actor_id,
            EvidenceAccessAction::Export,
            tenant_id,
            test_run_id,
            dispatch_id,
            now_ms,
        )
    }

    fn get(
        &self,
        actor_id: &str,
        action: EvidenceAccessAction,
        tenant_id: &str,
        test_run_id: Option<&str>,
        dispatch_id: &str,
        now_ms: u64,
    ) -> Result<Option<EvidenceRecord>, RelayError> {
        self.authorizer
            .authorize(actor_id, action, tenant_id, test_run_id)?;
        let record = self.store.get(tenant_id, test_run_id, dispatch_id)?;
        self.audits.append(EvidenceAuditEvent {
            at_ms: now_ms,
            actor_id: actor_id.into(),
            action: action.as_str().into(),
            tenant_id: tenant_id.into(),
            test_run_id: test_run_id.map(str::to_owned),
            dispatch_id: dispatch_id.into(),
        })?;
        Ok(record)
    }
}

/// Encryption boundary for persisted evidence. Keys remain outside this crate.
pub trait EvidenceEncryptor: Send + Sync {
    /// Encrypts plaintext for exactly one tenant/test-run object key.
    fn encrypt(
        &self,
        tenant_id: &str,
        test_run_id: Option<&str>,
        plaintext: &[u8],
    ) -> Result<Vec<u8>, RelayError>;
    /// Decrypts ciphertext for exactly one tenant/test-run object key.
    fn decrypt(
        &self,
        tenant_id: &str,
        test_run_id: Option<&str>,
        ciphertext: &[u8],
    ) -> Result<Vec<u8>, RelayError>;
}

/// Deployment object-store boundary used by production evidence adapters.
///
/// Implementations typically wrap S3, GCS, or an internal blob service. The adapter receives
/// only opaque ciphertext; encryption keys and plaintext must not be persisted by this layer.
pub trait EvidenceObjectStore: Send + Sync {
    /// Writes ciphertext under an exact object key.
    fn put_object(&self, key: &str, ciphertext: Vec<u8>) -> Result<(), RelayError>;
    /// Reads ciphertext under an exact object key.
    fn get_object(&self, key: &str) -> Result<Option<Vec<u8>>, RelayError>;
    /// Deletes every object created before `before_ms` and returns its count.
    fn delete_before(&self, before_ms: u64) -> Result<u64, RelayError>;
}

/// Bounded retry settings for deployment object-store and KMS boundaries.
///
/// Retries are intentionally synchronous and contain no sleep: deployment hosts own backoff,
/// jitter, and request deadlines.  This adapter only guarantees that an idempotent operation is
/// attempted at most `max_attempts` times and never retries a policy or validation failure.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct EvidenceRetryPolicy {
    /// Total attempts, including the initial call. Zero is treated as one attempt.
    pub max_attempts: u8,
}

impl Default for EvidenceRetryPolicy {
    fn default() -> Self {
        Self { max_attempts: 3 }
    }
}

impl EvidenceRetryPolicy {
    fn attempts(self) -> u8 {
        self.max_attempts.max(1)
    }

    fn retryable(error: &RelayError) -> bool {
        matches!(
            error.code,
            RelayErrorCode::ClientUnavailable
                | RelayErrorCode::Timeout
                | RelayErrorCode::StreamError
        )
    }
}

/// Retries transient failures from a deployment object store.
///
/// Object keys are supplied by [`ObjectStoreEvidenceStore`] and are deterministic, so repeating
/// `put_object` is safe for stores that provide the normal overwrite-by-key idempotency contract.
pub struct RetryingEvidenceObjectStore {
    inner: Arc<dyn EvidenceObjectStore>,
    policy: EvidenceRetryPolicy,
}

impl RetryingEvidenceObjectStore {
    /// Wraps a deployment object store with bounded transient-failure retries.
    #[must_use]
    pub fn new(inner: Arc<dyn EvidenceObjectStore>, policy: EvidenceRetryPolicy) -> Self {
        Self { inner, policy }
    }

    fn retry<T>(&self, operation: impl Fn() -> Result<T, RelayError>) -> Result<T, RelayError> {
        let attempts = self.policy.attempts();
        for attempt in 1..=attempts {
            match operation() {
                Ok(value) => return Ok(value),
                Err(error) if attempt < attempts && EvidenceRetryPolicy::retryable(&error) => {}
                Err(error) => return Err(error),
            }
        }
        unreachable!("a non-zero retry policy always returns from the loop")
    }
}

impl EvidenceObjectStore for RetryingEvidenceObjectStore {
    fn put_object(&self, key: &str, ciphertext: Vec<u8>) -> Result<(), RelayError> {
        self.retry(|| self.inner.put_object(key, ciphertext.clone()))
    }

    fn get_object(&self, key: &str) -> Result<Option<Vec<u8>>, RelayError> {
        self.retry(|| self.inner.get_object(key))
    }

    fn delete_before(&self, before_ms: u64) -> Result<u64, RelayError> {
        self.retry(|| self.inner.delete_before(before_ms))
    }
}

/// Retries transient failures from a deployment envelope/KMS provider.
///
/// Encryption and decryption inputs are copied for each retry so an implementation never
/// receives a borrowed buffer after the caller returns.
pub struct RetryingEvidenceEncryptor {
    inner: Arc<dyn EvidenceEncryptor>,
    policy: EvidenceRetryPolicy,
}

impl RetryingEvidenceEncryptor {
    /// Wraps an envelope/KMS provider with bounded transient-failure retries.
    #[must_use]
    pub fn new(inner: Arc<dyn EvidenceEncryptor>, policy: EvidenceRetryPolicy) -> Self {
        Self { inner, policy }
    }

    fn retry<T>(&self, operation: impl Fn() -> Result<T, RelayError>) -> Result<T, RelayError> {
        let attempts = self.policy.attempts();
        for attempt in 1..=attempts {
            match operation() {
                Ok(value) => return Ok(value),
                Err(error) if attempt < attempts && EvidenceRetryPolicy::retryable(&error) => {}
                Err(error) => return Err(error),
            }
        }
        unreachable!("a non-zero retry policy always returns from the loop")
    }
}

impl EvidenceEncryptor for RetryingEvidenceEncryptor {
    fn encrypt(
        &self,
        tenant_id: &str,
        test_run_id: Option<&str>,
        plaintext: &[u8],
    ) -> Result<Vec<u8>, RelayError> {
        self.retry(|| self.inner.encrypt(tenant_id, test_run_id, plaintext))
    }

    fn decrypt(
        &self,
        tenant_id: &str,
        test_run_id: Option<&str>,
        ciphertext: &[u8],
    ) -> Result<Vec<u8>, RelayError> {
        self.retry(|| self.inner.decrypt(tenant_id, test_run_id, ciphertext))
    }
}

/// Encrypted evidence persistence adapter for a deployment object store.
pub struct ObjectStoreEvidenceStore {
    objects: std::sync::Arc<dyn EvidenceObjectStore>,
    encryptor: std::sync::Arc<dyn EvidenceEncryptor>,
}

/// Host-driven retention scheduler for an object-store evidence adapter.
///
/// The host invokes [`Self::run_due`] from its scheduler loop; this keeps process lifecycle,
/// deployment identity, and retry policy outside the evidence data boundary.
pub struct RetentionScheduler {
    store: Arc<ObjectStoreEvidenceStore>,
    interval_ms: u64,
    next_run_ms: Mutex<u64>,
}

impl RetentionScheduler {
    /// Creates a retention scheduler that first runs at `first_run_ms`.
    #[must_use]
    pub fn new(store: Arc<ObjectStoreEvidenceStore>, interval_ms: u64, first_run_ms: u64) -> Self {
        Self {
            store,
            interval_ms: interval_ms.max(1),
            next_run_ms: Mutex::new(first_run_ms),
        }
    }
    /// Runs deletion once when due and returns the deleted-object count.
    pub fn run_due(&self, now_ms: u64) -> Result<Option<u64>, RelayError> {
        let mut next = self.next_run_ms.lock().map_err(|_| {
            RelayError::new(
                RelayErrorCode::StreamError,
                "retention scheduler lock poisoned",
            )
        })?;
        if now_ms < *next {
            return Ok(None);
        }
        let deleted = self.store.enforce_retention(now_ms)?;
        *next = now_ms.saturating_add(self.interval_ms);
        Ok(Some(deleted))
    }
}

impl ObjectStoreEvidenceStore {
    /// Creates an adapter with a host-provided object store and envelope/KMS encryptor.
    #[must_use]
    pub fn new(
        objects: std::sync::Arc<dyn EvidenceObjectStore>,
        encryptor: std::sync::Arc<dyn EvidenceEncryptor>,
    ) -> Self {
        Self { objects, encryptor }
    }

    /// Deletes objects beyond the mandatory seven-day retention boundary.
    pub fn enforce_retention(&self, now_ms: u64) -> Result<u64, RelayError> {
        self.objects
            .delete_before(now_ms.saturating_sub(EVIDENCE_RETENTION_MS))
    }

    fn key(record: &EvidenceRecord) -> String {
        format!(
            "relay-evidence/{}/{}/{}.json.enc",
            record.tenant_id,
            record.test_run_id.as_deref().unwrap_or("default"),
            record.dispatch_id
        )
    }
}

impl EvidenceStore for ObjectStoreEvidenceStore {
    fn put(&self, record: EvidenceRecord) -> Result<(), RelayError> {
        let plaintext = serde_json::to_vec(&record).map_err(|_| {
            RelayError::new(
                RelayErrorCode::InvalidMessage,
                "evidence serialization failed",
            )
        })?;
        let ciphertext =
            self.encryptor
                .encrypt(&record.tenant_id, record.test_run_id.as_deref(), &plaintext)?;
        self.objects.put_object(&Self::key(&record), ciphertext)
    }

    fn get(
        &self,
        tenant_id: &str,
        test_run_id: Option<&str>,
        dispatch_id: &str,
    ) -> Result<Option<EvidenceRecord>, RelayError> {
        let record_key = EvidenceRecord {
            tenant_id: tenant_id.into(),
            test_run_id: test_run_id.map(str::to_owned),
            dispatch_id: dispatch_id.into(),
            metadata_json: String::new(),
            body: None,
        };
        let Some(ciphertext) = self.objects.get_object(&Self::key(&record_key))? else {
            return Ok(None);
        };
        let plaintext = self
            .encryptor
            .decrypt(tenant_id, test_run_id, &ciphertext)?;
        let record: EvidenceRecord = serde_json::from_slice(&plaintext).map_err(|_| {
            RelayError::new(
                RelayErrorCode::InvalidMessage,
                "evidence decryption payload is invalid",
            )
        })?;
        if record.tenant_id != tenant_id
            || record.test_run_id.as_deref() != test_run_id
            || record.dispatch_id != dispatch_id
        {
            return Err(RelayError::new(
                RelayErrorCode::Unauthorized,
                "evidence payload does not match the requested scope",
            ));
        }
        Ok(Some(record))
    }
}

/// Streaming capture session. It enforces a scope-wide quota before persistence.
pub struct EvidenceCapture<'a> {
    store: &'a EncryptedEvidenceStore,
    record: EvidenceRecord,
    quota_bytes: u64,
}
impl<'a> EvidenceCapture<'a> {
    /// Appends parseable, already-redacted capture bytes. Opaque TLS must not be supplied here.
    pub fn write(&mut self, bytes: &[u8]) -> Result<(), RelayError> {
        let current = self.record.body.as_ref().map_or(0, Vec::len) as u64;
        let total = current.saturating_add(bytes.len() as u64);
        if total > self.quota_bytes {
            return Err(RelayError::new(
                crate::RelayErrorCode::QuotaExceeded,
                "evidence capture quota exhausted",
            ));
        }
        self.store.reserve(
            &self.record.tenant_id,
            self.record.test_run_id.as_deref(),
            bytes.len() as u64,
        )?;
        self.record
            .body
            .get_or_insert_with(Vec::new)
            .extend_from_slice(bytes);
        Ok(())
    }
    /// Encrypts and commits the record.
    pub fn finish(self, now_ms: u64) -> Result<(), RelayError> {
        self.store.put_at(self.record, now_ms)
    }
}

#[derive(Clone)]
struct StoredEvidence {
    ciphertext: Vec<u8>,
    created_at_ms: u64,
    captured_bytes: u64,
}
type EvidenceObjectKey = (String, Option<String>, String);

/// In-memory object-store implementation with envelope encryption, scoped quota, auditing, and retention.
/// Production hosts can place an object-store backed encryptor behind the same boundary.
pub struct EncryptedEvidenceStore {
    encryptor: Box<dyn EvidenceEncryptor>,
    quotas: Mutex<BTreeMap<(String, Option<String>), u64>>,
    used: Mutex<BTreeMap<(String, Option<String>), u64>>,
    objects: Mutex<BTreeMap<EvidenceObjectKey, StoredEvidence>>,
    audits: Mutex<Vec<EvidenceAuditEvent>>,
    metrics: Option<Arc<crate::metrics::RelayMetrics>>,
}
impl EncryptedEvidenceStore {
    /// Creates a store with quota accounting per tenant/test-run scope.
    pub fn new(encryptor: Box<dyn EvidenceEncryptor>) -> Self {
        Self {
            encryptor,
            quotas: Mutex::new(BTreeMap::new()),
            used: Mutex::new(BTreeMap::new()),
            objects: Mutex::new(BTreeMap::new()),
            audits: Mutex::new(Vec::new()),
            metrics: None,
        }
    }
    /// Attaches relay metrics for per-scope capture-quota usage.
    pub fn with_metrics(mut self, metrics: Arc<crate::metrics::RelayMetrics>) -> Self {
        self.metrics = Some(metrics);
        self
    }
    /// Configures the maximum retained capture bytes for one scope.
    pub fn set_quota(&self, tenant_id: impl Into<String>, test_run_id: Option<String>, bytes: u64) {
        if let Ok(mut quotas) = self.quotas.lock() {
            quotas.insert((tenant_id.into(), test_run_id), bytes);
        }
    }
    /// Starts a streaming write for a parseable request or response record.
    pub fn begin_capture(&self, record: EvidenceRecord) -> Result<EvidenceCapture<'_>, RelayError> {
        if record.body.as_ref().is_some_and(|body| !body.is_empty()) {
            return Err(RelayError::new(
                crate::RelayErrorCode::InvalidMessage,
                "streaming evidence must start without a body",
            ));
        }
        let key = (record.tenant_id.clone(), record.test_run_id.clone());
        let quota = self
            .quotas
            .lock()
            .map_err(|_| {
                RelayError::new(
                    crate::RelayErrorCode::QuotaExceeded,
                    "evidence quota lock poisoned",
                )
            })?
            .get(&key)
            .copied()
            .ok_or_else(|| {
                RelayError::new(
                    crate::RelayErrorCode::QuotaExceeded,
                    "no evidence quota configured",
                )
            })?;
        Ok(EvidenceCapture {
            store: self,
            record,
            quota_bytes: quota,
        })
    }
    /// Begins capture only when content is parseable and can be redacted before persistence.
    pub fn begin_classified_capture(
        &self,
        classification: CaptureClassification,
        record: EvidenceRecord,
    ) -> Result<EvidenceCapture<'_>, RelayError> {
        if classification == CaptureClassification::OpaqueTls {
            return Err(RelayError::new(
                crate::RelayErrorCode::PolicyDenied,
                "opaque TLS payloads are metadata-only and cannot be captured",
            ));
        }
        self.begin_capture(record)
    }
    /// Retrieves a record only when the actor's tenant and test-run grant exactly match.
    pub fn access(
        &self,
        actor: &EvidenceActor,
        tenant_id: &str,
        test_run_id: Option<&str>,
        dispatch_id: &str,
        now_ms: u64,
    ) -> Result<Option<EvidenceRecord>, RelayError> {
        self.authorize(actor, tenant_id, test_run_id)?;
        self.audit(actor, "access", tenant_id, test_run_id, dispatch_id, now_ms);
        self.read(tenant_id, test_run_id, dispatch_id)
    }
    /// Exports a record and writes a distinct audit event.
    pub fn export(
        &self,
        actor: &EvidenceActor,
        tenant_id: &str,
        test_run_id: Option<&str>,
        dispatch_id: &str,
        now_ms: u64,
    ) -> Result<Option<EvidenceRecord>, RelayError> {
        self.authorize(actor, tenant_id, test_run_id)?;
        self.audit(actor, "export", tenant_id, test_run_id, dispatch_id, now_ms);
        self.read(tenant_id, test_run_id, dispatch_id)
    }
    /// Returns access and export audit events.
    pub fn audit_events(&self) -> Vec<EvidenceAuditEvent> {
        self.audits
            .lock()
            .map(|events| events.clone())
            .unwrap_or_default()
    }
    /// Deletes evidence older than the mandatory seven-day retention and returns the deleted count.
    pub fn delete_expired(&self, now_ms: u64) -> usize {
        let mut removed = Vec::new();
        if let Ok(mut objects) = self.objects.lock() {
            objects.retain(|key, value| {
                let keep = now_ms.saturating_sub(value.created_at_ms) < EVIDENCE_RETENTION_MS;
                if !keep {
                    removed.push((key.0.clone(), key.1.clone(), value.captured_bytes));
                }
                keep
            });
        }
        if let Ok(mut used) = self.used.lock() {
            for (tenant, run, bytes) in &removed {
                let key = (tenant.clone(), run.clone());
                let current = used.get(&key).copied().unwrap_or(0);
                used.insert(key, current.saturating_sub(*bytes));
            }
        }
        removed.len()
    }
    fn reserve(&self, tenant: &str, run: Option<&str>, bytes: u64) -> Result<(), RelayError> {
        let key = (tenant.into(), run.map(str::to_owned));
        let quota = self
            .quotas
            .lock()
            .ok()
            .and_then(|q| q.get(&key).copied())
            .unwrap_or(0);
        let mut used = self.used.lock().map_err(|_| {
            RelayError::new(
                crate::RelayErrorCode::QuotaExceeded,
                "evidence usage lock poisoned",
            )
        })?;
        let next = used.get(&key).copied().unwrap_or(0).saturating_add(bytes);
        if next > quota {
            return Err(RelayError::new(
                crate::RelayErrorCode::QuotaExceeded,
                "evidence capture quota exhausted",
            ));
        }
        used.insert(key, next);
        if let Some(metrics) = &self.metrics {
            metrics.set_capture_bytes(scope_metric_key(tenant, run), next);
        }
        Ok(())
    }
    fn put_at(&self, record: EvidenceRecord, now_ms: u64) -> Result<(), RelayError> {
        let captured_bytes = record.body.as_ref().map_or(0, Vec::len) as u64;
        let serialized = serde_json::to_vec(&record).map_err(|_| {
            RelayError::new(
                crate::RelayErrorCode::StreamError,
                "evidence serialization failed",
            )
        })?;
        let ciphertext = self.encryptor.encrypt(
            &record.tenant_id,
            record.test_run_id.as_deref(),
            &serialized,
        )?;
        self.objects
            .lock()
            .map_err(|_| {
                RelayError::new(
                    crate::RelayErrorCode::StreamError,
                    "evidence object lock poisoned",
                )
            })?
            .insert(
                (record.tenant_id, record.test_run_id, record.dispatch_id),
                StoredEvidence {
                    ciphertext,
                    created_at_ms: now_ms,
                    captured_bytes,
                },
            );
        Ok(())
    }
    fn read(
        &self,
        tenant: &str,
        run: Option<&str>,
        dispatch: &str,
    ) -> Result<Option<EvidenceRecord>, RelayError> {
        let key = (tenant.into(), run.map(str::to_owned), dispatch.into());
        let object = self
            .objects
            .lock()
            .map_err(|_| {
                RelayError::new(
                    crate::RelayErrorCode::StreamError,
                    "evidence object lock poisoned",
                )
            })?
            .get(&key)
            .cloned();
        let Some(object) = object else {
            return Ok(None);
        };
        serde_json::from_slice(&self.encryptor.decrypt(tenant, run, &object.ciphertext)?)
            .map(Some)
            .map_err(|_| {
                RelayError::new(
                    crate::RelayErrorCode::StreamError,
                    "evidence decryption payload is invalid",
                )
            })
    }
    fn authorize(
        &self,
        actor: &EvidenceActor,
        tenant: &str,
        run: Option<&str>,
    ) -> Result<(), RelayError> {
        if actor.tenant_id != tenant
            || actor
                .test_run_id
                .as_deref()
                .is_some_and(|allowed| Some(allowed) != run)
        {
            return Err(RelayError::new(
                crate::RelayErrorCode::Unauthorized,
                "actor is not authorized for evidence scope",
            ));
        }
        Ok(())
    }
    fn audit(
        &self,
        actor: &EvidenceActor,
        action: &str,
        tenant: &str,
        run: Option<&str>,
        dispatch: &str,
        now: u64,
    ) {
        if let Ok(mut events) = self.audits.lock() {
            events.push(EvidenceAuditEvent {
                at_ms: now,
                actor_id: actor.actor_id.clone(),
                action: action.into(),
                tenant_id: tenant.into(),
                test_run_id: run.map(str::to_owned),
                dispatch_id: dispatch.into(),
            });
        }
    }
}

fn scope_metric_key(tenant: &str, run: Option<&str>) -> String {
    match run {
        Some(run) => format!("{tenant}/{run}"),
        None => tenant.into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    struct PrefixEncryptor;
    impl EvidenceEncryptor for PrefixEncryptor {
        fn encrypt(
            &self,
            _tenant: &str,
            _run: Option<&str>,
            plaintext: &[u8],
        ) -> Result<Vec<u8>, RelayError> {
            Ok([b"enc:".as_slice(), plaintext].concat())
        }
        fn decrypt(
            &self,
            _tenant: &str,
            _run: Option<&str>,
            ciphertext: &[u8],
        ) -> Result<Vec<u8>, RelayError> {
            ciphertext
                .strip_prefix(b"enc:")
                .map(ToOwned::to_owned)
                .ok_or_else(|| {
                    RelayError::new(crate::RelayErrorCode::Unauthorized, "not encrypted")
                })
        }
    }
    #[derive(Default)]
    struct Objects(Mutex<BTreeMap<String, Vec<u8>>>);
    impl EvidenceObjectStore for Objects {
        fn put_object(&self, key: &str, ciphertext: Vec<u8>) -> Result<(), RelayError> {
            self.0.lock().unwrap().insert(key.into(), ciphertext);
            Ok(())
        }
        fn get_object(&self, key: &str) -> Result<Option<Vec<u8>>, RelayError> {
            Ok(self.0.lock().unwrap().get(key).cloned())
        }
        fn delete_before(&self, _before_ms: u64) -> Result<u64, RelayError> {
            let count = self.0.lock().unwrap().len() as u64;
            self.0.lock().unwrap().clear();
            Ok(count)
        }
    }
    #[test]
    fn sensitive_headers_are_redacted() {
        let p = CapturePolicy::default();
        assert_eq!(p.header_action("Authorization"), HeaderCapture::Redact);
        assert_eq!(p.header_action("Accept"), HeaderCapture::Keep);
    }
    #[test]
    fn encrypted_capture_enforces_scope_quota_audits_and_retention() {
        let store = EncryptedEvidenceStore::new(Box::new(PrefixEncryptor));
        store.set_quota("tenant", Some("run".into()), 3);
        let mut capture = store
            .begin_capture(EvidenceRecord {
                tenant_id: "tenant".into(),
                test_run_id: Some("run".into()),
                dispatch_id: "d".into(),
                metadata_json: "{}".into(),
                body: None,
            })
            .unwrap();
        capture.write(b"abc").unwrap();
        assert_eq!(
            capture.write(b"d").unwrap_err().code,
            crate::RelayErrorCode::QuotaExceeded
        );
        capture.finish(1).unwrap();
        let actor = EvidenceActor {
            actor_id: "operator".into(),
            tenant_id: "tenant".into(),
            test_run_id: Some("run".into()),
        };
        assert_eq!(
            store
                .access(&actor, "tenant", Some("run"), "d", 2)
                .unwrap()
                .unwrap()
                .body,
            Some(b"abc".to_vec())
        );
        assert_eq!(
            store
                .access(
                    &EvidenceActor {
                        actor_id: "other".into(),
                        tenant_id: "other".into(),
                        test_run_id: None
                    },
                    "tenant",
                    Some("run"),
                    "d",
                    2
                )
                .unwrap_err()
                .code,
            crate::RelayErrorCode::Unauthorized
        );
        assert_eq!(store.delete_expired(EVIDENCE_RETENTION_MS + 1), 1);
        assert_eq!(store.audit_events().len(), 1);
    }
    #[test]
    fn object_store_adapter_encrypts_and_round_trips_exact_scope() {
        let objects = Arc::new(Objects::default());
        let store = ObjectStoreEvidenceStore::new(objects.clone(), Arc::new(PrefixEncryptor));
        let record = EvidenceRecord {
            tenant_id: "tenant".into(),
            test_run_id: Some("run".into()),
            dispatch_id: "d".into(),
            metadata_json: "{}".into(),
            body: Some(b"body".to_vec()),
        };
        store.put(record.clone()).unwrap();
        assert_eq!(store.get("tenant", Some("run"), "d").unwrap(), Some(record));
        assert_eq!(
            store.enforce_retention(EVIDENCE_RETENTION_MS + 1).unwrap(),
            1
        );
    }
    #[test]
    fn object_store_adapter_rejects_a_decrypted_record_from_another_scope() {
        let objects = Arc::new(Objects::default());
        let store = ObjectStoreEvidenceStore::new(objects.clone(), Arc::new(PrefixEncryptor));
        let requested = EvidenceRecord {
            tenant_id: "tenant".into(),
            test_run_id: Some("run".into()),
            dispatch_id: "requested".into(),
            metadata_json: "{}".into(),
            body: None,
        };
        let mismatched = EvidenceRecord {
            dispatch_id: "other".into(),
            ..requested.clone()
        };
        objects.0.lock().unwrap().insert(
            ObjectStoreEvidenceStore::key(&requested),
            PrefixEncryptor
                .encrypt(
                    "tenant",
                    Some("run"),
                    &serde_json::to_vec(&mismatched).unwrap(),
                )
                .unwrap(),
        );
        assert_eq!(
            store
                .get("tenant", Some("run"), "requested")
                .unwrap_err()
                .code,
            RelayErrorCode::Unauthorized
        );
    }
    #[test]
    fn retention_scheduler_runs_only_at_its_due_boundary() {
        let objects = Arc::new(Objects::default());
        let store = Arc::new(ObjectStoreEvidenceStore::new(
            objects,
            Arc::new(PrefixEncryptor),
        ));
        let scheduler = RetentionScheduler::new(store, 10, 5);
        assert_eq!(scheduler.run_due(4).unwrap(), None);
        assert_eq!(scheduler.run_due(5).unwrap(), Some(0));
        assert_eq!(scheduler.run_due(14).unwrap(), None);
        assert_eq!(scheduler.run_due(15).unwrap(), Some(0));
    }

    struct FlakyObjects {
        attempts: Mutex<u8>,
        failures_before_success: u8,
    }
    impl EvidenceObjectStore for FlakyObjects {
        fn put_object(&self, _key: &str, _ciphertext: Vec<u8>) -> Result<(), RelayError> {
            let mut attempts = self.attempts.lock().unwrap();
            *attempts = attempts.saturating_add(1);
            if *attempts <= self.failures_before_success {
                return Err(RelayError::new(
                    RelayErrorCode::ClientUnavailable,
                    "object store temporarily unavailable",
                ));
            }
            Ok(())
        }
        fn get_object(&self, _key: &str) -> Result<Option<Vec<u8>>, RelayError> {
            Ok(None)
        }
        fn delete_before(&self, _before_ms: u64) -> Result<u64, RelayError> {
            Ok(0)
        }
    }

    struct FlakyEncryptor {
        attempts: Mutex<u8>,
    }
    impl EvidenceEncryptor for FlakyEncryptor {
        fn encrypt(
            &self,
            _tenant: &str,
            _run: Option<&str>,
            plaintext: &[u8],
        ) -> Result<Vec<u8>, RelayError> {
            let mut attempts = self.attempts.lock().unwrap();
            *attempts = attempts.saturating_add(1);
            if *attempts == 1 {
                return Err(RelayError::new(RelayErrorCode::Timeout, "KMS timed out"));
            }
            Ok(plaintext.to_vec())
        }
        fn decrypt(
            &self,
            _tenant: &str,
            _run: Option<&str>,
            ciphertext: &[u8],
        ) -> Result<Vec<u8>, RelayError> {
            Ok(ciphertext.to_vec())
        }
    }

    #[test]
    fn deployment_adapters_retry_transient_store_and_kms_failures_only() {
        let objects = Arc::new(FlakyObjects {
            attempts: Mutex::new(0),
            failures_before_success: 2,
        });
        let retrying_objects = RetryingEvidenceObjectStore::new(
            objects.clone(),
            EvidenceRetryPolicy { max_attempts: 3 },
        );
        retrying_objects
            .put_object("idempotent-key", vec![1])
            .unwrap();
        assert_eq!(*objects.attempts.lock().unwrap(), 3);

        let kms = Arc::new(FlakyEncryptor {
            attempts: Mutex::new(0),
        });
        let retrying_kms =
            RetryingEvidenceEncryptor::new(kms.clone(), EvidenceRetryPolicy { max_attempts: 2 });
        assert_eq!(
            retrying_kms.encrypt("tenant", None, b"plaintext").unwrap(),
            b"plaintext"
        );
        assert_eq!(*kms.attempts.lock().unwrap(), 2);

        let non_retryable = RetryingEvidenceObjectStore::new(
            Arc::new(FlakyObjects {
                attempts: Mutex::new(0),
                failures_before_success: 1,
            }),
            EvidenceRetryPolicy { max_attempts: 1 },
        );
        assert_eq!(
            non_retryable.put_object("key", vec![]).unwrap_err().code,
            RelayErrorCode::ClientUnavailable
        );
    }

    struct DeploymentAuthorizer;
    impl DeploymentEvidenceAuthorizer for DeploymentAuthorizer {
        fn authorize(
            &self,
            actor_id: &str,
            action: EvidenceAccessAction,
            tenant_id: &str,
            test_run_id: Option<&str>,
        ) -> Result<(), RelayError> {
            if actor_id == "deployment-operator"
                && action == EvidenceAccessAction::Export
                && tenant_id == "tenant"
                && test_run_id == Some("run")
            {
                Ok(())
            } else {
                Err(RelayError::new(
                    RelayErrorCode::Unauthorized,
                    "deployment identity is not authorized for evidence scope",
                ))
            }
        }
    }

    #[derive(Default)]
    struct ImmutableAudits(Mutex<Vec<EvidenceAuditEvent>>);
    impl EvidenceAuditStore for ImmutableAudits {
        fn append(&self, event: EvidenceAuditEvent) -> Result<(), RelayError> {
            self.0.lock().unwrap().push(event);
            Ok(())
        }
    }

    #[test]
    fn deployment_identity_authorizes_export_and_persists_an_audit_event() {
        let objects = Arc::new(Objects::default());
        let store: Arc<dyn EvidenceStore> = Arc::new(ObjectStoreEvidenceStore::new(
            objects,
            Arc::new(PrefixEncryptor),
        ));
        store
            .put(EvidenceRecord {
                tenant_id: "tenant".into(),
                test_run_id: Some("run".into()),
                dispatch_id: "dispatch".into(),
                metadata_json: "{}".into(),
                body: None,
            })
            .unwrap();
        let audits = Arc::new(ImmutableAudits::default());
        let access =
            AuthorizedEvidenceStore::new(store, Arc::new(DeploymentAuthorizer), audits.clone());

        assert_eq!(
            access
                .access("deployment-operator", "tenant", Some("run"), "dispatch", 10)
                .unwrap_err()
                .code,
            RelayErrorCode::Unauthorized
        );
        assert!(access
            .export("deployment-operator", "tenant", Some("run"), "dispatch", 11)
            .unwrap()
            .is_some());
        assert_eq!(
            audits.0.lock().unwrap().as_slice(),
            &[EvidenceAuditEvent {
                at_ms: 11,
                actor_id: "deployment-operator".into(),
                action: "export".into(),
                tenant_id: "tenant".into(),
                test_run_id: Some("run".into()),
                dispatch_id: "dispatch".into(),
            }]
        );
    }
}
