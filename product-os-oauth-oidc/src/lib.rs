Warning: truncated output (original token count: 35040)
Total output lines: 3506

//! # Product OS: OAuth and OIDC
//!
//! OAuth 2.0 and OpenID Connect (OIDC) implementation for the Product OS ecosystem.
//!
//! This crate provides a server-side OAuth 2.0 and OIDC implementation built
//! on `oxide-auth` with Product OS integrations. External OIDC client
//! verification is not included because the available upstream verifier
//! accepts classical signature algorithms.
//!
//! ## Features
//!
//! - **`server`**: Enables server-side OAuth/OIDC functionality including:
//!   - Full OAuth 2.0 authorization server implementation
//!   - Authorization code flow with PKCE support
//!   - Device code grant flow
//!   - Client credentials grant flow
//!   - Token issuance, refresh, and revocation
//!   - Client registration and management
//!   - Scope management
//!   - Integration with Product OS relational store
//!
//! - **`cimd`**: Enables Client ID Metadata Document discovery for public OAuth clients
//!
//! - **`all`**: Enables the `server` feature
//!
//! ## Server-Side Usage
//!
//! ```rust,no_run
//! # #[cfg(feature = "server")]
//! # {
//! use std::sync::Arc;
//! use product_os_oauth_oidc::{ProductOSOIDCServer, setup_oidc_store};
//! use product_os_store::ProductOSRelationalStore;
//!
//! # async fn example() {
//! // Create a relational store
//! let store_config = product_os_store::RelationalStore {
//!     enabled: true,
//!     kind: product_os_store::RelationalKind::Sqlite,
//!     db_name: ":memory:".into(),
//!     pool_size: 1,
//!     ..Default::default()
//! };
//! let store = Arc::new(ProductOSRelationalStore::try_new(&store_config).unwrap());
//!
//! // Setup database tables
//! setup_oidc_store(store.clone()).await.unwrap();
//!
//! // Create server configuration
//! let config = serde_json::json!({
//!     "issuer": "https://auth.example.com",
//!     "authorization_endpoint": "https://auth.example.com/authorize",
//!     "token_endpoint": "https://auth.example.com/token",
//! });
//!
//! // Create the OAuth/OIDC server
//! let server = ProductOSOIDCServer::new(
//!     "my_auth_server".to_string(),
//!     config,
//!     store,
//! );
//! # }
//! # }
//! ```
//!
//! ## Client Registration
//!
//! ```rust,no_run
//! # #[cfg(feature = "server")]
//! # {
//! use std::str::FromStr;
//! use chrono::Duration;
//! use oxide_auth::endpoint::Scope;
//! use url::Url;
//! use product_os_oauth_oidc::{
//!     ProductOSOIDC2Client,
//!     ProductOSOIDCClientAuthenticationMethod,
//! };
//!
//! // Create a confidential client with secret
//! let client = ProductOSOIDC2Client::new_secret(
//!     "my_client_id".to_string(),
//!     "my_app_id".to_string(),
//!     b"client_secret".to_vec(),
//!     ProductOSOIDCClientAuthenticationMethod::SecretPost,
//!     Url::from_str("https://myapp.com/callback").unwrap(),
//!     Scope::from_str("openid profile email").unwrap(),
//!     Duration::minutes(15),  // transaction lifetime
//!     Duration::hours(1),     // grant lifetime
//!     Duration::days(30),     // refresh lifetime
//! );
//!
//! // Or create a public client (no secret)
//! let public_client = ProductOSOIDC2Client::new_public(
//!     "public_client_id".to_string(),
//!     "my_app_id".to_string(),
//!     Url::from_str("https://myapp.com/callback").unwrap(),
//!     Scope::from_str("openid").unwrap(),
//!     Duration::minutes(10),
//!     Duration::minutes(30),
//!     Duration::days(14),
//! );
//! # }
//! ```
//!
//! ## OAuth 2.0 Flows
//!
//! ### Authorization Code Flow
//!
//! The server supports standard OAuth 2.0 authorization code flow:
//! 1. Client redirects user to authorization endpoint
//! 2. User authenticates and grants consent
//! 3. Server redirects back with authorization code
//! 4. Client exchanges code for access token
//!
//! ### Authorization Code Flow with PKCE
//!
//! For enhanced security, especially for public clients:
//! 1. Client generates code verifier and challenge
//! 2. Includes challenge in authorization request
//! 3. Includes verifier in token request
//! 4. Server validates the challenge/verifier pair
//!
//! ### Device Code Flow
//!
//! For input-constrained devices:
//! 1. Device requests device code
//! 2. User authenticates on separate device
//! 3. Device polls for token
//!
//! ## Security Considerations
//!
//! - Always use HTTPS in production
//! - Store client secrets securely
//! - Implement rate limiting
//! - Validate redirect URIs strictly
//! - Use PKCE for public clients
//! - Issue public-client refresh tokens only when one-use rotation and replay
//!   detection are enabled, the client advertises the refresh grant, and the
//!   host policy sets a nonzero lifetime
//! - Set appropriate token lifetimes
//!
//! ## Standards Compliance
//!
//! This implementation follows:
//! - [RFC 6749](https://oauth.net/2/) - The OAuth 2.0 Authorization Framework
//! - [RFC 7636](https://oauth.net/2/pkce/) - Proof Key for Code Exchange (PKCE)
//! - [RFC 8628](https://oauth.net/2/device-flow/) - OAuth 2.0 Device Authorization Grant
//! - [OpenID Connect Core 1.0](https://openid.net/specs/openid-connect-core-1_0.html)
//!
//! ## Database Schema
//!
//! The server requires several database tables which are automatically created by `setup_oidc_store`:
//! - `ProductOSOIDCApplicationStore` - Application registrations
//! - `ProductOSOIDCClientStore` - Client configurations
//! - `ProductOSOIDCGrantStore` - Authorization grants
//! - `ProductOSOIDCTokenStore` - Issued tokens
//! - `ProductOSOIDCTransactionStore` - Pending transactions
//! - `ProductOSOIDCScopeStore` - Available scopes
//!
//! ## Error Handling
//!
//! Most methods return `Result<T, WebError>` for server operations. The `WebError` type from
//! `oxide-auth-axum` provides standard OAuth/OIDC error responses.

#![warn(missing_docs)]
#![allow(unexpected_cfgs)]

#[cfg(feature = "server")]
mod audit_diagnostics;
#[cfg(feature = "server")]
mod errors;
#[cfg(feature = "server")]
mod events;
#[cfg(feature = "server")]
mod http_diagnostics;
#[cfg(feature = "server")]
mod oidc_handler;
#[cfg(feature = "server")]
mod response;
#[cfg(feature = "server")]
mod security_audit;
#[cfg(feature = "server")]
mod token_diagnostics;
#[cfg(all(test, feature = "server"))]
mod token_endpoint_diagnostics_tests;
#[cfg(feature = "server")]
mod token_lifecycle;

#[cfg(feature = "server")]
pub use errors::{OAuthOidcError, Result as OAuthOidcResult};

#[cfg(feature = "server")]
mod authorizer;
#[cfg(feature = "cimd")]
pub mod cimd;
#[cfg(feature = "dcr")]
mod dcr;
#[cfg(feature = "server")]
mod issuer;
#[cfg(feature = "server")]
mod registrar;
#[cfg(feature = "server")]
mod relational_store;
#[cfg(feature = "server")]
mod scopes;
#[cfg(feature = "server")]
mod solicitor;

#[cfg(feature = "server")]
use parking_lot::Mutex;
#[cfg(feature = "server")]
use std::borrow::Cow;
#[cfg(feature = "server")]
use std::collections::HashMap;
#[cfg(feature = "server")]
use std::str::FromStr;
#[cfg(feature = "server")]
use std::sync::Arc;
#[cfg(feature = "server")]
use uuid::Uuid;

#[cfg(feature = "server")]
pub use crate::events::ALL as EVENT_DESCRIPTORS;
#[cfg(feature = "server")]
pub use crate::response::{OAuthRequest, OAuthResource, OAuthResponse, WebError};
#[cfg(feature = "server")]
pub use crate::security_audit::{
    SecurityAuditError, SecurityDecisionAuditor, SecurityDecisionOutcome, SecurityDecisionRecord,
};
#[cfg(feature = "server")]
pub use oxide_auth::endpoint::{WebRequest, WebResponse};

