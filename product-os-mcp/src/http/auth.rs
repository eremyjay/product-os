//! HTTP authorization hooks for MCP mounts.

use product_os_routing::HeaderMap;
use product_os_server::StatusCode;
#[cfg(feature = "http-oidc")]
use serde::Deserialize;
use serde_json::{Map, Value};
use std::sync::Arc;
#[cfg(feature = "http-oidc")]
use std::time::{Duration, SystemTime};

use async_trait::async_trait;

use super::HttpMountConfig;
use crate::registry::{McpAuthenticatedContext, McpAuthenticatedPrincipal};

/// Authentication failure details used to build OAuth Bearer challenges.
#[derive(Debug, Clone)]
pub struct McpHttpAuthError {
    /// HTTP status to return.
    pub status: StatusCode,
    /// OAuth Bearer error code, when applicable.
    pub error: Option<&'static str>,
    /// Scopes required by the failed request.
    pub scopes: Vec<String>,
    /// Safe description to expose to the caller.
    pub description: Option<String>,
}

impl McpHttpAuthError {
    /// Build an authentication error from an HTTP status.
    pub fn from_status(status: StatusCode) -> Self {
        let error = match status {
            StatusCode::UNAUTHORIZED => Some("invalid_token"),
            _ => None,
        };
        Self {
            status,
            error,
            scopes: Vec::new(),
            description: None,
        }
    }

    /// Build a challenge for a request with no usable Bearer credential.
    pub fn missing_bearer_token() -> Self {
        Self {
            status: StatusCode::UNAUTHORIZED,
            error: None,
            scopes: Vec::new(),
            description: None,
        }
    }

    /// Build an insufficient-scope failure for an operation.
    pub fn insufficient_scope(scopes: Vec<String>) -> Self {
        Self {
            status: StatusCode::FORBIDDEN,
            error: Some("insufficient_scope"),
            scopes,
            description: Some("The access token does not grant the required scopes.".into()),
        }
    }
}

/// Authorize an inbound MCP HTTP request.
#[async_trait]
pub trait McpHttpAuthorizer: Send + Sync {
    /// Return `Ok(())` when the request may proceed.
    fn authorize(&self, headers: &HeaderMap, mount: &HttpMountConfig) -> Result<(), StatusCode>;

    /// Authenticate a request and return the verified identity and claims.
    ///
    /// The default preserves existing authorizers that only make an allow/deny
    /// decision. Token-aware implementations should override this method.
    async fn authenticate(
        &self,
        headers: &HeaderMap,
        mount: &HttpMountConfig,
    ) -> Result<McpAuthenticatedContext, McpHttpAuthError> {
        self.authorize(headers, mount).map_err(|status| {
            if status == StatusCode::UNAUTHORIZED && bearer_token(headers).is_none() {
                McpHttpAuthError::missing_bearer_token()
            } else {
                McpHttpAuthError::from_status(status)
            }
        })?;
        Ok(McpAuthenticatedContext::default())
    }

    /// Authenticate using the mount's event hook. Custom authorizers can
    /// override this to report safe dependency diagnostics.
    async fn authenticate_with_trace(
        &self,
        headers: &HeaderMap,
        mount: &HttpMountConfig,
        _trace: &product_os_log_trace::LogTrace,
    ) -> Result<McpAuthenticatedContext, McpHttpAuthError> {
        self.authenticate(headers, mount).await
    }
}

pub(super) fn parse_bearer_token(authorization: Option<&str>) -> Option<&str> {
    let (scheme, token) = authorization?.split_once(' ')?;
    if scheme.eq_ignore_ascii_case("Bearer") {
        let token = token.trim();
        (!token.is_empty()).then_some(token)
    } else {
        None
    }
}

fn bearer_token(headers: &HeaderMap) -> Option<&str> {
    parse_bearer_token(
        headers
            .get("authorization")
            .and_then(|value| value.to_str().ok()),
    )
}

/// Default origin + bearer-token checks from [`HttpMountConfig`].
#[derive(Debug, Default, Clone)]
pub struct DefaultMcpHttpAuthorizer;

impl McpHttpAuthorizer for DefaultMcpHttpAuthorizer {
    fn authorize(&self, headers: &HeaderMap, mount: &HttpMountConfig) -> Result<(), StatusCode> {
        let origin = headers.get("origin").and_then(|v| v.to_str().ok());
        if !mount.origin_allowed(origin) {
            return Err(StatusCode::FORBIDDEN);
        }
        if mount.protected_resource_metadata.is_some() && mount.bearer_token.is_none() {
            // OAuth metadata declares this mount protected. The default
            // authorizer cannot validate an external token, so fail closed
            // until an explicit authorizer is installed.
            return Err(StatusCode::UNAUTHORIZED);
        }
        let authorization = headers.get("authorization").and_then(|v| v.to_str().ok());
        if !mount.authorization_allowed(authorization) {
            return Err(StatusCode::UNAUTHORIZED);
        }
        Ok(())
    }
}

/// Bearer token authorizer for simple service-to-service mounts.
#[derive(Debug, Clone)]
pub struct BearerTokenAuthorizer {
    token: String,
}

