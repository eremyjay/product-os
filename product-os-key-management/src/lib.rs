#![forbid(unsafe_code)]
#![deny(missing_docs)]
//! Scoped envelope encryption and pluggable provider middleware.

use aes_gcm::{
    aead::{Aead, KeyInit, Payload},
    Aes256Gcm, Nonce,
};
use async_trait::async_trait;
use base64::{engine::general_purpose::STANDARD, Engine};
use rand::{rngs::OsRng, RngCore};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use thiserror::Error;

/// Safe non-secret error classifications.
#[derive(Clone, Debug, Error, Eq, PartialEq)]
pub enum KeyManagementError {
    /// Caller lacks the required scope or action.
    #[error("unauthorized")]
    Unauthorized,
    /// Ciphertext or request failed validation.
    #[error("invalid request or ciphertext")]
    Invalid,
    /// Provider may recover on a later attempt.
    #[error("provider unavailable")]
    Unavailable,
    /// A provider circuit is open after consecutive transient failures.
    #[error("provider temporarily unavailable")]
    CircuitOpen,
    /// Tenant request quota has been exhausted.
    #[error("rate limited")]
    RateLimited,
    /// Root key or persisted keyring cannot be read safely.
    #[error("keyring unavailable")]
    KeyringUnavailable,
}
/// Result alias for key-management operations.
pub type Result<T> = std::result::Result<T, KeyManagementError>;
/// Supported key-management actions.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum KeyOperation {
    /// Encrypt plaintext.
    Encrypt,
    /// Decrypt an envelope.
    Decrypt,
    /// Create a new active wrapping-key version.
    Rotate,
    /// Move an envelope to the active wrapping-key version.
    Rewrap,
    /// Read non-secret key metadata.
    Status,
}
/// Authenticated context propagated across provider middleware.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RequestContext {
    /// Correlation ID.
    pub operation_id: String,
    /// Workload identity.
    pub workload_id: String,
    /// Tenant.
    pub tenant_id: String,
    /// Optional run.
    pub test_run_id: Option<String>,
    /// Encryption purpose.
    pub purpose: String,
    /// Deadline.
    pub deadline_ms: u64,
    /// Idempotency key.
    pub idempotency_key: String,
}
impl RequestContext {
    fn scope(&self) -> String {
        format!(
            "{}\0{}\0{}",
            self.tenant_id,
            self.test_run_id.as_deref().unwrap_or(""),
            self.purpose
        )
    }
    fn aad(&self) -> Vec<u8> {
        format!("product-os-km-v1\0{}", self.scope()).into_bytes()
    }
}
/// Versioned, scope-bound envelope ciphertext.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Envelope {
    /// Version.
    pub version: u8,
    /// Wrapping key version.
    pub key_version: u64,
    /// Base64 payload nonce.
    pub nonce: String,
    /// Base64 payload ciphertext.
    pub ciphertext: String,
    /// Base64 wrapped data key.
    pub wrapped_data_key: String,
    /// Base64 wrapping nonce.
    pub wrap_nonce: String,
}
/// Public non-secret scope-key status.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct KeyStatus {
    /// Active version.
    pub active_version: u64,
    /// Retained versions.
    pub versions: Vec<u64>,
}
/// Provider-neutral async key-management contract.
#[async_trait]
pub trait KeyManager: Send + Sync {
    /// Encrypts.
    async fn encrypt(&self, context: RequestContext, plaintext: Vec<u8>) -> Result<Envelope>;
    /// Decrypts.
    async fn decrypt(&self, context: RequestContext, envelope: Envelope) -> Result<Vec<u8>>;
    /// Rotates.
    async fn rotate(&self, context: RequestContext) -> Result<KeyStatus>;
    /// Rewraps.
    async fn rewrap(&self, context: RequestContext, envelope: Envelope) -> Result<Envelope>;
    /// Reads status.
    async fn status(&self, context: RequestContext) -> Result<KeyStatus>;
}
/// Middleware service call boundary for third-party providers.
#[async_trait]
pub trait KeyManagerService: Send + Sync {
    /// Executes a provider operation.
    async fn call(
        &self,
        operation: KeyOperation,
        context: RequestContext,
        envelope: Option<Envelope>,
        plaintext: Option<Vec<u8>>,
    ) -> Result<KeyResponse>;
}
/// Provider operation response.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum KeyResponse {
    /// Ciphertext response.
    Envelope(Envelope),
    /// Plaintext response.
    Plaintext(Vec<u8>),
    /// Status response.
    Status(KeyStatus),
}
/// Composable provider middleware layer.
pub trait KeyManagerLayer: Send + Sync {
    /// Wraps an inner service.
    fn layer(&self, inner: Arc<dyn KeyManagerService>) -> Arc<dyn KeyManagerService>;
}
struct Base(Arc<dyn KeyManager>);
#[async_trait]
impl KeyManagerService for Base {
    async fn call(
        &self,
        op: KeyOperation,
        ctx: RequestContext,
        env: Option<Envelope>,
        text: Option<Vec<u8>>,
    ) -> Result<KeyResponse> {
        match op {
            KeyOperation::Encrypt => Ok(KeyResponse::Envelope(
                self.0
                    .encrypt(ctx, text.ok_or(KeyManagementError::Invalid)?)
                    .await?,
            )),
            KeyOperation::Decrypt => Ok(KeyResponse::Plaintext(
                self.0
                    .decrypt(ctx, env.ok_or(KeyManagementError::Invalid)?)
                    .await?,
            )),
            KeyOperation::Rotate => Ok(KeyResponse::Status(self.0.rotate(ctx).await?)),
            KeyOperation::Rewrap => Ok(KeyResponse::Envelope(
                self.0
                    .rewrap(ctx, env.ok_or(KeyManagementError::Invalid)?)
                    .await?,
            )),
            KeyOperation::Status => Ok(KeyResponse::Status(self.0.status(ctx).await?)),
        }
    }
}
/// Creates a provider pipeline; layers are applied in caller-supplied order.
pub fn pipeline(
    manager: Arc<dyn KeyManager>,
    layers: impl IntoIterator<Item = Arc<dyn KeyManagerLayer>>,
) -> Arc<dyn KeyManagerService> {
    layers
        .into_iter()
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .fold(
            Arc::new(Base(manager)) as Arc<dyn KeyManagerService>,
            |inner, layer| layer.layer(inner),
        )
}
/// Credential source used by provider adapters. Implementations must never expose credentials.
pub trait CredentialRefresher: Send + Sync {
    /// Ensures a usable provider credential exists, refreshing it when needed.
    fn refresh_if_needed(&self) -> Result<()>;
}
/// Refreshes provider credentials immediately before an operation.
pub struct CredentialRefreshLayer(pub Arc<dyn CredentialRefresher>);
impl KeyManagerLayer for CredentialRefreshLayer {
    fn layer(&self, inner: Arc<dyn KeyManagerService>) -> Arc<dyn KeyManagerService> {
        Arc::new(CredentialRefresh(self.0.clone(), inner))
    }
}
struct CredentialRefresh(Arc<dyn CredentialRefresher>, Arc<dyn KeyManagerService>);
#[async_trait]
impl KeyManagerService for CredentialRefresh {
    async fn call(
        &self,
        op: KeyOperation,
        ctx: RequestContext,
        env: Option<Envelope>,
        text: Option<Vec<u8>>,
    ) -> Result<KeyResponse> {
        self.0.refresh_if_needed()?;
        self.1.call(op, ctx, env, text).await
    }
}
/// Circuit-breaker settings. `failure_threshold` and `open_for` are bounded to safe minimums.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CircuitBreakerConfig {
    /// Consecutive unavailable responses that open the circuit.
    pub failure_threshold: u32,
    /// Period before one probe request may pass through.
    pub open_for: Duration,
}
impl Default for CircuitBreakerConfig {
    fn default() -> Self {
        Self {
            failure_threshold: 5,
            open_for: Duration::from_secs(30),
        }
    }
}
/// Rejects calls while a provider is known unhealthy and allows a single recovery probe.
pub struct CircuitBreakerLayer {
    /// Settings for this layer.
    pub config: CircuitBreakerConfig,
}
impl KeyManagerLayer for CircuitBreakerLayer {
    fn layer(&self, inner: Arc<dyn KeyManagerService>) -> Arc<dyn KeyManagerService> {
        Arc::new(CircuitBreaker {
            config: self.config,
            state: Mutex::new(CircuitState::default()),
            inner,
        })
    }
}
#[derive(Default)]
struct CircuitState {
    failures: u32,
    opened_at: Option<Instant>,
    probing: bool,
    generation: u64,
}
struct CircuitBreaker {
    config: CircuitBreakerConfig,
    state: Mutex<CircuitState>,
    inner: Arc<dyn KeyManagerService>,
}
struct CircuitProbe<'a> {
    state: &'a Mutex<CircuitState>,
    generation: u64,
}
impl Drop for CircuitProbe<'_> {
    fn drop(&mut self) {
        if let Ok(mut state) = self.state.lock() {
            if state.generation == self.generation {
                state.probing = false;
            }
        }
    }
}
#[async_trait]
impl KeyManagerService for CircuitBreaker {
    async fn call(
        &self,
        op: KeyOperation,
        ctx: RequestContext,
        env: Option<Envelope>,
        text: Option<Vec<u8>>,
    ) -> Result<KeyResponse> {
        let (generation, probing) = {
            let mut state = self
                .state
                .lock()
                .map_err(|_| KeyManagementError::Unavailable)?;
            if let Some(opened) = state.opened_at {
                if opened.elapsed() < self.config.open_for.max(Duration::from_millis(1))
                    || state.probing
                {
                    return Err(KeyManagementError::CircuitOpen);
                }
                state.probing = true;
            }
            (state.generation, state.probing)
        };
        // Dropping a cancelled future must release the recovery probe.
        let probe = probing.then(|| CircuitProbe {
            state: &self.state,
            generation,
        });
        let result = self.inner.call(op, ctx, env, text).await;
        let mut state = self
            .state
            .lock()
            .map_err(|_| KeyManagementError::Unavailable)?;
        // Requests started before the circuit opened cannot close a newer circuit.
        if state.generation == generation {
            state.probing = false;
            if matches!(result, Err(KeyManagementError::Unavailable)) {
                state.failures = state.failures.saturating_add(1);
                if state.failures >= self.config.failure_threshold.max(1) {
                    state.opened_at = Some(Instant::now());
                    state.generation = state.generation.wrapping_add(1);
                }
            } else {
                state.failures = 0;
                if state.opened_at.take().is_some() {
                    state.generation = state.generation.wrapping_add(1);
                }
            }
        }
        drop(state);
        drop(probe);
        result
    }
}
/// Per-tenant fixed-window quota settings.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TenantRateLimit {
    /// Requests permitted during a window.
    pub requests: u32,
    /// Window duration.
    pub window: Duration,
}
/// Enforces independent per-tenant operation quotas without retaining request data.
pub struct TenantRateLimitLayer {
    /// Quota applied to every tenant.
    pub limit: TenantRateLimit,
}
impl KeyManagerLayer for TenantRateLimitLayer {
    fn layer(&self, inner: Arc<dyn KeyManagerService>) -> Arc<dyn KeyManagerService> {
        Arc::new(TenantRateLimiter {
            limit: self.limit,
            buckets: Mutex::new(BTreeMap::new()),
            inner,
        })
    }
}
struct TenantRateLimiter {
    limit: TenantRateLimit,
    buckets: Mutex<BTreeMap<String, (u64, u32)>>,
    inner: Arc<dyn KeyManagerService>,
}
#[async_trait]
impl KeyManagerService for TenantRateLimiter {
    async fn call(
        &self,
        op: KeyOperation,
        ctx: RequestContext,
        env: Option<Envelope>,
        text: Option<Vec<u8>>,
    ) -> Result<KeyResponse> {
        let window_ms = self.limit.window.as_millis().max(1) as u64;
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|_| KeyManagementError::Unavailable)?
            .as_millis() as u64;
        let period = now / window_ms;
        {
            let mut buckets = self
                .buckets
                .lock()
                .map_err(|_| KeyManagementError::Unavailable)?;
            let entry = buckets.entry(ctx.tenant_id.clone()).or_insert((period, 0));
            if entry.0 != period {
                *entry = (period, 0);
            }
            if entry.1 >= self.limit.requests.max(1) {
                return Err(KeyManagementError::RateLimited);
            }
            entry.1 += 1;
        }
        self.inner.call(op, ctx, env, text).await
    }
}
/// Redacted metric point emitted after every provider call.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MetricEvent {
    /// Operation.
    pub operation: KeyOperation,
    /// Outcome class only.
    pub result: &'static str,
    /// Call latency.
    pub elapsed: Duration,
}
/// Metrics export boundary. Labels must not include secrets or unapproved identities.
pub trait MetricsSink: Send + Sync {
    /// Emits an aggregate-safe event.
    fn record(&self, event: MetricEvent);
}
/// Emits provider operation metrics.
pub struct MetricsLayer(pub Arc<dyn MetricsSink>);
impl KeyManagerLayer for MetricsLayer {
    fn layer(&self, inner: Arc<dyn KeyManagerService>) -> Arc<dyn KeyManagerService> {
        Arc::new(Metrics(self.0.clone(), inner))
    }
}
struct Metrics(Arc<dyn MetricsSink>, Arc<dyn KeyManagerService>);
#[async_trait]
impl KeyManagerService for Metrics {
    async fn call(
        &self,
        op: KeyOperation,
        ctx: RequestContext,
        env: Option<Envelope>,
        text: Option<Vec<u8>>,
    ) -> Result<KeyResponse> {
        let start = Instant::now();
        let result = self.1.call(op, ctx, env, text).await;
        self.0.record(MetricEvent {
            operation: op,
            result: match &result {
                Ok(_) => "ok",
                Err(KeyManagementError::Unauthorized) => "unauthorized",
                Err(KeyManagementError::RateLimited) => "rate_limited",
                Err(_) => "error",
            },
            elapsed: start.elapsed(),
        });
        result
    }
}
/// Authorization middleware callback.
pub trait Authorizer: Send + Sync {
    /// Authorizes the exact operation and context.
    fn authorize(&self, op: KeyOperation, context: &RequestContext) -> Result<()>;
}
/// Provider authorization middleware.
pub struct AuthorizationLayer(pub Arc<dyn Authorizer>);
impl KeyManagerLayer for AuthorizationLayer {
    fn layer(&self, inner: Arc<dyn KeyManagerService>) -> Arc<dyn KeyManagerService> {
        Arc::new(Authorization(self.0.clone(), inner))
    }
}
struct Authorization(Arc<dyn Authorizer>, Arc<dyn KeyManagerService>);
#[async_trait]
impl KeyManagerService for Authorization {
    async fn call(
        &self,
        op: KeyOperation,
        ctx: RequestContext,
        env: Option<Envelope>,
        text: Option<Vec<u8>>,
    ) -> Result<KeyResponse> {
        self.0.authorize(op, &ctx)?;
        self.1.call(op, ctx, env, text).await
    }
}
/// Bounded retry middleware for unavailable providers. Rotation is never retried.
pub struct RetryLayer {
    /// Maximum total attempts.
    pub attempts: u8,
}
impl KeyManagerLayer for RetryLayer {
    fn layer(&self, inner: Arc<dyn KeyManagerService>) -> Arc<dyn KeyManagerService> {
        Arc::new(Retry(self.attempts.max(1), inner))
    }
}
struct Retry(u8, Arc<dyn KeyManagerService>);
#[async_trait]
impl KeyManagerService for Retry {
    async fn call(
        &self,
        op: KeyOperation,
        ctx: RequestContext,
        env: Option<Envelope>,
        text: Option<Vec<u8>>,
    ) -> Result<KeyResponse> {
        // A provider can commit a rotation before its response is lost.
        let attempts = if op == KeyOperation::Rotate {
            1
        } else {
            self.0
        };
        for count in 0..attempts {
            match self
                .1
                .call(op, ctx.clone(), env.clone(), text.clone())
                .await
            {
                Ok(value) => return Ok(value),
                Err(KeyManagementError::Unavailable) if count + 1 < attempts => continue,
                Err(error) => return Err(error),
            }
        }
        Err(KeyManagementError::Unavailable)
    }
}
/// Redacted audit record that excludes all secret material.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AuditEvent {
    /// Workload.
    pub workload_id: String,
    /// Action.
    pub operation: KeyOperation,
    /// Tenant.
    pub tenant_id: String,
    /// Outcome.
    pub succeeded: bool,
}
/// Append-only audit boundary.
pub trait AuditSink: Send + Sync {
    /// Records a redacted event.
    fn append(&self, event: AuditEvent) -> Result<()>;
}
/// Audit middleware.
pub struct AuditLayer(pub Arc<dyn AuditSink>);
impl KeyManagerLayer for AuditLayer {
    fn layer(&self, inner: Arc<dyn KeyManagerService>) -> Arc<dyn KeyManagerService> {
        Arc::new(Audit(self.0.clone(), inner))
    }
}
struct Audit(Arc<dyn AuditSink>, Arc<dyn KeyManagerService>);
#[async_trait]
impl KeyManagerService for Audit {
    async fn call(
        &self,
        op: KeyOperation,
        ctx: RequestContext,
        env: Option<Envelope>,
        text: Option<Vec<u8>>,
    ) -> Result<KeyResponse> {
        let result = self.1.call(op, ctx.clone(), env, text).await;
        self.0.append(AuditEvent {
            workload_id: ctx.workload_id,
            operation: op,
            tenant_id: ctx.tenant_id,
            succeeded: result.is_ok(),
        })?;
        result
    }
}
/// Extension point used by maintained credential, circuit-breaker, rate-limit, and metrics layers.
pub type ProviderMiddleware = Arc<dyn KeyManagerLayer>;