#[cfg(feature = "server")]
use oxide_auth::{
    code_grant::{error::AccessTokenErrorType, extensions::Pkce},
    primitives::{
        grant::Extensions, prelude::ClientUrl as OAuthClientUrl, prelude::Scope as OAuthScope,
        registrar::ExactUrl,
    },
};

#[cfg(feature = "server")]
use chrono::{Duration, Utc};
#[cfg(feature = "server")]
use url::Url;

#[cfg(feature = "server")]
use authorizer::*;
#[cfg(feature = "dcr")]
pub use dcr::{DcrClientRegistration, DcrError, DcrPolicy};
#[cfg(feature = "server")]
use issuer::*;
#[cfg(feature = "server")]
use product_os_store::ProductOSRelationalStore;
#[cfg(feature = "server")]
use registrar::*;
#[cfg(feature = "server")]
pub use registrar::{
    AccessTokenAuthenticationError, ProductOSOIDC2Application, ProductOSOIDC2Client,
    ProductOSOIDCAccessToken, ProductOSOIDCClientAuthenticationMethod,
};
#[cfg(feature = "server")]
use scopes::*;
#[cfg(feature = "server")]
use solicitor::*;

#[cfg(feature = "server")]
pub use crate::oidc_handler::register_oidc_routes;
#[cfg(feature = "server")]
pub use crate::relational_store::setup_oidc_store;

#[cfg(feature = "cimd")]
pub use cimd::{
    CimdClientMetadata, CimdDocumentFetcher, CimdError, CimdFetchCause, CimdFetchFailure,
    CimdResolver, ResolvedCimdClient,
};

#[cfg(feature = "server")]
use product_os_capabilities::{async_trait, Feature, RegistryFeature};
#[cfg(feature = "server")]
use product_os_router::shared::{
    Body, HeaderMap, IntoResponse, Response, ResponseBuilder, StatusCode,
};
#[cfg(feature = "server")]
use product_os_router::ProductOSRouter;

/// The main OAuth 2.0 and OIDC server implementation.
///
/// `ProductOSOIDCServer` provides a complete OAuth 2.0 authorization server with OIDC support.
/// It handles client registration, authorization requests, token issuance, and more.
///
/// # Components
///
/// The server is composed of several internal components:
/// - **Registrar**: Manages client registration and retrieval
/// - **Authorizer**: Handles authorization code storage and retrieval
/// - **Issuer**: Issues and manages access tokens and refresh tokens
/// - **Solicitor**: Manages authorization transactions
/// - **Scopes**: Manages available OAuth scopes
///
/// # Example
///
/// ```rust,no_run
/// # #[cfg(feature = "server")]
/// # {
/// use std::sync::Arc;
/// use product_os_oauth_oidc::ProductOSOIDCServer;
/// use product_os_store::ProductOSRelationalStore;
///
/// # async fn example() {
/// // Create store configuration
/// let store_config = product_os_store::RelationalStore {
///     enabled: true,
///     kind: product_os_store::RelationalKind::Sqlite,
///     db_name: ":memory:".into(),
///     pool_size: 1,
///     ..Default::default()
/// };
///
/// let store = Arc::new(ProductOSRelationalStore::try_new(&store_config).unwrap());
///
/// // Create server
/// let config = serde_json::json!({
///     "issuer": "https://auth.example.com",
///     "authorization_endpoint": "https://auth.example.com/authorize",
///     "token_endpoint": "https://auth.example.com/token",
/// });
///
/// let server = ProductOSOIDCServer::new(
///     "auth_server".to_string(),
///     config,
///     store,
/// );
/// # }
/// # }
/// ```
#[cfg(feature = "server")]
#[async_trait]
pub trait AuthorizationSubjectResolver: Send + Sync {
    /// Resolve a user from trusted request authentication state. Implementors
    /// must validate their session/token and must not read a subject claim from
    /// OAuth query or form parameters.
    async fn authenticated_subject(&self, headers: &HeaderMap) -> Result<uuid::Uuid, WebError>;
}

/// Verified authorization transaction details for a host consent page.
#[cfg(feature = "server")]
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct OAuthConsentRequest {
    /// Opaque transaction identifier.
    pub transaction_id: String,
    /// OAuth client identifier bound to this transaction.
    pub client_id: String,
    /// Requested scope set bound to this transaction.
    pub scope: String,
    /// Exact redirect URI bound to this transaction.
    pub redirect_uri: String,
    /// Resource audience bound to this transaction.
    pub audience: String,
    /// Client CSRF state value stored when authorization began.
    pub state: Option<String>,
    /// Transaction expiry.
    pub expires_at: chrono::DateTime<chrono::Utc>,
}

#[cfg(feature = "server")]
#[derive(Clone)]
/// OAuth/OIDC server with optional host-authenticated consent decisions.
pub struct ProductOSOIDCServer {
    identifier: String,
    configuration: serde_json::Value,
    allowed_audiences: Vec<String>,

    registrar: ProductOSOIDC2Registrar,
    authorizer: ProductOSOIDC2Authorizer,
    issuer: ProductOSOIDC2Issuer,
    solicitor: ProductOSOIDCSolicitor,
    scopes: ProductOSOIDCScopes,
    authorization_subject_resolver: Option<Arc<dyn AuthorizationSubjectResolver>>,
    mcp_oauth_resources: Option<Vec<String>>,
    log_trace: product_os_log_trace::LogTrace,
    security_auditor: Option<Arc<dyn SecurityDecisionAuditor>>,
    #[cfg(feature = "cimd")]
    cimd: Option<(CimdResolver, CimdPolicy)>,
    #[cfg(feature = "dcr")]
    dcr: Option<DcrPolicy>,
}

/// Host policy for resolving public OAuth clients from CIMD documents.
#[cfg(feature = "cimd")]
#[derive(Clone)]
pub struct CimdPolicy {
    /// Existing application registration whose consent page serves this issuer.
    pub application: ProductOSOIDC2Application,
    /// Upper bound of scopes this issuer can grant to any CIMD client.
    pub allowed_scopes: String,
    /// Client identifiers that must not be confused with this issuer or its
    /// trusted resource servers, compared as exact strings.
    pub conflicting_identifiers: Vec<String>,
    /// Resource indicators this issuer is allowed to issue tokens for.
    pub allowed_resources: Vec<String>,
    /// Maximum authorization transaction lifetime, in minutes.
    pub transaction_lifetime_minutes: u32,
    /// Access-token lifetime, in minutes.
    pub grant_lifetime_minutes: u32,
    /// Refresh-token lifetime for CIMD clients that advertise the
    /// `refresh_token` grant. A zero value disables that grant. Refresh tokens
    /// are single-use and rotated with replay detection.
    pub refresh_lifetime_minutes: u32,
}

/*
impl Endpoint<OAuthRequest> for ProductOSOIDC {
    type Error = ();

    fn registrar(&self) -> Option<&dyn Registrar> {
        Some(&self.registrar)
    }

    fn authorizer_mut(&mut self) -> Option<&mut dyn Authorizer> {
        Some(&mut self.authorizer)
    }

    fn issuer_mut(&mut self) -> Option<&mut dyn Issuer> {
        Some(&mut self.issuer)
    }

    fn owner_solicitor(&mut self) -> Option<&mut dyn OwnerSolicitor<OAuthRequest>> {
        Some(&mut self.solicitor)
    }

    fn scopes(&mut self) -> Option<&mut dyn Scopes<OAuthRequest>> {
        Some(&mut self.scopes)
    }

    fn response(&mut self, request: Request<Body>, kind: Template) -> Result<OAuthResponse, ()> {
        match self.token(request) {
            Ok(response) => Ok(response),
            Err(_) => {
                match self.authorize(request) {
                    Ok(response) => Ok(response),
                    Err(_) => Err(())
                }
            }
        }
    }

    fn error(&mut self, err: OAuthError) -> Self::Error {
        todo!()
    }

    fn web_error(&mut self, err: WebError) -> Self::Error {
        todo!()
    }

    fn extension(&mut self) -> Option<&mut dyn oxide_auth::endpoint::Extension> {
        todo!()
    }
}
*/

// https://oauth.net/2/
// https://openid.net/specs/openid-connect-core-1_0.html
#[cfg(feature = "server")]
impl ProductOSOIDCServer {
    fn oauth_error(code: &str) -> WebError {
        WebError::InternalError(Some(code.to_owned()))
    }