impl BearerTokenAuthorizer {
    /// Require the given bearer token.
    pub fn new(token: impl Into<String>) -> Self {
        Self {
            token: token.into(),
        }
    }
}

impl McpHttpAuthorizer for BearerTokenAuthorizer {
    fn authorize(&self, headers: &HeaderMap, _mount: &HttpMountConfig) -> Result<(), StatusCode> {
        match bearer_token(headers) {
            Some(token) if token == self.token => Ok(()),
            _ => Err(StatusCode::UNAUTHORIZED),
        }
    }
}

/// HS256 JWT bearer validation via [`product_os_security::JWTGenerator`].
#[cfg(feature = "http-jwt")]
pub struct JwtHs256Authorizer {
    secret: Vec<u8>,
}

#[cfg(feature = "http-jwt")]
impl JwtHs256Authorizer {
    /// Validate bearer tokens signed with the given HS256 secret.
    pub fn new(secret: impl Into<Vec<u8>>) -> Self {
        Self {
            secret: secret.into(),
        }
    }

    fn generator() -> product_os_security::JWTGenerator {
        product_os_security::JWTGenerator::new(
            None,
            None,
            "product-os-mcp".into(),
            3600,
            "mcp-clients".into(),
            16,
        )
    }
}

#[cfg(feature = "http-jwt")]
impl McpHttpAuthorizer for JwtHs256Authorizer {
    fn authorize(&self, headers: &HeaderMap, _mount: &HttpMountConfig) -> Result<(), StatusCode> {
        let token = bearer_token(headers).ok_or(StatusCode::UNAUTHORIZED)?;
        let verify = product_os_security::EmptyClaims::default();
        Self::generator()
            .jwt_verify_auth(&verify, token, &self.secret, &[], None)
            .map_err(|_| StatusCode::UNAUTHORIZED)?;
        Ok(())
    }
}

/// OIDC-style bearer validation against a JWKS endpoint using ML-DSA-65 keys.
#[cfg(feature = "http-oidc")]
#[derive(Debug, Clone)]
pub struct OidcJwksAuthorizer {
    jwks_url: String,
    audience: Option<String>,
    issuer: Option<String>,
    async_client: product_os_request::http_client::HttpClient,
    blocking_client: product_os_request::blocking_client::Client,
    cache_ttl: Duration,
    keys: Arc<std::sync::Mutex<Option<CachedJwkSet>>>,
}

#[cfg(feature = "http-oidc")]
#[derive(Debug, Clone)]
struct CachedJwkSet {
    value: MlDsaJwkSet,
    fetched_at: SystemTime,
}

#[cfg(feature = "http-oidc")]
#[derive(Debug, Clone, Deserialize)]
struct MlDsaJwkSet {
    keys: Vec<MlDsaJwk>,
}

#[cfg(feature = "http-oidc")]
#[derive(Debug, Clone, Deserialize)]
struct MlDsaJwk {
    kid: String,
    kty: String,
    alg: String,
    x: String,
}

#[cfg(feature = "http-oidc")]
fn auth_event(
    trace: &product_os_log_trace::LogTrace,
    started: std::time::Instant,
    descriptor: &'static product_os_log_trace::EventDescriptor,
    reason: &'static str,
    stage: &'static str,
    detail: &'static str,
) {
    let outcome = if std::ptr::eq(descriptor, &crate::events::OPERATION_FAILED) {
        "failed"
    } else if std::ptr::eq(descriptor, &crate::events::OPERATION_REJECTED) {
        "rejected"
    } else {
        "completed"
    };
    crate::events::emit_operation_detail(
        trace,
        descriptor,
        "http_auth",
        outcome,
        reason,
        detail,
        stage,
        started.elapsed().as_millis().min(u64::MAX as u128) as u64,
        product_os_log_trace::EventContext::default(),
    );
}

#[cfg(feature = "http-oidc")]
impl OidcJwksAuthorizer {
    /// Validate bearer tokens using keys fetched from `jwks_url`.
    pub fn new(jwks_url: impl Into<String>) -> Self {
        Self {
            jwks_url: jwks_url.into(),
            audience: None,
            issuer: None,
            async_client: product_os_request::http_client::HttpClient::builder()
                .timeout(Duration::from_secs(5))
                .build()
                .expect("valid async JWKS client configuration"),
            blocking_client: product_os_request::blocking_client::Client::builder()
                .timeout(Duration::from_secs(5))
                .build()
                .expect("valid blocking JWKS client configuration"),
            cache_ttl: Duration::from_secs(300),
            keys: Arc::new(std::sync::Mutex::new(None)),
        }
    }

    /// Require a specific JWT `aud` claim.
    pub fn with_audience(mut self, audience: impl Into<String>) -> Self {
        self.audience = Some(audience.into());
        self
    }

    /// Require a specific JWT `iss` claim.
    pub fn with_issuer(mut self, issuer: impl Into<String>) -> Self {
        self.issuer = Some(issuer.into());
        self
    }

    /// Set how long a fetched key set remains cached. Defaults to five minutes.
    pub fn with_jwks_cache_ttl(mut self, ttl: Duration) -> Self {
        self.cache_ttl = ttl;
        self
    }