#[derive(Clone, Serialize, Deserialize)]
struct State {
    scopes: BTreeMap<String, Scope>,
}
#[derive(Clone, Serialize, Deserialize)]
struct Scope {
    active: u64,
    keys: BTreeMap<u64, String>,
}
/// Single-writer self-hosted provider using an encrypted file keyring.
pub struct FileKeyManager {
    root: zeroize::Zeroizing<[u8; 32]>,
    file: PathBuf,
    state: Mutex<State>,
}
impl FileKeyManager {
    /// Opens using exactly 32 root-key bytes from a mounted file.
    pub fn open(root_file: impl AsRef<Path>, keyring_file: impl Into<PathBuf>) -> Result<Self> {
        let root_file = root_file.as_ref();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let metadata =
                fs::metadata(root_file).map_err(|_| KeyManagementError::KeyringUnavailable)?;
            if !metadata.is_file() || metadata.permissions().mode() & 0o077 != 0 {
                return Err(KeyManagementError::KeyringUnavailable);
            }
        }
        let raw = zeroize::Zeroizing::new(
            fs::read(root_file).map_err(|_| KeyManagementError::KeyringUnavailable)?,
        );
        let root = raw
            .as_slice()
            .try_into()
            .map_err(|_| KeyManagementError::KeyringUnavailable)?;
        Self::open_with_root(root, keyring_file)
    }

    /// Opens a keyring using a root key supplied by a trusted key-unwrapping provider.
    pub fn open_with_root(root: [u8; 32], keyring_file: impl Into<PathBuf>) -> Result<Self> {
        let root = zeroize::Zeroizing::new(root);
        let file = keyring_file.into();
        let state = if file.exists() {
            load(
                &root,
                &fs::read(&file).map_err(|_| KeyManagementError::KeyringUnavailable)?,
            )?
        } else {
            State {
                scopes: BTreeMap::new(),
            }
        };
        Ok(Self {
            root,
            file,
            state: Mutex::new(state),
        })
    }
    fn persist(&self, state: &State) -> Result<()> {
        use std::{fs::OpenOptions, io::Write};
        let mut name = self
            .file
            .file_name()
            .ok_or(KeyManagementError::KeyringUnavailable)?
            .to_os_string();
        name.push(format!(".tmp-{:016x}", OsRng.next_u64()));
        let temporary = self.file.with_file_name(name);
        let bytes = save(&self.root, state)?;
        let mut options = OpenOptions::new();
        options.create_new(true).write(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut output = options
            .open(&temporary)
            .map_err(|_| KeyManagementError::KeyringUnavailable)?;
        let result = output
            .write_all(&bytes)
            .and_then(|_| output.sync_all())
            .and_then(|_| fs::rename(&temporary, &self.file));
        if result.is_err() {
            let _ = fs::remove_file(&temporary);
        }
        result.map_err(|_| KeyManagementError::KeyringUnavailable)
    }
    fn commit(&self, state: &mut State, next: State) -> Result<()> {
        self.persist(&next)?;
        // The renamed file is already visible, even if directory sync fails.
        *state = next;
        #[cfg(unix)]
        {
            let parent = self
                .file
                .parent()
                .filter(|path| !path.as_os_str().is_empty())
                .unwrap_or_else(|| Path::new("."));
            fs::File::open(parent)
                .and_then(|directory| directory.sync_all())
                .map_err(|_| KeyManagementError::KeyringUnavailable)?;
        }
        Ok(())
    }
    fn active(&self, state: &mut State, scope: &str) -> Result<(u64, [u8; 32])> {
        if !state.scopes.contains_key(scope) {
            let mut key = [0; 32];
            OsRng.fill_bytes(&mut key);
            let mut keys = BTreeMap::new();
            keys.insert(1, wrap(&self.root, &key)?);
            state.scopes.insert(scope.into(), Scope { active: 1, keys });
        }
        let entry = state
            .scopes
            .get(scope)
            .ok_or(KeyManagementError::KeyringUnavailable)?;
        Ok((
            entry.active,
            unwrap(
                &self.root,
                entry
                    .keys
                    .get(&entry.active)
                    .ok_or(KeyManagementError::KeyringUnavailable)?,
            )?,
        ))
    }
}
#[async_trait]
impl KeyManager for FileKeyManager {
    async fn encrypt(&self, ctx: RequestContext, text: Vec<u8>) -> Result<Envelope> {
        let mut state = self
            .state
            .lock()
            .map_err(|_| KeyManagementError::Unavailable)?;
        let scope = ctx.scope();
        let (version, kek) = if state.scopes.contains_key(&scope) {
            self.active(&mut state, &scope)?
        } else {
            let mut next = state.clone();
            let active = self.active(&mut next, &scope)?;
            self.commit(&mut state, next)?;
            active
        };
        let mut dek = [0; 32];
        OsRng.fill_bytes(&mut dek);
        let (nonce, ciphertext) = seal(&dek, &ctx.aad(), &text)?;
        let (wrap_nonce, wrapped_data_key) = seal(&kek, &ctx.aad(), &dek)?;
        Ok(Envelope {
            version: 1,
            key_version: version,
            nonce: STANDARD.encode(nonce),
            ciphertext: STANDARD.encode(ciphertext),
            wrapped_data_key: STANDARD.encode(wrapped_data_key),
            wrap_nonce: STANDARD.encode(wrap_nonce),
        })
    }
    async fn decrypt(&self, ctx: RequestContext, env: Envelope) -> Result<Vec<u8>> {
        if env.version != 1 {
            return Err(KeyManagementError::Invalid);
        }
        let state = self
            .state
            .lock()
            .map_err(|_| KeyManagementError::Unavailable)?;
        let scope = state
            .scopes
            .get(&ctx.scope())
            .ok_or(KeyManagementError::Invalid)?;
        let kek = unwrap(
            &self.root,
            scope
                .keys
                .get(&env.key_version)
                .ok_or(KeyManagementError::Invalid)?,
        )?;
        let dek = open(
            &kek,
            &ctx.aad(),
            &decode(&env.wrap_nonce)?,
            &decode(&env.wrapped_data_key)?,
        )?;
        let dek = dek
            .as_slice()
            .try_into()
            .map_err(|_| KeyManagementError::Invalid)?;
        open(
            &dek,
            &ctx.aad(),
            &decode(&env.nonce)?,
            &decode(&env.ciphertext)?,
        )
    }
    async fn rotate(&self, ctx: RequestContext) -> Result<KeyStatus> {
        let mut state = self
            .state
            .lock()
            .map_err(|_| KeyManagementError::Unavailable)?;
        let scope = ctx.scope();
        let mut next_state = state.clone();
        let _ = self.active(&mut next_state, &scope)?;
        let entry = next_state
            .scopes
            .get_mut(&scope)
            .ok_or(KeyManagementError::KeyringUnavailable)?;
        let next = entry
            .active
            .checked_add(1)
            .ok_or(KeyManagementError::KeyringUnavailable)?;
        let mut key = [0; 32];
        OsRng.fill_bytes(&mut key);
        entry.keys.insert(next, wrap(&self.root, &key)?);
        entry.active = next;
        let result = status(entry);
        self.commit(&mut state, next_state)?;
        Ok(result)
    }
    async fn rewrap(&self, ctx: RequestContext, env: Envelope) -> Result<Envelope> {
        let text = self.decrypt(ctx.clone(), env).await?;
        self.encrypt(ctx, text).await
    }
    async fn status(&self, ctx: RequestContext) -> Result<KeyStatus> {
        let state = self
            .state
            .lock()
            .map_err(|_| KeyManagementError::Unavailable)?;
        state
            .scopes
            .get(&ctx.scope())
            .map(status)
            .ok_or(KeyManagementError::Invalid)
    }
}
fn status(scope: &Scope) -> KeyStatus {
    KeyStatus {
        active_version: scope.active,
        versions: scope.keys.keys().copied().collect(),
    }
}
fn decode(value: &str) -> Result<Vec<u8>> {
    STANDARD
        .decode(value)
        .map_err(|_| KeyManagementError::Invalid)
}
fn crypto(key: &[u8; 32]) -> Aes256Gcm {
    Aes256Gcm::new_from_slice(key).expect("fixed AES key")
}
fn seal(key: &[u8; 32], aad: &[u8], text: &[u8]) -> Result<(Vec<u8>, Vec<u8>)> {
    let mut nonce = [0; 12];
    OsRng.fill_bytes(&mut nonce);
    Ok((
        nonce.to_vec(),
        crypto(key)
            .encrypt(Nonce::from_slice(&nonce), Payload { msg: text, aad })
            .map_err(|_| KeyManagementError::Invalid)?,
    ))
}
fn open(key: &[u8; 32], aad: &[u8], nonce: &[u8], text: &[u8]) -> Result<Vec<u8>> {
    if nonce.len() != 12 {
        return Err(KeyManagementError::Invalid);
    }
    crypto(key)
        .decrypt(Nonce::from_slice(nonce), Payload { msg: text, aad })
        .map_err(|_| KeyManagementError::Invalid)
}
fn wrap(root: &[u8; 32], key: &[u8; 32]) -> Result<String> {
    let (nonce, text) = seal(root, b"product-os-keyring-v1", key)?;
    Ok(format!(
        "{}.{}",
        STANDARD.encode(nonce),
        STANDARD.encode(text)
    ))
}
fn unwrap(root: &[u8; 32], value: &str) -> Result<[u8; 32]> {
    let (nonce, text) = value
        .split_once('.')
        .ok_or(KeyManagementError::KeyringUnavailable)?;
    open(
        root,
        b"product-os-keyring-v1",
        &decode(nonce)?,
        &decode(text)?,
    )?
    .as_slice()
    .try_into()
    .map_err(|_| KeyManagementError::KeyringUnavailable)
}
fn save(root: &[u8; 32], state: &State) -> Result<Vec<u8>> {
    let json = serde_json::to_vec(state).map_err(|_| KeyManagementError::KeyringUnavailable)?;
    let (nonce, text) = seal(root, b"product-os-keyring-state-v1", &json)?;
    Ok(format!("{}.{}", STANDARD.encode(nonce), STANDARD.encode(text)).into_bytes())
}
fn load(root: &[u8; 32], bytes: &[u8]) -> Result<State> {
    let value = std::str::from_utf8(bytes).map_err(|_| KeyManagementError::KeyringUnavailable)?;
    let (nonce, text) = value
        .split_once('.')
        .ok_or(KeyManagementError::KeyringUnavailable)?;
    serde_json::from_slice(&open(
        root,
        b"product-os-keyring-state-v1",
        &decode(nonce)?,
        &decode(text)?,
    )?)
    .map_err(|_| KeyManagementError::KeyringUnavailable)
}