    /// Creates a new OAuth/OIDC server instance.
    ///
    /// # Parameters
    ///
    /// - `identifier`: A unique identifier for this server instance
    /// - `configuration`: Server configuration as JSON (should include issuer, endpoints, etc.)
    /// - `relational_store`: Arc-wrapped relational store for persisting OAuth data
    ///
    /// # Returns
    ///
    /// A new `ProductOSOIDCServer` instance ready to handle OAuth/OIDC requests
    ///
    /// # Example
    ///
    /// ```rust,no_run
    /// # #[cfg(feature = "server")]
    /// # {
    /// use std::sync::Arc;
    /// use product_os_oauth_oidc::ProductOSOIDCServer;
    /// use product_os_store::ProductOSRelationalStore;
    ///
    /// # fn example() {
    /// # let store_config = product_os_store::RelationalStore {
    ///     enabled: true,
    ///     kind: product_os_store::RelationalKind::Sqlite,
    ///     db_name: ":memory:".into(),
    ///     pool_size: 1,
    ///     ..Default::default()
    /// };
    /// # let store = Arc::new(ProductOSRelationalStore::try_new(&store_config).unwrap());
    /// let config = serde_json::json!({
    ///     "issuer": "https://auth.example.com",
    ///     "authorization_endpoint": "https://auth.example.com/authorize",
    ///     "token_endpoint": "https://auth.example.com/token",
    /// });
    ///
    /// let server = ProductOSOIDCServer::new("my_server".to_string(), config, store);
    /// # }
    /// # }
    /// ```
    pub fn new(
        identifier: String,
        configuration: serde_json::Value,
        relational_store: Arc<ProductOSRelationalStore>,
    ) -> Self {
        let registrar = ProductOSOIDC2Registrar::new(relational_store.clone());
        let authorizer = ProductOSOIDC2Authorizer::new(relational_store.clone());
        let scopes = ProductOSOIDCScopes::new(relational_store.clone());
        let solicitor = ProductOSOIDCSolicitor::new(relational_store.clone());
        let issuer_identifier = configuration
            .get("issuer")
            .and_then(serde_json::Value::as_str)
            .filter(|value| !value.is_empty())
            .unwrap_or(&identifier)
            .to_owned();
        let mut issuer = ProductOSOIDC2Issuer::new(issuer_identifier, relational_store.clone());
        if let (Some(key_id), Some(encoded_key)) = (
            configuration
                .get("token_signing_key_id")
                .and_then(serde_json::Value::as_str),
            configuration
                .get("token_signing_private_key")
                .and_then(serde_json::Value::as_str),
        ) {
            use base64::engine::general_purpose::STANDARD;
            use base64::Engine as _;
            if let Ok(private_key) = STANDARD.decode(encoded_key) {
                if let Ok(configured) = issuer
                    .clone()
                    .with_signing_key(key_id.to_owned(), private_key)
                {
                    issuer = configured;
                }
            }
        }
        let allowed_audiences = configuration
            .get("allowed_audiences")
            .and_then(serde_json::Value::as_array)
            .map(|values| {
                values
                    .iter()
                    .filter_map(serde_json::Value::as_str)
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default();

        Self {
            identifier: identifier.clone(),
            configuration,
            allowed_audiences,

            registrar,
            authorizer,
            issuer,
            solicitor,
            scopes,
            authorization_subject_resolver: None,
            mcp_oauth_resources: None,
            log_trace: product_os_log_trace::LogTrace::noop(),
            security_auditor: None,
            #[cfg(feature = "cimd")]
            cimd: None,
            #[cfg(feature = "dcr")]
            dcr: None,
        }
    }

    /// Injects the consuming application's event hook for OAuth/OIDC endpoints.
    pub fn with_log_trace(mut self, log_trace: product_os_log_trace::LogTrace) -> Self {
        self.log_trace = log_trace;
        self.issuer = self.issuer.with_log_trace(self.log_trace.clone());
        #[cfg(feature = "cimd")]
        if let Some((resolver, _)) = self.cimd.as_mut() {
            *resolver = resolver.clone().with_log_trace(self.log_trace.clone());
        }
        self
    }

    /// Injects the consuming application's acknowledged durable audit writer.
    /// HTTP OAuth decisions are not returned to callers if this writer fails.
    pub fn with_security_decision_auditor(
        mut self,
        auditor: Arc<dyn SecurityDecisionAuditor>,
    ) -> Self {
        self.security_auditor = Some(auditor);
        self
    }

    /// Persists one authentication or authorization decision before its
    /// associated response or credential is released to the caller.
    pub async fn record_security_decision(
        &self,
        record: SecurityDecisionRecord,
    ) -> Result<(), SecurityAuditError> {
        audit_diagnostics::record(&self.log_trace, self.security_auditor.as_deref(), record).await
    }

    pub(crate) fn emit_http_event(
        &self,
        operation: &'static str,
        status: u16,
        reason: Option<&'static str>,
        internal_failure: bool,
        context: product_os_log_trace::EventContext,
        original: Option<(u16, &'static str)>,
    ) {
        http_diagnostics::emit(
            &self.log_trace,
            operation,
            status,
            reason,
            internal_failure,
            context,
            original,
        );
    }

    /// Enable constrained Dynamic Client Registration for compatible public
    /// clients. The policy must provide exact HTTPS redirect URI and scope
    /// allowlists; registrations are public clients and require PKCE S256.
    #[cfg(feature = "dcr")]
    pub fn with_dcr_support(mut self, policy: DcrPolicy) -> Self {
        self.dcr = Some(policy);
        self
    }

    /// Register a public OAuth client under the configured DCR policy.
    #[cfg(feature = "dcr")]
    pub async fn register_dynamic_client(
        &self,
        request: serde_json::Value,
    ) -> Result<DcrClientRegistration, DcrError> {
        self.register_dynamic_client_observed(request).await.0
    }

    #[cfg(feature = "dcr")]
    pub(crate) async fn register_dynamic_client_observed(
        &self,
        request: serde_json::Value,
    ) -> (
        Result<DcrClientRegistration, DcrError>,
        Option<(&'static str, &'static str)>,
    ) {
        let mut storage_detail = None;
        let result = match self.dcr.as_ref() {
            Some(policy) => {
                dcr::register_client(&self.registrar, policy, request, &mut storage_detail).await
            }
            None => Err(DcrError::Unavailable("dcr_not_enabled")),
        };
        (result, storage_detail)
    }

    /// Returns whether constrained Dynamic Client Registration is enabled.
    #[cfg(feature = "dcr")]
    pub fn dcr_supported(&self) -> bool {
        self.dcr.is_some()
    }

    /// Configure the host application's trusted user-session resolver for the
    /// HTTP consent decision route. Without this resolver, that route fails
    /// closed instead of issuing a user authorization with an ambiguous owner.
    pub fn with_authorization_subject_resolver(
        mut self,
        resolver: Arc<dyn AuthorizationSubjectResolver>,
    ) -> Self {
        self.authorization_subject_resolver = Some(resolver);
        self
    }

    /// Restrict tokens to exact audiences configured by this resource-server
    /// owner. An empty list leaves token issuance disabled for all audiences.
    pub fn with_allowed_audiences(
        mut self,
        allowed_audiences: Vec<String>,
    ) -> Result<Self, WebError> {
        let unique: std::collections::BTreeSet<_> = allowed_audiences.iter().collect();
        if allowed_audiences.is_empty()
            || unique.len() != allowed_audiences.len()
            || allowed_audiences.iter().any(|audience| {
                audience.trim().is_empty() || audience.chars().any(char::is_control)
            })
        {
            return Err(WebError::Query);
        }
        self.allowed_audiences = allowed_audiences;
        Ok(self)
    }

    /// Configure the stable ML-DSA-65 key used to sign issued tokens.
    /// The deployment must supply a persisted key so signatures survive restarts.
    pub fn with_token_signing_key(
        mut self,
        key_id: String,
        private_key_pkcs8: Vec<u8>,
    ) -> Result<Self, WebError> {
        self.issuer = self
            .issuer
            .with_signing_key(key_id, private_key_pkcs8)
            .map_err(|_| WebError::InternalError(None))?;
        Ok(self)
    }

    /// Indicates whether a valid issuer-owned ML-DSA-65 signing key is configured.
    pub fn has_token_signing_key(&self) -> bool {
        self.issuer.has_signing_key()
    }

    /// Indicates whether token audiences are constrained to an explicit allowlist.
    pub fn has_allowed_audiences(&self) -> bool {
        !self.allowed_audiences.is_empty()
    }

    /// Indicates whether the server is configured to issue tokens safely.
    pub fn token_issuance_is_configured(&self) -> bool {
        self.has_token_signing_key() && self.has_allowed_audiences()
    }

    /// Return the active ML-DSA-65 public key using the RFC 9964 AKP JWK profile.
    pub async fn jwks(&self) -> Result<OAuthResponse, WebError> {
        use base64::engine::general_purpose::URL_SAFE_NO_PAD;
        use base64::Engine as _;

        let public_key = self
            .issuer
            .public_signing_key()
            .map_err(|_| WebError::InternalError(None))?;
        let keys = serde_json::json!({
            "keys": [{
                "kty": "AKP",
                "alg": "ML-DSA-65",
                "use": "sig",
                "kid": self.issuer.key_id(),
                "pub": URL_SAFE_NO_PAD.encode(public_key),
            }]
        });
        let mut response = OAuthResponse::default();
        response.body_json(&keys.to_string())?;
        Ok(response)
    }

    fn is_allowed_audience(&self, audience: &str) -> bool {
        !audience.is_empty()
            && self
                .allowed_audiences
                .iter()
                .any(|allowed| allowed == audience)
            && self.mcp_oauth_resources.as_ref().map_or(true, |resources| {
                resources.iter().any(|resource| resource == audience)
            })
            && {
                #[cfg(feature = "cimd")]
                {
                    self.cimd.as_ref().map_or(true, |(_, policy)| {
                        policy
                            .allowed_resources
                            .iter()
                            .any(|resource| resource == audience)
                    })
                }
                #[cfg(not(feature = "cimd"))]
                {
                    true
                }
            }
    }

    /// Enable the MCP OAuth profile for an explicit set of protected resources.
    ///
    /// This profile advertises authorization code with PKCE S256, requires a
    /// resource indicator on authorization and token requests, and binds each
    /// grant to one allowlisted resource. Resource URLs must be HTTPS, except
    /// loopback HTTP URLs used for local development.
    pub fn with_mcp_oauth_profile(
        mut self,
        mut allowed_resources: Vec<String>,
    ) -> Result<Self, WebError> {
        if allowed_resources.is_empty() {
            return Err(WebError::Query);
        }
        for field in ["issuer", "authorization_endpoint", "token_endpoint"] {
            let value = self
                .configuration
                .get(field)
                .and_then(serde_json::Value::as_str)
                .ok_or(WebError::Query)?;
            let parsed = Url::parse(value).map_err(|_| WebError::Query)?;
            if !matches!(parsed.scheme(), "https" | "http")
                || parsed.host_str().is_none()
                || !parsed.username().is_empty()
                || parsed.password().is_some()
                || parsed.query().is_some()
                || parsed.fragment().is_some()
                || (parsed.scheme() == "http"
                    && !parsed.host_str().is_some_and(|host| {
                        host.eq_ignore_ascii_case("localhost")
                            || host == "127.0.0.1"
                            || host == "[::1]"
                            || host == "::1"
                    }))
            {
                return Err(WebError::Query);
            }
        }
        if let Some(value) = self
            .configuration
            .get("introspection_endpoint")
            .and_then(serde_json::Value::as_str)
        {
            let parsed = Url::parse(value).map_err(|_| WebError::Query)?;
            if !matches!(parsed.scheme(), "https" | "http")
                || parsed.host_str().is_none()
                || !parsed.username().is_empty()
                || parsed.password().is_some()
                || parsed.query().is_some()
                || parsed.fragment().is_some()
                || (parsed.scheme() == "http"
                    && !parsed.host_str().is_some_and(|host| {
                        host.eq_ignore_ascii_case("localhost")
                            || host == "127.0.0.1"
                            || host == "[::1]"
                            || host == "::1"
                    }))
            {
                return Err(WebError::Query);
            }
        }
        for resource in &allowed_resources {
            let parsed = Url::parse(resource).map_err(|_| WebError::Query)?;
            if !matches!(parsed.scheme(), "https" | "http")
                || parsed.host_str().is_none()
                || !parsed.username().is_empty()
                || parsed.password().is_some()
                || parsed.fragment().is_some()
                || parsed.query().is_some()
                || (parsed.scheme() == "http"
                    && !parsed.host_str().is_some_and(|host| {
                        host.eq_ignore_ascii_case("localhost")
                            || host == "127.0.0.1"
                            || host == "[::1]"
                            || host == "::1"
                    }))
            {
                return Err(WebError::Query);
            }
        }
        allowed_resources.sort();
        allowed_resources.dedup();
        self.allowed_audiences = allowed_resources.clone();
        self.mcp_oauth_resources = Some(allowed_resources);
        Ok(self)
    }

    fn is_mcp_protected_resource(&self, resource: &str) -> bool {
        self.mcp_oauth_resources
            .as_ref()
            .is_some_and(|allowed| allowed.iter().any(|candidate| candidate == resource))
    }

    async fn authenticate_client(
        &self,
        client_id: &str,
        client_secret: Option<&str>,
    ) -> Result<ProductOSOIDC2Client, WebError> {
        self.authenticate_client_observed(client_id, client_secret, None)
            .await
    }

    async fn authenticate_client_observed(
        &self,
        client_id: &str,
        client_secret: Option<&str>,
        mut observation: Option<&mut token_lifecycle::Observation<'_>>,
    ) -> Result<ProductOSOIDC2Client, WebError> {
        if let Some(observation) = observation.as_deref_mut() {
            observation.failure("client_lookup", "client_lookup_failed");
        }
        let client = match self.registrar.get_client_with_cause(client_id).await {
            Ok(Some(client)) => client,
            Ok(None) => {
                if let Some(observation) = observation.as_deref_mut() {
                    observation.rejected("client_lookup", "client_unknown");
                }
                return Err(Self::oauth_error("invalid_client"));
            }
            Err(error) => {
                if let Some(observation) = observation.as_deref_mut() {
                    observation.storage_error("client_lookup", &error);
                }
                return Err(Self::oauth_error("invalid_client"));
            }
        };
        let authenticated = if client.is_public_client() {
            client_secret.is_none()
        } else {
            client_secret.is_some_and(|secret| client.verify_secret(secret.as_bytes()).is_ok())
        };
        if authenticated {
            Ok(client)
        } else {
            if let Some(observation) = observation {
                observation.rejected("client_authentication", "client_authentication_failed");
            }
            Err(Self::oauth_error("invalid_client"))
        }
    }

    /// Enable CIMD lookup for public clients that identify themselves with an
    /// HTTPS metadata-document URL. Explicitly registered non-URL clients keep
    /// using the existing registration path.
    #[cfg(feature = "cimd")]
    pub fn with_cimd_support(mut self, policy: CimdPolicy) -> Self {
        if self.allowed_audiences.is_empty() {
            self.allowed_audiences = policy.allowed_resources.clone();
        }
        self.cimd = Some((
            CimdResolver::default().with_log_trace(self.log_trace.clone()),
            policy,
        ));
        self
    }

    /// Enable CIMD lookup with an application-supplied safe fetcher, for
    /// deployments that apply outbound network policy outside this crate.
    #[cfg(feature = "cimd")]
    pub fn with_cimd_resolver(mut self, resolver: CimdResolver, policy: CimdPolicy) -> Self {
        if self.allowed_audiences.is_empty() {
            self.allowed_audiences = policy.allowed_resources.clone();
        }
        self.cimd = Some((resolver.with_log_trace(self.log_trace.clone()), policy));
        self
    }

    /// Resolve current validated CIMD metadata for a client, when the
    /// identifier uses the CIMD URL form.
    #[cfg(feature = "cimd")]
    pub async fn cimd_client_metadata(
        &self,
        client_id: &str,
    ) -> Result<Option<ResolvedCimdClient>, WebError> {
        if !client_id.starts_with("https://") {
            return Ok(None);
        }
        let (resolver, _) = self.cimd.as_ref().ok_or(WebError::Query)?;
        resolver
            .resolve(client_id)
            .await
            .map(Some)
            .map_err(|_| WebError::Query)
    }

    /// Resolve CIMD metadata while preserving its stable, data-free error category.
    /// Consumers can use this at a request boundary to apply their own event policy.
    #[cfg(feature = "cimd")]
    pub async fn cimd_client_metadata_diagnostic(
        &self,
        client_id: &str,
    ) -> Result<Option<ResolvedCimdClient>, CimdError> {
        if !client_id.starts_with("https://") {
            return Ok(None);
        }
        let (resolver, _) = self
            .cimd
            .as_ref()
            .ok_or(CimdError::TemporarilyUnavailable)?;
        resolver.resolve(client_id).await.map(Some)
    }

    #[cfg(feature = "cimd")]
    async fn resolve_cimd_client(
        &self,
        client_id: &str,
    ) -> Result<Option<CimdClientMetadata>, WebError> {
        if !client_id.starts_with("https://") {
            return Ok(None);
        }
        let (resolver, policy) = self.cimd.as_ref().ok_or(WebError::Query)?;
        if self
            .registrar
            .get_client(client_id)
            .await
            .map_err(|_| WebError::InternalError(None))?
            .is_some_and(|registered| !registered.is_cimd_registration())
        {
            return Ok(None);
        }
        if self
            .configuration
            .get("issuer")
            .and_then(|value| value.as_str())
            .is_some_and(|issuer| issuer == client_id)
            || policy
                .conflicting_identifiers
                .iter()
                .any(|identifier| identifier == client_id)
        {
            return Err(WebError::InternalError(Some(
                AccessTokenErrorType::InvalidClient.to_string(),
            )));
        }
        let resolved = match resolver.resolve(client_id).await {
            Ok(resolved) => resolved,
            Err(CimdError::ClientIdMismatch) => {
                self.issuer
                    .revoke_by_client_id(client_id)
                    .await
                    .map_err(|_| WebError::InternalError(None))?;
                return Err(WebError::InternalError(Some(
                    AccessTokenErrorType::InvalidClient.to_string(),
                )));
            }
            Err(CimdError::TemporarilyUnavailable) => return Err(WebError::TemporarilyUnavailable),
            Err(_) => {
                return Err(WebError::InternalError(Some(
                    AccessTokenErrorType::InvalidClient.to_string(),
                )))
            }
        };
        let app = policy.application.clone();
        let refresh_requested = resolved
            .metadata
            .grant_types
            .iter()
            .any(|grant| grant == "refresh_token");
        if refresh_requested && policy.refresh_lifetime_minutes == 0 {
            return Err(WebError::InternalError(Some(
                AccessTokenErrorType::InvalidClient.to_string(),
            )));
        }
        self.registrar
            .register_application(app.clone())
            .await
            .map_err(|_| WebError::InternalError(None))?;
        let allowed_scopes = policy
            .allowed_scopes
            .split_ascii_whitespace()
            .filter(|scope| *scope != "offline_access" || refresh_requested)
            .collect::<Vec<_>>()
            .join(" ");
        let scope =
            OAuthScope::from_str(&allowed_scopes).map_err(|_| WebError::InternalError(None))?;
        let mut redirects = resolved.metadata.redirect_uris.iter();
        let first = redirects.next().ok_or_else(|| WebError::Query)?;
        let first_url = Url::parse(first).map_err(|_| WebError::Query)?;
        let mut client = ProductOSOIDC2Client::new_public(
            client_id.to_owned(),
            app.app_id,
            first_url,
            scope,
            Duration::minutes(i64::from(policy.transaction_lifetime_minutes)),
            Duration::minutes(i64::from(policy.grant_lifetime_minutes)),
            Duration::minutes(if refresh_requested {
                i64::from(policy.refresh_lifetime_minutes)
            } else {
                0
            }),
        );
        client.mark_cimd();
        for redirect in redirects {
            client.add_redirect_uri(Url::parse(redirect).map_err(|_| WebError::Query)?);
        }
        self.registrar
            .register_client(client)
            .await
            .map_err(|_| WebError::Query)?;
        Ok(Some(resolved.metadata))
    }

    /// Persist a client which may request tokens from this authorization server.
    ///
    /// Registration is deliberately explicit: callers can create separate clients for
    /// relay agents and mobile participants, each with only the scopes appropriate to
    /// that role and relay context. Refresh tokens are opaque, single-use credentials;
    /// a rotated-token replay revokes only its persisted token family.
    pub async fn register_client(&self, client: ProductOSOIDC2Client) -> Result<(), ()> {
        self.registrar.register_client(client).await
    }

    /// Remove a client registration and revoke its access and refresh tokens.
    /// Token validation also requires the client registration to remain active.
    pub async fn deregister_client(&self, client_id: String) -> Result<(), ()> {
        self.issuer.revoke_by_client_id(&client_id).await?;
        self.registrar.deregister_client(client_id).await
    }

    /// Persist the application record used to resolve a client to its consent
    /// page. Authorization-code clients require this registration before the
    /// `/authorize` endpoint can begin a consent transaction.
    pub async fn register_application(
        &self,
        application: ProductOSOIDC2Application,
    ) -> Result<(), ()> {
        self.registrar.register_application(application).await
    }

    /// Persist a scope made available to a registered application.
    ///
    /// A relay authority uses this to expose narrowly scoped permissions such as
    /// `relay.agent` and `relay.mobile`, rather than treating a shared bootstrap
    /// string as a credential.
    pub async fn add_scope(
        &self,
        app_id: String,
        name: String,
        description: String,
    ) -> Result<(), ()> {
        self.scopes.add_scope(app_id, name, description).await
    }

    /// Validates an issued access token against the persist…15040 tokens truncated… self
                    .authorization_error_redirect(&transaction, "access_denied")
                    .map(Some),
                OIDCTransactionState::Authorized => match &transaction.method {
                    OIDCTransactionMethod::AuthorizationCode(state) => {
                        match self
                            .registrar
                            .get_grant_lifetime(transaction.pre_grant.client_id.as_str())
                            .await
                        {
                            Ok(duration) => {
                                match self
                                    .solicitor
                                    .grant(&transaction, subject, duration, None)
                                    .await
                                {
                                    Ok(approved_grant) => {
                                        let result =
                                            self.authorizer.authorize(approved_grant, None).await;

                                        match result {
                                            Ok(code) => {
                                                let mut url =
                                                    Url::from(transaction.pre_grant.redirect_uri);

                                                {
                                                    let mut query = url.query_pairs_mut();
                                                    query.append_pair("code", code.as_str());
                                                    if let Some(state) = state.as_deref() {
                                                        query.append_pair("state", state);
                                                    }
                                                    if let Some(issuer) = self
                                                        .configuration
                                                        .get("issuer")
                                                        .and_then(|value| value.as_str())
                                                    {
                                                        query.append_pair("iss", issuer);
                                                    }
                                                }

                                                Ok(Some(url.to_string()))
                                            }
                                            Err(_) => Err(WebError::InternalError(Some(
                                                "Failed to generate code".to_string(),
                                            ))),
                                        }
                                    }
                                    Err(_) => Err(WebError::InternalError(Some(
                                        "Failed to generate grant".to_string(),
                                    ))),
                                }
                            }
                            Err(_) => Err(WebError::InternalError(Some(
                                "Invalid grant duration".to_string(),
                            ))),
                        }
                    }
                    OIDCTransactionMethod::AuthorizationCodePKCE(
                        state,
                        pkce,
                        challenge,
                        challenge_method,
                    ) => {
                        let mut extensions = Extensions::new();

                        match challenge {
                            Some(c) => {
                                extensions.set(&pkce, c.clone());
                            }
                            None => {
                                return Err(WebError::InternalError(Some(
                                    "Invalid challenge".to_string(),
                                )))
                            }
                        };

                        match self
                            .registrar
                            .get_grant_lifetime(transaction.pre_grant.client_id.as_str())
                            .await
                        {
                            Ok(duration) => {
                                match self
                                    .solicitor
                                    .grant(&transaction, subject, duration, Some(extensions))
                                    .await
                                {
                                    Ok(mut approved_grant) => {
                                        let redirect_uri =
                                            approved_grant.grant.redirect_uri.clone();
                                        approved_grant.challenge_method =
                                            ApprovedGrant::get_challenge_method_value(
                                                challenge_method.clone(),
                                            );

                                        let result =
                                            self.authorizer.authorize(approved_grant, None).await;

                                        match result {
                                            Ok(code) => {
                                                let mut url = redirect_uri;
                                                {
                                                    let mut query = url.query_pairs_mut();
                                                    query.append_pair("code", code.as_str());
                                                    if let Some(state) = state.as_deref() {
                                                        query.append_pair("state", state);
                                                    }
                                                    if let Some(issuer) = self
                                                        .configuration
                                                        .get("issuer")
                                                        .and_then(|value| value.as_str())
                                                    {
                                                        query.append_pair("iss", issuer);
                                                    }
                                                }

                                                Ok(Some(url.to_string()))
                                            }
                                            Err(_) => Err(WebError::InternalError(Some(
                                                "Failed to generate code".to_string(),
                                            ))),
                                        }
                                    }
                                    Err(_) => Err(WebError::InternalError(Some(
                                        "Failed to generate grant".to_string(),
                                    ))),
                                }
                            }
                            Err(_) => Err(WebError::InternalError(Some(
                                "Invalid grant duration".to_string(),
                            ))),
                        }
                    }
                    OIDCTransactionMethod::AuthorizationDeviceCode(d_code, u_code) => {
                        if user_code.is_some() && user_code.unwrap().eq(u_code) {
                            match self
                                .registrar
                                .get_grant_lifetime(transaction.pre_grant.client_id.as_str())
                                .await
                            {
                                Ok(duration) => {
                                    match self
                                        .solicitor
                                        .grant(&transaction, subject, duration, None)
                                        .await
                                    {
                                        Ok(approved_grant) => {
                                            let result = self
                                                .authorizer
                                                .authorize(approved_grant, Some(d_code.to_string()))
                                                .await;

                                            match result {
                                                Ok(_) => Ok(None),
                                                Err(_) => Err(WebError::InternalError(Some(
                                                    AccessTokenErrorType::UnauthorizedClient
                                                        .to_string(),
                                                ))),
                                            }
                                        }
                                        Err(_) => Err(WebError::InternalError(Some(
                                            "Failed to generate grant".to_string(),
                                        ))),
                                    }
                                }
                                Err(_) => Err(WebError::InternalError(Some(
                                    "Invalid grant duration".to_string(),
                                ))),
                            }
                        } else {
                            Err(WebError::InternalError(Some(
                                "Invalid user code".to_string(),
                            )))
                        }
                    }
                },
            },
            Err(e) => Err(e),
        }
    }

