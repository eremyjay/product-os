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

    /// Validates an issued access token against the persistent OAuth store.
    ///
    /// This is suitable for an authority which must convert an OAuth grant into
    /// a short-lived, independently signed relay enrollment credential. It
    /// rejects refresh tokens and expired access tokens.
    pub async fn authenticate_access_token(
        &self,
        token: &str,
    ) -> Result<ProductOSOIDCAccessToken, ()> {
        self.authenticate_access_token_with_context(
            token,
            product_os_log_trace::EventContext::default(),
        )
        .await
        .map_err(|_| ())
    }

    /// Validates an access token and emits a safe typed outcome through the
    /// injected consumer hook, correlated to the supplied request context.
    pub async fn authenticate_access_token_with_context(
        &self,
        token: &str,
        context: product_os_log_trace::EventContext,
    ) -> Result<ProductOSOIDCAccessToken, AccessTokenAuthenticationError> {
        let mut observation = token_diagnostics::Observation::new(&self.log_trace, context);
        let result = self
            .registrar
            .authenticate_access_token_observed(token, &mut observation.detail)
            .await;
        observation.finish(&result);

        result.map(|mut access_token| {
            access_token.issuer = self
                .configuration
                .get("issuer")
                .and_then(serde_json::Value::as_str)
                .map(str::to_owned);
            access_token
        })
    }

    /// Immediately revoke all access and refresh tokens for a user's one
    /// delegated client grant.
    pub async fn revoke_subject_client(
        &self,
        subject: uuid::Uuid,
        client_id: &str,
    ) -> Result<(), ()> {
        self.issuer
            .revoke_by_subject_and_client(subject, client_id)
            .await
    }

    /// Return consent details from the issuer's stored transaction. The client
    /// identifier, scopes, redirect URI, resource, and state are read from the
    /// transaction instead of being trusted from the browser.
    pub async fn consent_request(
        &self,
        transaction_id: &str,
    ) -> Result<Option<OAuthConsentRequest>, WebError> {
        let Some(transaction) = self.solicitor.get_transaction(transaction_id).await? else {
            return Ok(None);
        };
        if transaction.until <= Utc::now() {
            return Ok(None);
        }
        let state = match &transaction.method {
            OIDCTransactionMethod::AuthorizationCode(state)
            | OIDCTransactionMethod::AuthorizationCodePKCE(state, _, _, _) => state.clone(),
            _ => None,
        };
        Ok(Some(OAuthConsentRequest {
            transaction_id: transaction.identifier,
            client_id: transaction.pre_grant.client_id,
            scope: transaction.pre_grant.scope.to_string(),
            redirect_uri: transaction.pre_grant.redirect_uri.to_url().to_string(),
            audience: transaction.audience,
            state,
            expires_at: transaction.until,
        }))
    }

    /// Test endpoint for verifying server is operational.
    ///
    /// This endpoint can be used for health checks and connectivity testing.
    ///
    /// # Parameters
    ///
    /// - `query`: Query parameters from the request (currently unused)
    ///
    /// # Returns
    ///
    /// - `Ok(OAuthResponse)`: Empty successful response
    /// - `Err(WebError)`: Error if test fails
    pub async fn test(&self, _query: HashMap<String, String>) -> Result<OAuthResponse, WebError> {
        let response = OAuthResponse::default();
        Ok(response)
    }

    /// Returns the server's OIDC discovery configuration.
    ///
    /// This endpoint provides the OAuth/OIDC configuration metadata as specified in
    /// [OpenID Connect Discovery 1.0](https://openid.net/specs/openid-connect-discovery-1_0.html).
    ///
    /// # Parameters
    ///
    /// - `query`: Query parameters from the request
    ///
    /// # Returns
    ///
    /// - `Ok(OAuthResponse)`: Response containing the configuration JSON
    /// - `Err(WebError)`: Error if configuration cannot be generated
    pub async fn configuration(
        &self,
        query: HashMap<String, String>,
    ) -> Result<OAuthResponse, WebError> {
        let _ = query;

        let mut response = OAuthResponse::default();
        // Discovery is public. Copy only recognized metadata fields so an
        // unrelated secret in server configuration cannot be reflected.
        const PUBLIC_METADATA: &[&str] = &[
            "issuer",
            "authorization_endpoint",
            "token_endpoint",
            "jwks_uri",
            "registration_endpoint",
            "revocation_endpoint",
            "introspection_endpoint",
            "device_authorization_endpoint",
            "end_session_endpoint",
            "scopes_supported",
            "service_documentation",
            "ui_locales_supported",
            "op_policy_uri",
            "op_tos_uri",
        ];
        let mut configuration = serde_json::Map::new();
        if let Some(source) = self.configuration.as_object() {
            for key in PUBLIC_METADATA {
                if let Some(value) = source.get(*key) {
                    configuration.insert((*key).to_owned(), value.clone());
                }
            }
        }
        let issuer_is_configured = configuration
            .get("issuer")
            .and_then(serde_json::Value::as_str)
            .is_some_and(|issuer| !issuer.is_empty());
        if issuer_is_configured {
            configuration.insert(
                "authorization_response_iss_parameter_supported".to_string(),
                serde_json::Value::Bool(true),
            );
            configuration.insert(
                "code_challenge_methods_supported".to_string(),
                serde_json::json!(["S256"]),
            );
            configuration.insert(
                "response_types_supported".to_string(),
                serde_json::json!(["code"]),
            );
            configuration.insert(
                "id_token_signing_alg_values_supported".to_string(),
                serde_json::json!(["ML-DSA-65"]),
            );
            configuration.insert(
                "grant_types_supported".to_string(),
                serde_json::json!([
                    "authorization_code",
                    "client_credentials",
                    "refresh_token",
                    "urn:ietf:params:oauth:grant-type:device_code"
                ]),
            );
            configuration.insert(
                "token_endpoint_auth_methods_supported".to_string(),
                serde_json::json!(["none", "client_secret_post"]),
            );
            configuration.insert(
                "introspection_endpoint_auth_methods_supported".to_string(),
                serde_json::json!(["client_secret_basic", "client_secret_post"]),
            );
        }
        if issuer_is_configured && self.mcp_oauth_resources.is_some() {
            configuration.insert(
                "code_challenge_methods_supported".to_string(),
                serde_json::json!(["S256"]),
            );
            configuration.insert(
                "response_types_supported".to_string(),
                serde_json::json!(["code"]),
            );
            configuration.insert(
                "grant_types_supported".to_string(),
                serde_json::json!(["authorization_code", "refresh_token"]),
            );
            configuration.insert(
                "token_endpoint_auth_methods_supported".to_string(),
                serde_json::json!(["none", "client_secret_post"]),
            );
            if configuration.contains_key("introspection_endpoint") {
                configuration.insert(
                    "introspection_endpoint_auth_methods_supported".to_string(),
                    serde_json::json!(["client_secret_basic", "client_secret_post"]),
                );
            }
        }
        #[cfg(feature = "cimd")]
        if self.cimd.is_some() && issuer_is_configured {
            let refresh_supported = self.mcp_oauth_resources.is_some()
                || self
                    .cimd
                    .as_ref()
                    .is_some_and(|(_, policy)| policy.refresh_lifetime_minutes > 0);
            configuration.insert(
                "client_id_metadata_document_supported".to_string(),
                serde_json::Value::Bool(true),
            );
            configuration.insert(
                "code_challenge_methods_supported".to_string(),
                serde_json::json!(["S256"]),
            );
            configuration.insert(
                "response_types_supported".to_string(),
                serde_json::json!(["code"]),
            );
            configuration.insert(
                "grant_types_supported".to_string(),
                if refresh_supported {
                    serde_json::json!(["authorization_code", "refresh_token"])
                } else {
                    serde_json::json!(["authorization_code"])
                },
            );
            configuration.insert(
                "token_endpoint_auth_methods_supported".to_string(),
                if self.mcp_oauth_resources.is_some() {
                    serde_json::json!(["none", "client_secret_post"])
                } else {
                    serde_json::json!(["none"])
                },
            );
        }
        #[cfg(feature = "dcr")]
        if let Some(policy) = self.dcr.as_ref().filter(|_| issuer_is_configured) {
            configuration.insert(
                "registration_endpoint".to_string(),
                serde_json::Value::String(policy.registration_endpoint.clone()),
            );
            configuration.insert(
                "code_challenge_methods_supported".to_string(),
                serde_json::json!(["S256"]),
            );
            configuration.insert(
                "response_types_supported".to_string(),
                serde_json::json!(["code"]),
            );
            configuration.insert(
                "grant_types_supported".to_string(),
                if self.mcp_oauth_resources.is_some() {
                    serde_json::json!(["authorization_code", "refresh_token"])
                } else {
                    serde_json::json!(["authorization_code"])
                },
            );
            configuration.insert(
                "token_endpoint_auth_methods_supported".to_string(),
                if self.mcp_oauth_resources.is_some() {
                    serde_json::json!(["none", "client_secret_post"])
                } else {
                    serde_json::json!(["none"])
                },
            );
        }
        let configuration = serde_json::Value::Object(configuration).to_string();
        match response.body_json(&configuration) {
            Ok(_) => Ok(response),
            Err(error) => Err(error),
        }
    }

    /// Handles OAuth 2.0 authorization requests.
    ///
    /// This is the main authorization endpoint that initiates the OAuth flow. It supports:
    /// - Authorization Code flow
    /// - Authorization Code flow with PKCE
    ///
    /// # Parameters
    ///
    /// - `query`: Query parameters including:
    ///   - `response_type`: The only supported response type is `code`.
    ///   - `client_id`: The client identifier
    ///   - `redirect_uri`: Where to redirect after authorization
    ///   - `scope`: Requested scopes
    ///   - `state`: Client state for CSRF protection
    ///   - `code_challenge`: PKCE code challenge (if using PKCE)
    ///   - `code_challenge_method`: PKCE challenge method (`S256` only)
    ///
    /// # Returns
    ///
    /// - `Ok(OAuthResponse)`: Redirect response to consent page or callback
    /// - `Err(WebError)`: Error if authorization request is invalid
    pub async fn authorize(
        &self,
        mut query: HashMap<String, String>,
    ) -> Result<OAuthResponse, WebError> {
        if let Some(allowed_resources) = &self.mcp_oauth_resources {
            let resource = query
                .get("resource")
                .ok_or_else(|| Self::oauth_error("invalid_target"))?;
            if query.get("response_type").map(String::as_str) != Some("code")
                || query.get("code_challenge_method").map(String::as_str) != Some("S256")
                || query
                    .get("code_challenge")
                    .map_or(true, |challenge| challenge.is_empty())
            {
                return Err(WebError::Query);
            }
            if !allowed_resources.iter().any(|allowed| allowed == resource) {
                return Err(Self::oauth_error("invalid_target"));
            }
        }
        #[cfg(feature = "cimd")]
        if self.cimd.is_some() {
            if self
                .configuration
                .get("issuer")
                .and_then(serde_json::Value::as_str)
                .map_or(true, |issuer| issuer.is_empty())
            {
                return Err(WebError::InternalError(None));
            }
            if query.get("response_type").map(String::as_str) != Some("code")
                || query.get("code_challenge_method").map(String::as_str) != Some("S256")
            {
                return Err(WebError::Query);
            }
        }
        #[cfg(feature = "cimd")]
        let mut cimd_metadata = None;
        #[cfg(feature = "cimd")]
        if let Some(client_id) = query.get("client_id").cloned() {
            cimd_metadata = self.resolve_cimd_client(&client_id).await?;
        }
        #[cfg(feature = "cimd")]
        let cimd_client = cimd_metadata.is_some();
        #[cfg(feature = "cimd")]
        if cimd_client && !query.contains_key("scope") {
            let (_, policy) = self.cimd.as_ref().ok_or(WebError::Query)?;
            let default_scope = policy
                .allowed_scopes
                .split_ascii_whitespace()
                .filter(|scope| *scope != "offline_access")
                .collect::<Vec<_>>()
                .join(" ");
            query.insert("scope".to_owned(), default_scope);
        }
        #[cfg(feature = "cimd")]
        if cimd_client && !query.contains_key("resource") {
            return Err(Self::oauth_error("invalid_target"));
        }
        if let Some(resource) = query.get("resource").cloned() {
            let parsed = Url::parse(&resource).map_err(|_| Self::oauth_error("invalid_target"))?;
            if parsed.fragment().is_some() || parsed.username() != "" || parsed.password().is_some()
            {
                return Err(Self::oauth_error("invalid_target"));
            }
            if self
                .mcp_oauth_resources
                .as_ref()
                .is_some_and(|allowed| !allowed.iter().any(|candidate| candidate == &resource))
            {
                return Err(Self::oauth_error("invalid_target"));
            }
            #[cfg(feature = "cimd")]
            if self.cimd.as_ref().is_some_and(|(_, policy)| {
                !policy
                    .allowed_resources
                    .iter()
                    .any(|allowed| allowed == &resource)
            }) {
                return Err(Self::oauth_error("invalid_target"));
            }
            if query
                .get("audience")
                .is_some_and(|audience| audience != &resource)
            {
                return Err(Self::oauth_error("invalid_target"));
            }
            query.insert("audience".to_string(), resource);
        }

        let requested_audience = query
            .get("audience")
            .ok_or_else(|| Self::oauth_error("invalid_target"))?;
        if !self.is_allowed_audience(requested_audience) {
            return Err(Self::oauth_error("invalid_target"));
        }

        match query.get("response_type") {
            Some(v) => match v.as_str() {
                "code" => match query.get("code_challenge_method") {
                    Some(v) => match v.as_str() {
                        "S256" => match self.authorization_code_pkce_grant(query).await {
                            Ok(redirect_url) => {
                                let mut response = OAuthResponse::default();
                                let redirect = Url::parse(redirect_url.as_str())
                                    .map_err(|_| WebError::Query)?;
                                response.redirect(redirect)?;
                                Ok(response)
                            }
                            Err(e) => Err(e),
                        },
                        _ => Err(WebError::Query),
                    },
                    None if query.contains_key("code_challenge") => Err(WebError::Query),
                    None => match self.authorization_code_grant(query).await {
                        Ok(redirect_url) => {
                            let mut response = OAuthResponse::default();
                            let redirect =
                                Url::parse(redirect_url.as_str()).map_err(|_| WebError::Query)?;
                            response.redirect(redirect)?;

                            Ok(response)
                        }
                        Err(e) => Err(e),
                    },
                },
                _ => Err(WebError::Query),
            },
            None => Err(WebError::Query),
        }
    }

    /// Initiate the device authorization flow.
    pub async fn device_code(
        &self,
        query: HashMap<String, String>,
        body: serde_json::Value,
    ) -> Result<OAuthResponse, WebError> {
        let payload = self.device_code_grant(query, body).await;

        match payload {
            Ok(p) => {
                let mut response = OAuthResponse::default();
                response.body_json(p.as_str())?;
                Ok(response)
            }
            Err(e) => Err(e),
        }
    }

    /// Process user consent decision for an authorization request.
    pub async fn decision(
        &self,
        query: HashMap<String, String>,
        body: serde_json::Value,
    ) -> Result<OAuthResponse, WebError> {
        self.record_consent_security_decision(
            SecurityDecisionOutcome::Denied,
            "authorization_error",
            "oauth_protocol",
            None,
        )
        .await?;
        reject_request_supplied_subject(&query, &body)?;
        Err(WebError::Authorization)
    }

    /// Process a public HTTP decision using a subject recovered from the host's
    /// authenticated session. The subject is never accepted from request data.
    pub async fn decision_from_authenticated_request(
        &self,
        query: HashMap<String, String>,
        body: serde_json::Value,
        headers: &HeaderMap,
    ) -> Result<OAuthResponse, WebError> {
        // Browser consent carries ambient session credentials. The transaction
        // state is chosen by the OAuth client, so it is not a CSRF token. Public
        // consent POSTs must originate at this issuer; hosts with a separate
        // consent UI must validate CSRF there and use the trusted service API.
        let request_id = headers
            .get("x-request-id")
            .and_then(|value| value.to_str().ok())
            .and_then(|value| Uuid::parse_str(value).ok())
            .map(|value| product_os_log_trace::Identifier(*value.as_bytes()));
        if !consent_origin_matches(&self.configuration, headers) {
            self.record_consent_security_decision(
                SecurityDecisionOutcome::Denied,
                "authorization_error",
                "oauth_protocol",
                request_id,
            )
            .await?;
            return Err(WebError::Authorization);
        }
        if reject_request_supplied_subject(&query, &body).is_err() {
            self.record_consent_security_decision(
                SecurityDecisionOutcome::Denied,
                "authorization_error",
                "oauth_protocol",
                request_id,
            )
            .await?;
            return Err(WebError::Authorization);
        }
        let resolver = self
            .authorization_subject_resolver
            .as_ref()
            .ok_or(WebError::Authorization);
        let resolver = match resolver {
            Ok(resolver) => resolver,
            Err(error) => {
                self.record_consent_security_decision(
                    SecurityDecisionOutcome::Denied,
                    "authorization_error",
                    "oauth_protocol",
                    request_id,
                )
                .await?;
                return Err(error);
            }
        };
        let authenticated_subject = match resolver.authenticated_subject(headers).await {
            Ok(subject) => subject,
            Err(error) => {
                let outcome = if matches!(
                    &error,
                    WebError::InternalError(None) | WebError::TemporarilyUnavailable
                ) {
                    SecurityDecisionOutcome::Error
                } else {
                    SecurityDecisionOutcome::Denied
                };
                self.record_consent_security_decision(
                    outcome,
                    if outcome == SecurityDecisionOutcome::Error {
                        "temporarily_unavailable"
                    } else {
                        "unauthenticated"
                    },
                    "oauth_protocol",
                    request_id,
                )
                .await?;
                return Err(error);
            }
        };
        self.decision_for_authenticated_user_with_request_id(
            query,
            body,
            authenticated_subject,
            request_id,
        )
        .await
    }

    /// Process a consent decision on behalf of a user authenticated by the
    /// hosting application. `authenticated_subject` must come from trusted
    /// server-side authentication state, never from OAuth request parameters.
    /// The public `/decision` route intentionally cannot set an owner subject.
    pub async fn decision_for_authenticated_user(
        &self,
        query: HashMap<String, String>,
        body: serde_json::Value,
        authenticated_subject: uuid::Uuid,
    ) -> Result<OAuthResponse, WebError> {
        self.decision_for_authenticated_user_with_request_id(
            query,
            body,
            authenticated_subject,
            None,
        )
        .await
    }

    async fn decision_for_authenticated_user_with_request_id(
        &self,
        query: HashMap<String, String>,
        body: serde_json::Value,
        authenticated_subject: uuid::Uuid,
        request_id: Option<product_os_log_trace::Identifier>,
    ) -> Result<OAuthResponse, WebError> {
        if reject_request_supplied_subject(&query, &body).is_err() {
            self.record_consent_security_decision(
                SecurityDecisionOutcome::Denied,
                "authorization_error",
                "authenticated_oauth_session",
                request_id,
            )
            .await?;
            return Err(WebError::Authorization);
        }
        let approved = body.get("decision").and_then(serde_json::Value::as_str) == Some("approve");
        self.record_consent_security_decision(
            if approved {
                SecurityDecisionOutcome::Allowed
            } else {
                SecurityDecisionOutcome::Denied
            },
            if approved {
                "decision_allowed"
            } else {
                "authorization_denied"
            },
            "authenticated_oauth_session",
            request_id,
        )
        .await?;
        self.decision_for_subject(query, body, Some(authenticated_subject))
            .await
    }

    async fn record_consent_security_decision(
        &self,
        outcome: SecurityDecisionOutcome,
        reason: &'static str,
        auth_method: &'static str,
        request_id: Option<product_os_log_trace::Identifier>,
    ) -> Result<(), WebError> {
        self.record_security_decision(SecurityDecisionRecord::new(
            "oauth_consent_decision",
            outcome,
            reason,
            auth_method,
            None,
            request_id,
        ))
        .await
        .map_err(|_| WebError::TemporarilyUnavailable)
    }

    async fn decision_for_subject(
        &self,
        query: HashMap<String, String>,
        body: serde_json::Value,
        subject: Option<uuid::Uuid>,
    ) -> Result<OAuthResponse, WebError> {
        let decision = self.authorization_decision(query, body, subject).await;

        match decision {
            Ok(redirect_url_with_code) => match redirect_url_with_code {
                None => {
                    let response = OAuthResponse::default();
                    Ok(response)
                }
                Some(url) => {
                    let mut response = OAuthResponse::default();
                    let redirect = Url::parse(url.as_str()).map_err(|_| WebError::Query)?;
                    response.redirect(redirect)?;
                    Ok(response)
                }
            },
            Err(e) => Err(e),
        }
    }

    fn issued_token_response(token: IssuedTokens) -> Result<OAuthResponse, WebError> {
        let mut json_map = serde_json::Map::new();

        if let Some(id_token) = token.id {
            json_map.insert("id_token".to_string(), serde_json::Value::String(id_token));
        }
        json_map.insert(
            "access_token".to_string(),
            serde_json::Value::String(token.issued.token),
        );
        if let Some(refresh) = token.issued.refresh {
            json_map.insert(
                "refresh_token".to_string(),
                serde_json::Value::String(refresh),
            );
        }
        json_map.insert(
            "token_type".to_string(),
            serde_json::Value::String("Bearer".to_string()),
        );
        let expires_in = token
            .issued
            .until
            .signed_duration_since(Utc::now())
            .num_seconds()
            .max(0);
        json_map.insert(
            "expires_in".to_string(),
            serde_json::Value::Number(serde_json::Number::from(expires_in)),
        );

        let json_str = serde_json::Value::Object(json_map).to_string();
        let mut response = OAuthResponse::default();
        match response.body_json(&json_str) {
            Ok(_) => Ok(response),
            Err(e) => Err(e),
        }
    }

    fn refreshed_token_response(token: RefreshedTokens) -> Result<OAuthResponse, WebError> {
        let mut json_map = serde_json::Map::new();
        json_map.insert(
            "access_token".to_string(),
            serde_json::Value::String(token.refreshed.token),
        );
        // Refresh credentials rotate on every successful refresh request.
        if let Some(refresh) = token.refreshed.refresh {
            json_map.insert(
                "refresh_token".to_string(),
                serde_json::Value::String(refresh),
            );
        }
        json_map.insert(
            "token_type".to_string(),
            serde_json::Value::String("Bearer".to_string()),
        );
        let expires_in = token
            .refreshed
            .until
            .signed_duration_since(Utc::now())
            .num_seconds()
            .max(0);
        json_map.insert(
            "expires_in".to_string(),
            serde_json::Value::Number(serde_json::Number::from(expires_in)),
        );

        let json_str = serde_json::Value::Object(json_map).to_string();
        let mut response = OAuthResponse::default();
        match response.body_json(&json_str) {
            Ok(_) => Ok(response),
            Err(e) => Err(e),
        }
    }

    /// Exchange an authorization grant for tokens.
    pub async fn token(
        &self,
        query: HashMap<String, String>,
        body: serde_json::Value,
    ) -> Result<OAuthResponse, WebError> {
        #[cfg(feature = "cimd")]
        if self.cimd.is_some() {
            if self
                .configuration
                .get("issuer")
                .and_then(serde_json::Value::as_str)
                .map_or(true, |issuer| issuer.is_empty())
            {
                return Err(WebError::InternalError(None));
            }
            let object = body.as_object().ok_or(WebError::Body)?;
            if let Some(client_id) = object
                .get("client_id")
                .and_then(|value| value.as_str())
                .filter(|client_id| client_id.starts_with("https://"))
            {
                let grant_type = object
                    .get("grant_type")
                    .and_then(|value| value.as_str())
                    .ok_or(WebError::Body)?;
                let metadata = self.resolve_cimd_client(client_id).await?;
                if metadata.as_ref().is_some_and(|metadata| {
                    !["authorization_code", "refresh_token"].contains(&grant_type)
                        || (grant_type == "refresh_token"
                            && !metadata
                                .grant_types
                                .iter()
                                .any(|grant| grant == "refresh_token"))
                }) {
                    return Err(WebError::InternalError(Some(
                        AccessTokenErrorType::InvalidClient.to_string(),
                    )));
                }
            }
        }
        match body.as_object() {
            None => Err(WebError::Body),
            Some(b) => match b.get("grant_type") {
                Some(v) => match v.as_str() {
                    Some(grant_type) => match grant_type {
                        "authorization_code" => match self.access_token_grant(query, body).await {
                            Ok(token) => Self::issued_token_response(token),
                            Err(e) => Err(e),
                        },
                        "client_credentials" => {
                            match self.client_credentials_grant(query, body).await {
                                Ok(token) => Self::issued_token_response(token),
                                Err(e) => Err(e),
                            }
                        }
                        "urn:ietf:params:oauth:grant-type:device_code" | "device_code" => {
                            match self.access_code_token_grant(query, body).await {
                                Ok(token) => Self::issued_token_response(token),
                                Err(e) => Err(e),
                            }
                        }
                        "refresh_token" => match self.refresh_token_grant(query, body).await {
                            Ok(token) => Self::refreshed_token_response(token),
                            Err(e) => Err(e),
                        },
                        _ => Err(WebError::Body),
                    },
                    None => Err(WebError::Body),
                },
                None => Err(WebError::Body),
            },
        }
    }

    /// Revoke an access or refresh token owned by the authenticated OAuth client.
    pub async fn revoke(
        &self,
        _query: HashMap<String, String>,
        body: serde_json::Value,
    ) -> Result<OAuthResponse, WebError> {
        let mut observation = token_lifecycle::Observation::new(&self.log_trace, "revoke_endpoint");
        let result = self.revoke_observed(body, &mut observation).await;
        observation.finish(
            result
                .as_ref()
                .ok()
                .map(|_| ("revocation", "revocation_returned")),
        );
        result
    }

    async fn revoke_observed(
        &self,
        body: serde_json::Value,
        observation: &mut token_lifecycle::Observation<'_>,
    ) -> Result<OAuthResponse, WebError> {
        observation.rejected("request_validation", "invalid_request_shape");
        let object = body.as_object().ok_or(WebError::Body)?;
        if object.contains_key("subject") {
            return Err(WebError::Body);
        }
        let token = object
            .get("token")
            .and_then(serde_json::Value::as_str)
            .ok_or(WebError::Body)?;
        let client_id = object
            .get("client_id")
            .and_then(serde_json::Value::as_str)
            .ok_or(WebError::Authorization)?;
        let client_secret = object
            .get("client_secret")
            .and_then(serde_json::Value::as_str);
        let client = self
            .authenticate_client_observed(client_id, client_secret, Some(observation))
            .await?;
        observation.failure("revocation", "revocation_not_confirmed");
        self.issuer
            .revoke_by_token_for_client(token, client.get_client_id())
            .await
            .map_err(|_| WebError::TemporarilyUnavailable)?;
        Ok(OAuthResponse::default())
    }

    /// RFC 7662 token introspection for confidential resource-server clients.
    ///
    /// The request must contain `token`, `client_id`, and `client_secret` form
    /// fields. Tokens are resolved against the issuer's persisted access-token
    /// records, so refresh tokens and tokens for another client are not
    /// returned as active access tokens.
    pub async fn introspect_rfc7662(
        &self,
        body: HashMap<String, String>,
    ) -> Result<OAuthResponse, WebError> {
        let client_id = body.get("client_id").ok_or(WebError::Authorization)?;
        let client_secret = body.get("client_secret").ok_or(WebError::Authorization)?;
        if self
            .registrar
            .check(client_id, Some(client_secret.as_bytes()))
            .await
            .is_err()
        {
            return Err(WebError::Authorization);
        }

        let token = body.get("token").ok_or(WebError::Form)?;
        let mut result = serde_json::json!({ "active": false });
        if let Ok(access) = self.registrar.authenticate_access_token(token).await {
            let mut claims: serde_json::Map<String, serde_json::Value> =
                serde_json::Map::from_iter([
                    ("active".into(), serde_json::Value::Bool(true)),
                    (
                        "client_id".into(),
                        serde_json::Value::String(access.client_id.clone()),
                    ),
                    ("scope".into(), serde_json::Value::String(access.scope)),
                    ("aud".into(), serde_json::Value::String(access.audience)),
                    (
                        "exp".into(),
                        serde_json::Value::from(access.expires_at.timestamp()),
                    ),
                    (
                        "token_type".into(),
                        serde_json::Value::String("Bearer".into()),
                    ),
                ]);
            if let Some(issuer) = self
                .configuration
                .get("issuer")
                .and_then(serde_json::Value::as_str)
            {
                claims.insert("iss".into(), serde_json::Value::String(issuer.into()));
            }
            claims.insert(
                "sub".into(),
                serde_json::Value::String(
                    access
                        .subject
                        .map(|subject| subject.to_string())
                        .unwrap_or_else(|| access.client_id.clone()),
                ),
            );
            result = serde_json::Value::Object(claims);
        }

        let mut response = OAuthResponse::default();
        response.body_json(&result.to_string())?;
        Ok(response)
    }

    /// RFC 7662 introspection for Product OS feature calls which pass JSON.
    /// The network-facing endpoint remains form encoded as required by OAuth.
    pub async fn introspect_rfc7662_json(
        &self,
        body: serde_json::Value,
    ) -> Result<OAuthResponse, WebError> {
        let object = body.as_object().ok_or(WebError::Body)?;
        let mut fields = HashMap::new();
        for (key, value) in object {
            let value = value.as_str().ok_or(WebError::Body)?;
            fields.insert(key.clone(), value.to_owned());
        }
        self.introspect_rfc7662(fields).await
    }

    // ---- Internal functions

    /*
    GET https://YOUR_DOMAIN/authorize?
      audience=API_IDENTIFIER&
      scope=SCOPE&
      response_type=code&
      client_id=YOUR_CLIENT_ID&
      redirect_uri=https://YOUR_APP/callback&
      state=STATE
     */
    async fn authorization_code_grant(
        &self,
        query: HashMap<String, String>,
    ) -> Result<String, WebError> {
        let audience = match query.get("audience") {
            Some(v) => v,
            None => return Err(WebError::Query),
        };

        let scope = match query.get("scope") {
            Some(v) => v,
            None => return Err(WebError::Query),
        };

        /*
        let response_type = match query.get("response_type") {
            Some(v) => v,
            None => return Err(WebError::Query)
        };
        */

        let client_id = match query.get("client_id") {
            Some(v) => v,
            None => return Err(WebError::Query),
        };

        let redirect_uri = match query.get("redirect_uri") {
            Some(v) => v,
            None => return Err(WebError::Query),
        };

        let state = match query.get("state") {
            Some(v) => v,
            None => return Err(WebError::Query),
        };

        let client = self
            .registrar
            .get_client(client_id)
            .await
            .map_err(|_| WebError::InternalError(None))?
            .ok_or_else(|| Self::oauth_error("invalid_client"))?;
        if client.is_public_client() {
            // Public clients must bind every authorization code to a verifier.
            return Err(Self::oauth_error("invalid_request"));
        }

        let nonce = match query.get("nonce") {
            Some(v) => Some(v.to_string()),
            None => None,
        };

        let bound = self
            .registrar
            .bound_redirect(OAuthClientUrl {
                client_id: Cow::from(client_id.as_str()),
                redirect_uri: match ExactUrl::new(redirect_uri.to_string()) {
                    Ok(url) => Some(Cow::Owned(url)),
                    Err(_) => return Err(WebError::Query),
                },
            })
            .await;

        match bound {
            Ok(b) => {
                let requested_scope = OAuthScope::from_str(scope).map_err(|_| WebError::Query)?;
                let pre_grant = self.registrar.negotiate(b, Some(requested_scope)).await;

                match pre_grant {
                    Ok(pg) => {
                        match self
                            .registrar
                            .get_transaction_lifetime(pg.client_id.as_str())
                            .await
                        {
                            Ok(duration) => {
                                match self
                                    .solicitor
                                    .generate_transaction(
                                        OIDCTransactionMethod::AuthorizationCode(Some(
                                            state.to_string(),
                                        )),
                                        pg,
                                        audience.to_string(),
                                        duration,
                                        nonce,
                                    )
                                    .await
                                {
                                    None => Err(WebError::InternalError(Some(
                                        AccessTokenErrorType::UnauthorizedClient.to_string(),
                                    ))),
                                    Some(transaction) => {
                                        match self
                                            .registrar
                                            .get_consent_url(client_id.as_str())
                                            .await
                                        {
                                            Ok(mut url) => {
                                                {
                                                    let mut query = url.query_pairs_mut();
                                                    query.clear();
                                                    query.append_pair("client_id", client_id);
                                                    query.append_pair(
                                                        "transaction_id",
                                                        &transaction.identifier,
                                                    );
                                                    query.append_pair("scope", scope);
                                                    query.append_pair("state", state);
                                                }

                                                Ok(url.to_string())
                                            }
                                            Err(_) => {
                                                return Err(WebError::InternalError(Some(
                                                    "Consent URL not valid".to_string(),
                                                )))
                                            }
                                        }
                                    }
                                }
                            }
                            Err(_) => Err(WebError::InternalError(Some(
                                "Invalid transaction duration".to_string(),
                            ))),
                        }
                    }
                    Err(_) => Err(WebError::InternalError(Some(
                        "Negotiation failed".to_string(),
                    ))),
                }
            }
            Err(_) => Err(WebError::InternalError(Some("Registrar error".to_string()))),
        }
    }

    async fn authorization_code_pkce_grant(
        &self,
        query: HashMap<String, String>,
    ) -> Result<String, WebError> {
        /*
        let response_type = match query.get("response_type") {
            Some(v) => v,
            None => return Err(WebError::Query)
        };
        */

        let audience = match query.get("audience") {
            Some(v) => v,
            None => return Err(WebError::Query),
        };

        let scope = match query.get("scope") {
            Some(v) => v,
            None => return Err(WebError::Query),
        };

        let client_id = match query.get("client_id") {
            Some(v) => v,
            None => return Err(WebError::Query),
        };

        let redirect_uri = match query.get("redirect_uri") {
            Some(v) => v,
            None => return Err(WebError::Query),
        };

        let state = match query.get("state") {
            Some(v) => Some(v.to_string()),
            None => None,
        };

        let code_challenge = match query.get("code_challenge") {
            Some(v) => v,
            None => return Err(WebError::Query),
        };

        let code_challenge_method = match query.get("code_challenge_method") {
            Some(v) => v,
            None => return Err(WebError::Query),
        };

        let nonce = match query.get("nonce") {
            Some(v) => Some(v.to_string()),
            None => None,
        };

        let bound = self
            .registrar
            .bound_redirect(OAuthClientUrl {
                client_id: Cow::from(client_id.as_str()),
                redirect_uri: Some(Cow::Owned(
                    ExactUrl::new(redirect_uri.to_string()).map_err(|_| WebError::Query)?,
                )),
            })
            .await;

        match bound {
            Ok(b) => {
                let requested_scope = OAuthScope::from_str(scope).map_err(|_| WebError::Query)?;
                let pre_grant = self.registrar.negotiate(b, Some(requested_scope)).await;

                match pre_grant {
                    Ok(pg) => {
                        let pkce = Pkce::required();
                        let pkce_challenge = pkce.challenge(
                            Some(Cow::from(code_challenge_method.as_str())),
                            Some(Cow::from(code_challenge.as_str())),
                        );

                        match pkce_challenge {
                            Ok(challenge) => {
                                match self
                                    .registrar
                                    .get_transaction_lifetime(pg.client_id.as_str())
                                    .await
                                {
                                    Ok(duration) => {
                                        match self
                                            .solicitor
                                            .generate_transaction(
                                                OIDCTransactionMethod::AuthorizationCodePKCE(
                                                    state.clone(),
                                                    pkce,
                                                    challenge,
                                                    code_challenge_method.to_string(),
                                                ),
                                                pg,
                                                audience.to_string(),
                                                duration,
                                                nonce,
                                            )
                                            .await
                                        {
                                            None => Err(WebError::InternalError(Some(
                                                AccessTokenErrorType::UnauthorizedClient
                                                    .to_string(),
                                            ))),
                                            Some(transaction) => {
                                                match self
                                                    .registrar
                                                    .get_consent_url(client_id)
                                                    .await
                                                {
                                                    Ok(mut url) => {
                                                        let mut consent_query =
                                                            url::form_urlencoded::Serializer::new(
                                                                String::new(),
                                                            );
                                                        consent_query
                                                            .append_pair("client_id", client_id)
                                                            .append_pair(
                                                                "transaction_id",
                                                                transaction.identifier.as_str(),
                                                            )
                                                            .append_pair("scope", scope);
                                                        if let Some(state) = state.as_deref() {
                                                            consent_query
                                                                .append_pair("state", state);
                                                        }

                                                        url.set_query(Some(
                                                            &consent_query.finish(),
                                                        ));

                                                        Ok(url.to_string())
                                                    }
                                                    Err(_) => {
                                                        return Err(WebError::InternalError(Some(
                                                            "Consent URL not valid".to_string(),
                                                        )))
                                                    }
                                                }
                                            }
                                        }
                                    }
                                    Err(_) => Err(WebError::InternalError(Some(
                                        "Invalid transaction duration".to_string(),
                                    ))),
                                }
                            }
                            Err(_) => return Err(WebError::Query),
                        }
                    }
                    Err(_) => Err(WebError::InternalError(Some(
                        "Negotiation failed".to_string(),
                    ))),
                }
            }
            Err(_) => Err(WebError::InternalError(Some("Registrar error".to_string()))),
        }
    }

    async fn device_code_grant(
        &self,
        _: HashMap<String, String>,
        body: serde_json::Value,
    ) -> Result<String, WebError> {
        match body.as_object() {
            None => return Err(WebError::Body),
            Some(b) => {
                let client_id = match b.get("client_id") {
                    Some(v) => match v.as_str() {
                        None => return Err(WebError::Body),
                        Some(v) => v,
                    },
                    None => return Err(WebError::Body),
                };

                let client_secret = b.get("client_secret").and_then(serde_json::Value::as_str);
                let _client = self.authenticate_client(client_id, client_secret).await?;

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

                /*
                {
                  "device_code": "Ag_EE...ko1p",
                  "user_code": "QTZL-MCBW",
                  "verification_uri": "https://accounts.acmetest.org/activate",
                  "verification_uri_complete": "https://accounts.acmetest.org/activate?user_code=QTZL-MCBW",
                  "expires_in": 900,
                  "interval": 5
                }
                */
                match self
                    .registrar
                    .device_pre_grant(
                        client_id,
                        Some(OAuthScope::from_str(scope).map_err(|_| WebError::Query)?),
                    )
                    .await
                {
                    Ok(pg) => {
                        match self
                            .registrar
                            .get_transaction_lifetime(pg.client_id.as_str())
                            .await
                        {
                            Ok(duration) => {
                                match self
                                    .solicitor
                                    .generate_transaction(
                                        OIDCTransactionMethod::AuthorizationDeviceCode(
                                            "".to_string(),
                                            "".to_string(),
                                        ),
                                        pg,
                                        audience.to_string(),
                                        duration,
                                        None,
                                    )
                                    .await
                                {
                                    None => Err(WebError::InternalError(Some(
                                        AccessTokenErrorType::UnauthorizedClient.to_string(),
                                    ))),
                                    Some(transaction) => {
                                        match self.registrar.get_consent_url(client_id).await {
                                            Ok(url) => {
                                                let mut device_code_attributes =
                                                    serde_json::Map::new();

                                                if let OIDCTransactionMethod::AuthorizationDeviceCode(device_code, user_code) = transaction.method {
                                                    let mut verification_uri_complete = url.clone();
                                                    verification_uri_complete.query_pairs_mut().append_pair("user_code", &user_code);

                                                    device_code_attributes.insert("device_code".to_string(), serde_json::Value::String(device_code));
                                                    device_code_attributes.insert("user_code".to_string(), serde_json::Value::String(user_code));
                                                    device_code_attributes.insert("verification_uri".to_string(), serde_json::Value::String(url.to_string()));
                                                    device_code_attributes.insert("verification_uri_complete".to_string(), serde_json::Value::String(verification_uri_complete.to_string()));
                                                    device_code_attributes.insert("expires_in".to_string(), serde_json::Value::Number(serde_json::Number::from(transaction.until.signed_duration_since(Utc::now()).num_seconds().max(0))));
                                                    device_code_attributes.insert("interval".to_string(), serde_json::Value::Number(serde_json::Number::from(5)));

                                                    let device_code_response = serde_json::Value::Object(device_code_attributes);

                                                    Ok(device_code_response.to_string())
                                                }
                                                else {
                                                    return Err(WebError::InternalError(Some("Wrong authorization method".to_string())))
                                                }
                                            }
                                            Err(_) => {
                                                return Err(WebError::InternalError(Some(
                                                    "Consent URL not valid".to_string(),
                                                )))
                                            }
                                        }
                                    }
                                }
                            }
                            Err(_) => Err(WebError::InternalError(Some(
                                "Invalid transaction duration".to_string(),
                            ))),
                        }
                    }
                    Err(_) => Err(WebError::InternalError(Some("Registrar error".to_string()))),
                }
            }
        }
    }

    fn authorization_error_redirect(
        &self,
        transaction: &OIDCTransaction,
        error: &str,
    ) -> Result<String, WebError> {
        let state = match &transaction.method {
            OIDCTransactionMethod::AuthorizationCode(state)
            | OIDCTransactionMethod::AuthorizationCodePKCE(state, _, _, _) => state.as_deref(),
            _ => None,
        };
        let mut url = transaction.pre_grant.redirect_uri.to_url();
        {
            let mut query = url.query_pairs_mut();
            query.append_pair("error", error);
            if let Some(state) = state {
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
        Ok(url.to_string())
    }

    async fn authorization_decision(
        &self,
        query: HashMap<String, String>,
        body: serde_json::Value,
        subject: Option<uuid::Uuid>,
    ) -> Result<Option<String>, WebError> {
        let user_code = match body.as_object() {
            None => return Err(WebError::Body),
            Some(b) => match b.get("user_code") {
                Some(v) => match v.as_str() {
                    None => None,
                    Some(v) => Some(v.to_string()),
                },
                None => match query.get("user_code") {
                    Some(v) => Some(v.to_string()),
                    None => None,
                },
            },
        };

        let transaction_id = match body
            .as_object()
            .and_then(|object| object.get("transaction_id"))
            .and_then(serde_json::Value::as_str)
            .or_else(|| query.get("transaction_id").map(String::as_str))
        {
            Some(transaction_id) => transaction_id.to_owned(),
            None => {
                let user_code = user_code.as_deref().ok_or(WebError::Body)?;
                self.solicitor
                    .find_device_transaction(user_code)
                    .await?
                    .ok_or(WebError::Authorization)?
            }
        };

        let state = match body.as_object() {
            None => return Err(WebError::Body),
            Some(b) => match b.get("state") {
                Some(v) => match v.as_str() {
                    None => None,
                    Some(v) => Some(v.to_string()),
                },
                None => match query.get("state") {
                    Some(v) => Some(v.to_string()),
                    None => None,
                },
            },
        };

        let decision = match body.as_object() {
            None => return Err(WebError::Body),
            Some(b) => match b.get("decision") {
                Some(v) => match v.as_str() {
                    None => return Err(WebError::Body),
                    Some(tid) => tid,
                },
                None => match query.get("decision") {
                    Some(v) => v,
                    None => return Err(WebError::Body),
                },
            },
        };

        match self
            .solicitor
            .verify_transaction(
                &transaction_id,
                &decision.to_string(),
                state.clone(),
                user_code.clone(),
            )
            .await
        {
            Ok(transaction) => match &transaction.status {
                OIDCTransactionState::Pending => Err(WebError::InternalError(Some(
                    "Authorization Pending".to_string(),
                ))),
                OIDCTransactionState::Denied => self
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