/// Reusable provider conformance checks for adapter crates.
pub mod conformance {
    use super::*;
    /// Runs the provider-neutral encryption, isolation, rotation, rewrap, and tamper checks.
    ///
    /// `other_scope` must differ in tenant, run, or purpose from `context`.
    pub async fn verify(
        manager: &dyn KeyManager,
        context: RequestContext,
        other_scope: RequestContext,
    ) -> Result<()> {
        let plaintext = b"product-os provider conformance".to_vec();
        let envelope = manager.encrypt(context.clone(), plaintext.clone()).await?;
        if manager.decrypt(context.clone(), envelope.clone()).await? != plaintext {
            return Err(KeyManagementError::Invalid);
        }
        if manager.decrypt(other_scope, envelope.clone()).await.is_ok() {
            return Err(KeyManagementError::Invalid);
        }
        let mut tampered = envelope.clone();
        tampered.ciphertext.push('A');
        if manager.decrypt(context.clone(), tampered).await.is_ok() {
            return Err(KeyManagementError::Invalid);
        }
        let before = manager.status(context.clone()).await?.active_version;
        let after = manager.rotate(context.clone()).await?.active_version;
        if after <= before || manager.decrypt(context.clone(), envelope.clone()).await? != plaintext
        {
            return Err(KeyManagementError::Invalid);
        }
        let rewrapped = manager.rewrap(context.clone(), envelope).await?;
        if rewrapped.key_version != after || manager.decrypt(context, rewrapped).await? != plaintext
        {
            return Err(KeyManagementError::Invalid);
        }
        Ok(())
    }
}