    async fn access_token_grant(
        &self,
        _: HashMap<String, String>,
        body: serde_json::Value,
    ) -> Result<IssuedTokens, WebError> {
        match body.as_object() {
            None => return Err(WebError::Body),
            Some(b) => {
                /*
                let grant_type = match b.get("grant_type") {
                    Some(v) => {
                        match v.as_str() {
                            None => return Err(WebError::Body),
                            Some(v) => v
                        }
                    },
                    None => return Err(WebError::Body)
                };
                */

                let code = match b.get("code") {
                    Some(v) => match v.as_str() {
                        None => return Err(WebError::Body),
                        Some(v) => v,
                    },
                    None => return Err(WebError::Body),
                };

                let client_id = match b.get("client_id") {
                    Some(v) => match v.as_str() {
                        None => return Err(WebError::Body),
                        Some(v) => v,
                    },
                    None => return Err(WebError::Body),
                };

                let client_secret = match b.get("client_secret") {
                    Some(v) => match v.as_str() {
                        None => return Err(WebError::Body),
                        Some(v) => v,
                    },
                    None => "",
                };

                let code_verifier = match b.get("code_verifier") {
                    Some(v) => match v.as_str() {
                        None => return Err(WebError::Body),
                        Some(v) => v,
                    },
                    None => "",
                };

                let redirect_uri = match b.get("redirect_uri") {
                    Some(v) => match v.as_str() {
                        None => return Err(WebError::Body),
                        Some(v) => v,
                    },
                    None => return Err(WebError::Body),
                };

                let supplied_client_secret =
                    b.get("client_secret").and_then(serde_json::Value::as_str);
                self.authenticate_client(client_id, supplied_client_secret)
                    .await?;

                match self.authorizer.extract(code.as_ref()).await {
                    // Exact errors are intentionally not returned to OAuth clients.
                    Ok(result) => match result {
                        Some(approved_grant) => {
                            if client_id != approved_grant.grant.client_id {
                                return Err(WebError::InternalError(Some(
                                    AccessTokenErrorType::InvalidClient.to_string(),
                                )));
                            };
                            if self.mcp_oauth_resources.is_some()
                                && b.get("resource").and_then(|value| value.as_str())
                                    != Some(approved_grant.audience.as_str())
                            {
                                return Err(Self::oauth_error("invalid_target"));
                            }
                            #[cfg(feature = "cimd")]
                            if self.cimd.is_some()
                                && b.get("resource").and_then(|value| value.as_str())
                                    != Some(approved_grant.audience.as_str())
                            {
                                return Err(Self::oauth_error("invalid_target"));
                            }
                            if redirect_uri != approved_grant.grant.redirect_uri.as_str() {
                                return Err(WebError::InternalError(Some(
                                    AccessTokenErrorType::InvalidClient.to_string(),
                                )));
                            };

                            let client = match self.registrar.get_client(client_id.as_ref()).await {
                                Ok(Some(c)) => c,
                                _ => {
                                    return Err(WebError::InternalError(Some(
                                        AccessTokenErrorType::UnauthorizedClient.to_string(),
                                    )))
                                }
                            };

                            let pkce = Pkce::required();
                            let pkce_challenge =
                                approved_grant.grant.extensions.clone().remove(&pkce);
                            if client.is_public_client() {
                                if pkce_challenge.is_none() {
                                    return Err(WebError::InternalError(Some(
                                        AccessTokenErrorType::UnauthorizedClient.to_string(),
                                    )));
                                }
                            } else if client.verify_secret(client_secret.as_bytes()).is_err() {
                                // PKCE supplements, but does not replace, the
                                // authentication required for confidential clients.
                                return Err(WebError::InternalError(Some(
                                    AccessTokenErrorType::UnauthorizedClient.to_string(),
                                )));
                            }
                            if let Some(pkce_challenge) = pkce_challenge {
                                if pkce
                                    .verify(Some(pkce_challenge), Some(Cow::from(code_verifier)))
                                    .is_err()
                                {
                                    return Err(WebError::InternalError(Some(
                                        AccessTokenErrorType::UnauthorizedClient.to_string(),
                                    )));
                                }
                            }

                            match self.issuer.issue(approved_grant, client, None).await {
                                Ok(i) => Ok(i),
                                Err(_) => Err(WebError::InternalError(Some(
                                    AccessTokenErrorType::InvalidGrant.to_string(),
                                ))),
                            }
                        }
                        None => Err(WebError::InternalError(Some(
                            AccessTokenErrorType::InvalidGrant.to_string(),
                        ))),
                    },
                    Err(_) => Err(WebError::InternalError(Some(
                        AccessTokenErrorType::UnauthorizedClient.to_string(),
                    ))),
                }
            }
        }
    }