    fn cached_jwks(&self) -> Option<MlDsaJwkSet> {
        if let Ok(guard) = self.keys.lock() {
            if let Some(cached) = guard.as_ref() {
                if cached
                    .fetched_at
                    .elapsed()
                    .is_ok_and(|elapsed| elapsed < self.cache_ttl)
                {
                    return Some(cached.value.clone());
                }
            }
        }
        None
    }

    fn set_cached_jwks(&self, value: MlDsaJwkSet) {
        if let Ok(mut guard) = self.keys.lock() {
            *guard = Some(CachedJwkSet {
                value,
                fetched_at: SystemTime::now(),
            });
        }
    }

    fn jwks_blocking(&self, refresh: bool) -> Result<MlDsaJwkSet, StatusCode> {
        if !refresh {
            if let Some(set) = self.cached_jwks() {
                return Ok(set);
            }
        }
        let response = self
            .blocking_client
            .get(&self.jwks_url)
            .send()
            .map_err(|_| StatusCode::UNAUTHORIZED)?;
        if !response.status().is_success() {
            return Err(StatusCode::UNAUTHORIZED);
        }
        let set = response
            .json::<MlDsaJwkSet>()
            .map_err(|_| StatusCode::UNAUTHORIZED)?;
        self.set_cached_jwks(set.clone());
        Ok(set)
    }

    async fn jwks_async(
        &self,
        refresh: bool,
        trace: &product_os_log_trace::LogTrace,
    ) -> Result<MlDsaJwkSet, StatusCode> {
        let started = std::time::Instant::now();
        if !refresh {
            if let Some(set) = self.cached_jwks() {
                auth_event(
                    trace,
                    started,
                    &crate::events::OPERATION_COMPLETED,
                    "jwks_cache_hit",
                    "cache_lookup",
                    "A fresh cached key set was returned. Token validation is a separate step.",
                );
                return Ok(set);
            }
        }
        let response = self
            .async_client
            .get(&self.jwks_url)
            .send()
            .await
            .map_err(|error| {
                let (reason, detail) = if error.is_timeout() {
                    ("jwks_request_timeout", "The JWKS request timed out. Check issuer responsiveness and network availability.")
                } else if error.is_connect() {
                    ("jwks_connect_failed", "The JWKS client could not connect. Check network reachability and TLS configuration.")
                } else {
                    ("jwks_request_failed", "The JWKS request failed before a usable response arrived. Check client and issuer health.")
                };
                auth_event(trace, started, &crate::events::OPERATION_FAILED, reason, "jwks_request", detail);
                StatusCode::UNAUTHORIZED
            })?;
        if !response.status().is_success() {
            auth_event(trace, started, &crate::events::OPERATION_FAILED, "jwks_status_rejected", "jwks_status", "The JWKS endpoint returned a non-success status. Check issuer endpoint health and access configuration.");
            return Err(StatusCode::UNAUTHORIZED);
        }
        let set = response
            .json::<MlDsaJwkSet>()
            .await
            .map_err(|error| {
                let (reason, detail) = if error.is_timeout() {
                    ("jwks_body_timeout", "Reading the JWKS response exceeded the deadline. Check issuer responsiveness.")
                } else if error.is_decode() {
                    ("jwks_decode_failed", "The JWKS response did not match the expected key-set format. Check issuer publication.")
                } else {
                    ("jwks_body_failed", "The JWKS response body could not be read. Check connection health.")
                };
                auth_event(trace, started, &crate::events::OPERATION_FAILED, reason, "jwks_body", detail);
                StatusCode::UNAUTHORIZED
            })?;
        self.set_cached_jwks(set.clone());
        auth_event(trace, started, &crate::events::OPERATION_COMPLETED, "jwks_fetched", "jwks_cache_update", "The JWKS response was decoded and returned. This does not confirm cache retention or token validation.");
        Ok(set)
    }