/// Relay evidence adapter for this crate's scoped envelope encryption.
#[cfg(feature = "relay")]
pub mod relay {
    use super::*;
    use product_os_relay::{evidence::EvidenceEncryptor, RelayError, RelayErrorCode};

    /// Bridges relay's synchronous evidence boundary to a key manager without exposing key data.
    pub struct RelayEvidenceEncryptor {
        manager: Arc<dyn KeyManager>,
        workload_id: String,
        purpose: String,
    }
    impl RelayEvidenceEncryptor {
        /// Creates an adapter with a stable workload identity and evidence purpose.
        #[must_use]
        pub fn new(
            manager: Arc<dyn KeyManager>,
            workload_id: impl Into<String>,
            purpose: impl Into<String>,
        ) -> Self {
            Self {
                manager,
                workload_id: workload_id.into(),
                purpose: purpose.into(),
            }
        }
        fn context(&self, tenant_id: &str, test_run_id: Option<&str>) -> RequestContext {
            RequestContext {
                operation_id: "relay-evidence".into(),
                workload_id: self.workload_id.clone(),
                tenant_id: tenant_id.into(),
                test_run_id: test_run_id.map(str::to_owned),
                purpose: self.purpose.clone(),
                deadline_ms: u64::MAX,
                idempotency_key: "relay-evidence".into(),
            }
        }
        fn execute<T: Send + 'static>(
            &self,
            action: impl FnOnce(
                    Arc<dyn KeyManager>,
                )
                    -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<T>> + Send>>
                + Send
                + 'static,
        ) -> Result<T> {
            let manager = self.manager.clone();
            std::thread::spawn(move || {
                tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .map_err(|_| KeyManagementError::Unavailable)?
                    .block_on(action(manager))
            })
            .join()
            .map_err(|_| KeyManagementError::Unavailable)?
        }
        fn relay_error(error: KeyManagementError) -> RelayError {
            RelayError::new(
                match error {
                    KeyManagementError::Unauthorized => RelayErrorCode::Unauthorized,
                    KeyManagementError::Invalid => RelayErrorCode::InvalidMessage,
                    KeyManagementError::RateLimited => RelayErrorCode::QuotaExceeded,
                    _ => RelayErrorCode::ClientUnavailable,
                },
                "evidence encryption unavailable",
            )
        }
    }
    impl EvidenceEncryptor for RelayEvidenceEncryptor {
        fn encrypt(
            &self,
            tenant_id: &str,
            test_run_id: Option<&str>,
            plaintext: &[u8],
        ) -> std::result::Result<Vec<u8>, RelayError> {
            let ctx = self.context(tenant_id, test_run_id);
            let plaintext = plaintext.to_vec();
            self.execute(move |manager| {
                Box::pin(async move {
                    serde_json::to_vec(&manager.encrypt(ctx, plaintext).await?)
                        .map_err(|_| KeyManagementError::Invalid)
                })
            })
            .map_err(Self::relay_error)
        }
        fn decrypt(
            &self,
            tenant_id: &str,
            test_run_id: Option<&str>,
            ciphertext: &[u8],
        ) -> std::result::Result<Vec<u8>, RelayError> {
            let ctx = self.context(tenant_id, test_run_id);
            let envelope = serde_json::from_slice(ciphertext).map_err(|_| {
                RelayError::new(RelayErrorCode::InvalidMessage, "invalid encrypted evidence")
            })?;
            self.execute(move |manager| {
                Box::pin(async move { manager.decrypt(ctx, envelope).await })
            })
            .map_err(Self::relay_error)
        }
    }
}