    async fn refresh_token_grant(
        &self,
        _: HashMap<String, String>,
        body: serde_json::Value,
    ) -> Result<RefreshedTokens, WebError> {
        let mut observation = token_lifecycle::Observation::new(&self.log_trace, "refresh_grant");
        let result = self
            .refresh_token_grant_observed(body, &mut observation)
            .await;
        observation.finish(
            result
                .as_ref()
                .ok()
                .map(|_| ("rotation", "rotation_returned")),
        );
        result
    }

    async fn refresh_token_grant_observed(
        &self,
        body: serde_json::Value,
        observation: &mut token_lifecycle::Observation<'_>,
    ) -> Result<RefreshedTokens, WebError> {
        observation.rejected("request_validation", "invalid_request_shape");
        let body = body.as_object().ok_or(WebError::Body)?;
        let refresh_token = body
            .get("refresh_token")
            .and_then(serde_json::Value::as_str)
            .ok_or(WebError::Body)?;
        let client_id = body
            .get("client_id")
            .and_then(serde_json::Value::as_str)
            .ok_or(WebError::Body)?;
        let client_secret = match body.get("client_secret") {
            Some(value) => value.as_str().ok_or(WebError::Body)?,
            None => "",
        };
        let scope = match body.get("scope") {
            Some(value) => Some(value.as_str().ok_or(WebError::Body)?),
            None => None,
        };

        observation.failure("client_lookup", "client_lookup_failed");
        let client = match self.registrar.get_client_with_cause(client_id).await {
            Ok(Some(client)) => client,
            Ok(None) => {
                observation.rejected("client_lookup", "client_unknown");
                return Err(WebError::InternalError(Some(
                    AccessTokenErrorType::UnauthorizedClient.to_string(),
                )));
            }
            Err(error) => {
                observation.storage_error("client_lookup", &error);
                return Err(WebError::InternalError(Some(
                    AccessTokenErrorType::UnauthorizedClient.to_string(),
                )));
            }
        };
        let client_is_authenticated = if client.is_public_client() {
            client_secret.is_empty()
        } else {
            client.verify_secret(client_secret.as_bytes()).is_ok()
        };
        if !client_is_authenticated {
            observation.rejected("client_authentication", "client_authentication_failed");
            return Err(WebError::InternalError(Some(
                AccessTokenErrorType::UnauthorizedClient.to_string(),
            )));
        }

        observation.failure("grant_recovery", "grant_recovery_failed");
        match self.issuer.recover_refresh(refresh_token).await {
            Ok(Some(approved_grant)) => {
                if client_id != approved_grant.grant.client_id {
                    observation.rejected("client_binding", "client_mismatch");
                    return Err(WebError::InternalError(Some(
                        AccessTokenErrorType::InvalidClient.to_string(),
                    )));
                }
                if self.mcp_oauth_resources.is_some()
                    && body.get("resource").and_then(serde_json::Value::as_str)
                        != Some(approved_grant.audience.as_str())
                {
                    observation.rejected("resource_binding", "resource_mismatch");
                    return Err(Self::oauth_error("invalid_target"));
                }
                #[cfg(feature = "cimd")]
                if self.cimd.is_some()
                    && body.get("resource").and_then(serde_json::Value::as_str)
                        != Some(approved_grant.audience.as_str())
                {
                    observation.rejected("resource_binding", "resource_mismatch");
                    return Err(Self::oauth_error("invalid_target"));
                }
                if scope.is_some_and(|scope| !scope_matches(scope, &approved_grant.grant.scope)) {
                    observation.rejected("scope_validation", "scope_mismatch");
                    return Err(WebError::InternalError(Some(
                        AccessTokenErrorType::InvalidScope.to_string(),
                    )));
                }
                observation.failure("rotation", "rotation_not_confirmed");
                self.issuer
                    .rotate_refresh(refresh_token, approved_grant, client)
                    .await
                    .map_err(|_| {
                        WebError::InternalError(Some(
                            AccessTokenErrorType::InvalidGrant.to_string(),
                        ))
                    })
            }
            Ok(None) => {
                observation.rejected("grant_recovery", "refresh_grant_expired");
                Err(WebError::InternalError(Some(
                    AccessTokenErrorType::InvalidGrant.to_string(),
                )))
            }
            Err(_) => {
                observation.failure("replay_check", "grant_recovery_failed");
                let _ = self
                    .issuer
                    .revoke_replayed_refresh(refresh_token, client_id)
                    .await;
                observation.failure("grant_recovery", "grant_recovery_failed");
                Err(WebError::InternalError(Some(
                    AccessTokenErrorType::InvalidGrant.to_string(),
                )))
            }
        }
    }