    fn validate_with_set(
        &self,
        token: &str,
        set: &MlDsaJwkSet,
        trace: Option<&product_os_log_trace::LogTrace>,
    ) -> Result<(Map<String, Value>, McpAuthenticatedContext), StatusCode> {
        let started = std::time::Instant::now();
        let reject = |reason, stage, detail| {
            if let Some(trace) = trace {
                auth_event(
                    trace,
                    started,
                    &crate::events::OPERATION_REJECTED,
                    reason,
                    stage,
                    detail,
                );
            }
            StatusCode::UNAUTHORIZED
        };
        let kid = product_os_security::quantum_jwt::key_id(token)
            .map_err(|_| {
                reject(
                    "token_key_id_invalid",
                    "token_header",
                    "The token header could not be decoded.",
                )
            })?
            .ok_or_else(|| {
                reject(
                    "token_key_id_invalid",
                    "token_header",
                    "The token header lacked a key identifier.",
                )
            })?;
        let jwk = set.keys.iter().find(|key| key.kid == kid).ok_or_else(|| {
            reject(
                "token_key_id_unknown",
                "jwks_key_lookup",
                "The token key identifier was absent from the key set.",
            )
        })?;
        if jwk.kty != "ML-DSA" || jwk.alg != "ML-DSA-65" {
            return Err(reject(
                "jwks_algorithm_rejected",
                "jwks_key_policy",
                "The selected key did not use the required ML-DSA-65 profile.",
            ));
        }
        let public_key = product_os_security::try_base64_decode(&jwk.x).map_err(|_| {
            reject(
                "jwks_key_invalid",
                "jwks_key_decode",
                "The selected public key could not be decoded.",
            )
        })?;
        let now = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .map_err(|_| {
                reject(
                    "token_clock_unavailable",
                    "token_time",
                    "The system clock could not be read for token verification.",
                )
            })?
            .as_secs() as i64;
        let decoded: Value =
            product_os_security::quantum_jwt::verify(token, &public_key, Some(&kid), now).map_err(
                |_| {
                    reject(
                "token_verification_failed",
                "token_verify",
                "The signature or token validity checks failed. Token contents are excluded.",
            )
                },
            )?;
        let claims = decoded.as_object().cloned().ok_or_else(|| {
            reject(
                "token_claims_invalid",
                "claims_decode",
                "The verified token did not contain an object of claims.",
            )
        })?;
        if self.issuer.as_ref().is_some_and(|issuer| {
            claims.get("iss").and_then(Value::as_str) != Some(issuer.as_str())
        }) {
            return Err(reject(
                "token_issuer_mismatch",
                "issuer_validation",
                "The token issuer did not match the configured issuer.",
            ));
        }
        if let Some(audience) = &self.audience {
            let audience_matches = claims.get("aud").is_some_and(|value| {
                value.as_str() == Some(audience.as_str())
                    || value.as_array().is_some_and(|values| {
                        values
                            .iter()
                            .any(|value| value.as_str() == Some(audience.as_str()))
                    })
            });
            if !audience_matches {
                return Err(reject(
                    "token_audience_mismatch",
                    "audience_validation",
                    "The token audience did not match the configured resource.",
                ));
            }
        }
        let context = context_from_claims(claims.clone());
        Ok((claims, context))
    }

    fn validate(&self, token: &str) -> Result<McpAuthenticatedContext, StatusCode> {
        let kid = product_os_security::quantum_jwt::key_id(token)
            .map_err(|_| StatusCode::UNAUTHORIZED)?
            .ok_or(StatusCode::UNAUTHORIZED)?;
        let set = self.jwks_blocking(false)?;
        if set.keys.iter().any(|key| key.kid == kid) {
            return self
                .validate_with_set(token, &set, None)
                .map(|(_, context)| context);
        }
        let refreshed = self.jwks_blocking(true)?;
        self.validate_with_set(token, &refreshed, None)
            .map(|(_, context)| context)
    }

    async fn validate_async(
        &self,
        token: &str,
        trace: &product_os_log_trace::LogTrace,
    ) -> Result<McpAuthenticatedContext, StatusCode> {
        let started = std::time::Instant::now();
        let kid = product_os_security::quantum_jwt::key_id(token)
            .ok().flatten().ok_or_else(|| {
                auth_event(trace, started, &crate::events::OPERATION_REJECTED, "token_key_id_invalid", "token_header", "The token header did not contain a usable key identifier. No key fetch was requested.");
                StatusCode::UNAUTHORIZED
            })?;
        let set = self.jwks_async(false, trace).await?;
        if set.keys.iter().any(|key| key.kid == kid) {
            return self
                .validate_with_set(token, &set, Some(trace))
                .map(|(_, context)| context);
        }
        let refreshed = self.jwks_async(true, trace).await?;
        self.validate_with_set(token, &refreshed, Some(trace))
            .map(|(_, context)| context)
    }
}

/// OAuth RFC 7662 resource-server authorizer for a separately deployed issuer.
///
/// It uses a confidential resource-server client and validates the active
/// response before propagating identity, audience, issuer, expiry, and scopes.
#[cfg(feature = "http-oidc")]
#[derive(Clone)]
pub struct OidcIntrospectionAuthorizer {
    introspection_url: String,
    client_id: String,
    client_secret: String,
    audience: Option<String>,
    issuer: Option<String>,
    client_secret_post: bool,
    client: product_os_request::http_client::HttpClient,
}

#[cfg(feature = "http-oidc")]
impl OidcIntrospectionAuthorizer {
    /// Create an RFC 7662 verifier using `client_secret_basic` authentication.
    pub fn new(
        introspection_url: impl Into<String>,
        client_id: impl Into<String>,
        client_secret: impl Into<String>,
    ) -> Self {
        Self {
            introspection_url: introspection_url.into(),
            client_id: client_id.into(),
            client_secret: client_secret.into(),
            audience: None,
            issuer: None,
            client_secret_post: false,
            client: product_os_request::http_client::HttpClient::builder()
                .timeout(Duration::from_secs(5))
                .redirect(product_os_request::RedirectPolicy::None)
                .build()
                .expect("valid OAuth introspection client configuration"),
        }
    }

    /// Require the introspection response's audience to contain this resource.
    pub fn with_audience(mut self, audience: impl Into<String>) -> Self {
        self.audience = Some(audience.into());
        self
    }

    /// Require an exact issuer value in the introspection response.
    pub fn with_issuer(mut self, issuer: impl Into<String>) -> Self {
        self.issuer = Some(issuer.into());
        self
    }