/// HTTPS JSON service support, including JWT/JWKS authentication.
#[cfg(feature = "service")]
pub mod service {
    use super::*;
    use axum::{
        extract::{Extension, State as AxumState},
        http::{header, HeaderMap, StatusCode},
        response::IntoResponse,
        routing::post,
        Json, Router,
    };
    use product_os_request::{Method, ProductOSClient, ProductOSRequestClient, ProductOSRequester};
    use serde_json::Value;
    use std::time::Duration;

    /// Marker inserted by the TLS listener only after a successful TLS handshake.
    /// It has no public constructor so a plain HTTP router cannot accidentally enable KMS routes.
    #[derive(Clone, Debug)]
    pub struct VerifiedTls(());
    impl VerifiedTls {
        /// Creates the marker for a listener that has completed TLS verification.
        #[must_use]
        pub fn from_tls_listener() -> Self {
            Self(())
        }
    }
    /// JSON request fields supplied alongside an authenticated bearer token.
    #[derive(Clone, Debug, Deserialize)]
    pub struct EncryptRequest {
        /// Base64 plaintext.
        pub plaintext: String,
        /// Encryption purpose.
        pub purpose: String,
        /// Optional run.
        pub test_run_id: Option<String>,
        /// Idempotency key.
        pub idempotency_key: String,
    }
    /// JSON ciphertext request.
    #[derive(Clone, Debug, Deserialize)]
    pub struct EnvelopeRequest {
        /// Encryption purpose.
        pub purpose: String,
        /// Optional run.
        pub test_run_id: Option<String>,
        /// Idempotency key.
        pub idempotency_key: String,
        /// Envelope.
        pub envelope: Envelope,
    }
    /// JSON response for encryption or rewrapping.
    #[derive(Clone, Debug, Serialize)]
    pub struct EnvelopeResponse {
        /// Envelope.
        pub envelope: Envelope,
    }
    /// JSON response for decryption.
    #[derive(Clone, Debug, Serialize)]
    pub struct DecryptResponse {
        /// Base64 plaintext.
        pub plaintext: String,
    }
    /// JSON response for metadata-changing operations.
    #[derive(Clone, Debug, Serialize)]
    pub struct StatusResponse {
        /// Non-secret status.
        pub status: KeyStatus,
    }
    /// Required JWT claims. Action is checked against the endpoint operation.
    #[derive(Clone, Debug, Deserialize)]
    pub struct Claims {
        /// Subject/workload ID.
        pub sub: String,
        /// Tenant ID.
        pub tenant_id: String,
        /// Permitted KMS actions.
        pub actions: Vec<KeyOperation>,
        /// Optional issuer, validated by `JwtAuthenticator`.
        pub iss: Option<String>,
        /// Optional audience, validated by `JwtAuthenticator`.
        pub aud: Option<Value>,
        /// Standard expiration.
        pub exp: Option<u64>,
    }
    /// Source of JWT verification keys.
    #[derive(Clone, Debug)]
    pub enum JwksSource {
        /// A mounted local JWKS JSON file.
        StaticFile(PathBuf),
        /// HTTPS URL periodically refreshed with stale-cache fallback.
        Url(String),
    }
    /// JWT verifier configuration.
    #[derive(Clone, Debug)]
    pub struct JwtConfig {
        /// Expected issuer.
        pub issuer: String,
        /// Expected audience.
        pub audience: String,
        /// Key source.
        pub source: JwksSource,
        /// Refresh interval for URL source.
        pub refresh_every: Duration,
    }
    /// JWT authenticator with a bounded in-memory JWKS cache.
    #[derive(Clone, Debug, Deserialize)]
    struct MlDsaJwkSet {
        keys: Vec<MlDsaJwk>,
    }
    #[derive(Clone, Debug, Deserialize)]
    struct MlDsaJwk {
        kid: String,
        kty: String,
        alg: String,
        x: String,
    }
    /// Validates JWTs against configured signing keys.
    pub struct JwtAuthenticator {
        config: JwtConfig,
        client: ProductOSRequestClient,
        cache: tokio::sync::Mutex<Option<(Instant, MlDsaJwkSet)>>,
    }
    impl JwtAuthenticator {
        /// Creates an authenticator and validates static JWKS input on first request.
        #[must_use]
        pub fn new(config: JwtConfig) -> Self {
            let mut requester = ProductOSRequester::new();
            requester.use_webpki_roots(true);
            requester.set_timeout(30_000);
            requester.set_connect_timeout(10_000);
            let mut client = ProductOSRequestClient::new();
            let _ = client.try_build(&requester);
            Self {
                config,
                client,
                cache: tokio::sync::Mutex::new(None),
            }
        }
        async fn keys(&self) -> Result<MlDsaJwkSet> {
            let mut cache = self.cache.lock().await;
            let fresh = cache.as_ref().is_some_and(|(at, _)| {
                at.elapsed() < self.config.refresh_every.max(Duration::from_secs(1))
            });
            if fresh {
                return Ok(cache.as_ref().expect("checked").1.clone());
            }
            let loaded = match &self.config.source {
                JwksSource::StaticFile(path) => fs::read(path)
                    .ok()
                    .and_then(|v| serde_json::from_slice::<MlDsaJwkSet>(&v).ok()),
                JwksSource::Url(url) if url.starts_with("https://") => {
                    match self.client.request_simple(Method::GET, url).await {
                        Ok(response) if (200..300).contains(&response.status_code()) => self
                            .client
                            .json(response)
                            .await
                            .ok()
                            .and_then(|value| serde_json::from_value(value).ok()),
                        _ => None,
                    }
                }
                JwksSource::Url(_) => None,
            };
            if let Some(keys) = loaded {
                *cache = Some((Instant::now(), keys.clone()));
                return Ok(keys);
            }
            cache
                .as_ref()
                .map(|(_, keys)| keys.clone())
                .ok_or(KeyManagementError::Unavailable)
        }
        /// Validates a bearer JWT and returns only authenticated identity claims.
        pub async fn authenticate(&self, bearer: &str) -> Result<Claims> {
            let token = bearer
                .strip_prefix("Bearer ")
                .ok_or(KeyManagementError::Unauthorized)?;
            let kid = product_os_security::quantum_jwt::key_id(token)
                .map_err(|_| KeyManagementError::Unauthorized)?
                .ok_or(KeyManagementError::Unauthorized)?;
            let keys = self.keys().await?;
            let jwk = keys
                .keys
                .iter()
                .find(|key| key.kid == kid)
                .ok_or(KeyManagementError::Unauthorized)?;
            if jwk.kty != "ML-DSA" || jwk.alg != "ML-DSA-65" {
                return Err(KeyManagementError::Unauthorized);
            }
            let public_key = product_os_security::try_base64_decode(&jwk.x)
                .map_err(|_| KeyManagementError::Unauthorized)?;
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_err(|_| KeyManagementError::Unauthorized)?
                .as_secs() as i64;
            let claims: Claims =
                product_os_security::quantum_jwt::verify(token, &public_key, Some(&kid), now)
                    .map_err(|_| KeyManagementError::Unauthorized)?;
            if claims
                .iss
                .as_deref()
                .is_some_and(|issuer| issuer != self.config.issuer)
            {
                return Err(KeyManagementError::Unauthorized);
            }
            let audience_matches = claims.aud.as_ref().is_some_and(|aud| {
                aud.as_str() == Some(self.config.audience.as_str())
                    || aud.as_array().is_some_and(|items| {
                        items
                            .iter()
                            .any(|item| item.as_str() == Some(self.config.audience.as_str()))
                    })
            });
            if !audience_matches {
                return Err(KeyManagementError::Unauthorized);
            }
            Ok(claims)
        }
    }
    #[derive(Clone)]
    struct ServiceState {
        service: Arc<dyn KeyManagerService>,
        auth: Arc<JwtAuthenticator>,
    }
    /// Builds routes intended exclusively for a TLS listener. The listener must insert `VerifiedTls`.
    pub fn https_router(
        service: Arc<dyn KeyManagerService>,
        auth: Arc<JwtAuthenticator>,
    ) -> Router {
        Router::new()
            .route("/v1/encrypt", post(encrypt))
            .route("/v1/decrypt", post(decrypt))
            .route("/v1/rotate", post(rotate))
            .route("/v1/rewrap", post(rewrap))
            .route("/v1/status", post(status))
            .with_state(ServiceState { service, auth })
    }
    fn context(
        claims: Claims,
        operation: KeyOperation,
        purpose: String,
        run: Option<String>,
        idempotency_key: String,
    ) -> Result<RequestContext> {
        if !claims.actions.contains(&operation) {
            return Err(KeyManagementError::Unauthorized);
        }
        Ok(RequestContext {
            operation_id: idempotency_key.clone(),
            workload_id: claims.sub,
            tenant_id: claims.tenant_id,
            test_run_id: run,
            purpose,
            deadline_ms: u64::MAX,
            idempotency_key,
        })
    }
    async fn authenticated(
        state: &ServiceState,
        headers: &HeaderMap,
        _: VerifiedTls,
        operation: KeyOperation,
        purpose: String,
        run: Option<String>,
        id: String,
    ) -> Result<RequestContext> {
        let bearer = headers
            .get(header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            .ok_or(KeyManagementError::Unauthorized)?;
        context(
            state.auth.authenticate(bearer).await?,
            operation,
            purpose,
            run,
            id,
        )
    }
    fn error(error: KeyManagementError) -> (StatusCode, Json<Value>) {
        let status = match error {
            KeyManagementError::Unauthorized => StatusCode::UNAUTHORIZED,
            KeyManagementError::RateLimited => StatusCode::TOO_MANY_REQUESTS,
            KeyManagementError::Invalid => StatusCode::BAD_REQUEST,
            _ => StatusCode::SERVICE_UNAVAILABLE,
        };
        (
            status,
            Json(serde_json::json!({"error": error.to_string()})),
        )
    }
    async fn encrypt(
        AxumState(s): AxumState<ServiceState>,
        Extension(tls): Extension<VerifiedTls>,
        headers: HeaderMap,
        Json(r): Json<EncryptRequest>,
    ) -> impl IntoResponse {
        let out = async {
            let ctx = authenticated(
                &s,
                &headers,
                tls,
                KeyOperation::Encrypt,
                r.purpose,
                r.test_run_id,
                r.idempotency_key,
            )
            .await?;
            let text = super::decode(&r.plaintext)?;
            match s
                .service
                .call(KeyOperation::Encrypt, ctx, None, Some(text))
                .await?
            {
                KeyResponse::Envelope(envelope) => Ok(Json(EnvelopeResponse { envelope })),
                _ => Err(KeyManagementError::Invalid),
            }
        }
        .await;
        out.map(IntoResponse::into_response)
            .unwrap_or_else(|e| error(e).into_response())
    }
    async fn decrypt(
        AxumState(s): AxumState<ServiceState>,
        Extension(tls): Extension<VerifiedTls>,
        headers: HeaderMap,
        Json(r): Json<EnvelopeRequest>,
    ) -> impl IntoResponse {
        let out = async {
            let ctx = authenticated(
                &s,
                &headers,
                tls,
                KeyOperation::Decrypt,
                r.purpose,
                r.test_run_id,
                r.idempotency_key,
            )
            .await?;
            match s
                .service
                .call(KeyOperation::Decrypt, ctx, Some(r.envelope), None)
                .await?
            {
                KeyResponse::Plaintext(plaintext) => Ok(Json(DecryptResponse {
                    plaintext: STANDARD.encode(plaintext),
                })),
                _ => Err(KeyManagementError::Invalid),
            }
        }
        .await;
        out.map(IntoResponse::into_response)
            .unwrap_or_else(|e| error(e).into_response())
    }
    async fn rotate(
        AxumState(s): AxumState<ServiceState>,
        Extension(tls): Extension<VerifiedTls>,
        headers: HeaderMap,
        Json(r): Json<EncryptRequest>,
    ) -> impl IntoResponse {
        status_call(
            s,
            tls,
            headers,
            r.purpose,
            r.test_run_id,
            r.idempotency_key,
            KeyOperation::Rotate,
        )
        .await
    }
    async fn rewrap(
        AxumState(s): AxumState<ServiceState>,
        Extension(tls): Extension<VerifiedTls>,
        headers: HeaderMap,
        Json(r): Json<EnvelopeRequest>,
    ) -> impl IntoResponse {
        let out = async {
            let ctx = authenticated(
                &s,
                &headers,
                tls,
                KeyOperation::Rewrap,
                r.purpose,
                r.test_run_id,
                r.idempotency_key,
            )
            .await?;
            match s
                .service
                .call(KeyOperation::Rewrap, ctx, Some(r.envelope), None)
                .await?
            {
                KeyResponse::Envelope(envelope) => Ok(Json(EnvelopeResponse { envelope })),
                _ => Err(KeyManagementError::Invalid),
            }
        }
        .await;
        out.map(IntoResponse::into_response)
            .unwrap_or_else(|e| error(e).into_response())
    }
    async fn status(
        AxumState(s): AxumState<ServiceState>,
        Extension(tls): Extension<VerifiedTls>,
        headers: HeaderMap,
        Json(r): Json<EncryptRequest>,
    ) -> impl IntoResponse {
        status_call(
            s,
            tls,
            headers,
            r.purpose,
            r.test_run_id,
            r.idempotency_key,
            KeyOperation::Status,
        )
        .await
    }
    async fn status_call(
        s: ServiceState,
        tls: VerifiedTls,
        headers: HeaderMap,
        purpose: String,
        run: Option<String>,
        id: String,
        op: KeyOperation,
    ) -> axum::response::Response {
        let out = async {
            let ctx = authenticated(&s, &headers, tls, op, purpose, run, id).await?;
            match s.service.call(op, ctx, None, None).await? {
                KeyResponse::Status(status) => Ok(Json(StatusResponse { status })),
                _ => Err(KeyManagementError::Invalid),
            }
        }
        .await;
        out.map(IntoResponse::into_response)
            .unwrap_or_else(|e| error(e).into_response())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        future::{poll_fn, Future},
        sync::atomic::{AtomicBool, AtomicUsize, Ordering},
        task::{Context, Poll, Wake, Waker},
    };
    struct NoopWake;
    impl Wake for NoopWake {
        fn wake(self: Arc<Self>) {}
    }
    struct DelayedService {
        calls: AtomicUsize,
        release: AtomicBool,
    }
    struct UnavailableService(AtomicUsize);
    #[async_trait]
    impl KeyManagerService for UnavailableService {
        async fn call(
            &self,
            _: KeyOperation,
            _: RequestContext,
            _: Option<Envelope>,
            _: Option<Vec<u8>>,
        ) -> Result<KeyResponse> {
            self.0.fetch_add(1, Ordering::SeqCst);
            Err(KeyManagementError::Unavailable)
        }
    }
    #[async_trait]
    impl KeyManagerService for DelayedService {
        async fn call(
            &self,
            _: KeyOperation,
            _: RequestContext,
            _: Option<Envelope>,
            _: Option<Vec<u8>>,
        ) -> Result<KeyResponse> {
            if self.calls.fetch_add(1, Ordering::SeqCst) == 0 {
                poll_fn(|_| {
                    if self.release.load(Ordering::SeqCst) {
                        Poll::Ready(())
                    } else {
                        Poll::Pending
                    }
                })
                .await;
                Ok(KeyResponse::Status(KeyStatus {
                    active_version: 1,
                    versions: vec![1],
                }))
            } else {
                Err(KeyManagementError::Unavailable)
            }
        }
    }
    fn ctx(tenant: &str) -> RequestContext {
        RequestContext {
            operation_id: "op".into(),
            workload_id: "workload".into(),
            tenant_id: tenant.into(),
            test_run_id: Some("run".into()),
            purpose: "relay-evidence".into(),
            deadline_ms: u64::MAX,
            idempotency_key: "id".into(),
        }
    }
    #[test]
    fn circuit_ignores_stale_results_and_releases_cancelled_probes() {
        let service = Arc::new(DelayedService {
            calls: AtomicUsize::new(0),
            release: AtomicBool::new(false),
        });
        let breaker = CircuitBreaker {
            config: CircuitBreakerConfig {
                failure_threshold: 1,
                open_for: Duration::from_secs(60),
            },
            state: Mutex::new(CircuitState::default()),
            inner: service.clone(),
        };
        let waker = Waker::from(Arc::new(NoopWake));
        let mut context = Context::from_waker(&waker);
        let mut earlier = Box::pin(breaker.call(KeyOperation::Status, ctx("a"), None, None));
        assert!(earlier.as_mut().poll(&mut context).is_pending());
        let mut failure = Box::pin(breaker.call(KeyOperation::Status, ctx("a"), None, None));
        assert!(matches!(
            failure.as_mut().poll(&mut context),
            Poll::Ready(Err(KeyManagementError::Unavailable))
        ));
        service.release.store(true, Ordering::SeqCst);
        assert!(matches!(
            earlier.as_mut().poll(&mut context),
            Poll::Ready(Ok(_))
        ));
        assert!(breaker.state.lock().unwrap().opened_at.is_some());

        let pending = Arc::new(DelayedService {
            calls: AtomicUsize::new(0),
            release: AtomicBool::new(false),
        });
        let breaker = CircuitBreaker {
            config: CircuitBreakerConfig {
                failure_threshold: 1,
                open_for: Duration::from_millis(1),
            },
            state: Mutex::new(CircuitState {
                failures: 1,
                opened_at: Some(Instant::now() - Duration::from_secs(1)),
                ..CircuitState::default()
            }),
            inner: pending,
        };
        let mut probe = Box::pin(breaker.call(KeyOperation::Status, ctx("a"), None, None));
        assert!(probe.as_mut().poll(&mut context).is_pending());
        assert!(breaker.state.lock().unwrap().probing);
        drop(probe);
        assert!(!breaker.state.lock().unwrap().probing);
        let mut retry = Box::pin(breaker.call(KeyOperation::Status, ctx("a"), None, None));
        assert!(matches!(
            retry.as_mut().poll(&mut context),
            Poll::Ready(Err(KeyManagementError::Unavailable))
        ));
    }
    #[tokio::test]
    async fn retry_does_not_repeat_rotations() {
        let inner = Arc::new(UnavailableService(AtomicUsize::new(0)));
        let service = RetryLayer { attempts: 3 }.layer(inner.clone());
        assert_eq!(
            service
                .call(KeyOperation::Rotate, ctx("a"), None, None)
                .await,
            Err(KeyManagementError::Unavailable)
        );
        assert_eq!(inner.0.load(Ordering::SeqCst), 1);
        assert_eq!(
            service
                .call(KeyOperation::Status, ctx("a"), None, None)
                .await,
            Err(KeyManagementError::Unavailable)
        );
        assert_eq!(inner.0.load(Ordering::SeqCst), 4);
    }
    #[tokio::test]
    async fn encrypts_binds_scope_and_rotates() {
        let dir = std::env::temp_dir().join("pos-km-test");
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let root = dir.join("root");
        fs::write(&root, [1_u8; 32]).unwrap();
        #[cfg(unix)]
        fs::set_permissions(&root, std::os::unix::fs::PermissionsExt::from_mode(0o600)).unwrap();
        let manager = FileKeyManager::open(&root, dir.join("keyring")).unwrap();
        let value = manager.encrypt(ctx("a"), b"secret".to_vec()).await.unwrap();
        assert_eq!(
            manager.decrypt(ctx("a"), value.clone()).await.unwrap(),
            b"secret"
        );
        assert_eq!(
            manager.decrypt(ctx("b"), value.clone()).await.unwrap_err(),
            KeyManagementError::Invalid
        );
        assert_eq!(manager.rotate(ctx("a")).await.unwrap().active_version, 2);
        assert_eq!(
            manager.rewrap(ctx("a"), value).await.unwrap().key_version,
            2
        );
        let _ = fs::remove_dir_all(dir);
    }
    #[tokio::test]
    async fn failed_keyring_write_does_not_commit_rotation_or_new_scope() {
        let dir = std::env::temp_dir().join(format!("pos-km-commit-{:016x}", OsRng.next_u64()));
        let live = dir.join("live");
        let moved = dir.join("moved");
        fs::create_dir_all(&live).unwrap();
        let keyring = live.join("keyring");
        let manager = FileKeyManager::open_with_root([7; 32], &keyring).unwrap();
        let envelope = manager.encrypt(ctx("a"), b"data".to_vec()).await.unwrap();
        fs::rename(&live, &moved).unwrap();
        assert!(manager.rotate(ctx("a")).await.is_err());
        assert!(manager.encrypt(ctx("b"), b"data".to_vec()).await.is_err());
        assert_eq!(manager.status(ctx("a")).await.unwrap().active_version, 1);
        assert!(matches!(
            manager.status(ctx("b")).await,
            Err(KeyManagementError::Invalid)
        ));
        fs::rename(&moved, &live).unwrap();
        assert_eq!(
            manager.decrypt(ctx("a"), envelope.clone()).await.unwrap(),
            b"data"
        );
        assert_eq!(
            manager
                .encrypt(ctx("a"), b"next".to_vec())
                .await
                .unwrap()
                .key_version,
            1
        );
        let reopened = FileKeyManager::open_with_root([7; 32], keyring).unwrap();
        assert_eq!(reopened.status(ctx("a")).await.unwrap().active_version, 1);
        assert_eq!(reopened.decrypt(ctx("a"), envelope).await.unwrap(), b"data");
        fs::remove_dir_all(dir).unwrap();
    }
    #[tokio::test]
    async fn conformance_harness_and_tamper_recovery_work() {
        let dir = std::env::temp_dir().join(format!("pos-km-conformance-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let root = dir.join("root");
        fs::write(&root, [7_u8; 32]).unwrap();
        #[cfg(unix)]
        fs::set_permissions(&root, std::os::unix::fs::PermissionsExt::from_mode(0o600)).unwrap();
        let keyring = dir.join("keyring");
        let manager = FileKeyManager::open(&root, &keyring).unwrap();
        conformance::verify(&manager, ctx("a"), ctx("b"))
            .await
            .unwrap();
        fs::write(&keyring, b"corrupt").unwrap();
        assert!(matches!(
            FileKeyManager::open(&root, keyring),
            Err(KeyManagementError::KeyringUnavailable)
        ));
        let _ = fs::remove_dir_all(dir);
    }
    #[cfg(unix)]
    #[test]
    fn rejects_permissive_root_file() {
        let dir = std::env::temp_dir().join(format!("pos-km-perms-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let root = dir.join("root");
        fs::write(&root, [3_u8; 32]).unwrap();
        fs::set_permissions(&root, std::os::unix::fs::PermissionsExt::from_mode(0o644)).unwrap();
        assert!(matches!(
            FileKeyManager::open(&root, dir.join("keyring")),
            Err(KeyManagementError::KeyringUnavailable)
        ));
        let _ = fs::remove_dir_all(dir);
    }
    #[cfg(feature = "relay")]
    #[test]
    fn relay_evidence_adapter_round_trips_opaque_ciphertext() {
        use product_os_relay::evidence::EvidenceEncryptor;
        let dir = std::env::temp_dir().join(format!("pos-km-relay-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let root = dir.join("root");
        fs::write(&root, [9_u8; 32]).unwrap();
        #[cfg(unix)]
        fs::set_permissions(&root, std::os::unix::fs::PermissionsExt::from_mode(0o600)).unwrap();
        let manager: Arc<dyn KeyManager> =
            Arc::new(FileKeyManager::open(&root, dir.join("keyring")).unwrap());
        let adapter = crate::relay::RelayEvidenceEncryptor::new(manager, "relay", "relay-evidence");
        let cipher = adapter
            .encrypt("tenant", Some("run"), b"end-to-end evidence")
            .unwrap();
        assert_ne!(cipher, b"end-to-end evidence");
        assert_eq!(
            adapter.decrypt("tenant", Some("run"), &cipher).unwrap(),
            b"end-to-end evidence"
        );
        assert!(adapter.decrypt("other", Some("run"), &cipher).is_err());
        let _ = fs::remove_dir_all(dir);
    }
}