    async fn client_credentials_grant(
        &self,
        query: HashMap<String, String>,
        body: serde_json::Value,
    ) -> Result<IssuedTokens, WebError> {
        reject_request_supplied_subject(&query, &body)?;
        match body.as_object() {
            None => return Err(WebError::Body),
            Some(b) => {
                /*
                let grant_type = match b.get("grant_type") {
                    Some(v) => {
                        match v.as_str() {
                            None => return Err(WebError::Body),
                            Some(v) => v
                        }
                    },
                    None => return Err(WebError::Body)
                };
                */

                let client_id = match b.get("client_id") {
                    Some(v) => match v.as_str() {
                        None => return Err(WebError::Body),
                        Some(v) => v,
                    },
                    None => return Err(WebError::Body),
                };

                let client_secret = match b.get("client_secret") {
                    Some(v) => match v.as_str() {
                        None => return Err(WebError::Body),
                        Some(v) => v,
                    },
                    None => return Err(WebError::Body),
                };

                let scope = match b.get("scope") {
                    Some(v) => match v.as_str() {
                        None => return Err(WebError::Body),
                        Some(v) => v,
                    },
                    None => return Err(WebError::Body),
                };

                let audience = match b.get("audience") {
                    Some(v) => match v.as_str() {
                        None => return Err(WebError::Body),
                        Some(v) => v,
                    },
                    None => return Err(WebError::Body),
                };
                if !self.is_allowed_audience(audience) || self.is_mcp_protected_resource(audience) {
                    return Err(WebError::Authorization);
                }

                match self.registrar.get_client(client_id).await {
                    Ok(client) => match client {
                        None => {
                            return Err(WebError::InternalError(Some(
                                AccessTokenErrorType::UnauthorizedClient.to_string(),
                            )))
                        }
                        Some(c) => {
                            match c.verify_secret(client_secret.as_bytes()) {
                                Ok(_) => (),
                                Err(_) => {
                                    return Err(WebError::InternalError(Some(
                                        AccessTokenErrorType::UnauthorizedClient.to_string(),
                                    )))
                                }
                            }

                            let requested_scope =
                                OAuthScope::from_str(scope).map_err(|_| WebError::Body)?;
                            if !c.permits_scope(&requested_scope) {
                                return Err(WebError::InternalError(Some(
                                    AccessTokenErrorType::InvalidScope.to_string(),
                                )));
                            }
                            match self.registrar.get_grant_lifetime(client_id).await {
                                Ok(life) => {
                                    match self
                                        .solicitor
                                        .simple_grant(
                                            client_id.to_string(),
                                            None,
                                            audience.to_string(),
                                            requested_scope,
                                            life,
                                        )
                                        .await
                                    {
                                        Ok(approved_grant) => {
                                            match self.issuer.issue(approved_grant, c, None).await {
                                                Ok(i) => Ok(i),
                                                Err(_) => Err(WebError::InternalError(Some(
                                                    AccessTokenErrorType::InvalidGrant.to_string(),
                                                ))),
                                            }
                                        }
                                        Err(_) => Err(WebError::InternalError(Some(
                                            AccessTokenErrorType::UnauthorizedClient.to_string(),
                                        ))),
                                    }
                                }
                                Err(_) => Err(WebError::InternalError(Some(
                                    AccessTokenErrorType::UnauthorizedClient.to_string(),
                                ))),
                            }
                        }
                    },
                    Err(_) => Err(WebError::InternalError(Some(
                        AccessTokenErrorType::UnauthorizedClient.to_string(),
                    ))),
                }
            }
        }
    }