    /// Use `client_secret_post` instead of the default HTTP Basic method.
    pub fn with_client_secret_post(mut self) -> Self {
        self.client_secret_post = true;
        self
    }

    fn introspection_url_is_safe(&self) -> bool {
        let Ok(url) = url::Url::parse(&self.introspection_url) else {
            return false;
        };
        let loopback = url.host_str().is_some_and(|host| {
            host.eq_ignore_ascii_case("localhost")
                || host == "127.0.0.1"
                || host == "[::1]"
                || host == "::1"
        });
        (url.scheme() == "https" || (url.scheme() == "http" && loopback))
            && url.host_str().is_some()
            && url.username().is_empty()
            && url.password().is_none()
            && url.query().is_none()
            && url.fragment().is_none()
    }

    fn form_component(value: &str) -> String {
        url::form_urlencoded::Serializer::new(String::new())
            .append_pair("x", value)
            .finish()
            .strip_prefix("x=")
            .unwrap_or_default()
            .to_string()
    }

    fn basic_authorization(&self) -> String {
        use base64::engine::general_purpose::STANDARD;
        use base64::Engine as _;

        let credentials = format!(
            "{}:{}",
            Self::form_component(&self.client_id),
            Self::form_component(&self.client_secret)
        );
        format!("Basic {}", STANDARD.encode(credentials))
    }
}

#[cfg(feature = "http-oidc")]
#[async_trait]
impl McpHttpAuthorizer for OidcIntrospectionAuthorizer {
    fn authorize(&self, _headers: &HeaderMap, _mount: &HttpMountConfig) -> Result<(), StatusCode> {
        // Introspection is network-bound; the HTTP route uses `authenticate`
        // to await the verifier without blocking an executor thread.
        Err(StatusCode::UNAUTHORIZED)
    }

    async fn authenticate(
        &self,
        headers: &HeaderMap,
        mount: &HttpMountConfig,
    ) -> Result<McpAuthenticatedContext, McpHttpAuthError> {
        self.authenticate_with_trace(headers, mount, &product_os_log_trace::LogTrace::noop())
            .await
    }