    async fn access_code_token_grant(
        &self,
        _: HashMap<String, String>,
        body: serde_json::Value,
    ) -> Result<IssuedTokens, WebError> {
        match body.as_object() {
            None => return Err(WebError::Body),
            Some(b) => {
                /*
                let grant_type = match b.get("grant_type") {
                    Some(v) => {
                        match v.as_str() {
                            None => return Err(WebError::Body),
                            Some(v) => v
                        }
                    },
                    None => return Err(WebError::Body)
                };
                */

                let code = match b.get("device_code") {
                    Some(v) => match v.as_str() {
                        None => return Err(WebError::Body),
                        Some(v) => v,
                    },
                    None => return Err(WebError::Body),
                };

                let state = match b.get("state") {
                    Some(v) => match v.as_str() {
                        None => None,
                        Some(v) => Some(v.to_string()),
                    },
                    None => None,
                };

                let client_id = match b.get("client_id") {
                    Some(v) => match v.as_str() {
                        None => return Err(WebError::Body),
                        Some(v) => v,
                    },
                    None => return Err(WebError::Body),
                };

                let client_secret = b.get("client_secret").and_then(serde_json::Value::as_str);
                let client = self.authenticate_client(client_id, client_secret).await?;

                match self.authorizer.extract_device(code.as_ref()).await {
                    Ok(result) => match result {
                        Some(approved_grant) => {
                            if client_id != approved_grant.grant.client_id {
                                return Err(WebError::InternalError(Some(
                                    AccessTokenErrorType::InvalidClient.to_string(),
                                )));
                            };

                            match self.issuer.issue(approved_grant, client, None).await {
                                Ok(i) => Ok(i),
                                Err(_) => Err(WebError::InternalError(Some(
                                    AccessTokenErrorType::InvalidGrant.to_string(),
                                ))),
                            }
                        }
                        None => {
                            match self
                                .solicitor
                                .verify_transaction(&code.to_string(), &"".to_string(), state, None)
                                .await
                            {
                                Ok(transaction) => match &transaction.status {
                                    OIDCTransactionState::Pending => Err(WebError::InternalError(
                                        Some("Authorization Pending".to_string()),
                                    )),
                                    OIDCTransactionState::Denied => Err(WebError::InternalError(
                                        Some(AccessTokenErrorType::UnauthorizedClient.to_string()),
                                    )),
                                    OIDCTransactionState::Authorized => {
                                        Err(WebError::InternalError(Some(
                                            AccessTokenErrorType::InvalidGrant.to_string(),
                                        )))
                                    }
                                },
                                Err(_) => Err(WebError::InternalError(Some(
                                    AccessTokenErrorType::InvalidGrant.to_string(),
                                ))),
                            }
                        }
                    },
                    Err(_) => Err(WebError::InternalError(Some(
                        AccessTokenErrorType::UnauthorizedClient.to_string(),
                    ))),
                }
            }
        }
    }

    /*
    fn dynamic_client_registration() {
        todo!()
    }

    fn assisted_token_grant() {
        todo!()
    }

    fn resource_owner_password_credentials_grant() {
        todo!()
    }
    */

    fn process_error(e: WebError) -> Response {
        let (status, message) = match &e {
            WebError::Endpoint(_)
            | WebError::Header(_)
            | WebError::Form
            | WebError::Query
            | WebError::Body
            | WebError::Encoding => (StatusCode::BAD_REQUEST, e.to_string()),
            WebError::Authorization => (StatusCode::UNAUTHORIZED, e.to_string()),
            WebError::TemporarilyUnavailable => (
                StatusCode::SERVICE_UNAVAILABLE,
                "temporarily_unavailable".to_string(),
            ),
            WebError::InternalError(Some(message)) => {
                match crate::response::oauth_error_status(message) {
                    Some(status) => (status, message.clone()),
                    None => (StatusCode::UNAUTHORIZED, message.clone()),
                }
            }
            WebError::InternalError(None) => (
                StatusCode::INTERNAL_SERVER_ERROR,
                "Internal Server Error".to_string(),
            ),
        };

        let body = serde_json::json!({ "error": message }).to_string();

        let mut builder = ResponseBuilder::default()
            .status(status)
            .header("content-type", "application/json")
            .header("cache-control", "no-store")
            .header("pragma", "no-cache");
        if matches!(e, WebError::Authorization) {
            builder = builder.header("WWW-Authenticate", "Basic realm=\"oauth\"");
        }
        builder.body(Body::from(body)).unwrap_or_default()
    }
}

#[cfg(feature = "server")]
fn consent_origin_matches(configuration: &serde_json::Value, headers: &HeaderMap) -> bool {
    let Some(origin) = headers.get("origin").and_then(|value| value.to_str().ok()) else {
        return false;
    };
    if headers
        .get("sec-fetch-site")
        .and_then(|value| value.to_str().ok())
        == Some("cross-site")
    {
        return false;
    }
    configuration
        .get("issuer")
        .and_then(serde_json::Value::as_str)
        .and_then(|issuer| Url::parse(issuer).ok())
        .filter(|issuer| issuer.scheme() == "https")
        .is_some_and(|issuer| issuer.origin().ascii_serialization() == origin)
}

#[cfg(all(test, feature = "server"))]
mod consent_origin_security_tests {
    use super::*;
    #[test]
    fn public_consent_requires_issuer_origin() {
        let config = serde_json::json!({"issuer": "https://auth.example/tenant"});
        let mut headers = HeaderMap::new();
        assert!(!consent_origin_matches(&config, &headers));
        for origin in [
            "null",
            "https://evil.example",
            "https://auth.example.evil.test",
            "http://auth.example",
        ] {
            headers.insert("origin", origin.parse().unwrap());
            assert!(!consent_origin_matches(&config, &headers));
        }
        headers.insert("origin", "https://auth.example".parse().unwrap());
        assert!(consent_origin_matches(&config, &headers));
        headers.insert("sec-fetch-site", "cross-site".parse().unwrap());
        assert!(!consent_origin_matches(&config, &headers));
    }
}

#[cfg(feature = "server")]
fn reject_request_supplied_subject(
    query: &HashMap<String, String>,
    body: &serde_json::Value,
) -> Result<(), WebError> {
    if query.contains_key("subject") || body.get("subject").is_some() {
        return Err(WebError::Body);
    }
    Ok(())
}

#[cfg(all(test, feature = "server"))]
mod authorization_subject_tests {
    use super::{reject_request_supplied_subject, ProductOSOIDCServer, WebError};
    use product_os_store::{ProductOSRelationalStore, RelationalKind, RelationalStore};
    use std::collections::HashMap;
    use std::sync::Arc;

    #[test]
    fn consent_decision_rejects_subject_in_query_or_body() {
        let body_subject = serde_json::json!({"decision": "approve", "subject": "00000000-0000-0000-0000-000000000001"});
        assert!(reject_request_supplied_subject(&HashMap::new(), &body_subject).is_err());

        let mut query = HashMap::new();
        query.insert(
            "subject".to_owned(),
            "00000000-0000-0000-0000-000000000001".to_owned(),
        );
        assert!(reject_request_supplied_subject(
            &query,
            &serde_json::json!({"decision":"approve"})
        )
        .is_err());
    }

    #[test]
    fn consent_decision_allows_subject_free_requests() {
        assert!(reject_request_supplied_subject(
            &HashMap::new(),
            &serde_json::json!({"decision":"approve"})
        )
        .is_ok());
    }

    #[tokio::test]
    async fn http_consent_decision_fails_closed_without_host_authentication() {
        let config = RelationalStore {
            enabled: true,
            kind: RelationalKind::Sqlite,
            db_name: ":memory:".to_owned(),
            ..Default::default()
        };
        let store = Arc::new(ProductOSRelationalStore::try_new(&config).unwrap());
        let server = ProductOSOIDCServer::new("oidc-test".to_owned(), serde_json::json!({}), store);
        let result = server
            .decision_from_authenticated_request(
                HashMap::new(),
                serde_json::json!({"decision":"approve"}),
                &product_os_router::shared::HeaderMap::new(),
            )
            .await;
        assert!(matches!(result, Err(WebError::Authorization)));
    }
}

#[cfg(feature = "server")]
#[async_trait]
impl Feature for ProductOSOIDCServer {
    fn identifier(&self) -> String {
        self.identifier.to_owned()
    }

    async fn register(
        &self,
        oidc_server: Arc<dyn Feature>,
        base_path: String,
        router: &mut ProductOSRouter,
    ) -> RegistryFeature {
        oidc_handler::register_oidc_routes(base_path.as_str(), router, Arc::new(self.clone()));

        let mut path = base_path;
        path.push_str("/*sub_path");

        RegistryFeature {
            identifier: "OIDCServer".to_string(),
            paths: vec![path],
            feature: Some(oidc_server),
            feature_mut: None,
        }
    }

    async fn register_mut(
        &self,
        _oidc_server: Arc<Mutex<dyn Feature>>,
        _base_path: String,
        _router: &mut ProductOSRouter,
    ) -> RegistryFeature {
        panic!("Mutable oauth not allowed to be registered")
    }

    async fn request(
        &self,
        action: &product_os_capabilities::What,
        input: &Option<serde_json::Value>,
        _semver: &str,
    ) -> Response {
        let params = HashMap::new();
        let body = input.clone().unwrap_or(serde_json::Value::Null);

        let action_str = match action {
            product_os_capabilities::What::Characteristic(s) => s.as_str(),
            product_os_capabilities::What::Id(_) => "",
        };

        let result = match action_str {
            "test" => self.test(params).await,
            "authorize" => self.authorize(params).await,
            "device_code" => self.device_code(params, body).await,
            "decision" => self.decision(params, body).await,
            "token" => self.token(params, body).await,
            "revoke" => self.revoke(params, body).await,
            "introspect" => self.introspect_rfc7662_json(body).await,
            "jwks" => self.jwks().await,
            _ => Err(WebError::InternalError(Some("Not implemented".to_string()))),
        };

        match result {
            Ok(oauth_resp) => oauth_resp.into_response(),
            Err(e) => ProductOSOIDCServer::process_error(e),
        }
    }

    async fn request_mut(
        &mut self,
        action: &product_os_capabilities::What,
        input: &Option<serde_json::Value>,
        semver: &str,
    ) -> Response {
        self.request(action, input, semver).await
    }
}