    async fn authenticate_with_trace(
        &self,
        headers: &HeaderMap,
        _mount: &HttpMountConfig,
        trace: &product_os_log_trace::LogTrace,
    ) -> Result<McpAuthenticatedContext, McpHttpAuthError> {
        let started = std::time::Instant::now();
        if !self.introspection_url_is_safe() {
            auth_event(
                trace,
                started,
                &crate::events::OPERATION_FAILED,
                "introspection_endpoint_invalid",
                "endpoint_validation",
                "The configured introspection endpoint failed the URL policy. No request was sent.",
            );
            return Err(McpHttpAuthError {
                status: StatusCode::INTERNAL_SERVER_ERROR,
                error: None,
                scopes: Vec::new(),
                description: Some("The introspection endpoint URL is not trusted.".into()),
            });
        }
        let token = bearer_token(headers).ok_or_else(McpHttpAuthError::missing_bearer_token)?;
        let form = if self.client_secret_post {
            url::form_urlencoded::Serializer::new(String::new())
                .append_pair("token", token)
                .append_pair("client_id", &self.client_id)
                .append_pair("client_secret", &self.client_secret)
                .finish()
        } else {
            url::form_urlencoded::Serializer::new(String::new())
                .append_pair("token", token)
                .finish()
        };
        let mut request = self
            .client
            .post(&self.introspection_url)
            .header("content-type", "application/x-www-form-urlencoded")
            .body(form);
        if !self.client_secret_post {
            request = request.header("authorization", self.basic_authorization());
        }
        let mut response = request
            .header("accept", "application/json")
            .send()
            .await
            .map_err(|error| {
                let (reason, detail) = if error.is_timeout() {
                    ("introspection_timeout", "The introspection request exceeded its deadline. Check issuer responsiveness.")
                } else if error.is_connect() {
                    ("introspection_connect_failed", "The introspection client could not connect. Check network reachability and TLS configuration.")
                } else {
                    ("introspection_request_failed", "The introspection request failed before a usable response arrived. Check issuer health.")
                };
                auth_event(trace, started, &crate::events::OPERATION_FAILED, reason, "introspection_request", detail);
                McpHttpAuthError {
                status: StatusCode::SERVICE_UNAVAILABLE,
                error: None,
                scopes: Vec::new(),
                description: Some("The authorization server could not be reached.".into()),
                }
            })?;
        if !response.status().is_success() {
            auth_event(trace, started, &crate::events::OPERATION_FAILED, "introspection_status_rejected", "introspection_status", "The issuer returned a non-success introspection status. Check endpoint health and client configuration.");
            return Err(McpHttpAuthError {
                status: StatusCode::SERVICE_UNAVAILABLE,
                error: None,
                scopes: Vec::new(),
                description: Some("The authorization server rejected introspection.".into()),
            });
        }
        let content_type_is_json = response
            .headers()
            .get("content-type")
            .and_then(|value| value.to_str().ok())
            .is_some_and(|value| {
                value.split(';').next().is_some_and(|media_type| {
                    media_type.trim().eq_ignore_ascii_case("application/json")
                })
            });
        if !content_type_is_json {
            auth_event(
                trace,
                started,
                &crate::events::OPERATION_FAILED,
                "introspection_media_type_invalid",
                "introspection_headers",
                "The issuer did not return the required JSON media type.",
            );
            return Err(McpHttpAuthError {
                status: StatusCode::SERVICE_UNAVAILABLE,
                error: None,
                scopes: Vec::new(),
                description: Some(
                    "The authorization server returned invalid introspection data.".into(),
                ),
            });
        }
        let mut response_bytes = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(|_| {
            auth_event(
                trace,
                started,
                &crate::events::OPERATION_FAILED,
                "introspection_body_failed",
                "introspection_body",
                "The introspection response could not be read. Check issuer connection health.",
            );
            McpHttpAuthError {
                status: StatusCode::SERVICE_UNAVAILABLE,
                error: None,
                scopes: Vec::new(),
                description: Some(
                    "The authorization server returned invalid introspection data.".into(),
                ),
            }
        })? {
            if response_bytes.len().saturating_add(chunk.len()) > 64 * 1024 {
                auth_event(trace, started, &crate::events::OPERATION_FAILED, "introspection_body_too_large", "introspection_body", "The introspection response exceeded the permitted size. Check issuer response configuration.");
                return Err(McpHttpAuthError {
                    status: StatusCode::SERVICE_UNAVAILABLE,
                    error: None,
                    scopes: Vec::new(),
                    description: Some(
                        "The authorization server returned invalid introspection data.".into(),
                    ),
                });
            }
            response_bytes.extend_from_slice(&chunk);
        }
        let payload = serde_json::from_slice::<Value>(&response_bytes).map_err(|_| {
            auth_event(
                trace,
                started,
                &crate::events::OPERATION_FAILED,
                "introspection_json_invalid",
                "introspection_decode",
                "The introspection response was not valid JSON. Check issuer publication.",
            );
            McpHttpAuthError {
                status: StatusCode::SERVICE_UNAVAILABLE,
                error: None,
                scopes: Vec::new(),
                description: Some(
                    "The authorization server returned invalid introspection data.".into(),
                ),
            }
        })?;
        let claims = payload.as_object().cloned().ok_or_else(|| {
            auth_event(
                trace,
                started,
                &crate::events::OPERATION_FAILED,
                "introspection_shape_invalid",
                "introspection_decode",
                "The introspection response was not a JSON object.",
            );
            McpHttpAuthError {
                status: StatusCode::SERVICE_UNAVAILABLE,
                error: None,
                scopes: Vec::new(),
                description: Some(
                    "The authorization server returned invalid introspection data.".into(),
                ),
            }
        })?;
        if claims.get("active").and_then(Value::as_bool) != Some(true) {
            auth_event(
                trace,
                started,
                &crate::events::OPERATION_REJECTED,
                "introspection_inactive",
                "active_validation",
                "The issuer did not mark the token active.",
            );
            return Err(McpHttpAuthError::from_status(StatusCode::UNAUTHORIZED));
        }
        let context = context_from_claims(claims);
        if context.expires_at.is_some_and(|expires_at| {
            SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)
                .is_ok_and(|now| expires_at <= now.as_secs())
        }) {
            auth_event(
                trace,
                started,
                &crate::events::OPERATION_REJECTED,
                "token_expired",
                "expiry_validation",
                "The introspected token had expired.",
            );
            return Err(McpHttpAuthError::from_status(StatusCode::UNAUTHORIZED));
        }
        if self
            .audience
            .as_ref()
            .is_some_and(|audience| !context.audience.iter().any(|value| value == audience))
            || self
                .issuer
                .as_ref()
                .is_some_and(|issuer| context.issuer.as_deref() != Some(issuer.as_str()))
        {
            auth_event(
                trace,
                started,
                &crate::events::OPERATION_REJECTED,
                "introspection_claim_mismatch",
                "claims_validation",
                "The introspection issuer or audience did not match the configured values.",
            );
            return Err(McpHttpAuthError::from_status(StatusCode::UNAUTHORIZED));
        }
        auth_event(trace, started, &crate::events::OPERATION_COMPLETED, "introspection_accepted", "claims_validation", "The introspection response passed the configured checks. Token and claim values are excluded.");
        Ok(context)
    }
}

#[cfg(feature = "http-oidc")]
fn context_from_claims(claims: Map<String, Value>) -> McpAuthenticatedContext {
    let string_claim = |names: &[&str]| {
        names
            .iter()
            .find_map(|name| claims.get(*name).and_then(Value::as_str))
            .map(str::to_owned)
    };
    let scopes = claims
        .get("scope")
        .and_then(Value::as_str)
        .map(|scope| scope.split_ascii_whitespace().map(str::to_owned).collect())
        .or_else(|| {
            claims.get("scp").and_then(Value::as_array).map(|scopes| {
                scopes
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect()
            })
        })
        .unwrap_or_default();
    let audience = claims
        .get("aud")
        .map(|audience| match audience {
            Value::String(value) => vec![value.clone()],
            Value::Array(values) => values
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect(),
            _ => Vec::new(),
        })
        .unwrap_or_default();
    let issuer = string_claim(&["iss"]);
    let expires_at = claims.get("exp").and_then(Value::as_u64);
    let subject_id = string_claim(&["sub"]);
    let client_id = string_claim(&["client_id", "azp", "client"]);
    let principal = match (subject_id, client_id) {
        (Some(subject_id), Some(client_id)) => Some(McpAuthenticatedPrincipal {
            subject_id,
            client_id,
            grant_id: string_claim(&["grant_id"]),
        }),
        (None, Some(client_id)) => Some(McpAuthenticatedPrincipal {
            subject_id: client_id.clone(),
            client_id,
            grant_id: string_claim(&["grant_id"]),
        }),
        _ => None,
    };
    McpAuthenticatedContext {
        principal,
        issuer,
        audience,
        scopes,
        expires_at,
        claims,
    }
}

#[cfg(feature = "http-oidc")]
#[async_trait]
impl McpHttpAuthorizer for OidcJwksAuthorizer {
    fn authorize(&self, headers: &HeaderMap, _mount: &HttpMountConfig) -> Result<(), StatusCode> {
        let token = bearer_token(headers).ok_or(StatusCode::UNAUTHORIZED)?;
        self.validate(token).map(|_| ())
    }

    async fn authenticate(
        &self,
        headers: &HeaderMap,
        _mount: &HttpMountConfig,
    ) -> Result<McpAuthenticatedContext, McpHttpAuthError> {
        let token = bearer_token(headers).ok_or_else(McpHttpAuthError::missing_bearer_token)?;
        self.validate_async(token, &product_os_log_trace::LogTrace::noop())
            .await
            .map_err(McpHttpAuthError::from_status)
    }

    async fn authenticate_with_trace(
        &self,
        headers: &HeaderMap,
        _mount: &HttpMountConfig,
        trace: &product_os_log_trace::LogTrace,
    ) -> Result<McpAuthenticatedContext, McpHttpAuthError> {
        let token = bearer_token(headers).ok_or_else(McpHttpAuthError::missing_bearer_token)?;
        self.validate_async(token, trace)
            .await
            .map_err(McpHttpAuthError::from_status)
    }
}

/// Direct validator for access tokens issued by `product-os-oauth-oidc`.
///
/// The issuer stores the grant facts needed to authorize each token. This
/// in-process verifier checks those records directly; it does not depend on a
/// remote implementation of the Product OS ML-DSA JWKS profile.
#[cfg(feature = "http-product-os-oauth-oidc")]
#[derive(Clone)]
pub struct ProductOSOIDCAuthorizer {
    server: Arc<product_os_oauth_oidc::ProductOSOIDCServer>,
    audience: Option<String>,
    issuer: Option<String>,
}

#[cfg(feature = "http-product-os-oauth-oidc")]
impl ProductOSOIDCAuthorizer {
    /// Validate access tokens against the issuer's persisted grant records.
    pub fn new(server: Arc<product_os_oauth_oidc::ProductOSOIDCServer>) -> Self {
        Self {
            server,
            audience: None,
            issuer: None,
        }
    }

    /// Require the token's resource audience to match this MCP endpoint.
    pub fn with_audience(mut self, audience: impl Into<String>) -> Self {
        self.audience = Some(audience.into());
        self
    }

    /// Require the issuer identifier published by the authorization server.
    pub fn with_issuer(mut self, issuer: impl Into<String>) -> Self {
        self.issuer = Some(issuer.into());
        self
    }

    fn context(token: product_os_oauth_oidc::ProductOSOIDCAccessToken) -> McpAuthenticatedContext {
        let subject_id = token.subject.map(|subject| subject.to_string());
        let principal_id = subject_id
            .clone()
            .unwrap_or_else(|| token.client_id.clone());
        let audience = vec![token.audience.clone()];
        let scopes: Vec<String> = token
            .scope
            .split_ascii_whitespace()
            .map(str::to_owned)
            .collect();
        let expires_at = u64::try_from(token.expires_at.timestamp()).ok();
        let mut claims = Map::new();
        claims.insert("client_id".into(), Value::String(token.client_id.clone()));
        if let Some(subject_id) = &subject_id {
            claims.insert("sub".into(), Value::String(subject_id.clone()));
        }
        claims.insert("aud".into(), Value::String(token.audience.clone()));
        claims.insert("scope".into(), Value::String(token.scope));
        if let Some(expires_at) = expires_at {
            claims.insert("exp".into(), Value::from(expires_at));
        }
        if let Some(issuer) = token.issuer.clone() {
            claims.insert("iss".into(), Value::String(issuer));
        }
        McpAuthenticatedContext {
            principal: Some(McpAuthenticatedPrincipal {
                subject_id: principal_id,
                client_id: token.client_id,
                grant_id: None,
            }),
            issuer: token.issuer,
            audience,
            scopes,
            expires_at,
            claims,
        }
    }
}

#[cfg(feature = "http-product-os-oauth-oidc")]
#[async_trait]
impl McpHttpAuthorizer for ProductOSOIDCAuthorizer {
    fn authorize(&self, _headers: &HeaderMap, _mount: &HttpMountConfig) -> Result<(), StatusCode> {
        // The Product OS issuer exposes an async persistent-store validator.
        // The HTTP server calls `authenticate`; the legacy synchronous API
        // fails closed instead of blocking an executor thread.
        Err(StatusCode::UNAUTHORIZED)
    }

    async fn authenticate(
        &self,
        headers: &HeaderMap,
        _mount: &HttpMountConfig,
    ) -> Result<McpAuthenticatedContext, McpHttpAuthError> {
        let token = bearer_token(headers).ok_or_else(McpHttpAuthError::missing_bearer_token)?;
        let access_token = self
            .server
            .authenticate_access_token(token)
            .await
            .map_err(|_| McpHttpAuthError::from_status(StatusCode::UNAUTHORIZED))?;
        if self
            .audience
            .as_ref()
            .is_some_and(|audience| audience != &access_token.audience)
            || self
                .issuer
                .as_ref()
                .is_some_and(|issuer| access_token.issuer.as_deref() != Some(issuer.as_str()))
        {
            return Err(McpHttpAuthError::from_status(StatusCode::UNAUTHORIZED));
        }
        Ok(Self::context(access_token))
    }
}

/// Chain multiple authorizers; all must pass.
#[derive(Default)]
pub struct ChainedMcpHttpAuthorizer {
    hooks: Vec<Arc<dyn McpHttpAuthorizer>>,
}

impl ChainedMcpHttpAuthorizer {
    /// Create an empty chain.
    pub fn new() -> Self {
        Self::default()
    }

    /// Append an authorizer.
    pub fn with(mut self, hook: Arc<dyn McpHttpAuthorizer>) -> Self {
        self.hooks.push(hook);
        self
    }
}

fn authentication_context_is_populated(context: &McpAuthenticatedContext) -> bool {
    context.principal.is_some()
        || context.issuer.is_some()
        || !context.audience.is_empty()
        || !context.scopes.is_empty()
        || context.expires_at.is_some()
        || !context.claims.is_empty()
}

fn merge_authentication_context(
    target: &mut McpAuthenticatedContext,
    incoming: McpAuthenticatedContext,
) -> Result<(), McpHttpAuthError> {
    if !authentication_context_is_populated(&incoming) {
        return Ok(());
    }
    if !authentication_context_is_populated(target) {
        *target = incoming;
        return Ok(());
    }

    let principal_matches = match (&target.principal, &incoming.principal) {
        (Some(left), Some(right)) => {
            left.subject_id == right.subject_id
                && left.client_id == right.client_id
                && left.grant_id == right.grant_id
        }
        _ => true,
    };
    let issuer_matches = match (&target.issuer, &incoming.issuer) {
        (Some(left), Some(right)) => left == right,
        _ => true,
    };
    if !principal_matches || !issuer_matches {
        return Err(McpHttpAuthError::from_status(StatusCode::UNAUTHORIZED));
    }

    if target.principal.is_none() {
        target.principal = incoming.principal;
    }
    if target.issuer.is_none() {
        target.issuer = incoming.issuer;
    }
    if !target.audience.is_empty() && !incoming.audience.is_empty() {
        target
            .audience
            .retain(|audience| incoming.audience.contains(audience));
        if target.audience.is_empty() {
            return Err(McpHttpAuthError::from_status(StatusCode::UNAUTHORIZED));
        }
    } else if target.audience.is_empty() {
        target.audience = incoming.audience;
    }
    if !target.scopes.is_empty() && !incoming.scopes.is_empty() {
        target
            .scopes
            .retain(|scope| incoming.scopes.contains(scope));
    } else if target.scopes.is_empty() {
        target.scopes = incoming.scopes;
    }
    target.expires_at = match (target.expires_at, incoming.expires_at) {
        (Some(left), Some(right)) => Some(left.min(right)),
        (left, right) => left.or(right),
    };
    for (claim, value) in incoming.claims {
        if target
            .claims
            .get(&claim)
            .is_some_and(|existing| existing != &value)
        {
            return Err(McpHttpAuthError::from_status(StatusCode::UNAUTHORIZED));
        }
        target.claims.insert(claim, value);
    }
    Ok(())
}

#[async_trait]
impl McpHttpAuthorizer for ChainedMcpHttpAuthorizer {
    fn authorize(&self, headers: &HeaderMap, mount: &HttpMountConfig) -> Result<(), StatusCode> {
        for hook in &self.hooks {
            hook.authorize(headers, mount)?;
        }
        Ok(())
    }

    async fn authenticate(
        &self,
        headers: &HeaderMap,
        mount: &HttpMountConfig,
    ) -> Result<McpAuthenticatedContext, McpHttpAuthError> {
        let mut context = McpAuthenticatedContext::default();
        for hook in &self.hooks {
            merge_authentication_context(&mut context, hook.authenticate(headers, mount).await?)?;
        }
        Ok(context)
    }

    async fn authenticate_with_trace(
        &self,
        headers: &HeaderMap,
        mount: &HttpMountConfig,
        trace: &product_os_log_trace::LogTrace,
    ) -> Result<McpAuthenticatedContext, McpHttpAuthError> {
        let mut context = McpAuthenticatedContext::default();
        for hook in &self.hooks {
            merge_authentication_context(
                &mut context,
                hook.authenticate_with_trace(headers, mount, trace).await?,
            )?;
        }
        Ok(context)
    }
}
