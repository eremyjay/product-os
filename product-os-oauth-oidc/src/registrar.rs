use chrono::{DateTime, Duration, Utc};
use std::borrow::Cow;
use std::str::FromStr;
use std::sync::Arc;
use uuid::Uuid;

use oxide_auth::endpoint::{PreGrant, Scope};
use oxide_auth::primitives::prelude::ClientUrl;
use oxide_auth::primitives::registrar::{BoundClient, RegisteredUrl, RegistrarError};

use url::Url;

use crate::issuer::token_digest;
use crate::ProductOSOIDCTokenStore;
use product_os_store::{Expression, Fields, ProductOSRelationalObject, ProductOSRelationalStore};
use product_os_store_macros::{do_not_pluralize, ProductOSRelational};

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

fn is_loopback_host(host: &str) -> bool {
    host.eq_ignore_ascii_case("localhost")
        || host
            .trim_start_matches('[')
            .trim_end_matches(']')
            .parse::<std::net::IpAddr>()
            .is_ok_and(|ip| ip.is_loopback())
}

fn matches_loopback_redirect_except_port(registered: &Url, provided: &Url) -> bool {
    registered.scheme() == "http"
        && provided.scheme() == "http"
        && registered.host_str() == provided.host_str()
        && registered.host_str().is_some_and(is_loopback_host)
        && provided.host_str().is_some_and(is_loopback_host)
        && registered.username().is_empty()
        && provided.username().is_empty()
        && registered.password().is_none()
        && provided.password().is_none()
        && registered.path() == provided.path()
        && registered.query() == provided.query()
        && registered.fragment().is_none()
        && provided.fragment().is_none()
}

fn persisted_secret_hash(client: &ProductOSOIDC2Client) -> Option<String> {
    if let Some(hash) = client.client_secret_hash.as_deref() {
        return String::from_utf8(hash.to_vec()).ok();
    }
    client
        .client_secret
        .as_deref()
        .and_then(|secret| product_os_security::password_hash(secret).ok())
        .and_then(|hash| String::from_utf8(hash).ok())
}

fn decode_legacy_hex(value: &str) -> Option<Vec<u8>> {
    if value.len() % 2 != 0 {
        return None;
    }
    (0..value.len())
        .step_by(2)
        .map(|index| u8::from_str_radix(&value[index..index + 2], 16).ok())
        .collect()
}

/// Replace reversible client-secret encodings from older releases with
/// Argon2 verifiers and erase the retired client signing-key column.
pub(crate) async fn migrate_legacy_client_secrets(
    store: &Arc<ProductOSRelationalStore>,
) -> Result<(), product_os_store::ProductOSStoreError> {
    let mut clients = store
        .get_all::<ProductOSOIDCClientStore>(&ProductOSOIDCClientStore::relational_query_basic(
            Fields::All,
            None,
        ))
        .await?;
    for client in &mut clients {
        if let Some(encoded) = client.client_secret.as_deref() {
            if !encoded.starts_with("$argon2") {
                client.client_secret = decode_legacy_hex(encoded)
                    .and_then(|secret| product_os_security::password_hash(&secret).ok())
                    .and_then(|hash| String::from_utf8(hash).ok());
                store
                    .update(&client.relational_update(
                        Expression::EqualTo("client_id".to_string(), client.client_id.clone()),
                        None,
                    ))
                    .await?;
            }
        }
    }

    match store
        .execute_raw("UPDATE ProductOSOIDCClientStore SET client_key = NULL")
        .await
    {
        Ok(_) => {}
        Err(error) => {
            let message = error.to_string().to_ascii_lowercase();
            if !message.contains("no such column")
                && !message.contains("does not exist")
                && !message.contains("unknown column")
            {
                return Err(error);
            }
        }
    }
    Ok(())
}

#[derive(ProductOSRelational)]
#[do_not_pluralize]
pub struct ProductOSOIDCApplicationStore {
    pub app_id: String,
    pub consent_url: String,
    pub default_scope: String,
    pub default_transaction_lifetime: u32,
    pub default_grant_lifetime: u32,
    pub default_refresh_lifetime: u32,
}

/// OAuth application registration, including the browser consent page used
/// during authorization-code flows.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ProductOSOIDC2Application {
    /// Stable identifier shared by the application's OAuth clients.
    pub app_id: String,
    /// HTTPS page that authenticates the user and asks for consent.
    pub consent_url: Url,
    /// Default scopes shown to users when they authorize this application.
    pub default_scope: String,
    /// Maximum lifetime of an authorization transaction, in minutes.
    pub transaction_lifetime_minutes: u32,
    /// Default access-token lifetime, in minutes.
    pub grant_lifetime_minutes: u32,
    /// Maximum refresh-token lifetime, in minutes.
    pub refresh_lifetime_minutes: u32,
}

impl ProductOSOIDCApplicationStore {
    fn from_application(application: &ProductOSOIDC2Application) -> Self {
        Self {
            app_id: application.app_id.clone(),
            consent_url: application.consent_url.to_string(),
            default_scope: application.default_scope.clone(),
            default_transaction_lifetime: application.transaction_lifetime_minutes,
            default_grant_lifetime: application.grant_lifetime_minutes,
            default_refresh_lifetime: application.refresh_lifetime_minutes,
        }
    }
}

impl Default for ProductOSOIDCApplicationStore {
    fn default() -> Self {
        Self {
            app_id: "".to_string(),
            consent_url: "".to_string(),
            default_scope: "".to_string(),
            default_transaction_lifetime: 0,
            default_grant_lifetime: 0,
            default_refresh_lifetime: 0,
        }
    }
}

#[derive(ProductOSRelational)]
#[do_not_pluralize]
pub struct ProductOSOIDCClientStore {
    client_id: String,
    app_id: String,
    client_method: i16,
    // This column stores a one-way Argon2 verifier, never the client secret.
    client_secret: Option<String>,
    redirect_uri_1: Option<String>,
    redirect_uri_2: Option<String>,
    redirect_uri_3: Option<String>,
    redirect_uris_json: Option<String>,
    default_scope: String,
    transaction_lifetime: u32,
    grant_lifetime: u32,
    refresh_lifetime: u32,
    registration_source: String,
}

impl Default for ProductOSOIDCClientStore {
    fn default() -> Self {
        Self {
            client_id: "".to_string(),
            app_id: "".to_string(),
            client_method: 0,
            client_secret: None,
            redirect_uri_1: None,
            redirect_uri_2: None,
            redirect_uri_3: None,
            redirect_uris_json: None,
            default_scope: "".to_string(),
            transaction_lifetime: 0,
            grant_lifetime: 0,
            refresh_lifetime: 0,
            registration_source: "static".to_string(),
        }
    }
}

#[allow(dead_code)]
impl ProductOSOIDCClientStore {
    pub fn from(client: &ProductOSOIDC2Client) -> Self {
        Self {
            client_id: client.client_id.to_owned(),
            app_id: client.app_id.to_owned(),
            client_method: match client.client_method {
                ProductOSOIDCClientAuthenticationMethod::SecretPost => 0,
                ProductOSOIDCClientAuthenticationMethod::None => 2,
            },
            client_secret: persisted_secret_hash(client),
            redirect_uri_1: match client.redirect_uris.get(0) {
                None => None,
                Some(uri) => Some(uri.to_string()),
            },
            redirect_uri_2: match client.redirect_uris.get(1) {
                None => None,
                Some(uri) => Some(uri.to_string()),
            },
            redirect_uri_3: match client.redirect_uris.get(2) {
                None => None,
                Some(uri) => Some(uri.to_string()),
            },
            redirect_uris_json: serde_json::to_string(&client.redirect_uris).ok(),
            default_scope: client.default_scope.to_string(),
            transaction_lifetime: client.transaction_lifetime.num_minutes() as u32,
            grant_lifetime: client.grant_lifetime.num_minutes() as u32,
            refresh_lifetime: client.refresh_lifetime.num_minutes() as u32,
            registration_source: if client.is_dcr {
                "dcr".to_string()
            } else if client.is_cimd {
                "cimd".to_string()
            } else {
                "static".to_string()
            },
        }
    }

    pub fn to_oidc_client(self) -> ProductOSOIDC2Client {
        ProductOSOIDC2Client {
            client_id: self.client_id.to_owned(),
            app_id: self.app_id.to_owned(),
            client_method: match self.client_method {
                0 => ProductOSOIDCClientAuthenticationMethod::SecretPost,
                1 => ProductOSOIDCClientAuthenticationMethod::SecretPost,
                2 => ProductOSOIDCClientAuthenticationMethod::None,
                _ => panic!("Invalid authentication method chosen"),
            },
            client_secret: None,
            client_secret_hash: self.client_secret.map(String::into_bytes),
            redirect_uris: {
                let mut uris = self
                    .redirect_uris_json
                    .as_deref()
                    .and_then(|value| serde_json::from_str::<Vec<Url>>(value).ok())
                    .filter(|uris| !uris.is_empty())
                    .unwrap_or_default();
                if uris.is_empty() {
                    if self.redirect_uri_1.is_some() {
                        uris.push(
                            Url::parse(self.redirect_uri_1.as_ref().unwrap().as_str())
                                .unwrap_or(Url::from_str("http://none/").unwrap()),
                        )
                    }
                    if self.redirect_uri_2.is_some() {
                        uris.push(
                            Url::parse(self.redirect_uri_2.as_ref().unwrap().as_str())
                                .unwrap_or(Url::from_str("http://none/").unwrap()),
                        )
                    }
                    if self.redirect_uri_3.is_some() {
                        uris.push(
                            Url::parse(self.redirect_uri_3.as_ref().unwrap().as_str())
                                .unwrap_or(Url::from_str("http://none/").unwrap()),
                        )
                    }
                }
                uris
            },
            default_scope: Scope::from_str(self.default_scope.as_str()).unwrap(),
            transaction_lifetime: Duration::minutes(
                i64::try_from(self.transaction_lifetime).unwrap(),
            ),
            grant_lifetime: Duration::minutes(i64::try_from(self.grant_lifetime).unwrap()),
            refresh_lifetime: Duration::minutes(i64::try_from(self.refresh_lifetime).unwrap()),
            is_cimd: self.registration_source == "cimd",
            is_dcr: self.registration_source == "dcr",
        }
    }
}

/// OAuth 2.0 client configuration and credentials.
///
/// This struct represents a registered OAuth client, containing its credentials,
/// authentication method, redirect URIs, and token lifetime settings.
///
/// # Client Types
///
/// - **Public clients**: Created with `new_public`, have no secret (e.g., SPAs, mobile apps)
/// - **Confidential clients**: Created with `new_secret`, have a client secret (e.g., server-side apps)
///
/// # Example
///
/// ```rust
/// # #[cfg(feature = "server")]
/// # {
/// use std::str::FromStr;
/// use chrono::Duration;
/// use oxide_auth::endpoint::Scope;
/// use url::Url;
/// use product_os_oauth_oidc::{ProductOSOIDC2Client, ProductOSOIDCClientAuthenticationMethod};
///
/// // Create a confidential client
/// let client = ProductOSOIDC2Client::new_secret(
///     "my_client".to_string(),
///     "my_app".to_string(),
///     b"secret".to_vec(),
///     ProductOSOIDCClientAuthenticationMethod::SecretPost,
///     Url::from_str("https://example.com/callback").unwrap(),
///     Scope::from_str("openid profile").unwrap(),
///     Duration::minutes(15),
///     Duration::hours(1),
///     Duration::days(30),
/// );
///
/// assert_eq!(client.get_client_id(), "my_client");
/// # }
/// ```
#[allow(dead_code)]
pub struct ProductOSOIDC2Client {
    client_id: String,
    app_id: String,
    client_method: ProductOSOIDCClientAuthenticationMethod,
    client_secret: Option<Vec<u8>>,
    client_secret_hash: Option<Vec<u8>>,
    redirect_uris: Vec<Url>,
    default_scope: Scope,
    transaction_lifetime: Duration,
    grant_lifetime: Duration,
    refresh_lifetime: Duration,
    is_cimd: bool,
    is_dcr: bool,
}

/// Client authentication methods supported by the OAuth server.
///
/// Different authentication methods provide varying levels of security:
///
/// # Variants
///
/// * `SecretPost` - Client secret sent in POST body (most common)
/// * `None` - No authentication (for public clients only)
///
/// # Example
///
/// ```rust
/// # #[cfg(feature = "server")]
/// # {
/// use product_os_oauth_oidc::ProductOSOIDCClientAuthenticationMethod;
///
/// let method = ProductOSOIDCClientAuthenticationMethod::SecretPost;
/// # }
/// ```
pub enum ProductOSOIDCClientAuthenticationMethod {
    /// Client authenticates by including secret in POST body
    SecretPost,
    /// No authentication (public clients only)
    None,
}

#[allow(dead_code)]
impl ProductOSOIDC2Client {
    /// Returns whether every requested scope is explicitly allowed for this client.
    ///
    /// Scope negotiation must never treat an arbitrary client request as a
    /// grant. This is particularly important for relay clients because scopes
    /// such as `relay.mobile` and `relay.agent` carry different authority.
    pub fn permits_scope(&self, requested: &Scope) -> bool {
        let configured = self.default_scope.to_string();
        let permitted = configured
            .split_ascii_whitespace()
            .collect::<std::collections::BTreeSet<_>>();
        requested.to_string().split_ascii_whitespace().all(|scope| {
            permitted.contains(scope) && !(self.is_public_client() && scope == "offline_access")
        })
    }

    /// Creates a new public client (no client secret).
    ///
    /// Public clients are typically used for:
    /// - Single-page applications (SPAs)
    /// - Mobile applications
    /// - Desktop applications
    ///
    /// These clients cannot securely store a secret and should use PKCE for enhanced security.
    ///
    /// # Parameters
    ///
    /// - `client_id`: Unique identifier for the client
    /// - `app_id`: Application identifier this client belongs to
    /// - `redirect_uri`: URI to redirect to after authorization
    /// - `default_scope`: Default OAuth scopes for this client
    /// - `transaction_lifetime`: How long an authorization transaction stays valid
    /// - `grant_lifetime`: How long an access token is valid
    /// - `refresh_lifetime`: How long a refresh token is valid
    ///
    /// # Returns
    ///
    /// A new `ProductOSOIDC2Client` configured as a public client
    pub fn new_public(
        client_id: String,
        app_id: String,
        redirect_uri: Url,
        default_scope: Scope,
        transaction_lifetime: Duration,
        grant_lifetime: Duration,
        refresh_lifetime: Duration,
    ) -> ProductOSOIDC2Client {
        Self {
            client_id,
            app_id,
            client_method: ProductOSOIDCClientAuthenticationMethod::None,
            // Public clients do not authenticate with this value. The server
            // retains a private signing key so tokens issued to public PKCE
            // clients can still be signed and verified by this OIDC server.
            client_secret: None,
            client_secret_hash: None,
            redirect_uris: vec![redirect_uri],
            default_scope,
            transaction_lifetime,
            grant_lifetime,
            refresh_lifetime,
            is_cimd: false,
            is_dcr: false,
        }
    }

    /// Creates a new confidential client with a client secret.
    ///
    /// Confidential clients are typically used for:
    /// - Server-side web applications
    /// - Backend services
    /// - Trusted applications that can securely store credentials
    ///
    /// # Parameters
    ///
    /// - `client_id`: Unique identifier for the client
    /// - `app_id`: Application identifier this client belongs to
    /// - `client_secret`: Secret key for client authentication
    /// - `method`: Authentication method to use
    /// - `redirect_uri`: URI to redirect to after authorization
    /// - `default_scope`: Default OAuth scopes for this client
    /// - `transaction_lifetime`: How long an authorization transaction stays valid
    /// - `grant_lifetime`: How long an access token is valid
    /// - `refresh_lifetime`: How long a refresh token is valid
    ///
    /// # Returns
    ///
    /// A new `ProductOSOIDC2Client` configured as a confidential client
    pub fn new_secret(
        client_id: String,
        app_id: String,
        client_secret: Vec<u8>,
        method: ProductOSOIDCClientAuthenticationMethod,
        redirect_uri: Url,
        default_scope: Scope,
        transaction_lifetime: Duration,
        grant_lifetime: Duration,
        refresh_lifetime: Duration,
    ) -> ProductOSOIDC2Client {
        Self {
            client_id,
            app_id,
            client_method: match method {
                ProductOSOIDCClientAuthenticationMethod::SecretPost => method,
                _ => ProductOSOIDCClientAuthenticationMethod::SecretPost,
            },
            client_secret: Some(client_secret),
            client_secret_hash: None,
            redirect_uris: vec![redirect_uri],
            default_scope,
            transaction_lifetime,
            grant_lifetime,
            refresh_lifetime,
            is_cimd: false,
            is_dcr: false,
        }
    }

    /// Returns the client ID.
    pub fn get_client_id(&self) -> &str {
        &self.client_id
    }

    /// Returns whether this registration is a public client without a secret.
    pub fn is_public_client(&self) -> bool {
        matches!(
            &self.client_method,
            ProductOSOIDCClientAuthenticationMethod::None
        )
    }

    /// Returns the application ID this client belongs to.
    pub fn get_app_id(&self) -> &str {
        &self.app_id
    }

    /// Adds an additional redirect URI to this client.
    ///
    /// OAuth clients can have multiple redirect URIs. This allows the same client
    /// to be used in different contexts (e.g., development and production).
    ///
    /// # Parameters
    ///
    /// - `uri`: The redirect URI to add
    pub fn add_redirect_uri(&mut self, uri: Url) {
        self.redirect_uris.push(uri);
    }

    pub(crate) fn mark_cimd(&mut self) {
        self.is_cimd = true;
    }

    pub(crate) fn mark_dcr(&mut self) {
        self.is_dcr = true;
    }

    pub(crate) fn is_cimd_registration(&self) -> bool {
        self.is_cimd
    }

    /// Returns the transaction lifetime duration.
    pub fn get_transaction_lifetime(&self) -> Duration {
        self.transaction_lifetime
    }

    /// Returns the access token lifetime duration.
    pub fn get_grant_lifetime(&self) -> Duration {
        self.grant_lifetime
    }

    /// Returns the refresh token lifetime duration.
    pub fn get_refresh_lifetime(&self) -> Duration {
        self.refresh_lifetime
    }

    /// Verifies a provided client secret against the stored secret.
    ///
    /// # Parameters
    ///
    /// - `secret_supplied`: The secret to verify
    ///
    /// # Returns
    ///
    /// - `Ok(())`: Secret matches
    /// - `Err(())`: Secret doesn't match or client has no secret
    ///
    /// # Security
    ///
    /// Performs constant-time comparison to prevent timing attacks.
    pub fn verify_secret(&self, secret_supplied: &[u8]) -> Result<(), ()> {
        if self.is_public_client() {
            return Err(());
        }
        if let Some(hash) = self.client_secret_hash.as_deref() {
            return if product_os_security::password_verify(hash, secret_supplied) {
                Ok(())
            } else {
                Err(())
            };
        }
        self.client_secret
            .as_deref()
            .filter(|secret| constant_time_eq(secret, secret_supplied))
            .map(|_| ())
            .ok_or(())
    }
}

#[derive(Clone)]
pub struct ProductOSOIDC2Registrar {
    store: Arc<ProductOSRelationalStore>,
}

/// Internal registration causes retained until the protocol boundary.
pub(crate) enum RegistrationError {
    // The DCR HTTP boundary consumes the safe diagnostic detail. Legacy
    // registration APIs retain their unit error when DCR is disabled.
    #[cfg_attr(not(feature = "dcr"), allow(dead_code))]
    Storage(product_os_store::ProductOSStoreError),
    Conflict,
    SecretPreparation,
}

impl RegistrationError {
    #[cfg(feature = "dcr")]
    pub(crate) fn storage_detail(&self) -> Option<(&'static str, &'static str)> {
        match self {
            Self::Storage(error) => Some(error.diagnostic_detail()),
            _ => None,
        }
    }
}

/// Durable authorization information recovered from an active access token.
///
/// The token itself is not returned. Consumers should use this value to bind a
/// request to the registered client, audience, expiry, and granted scopes.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ProductOSOIDCAccessToken {
    /// Registered OAuth client which obtained the token.
    pub client_id: String,
    /// Optional authenticated subject.
    pub subject: Option<Uuid>,
    /// Audience attached when the token was issued.
    pub audience: String,
    /// Space-delimited scopes granted to the token.
    pub scope: String,
    /// Issuer identifier associated with the access token, when configured.
    pub issuer: Option<String>,
    /// Absolute access-token expiry.
    pub expires_at: DateTime<Utc>,
}

/// Safe failure categories for authority-side access-token validation.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AccessTokenAuthenticationError {
    /// The token is missing, expired, or belongs to an unregistered client.
    InvalidOrExpired,
    /// The token or client could not be checked because persistence failed.
    StorageUnavailable,
}

#[allow(dead_code)]
impl ProductOSOIDC2Registrar {
    pub fn new(relational_store: Arc<ProductOSRelationalStore>) -> Self {
        Self {
            store: relational_store,
        }
    }

    pub async fn register_client(&self, client: ProductOSOIDC2Client) -> Result<(), ()> {
        self.register_client_with_cause(client)
            .await
            .map_err(|_| ())
    }

    pub(crate) async fn register_client_with_cause(
        &self,
        mut client: ProductOSOIDC2Client,
    ) -> Result<(), RegistrationError> {
        client.redirect_uris.sort();
        client.redirect_uris.dedup();
        if let Some(existing) = self
            .get_client_with_cause(&client.client_id)
            .await
            .map_err(RegistrationError::Storage)?
        {
            if existing.is_cimd && client.is_cimd {
                client.client_secret = None;
                client.client_secret_hash = existing.client_secret_hash.clone();
                let row = ProductOSOIDCClientStore::from(&client);
                return self
                    .store
                    .update(&row.relational_update(
                        Expression::EqualTo("client_id".to_string(), client.client_id.clone()),
                        None,
                    ))
                    .await
                    .map(|_| ())
                    .map_err(RegistrationError::Storage);
            }
            if existing.is_public_client() && client.is_public_client() {
                let compatible = existing.app_id == client.app_id
                    && existing.redirect_uris == client.redirect_uris
                    && existing.default_scope == client.default_scope
                    && existing.transaction_lifetime == client.transaction_lifetime
                    && existing.grant_lifetime == client.grant_lifetime
                    && existing.refresh_lifetime == client.refresh_lifetime;
                if !compatible {
                    return Err(RegistrationError::Conflict);
                }
                return Ok(());
            } else if !existing.is_public_client() && !client.is_public_client() {
                let compatible = existing.app_id == client.app_id
                    && std::mem::discriminant(&existing.client_method)
                        == std::mem::discriminant(&client.client_method)
                    && existing.redirect_uris == client.redirect_uris
                    && existing.default_scope == client.default_scope
                    && existing.transaction_lifetime == client.transaction_lifetime
                    && existing.grant_lifetime == client.grant_lifetime
                    && existing.refresh_lifetime == client.refresh_lifetime;
                let same_secret = client
                    .client_secret
                    .as_deref()
                    .is_some_and(|secret| existing.verify_secret(secret).is_ok());
                if compatible && same_secret {
                    return Ok(());
                }
                return Err(RegistrationError::Conflict);
            } else {
                return Err(RegistrationError::Conflict);
            }
        }
        let row = ProductOSOIDCClientStore::from(&client);
        if !client.is_public_client() && row.client_secret.is_none() {
            return Err(RegistrationError::SecretPreparation);
        }
        self.store
            .insert(&row.relational_insert())
            .await
            .map(|_| ())
            .map_err(RegistrationError::Storage)
    }

    /// Persist an OAuth application and its trusted consent URL.
    pub async fn register_application(
        &self,
        application: ProductOSOIDC2Application,
    ) -> Result<(), ()> {
        self.register_application_with_cause(application)
            .await
            .map_err(|_| ())
    }

    pub(crate) async fn register_application_with_cause(
        &self,
        application: ProductOSOIDC2Application,
    ) -> Result<(), RegistrationError> {
        let existing = self
            .store
            .get_one::<ProductOSOIDCApplicationStore>(
                &ProductOSOIDCApplicationStore::relational_query_basic(
                    Fields::All,
                    Some(Expression::EqualTo(
                        "app_id".to_string(),
                        application.app_id.clone(),
                    )),
                ),
            )
            .await
            .map_err(RegistrationError::Storage)?;
        if let Some(existing) = existing {
            return if existing.consent_url == application.consent_url.as_str()
                && existing.default_scope == application.default_scope
                && existing.default_transaction_lifetime == application.transaction_lifetime_minutes
                && existing.default_grant_lifetime == application.grant_lifetime_minutes
                && existing.default_refresh_lifetime == application.refresh_lifetime_minutes
            {
                Ok(())
            } else {
                Err(RegistrationError::Conflict)
            };
        }
        self.store
            .insert(
                &ProductOSOIDCApplicationStore::from_application(&application).relational_insert(),
            )
            .await
            .map(|_| ())
            .map_err(RegistrationError::Storage)
    }

    pub async fn deregister_client(&self, client_id: String) -> Result<(), ()> {
        match self
            .store
            .delete(&ProductOSOIDCClientStore::relational_delete(
                Expression::EqualTo("client_id".to_string(), client_id.to_owned()),
                None,
            ))
            .await
        {
            Ok(_) => Ok(()),
            Err(_) => Err(()),
        }
    }

    pub async fn get_client(&self, client_id: &str) -> Result<Option<ProductOSOIDC2Client>, ()> {
        self.get_client_with_cause(client_id).await.map_err(|_| ())
    }

    pub(crate) async fn get_client_with_cause(
        &self,
        client_id: &str,
    ) -> Result<Option<ProductOSOIDC2Client>, product_os_store::ProductOSStoreError> {
        self.store
            .get_one::<ProductOSOIDCClientStore>(&ProductOSOIDCClientStore::relational_query_basic(
                product_os_store::Fields::All,
                Some(product_os_store::Expression::EqualTo(
                    "client_id".to_string(),
                    client_id.to_string(),
                )),
            ))
            .await
            .map(|result| result.map(|client| client.to_oidc_client()))
    }

    /// Resolves an access token from persistent storage and enforces expiry.
    ///
    /// This is the authority-facing validation API. It intentionally accepts
    /// access tokens only: refresh tokens are never credentials for a relay
    /// session or bootstrap request.
    pub async fn authenticate_access_token(
        &self,
        token: &str,
    ) -> Result<ProductOSOIDCAccessToken, ()> {
        self.authenticate_access_token_with_reason(token)
            .await
            .map_err(|_| ())
    }

    /// Validates an access token while preserving a safe rejection or storage
    /// failure category for the consuming authority.
    pub async fn authenticate_access_token_with_reason(
        &self,
        token: &str,
    ) -> Result<ProductOSOIDCAccessToken, AccessTokenAuthenticationError> {
        self.authenticate_access_token_observed(
            token,
            &mut crate::token_diagnostics::Detail::default(),
        )
        .await
    }

    pub(crate) async fn authenticate_access_token_observed(
        &self,
        token: &str,
        detail: &mut crate::token_diagnostics::Detail,
    ) -> Result<ProductOSOIDCAccessToken, AccessTokenAuthenticationError> {
        detail.stage = "token_lookup";
        let record = self
            .store
            .get_one::<ProductOSOIDCTokenStore>(&ProductOSOIDCTokenStore::relational_query_basic(
                product_os_store::Fields::All,
                Some(product_os_store::Expression::EqualTo(
                    "access".to_string(),
                    token_digest(token),
                )),
            ))
            .await
            .map_err(|error| {
                detail.reason = "token_lookup_failed";
                detail.cause = Some(error.diagnostic_detail());
                AccessTokenAuthenticationError::StorageUnavailable
            })?
            .ok_or_else(|| {
                detail.reason = "token_missing";
                AccessTokenAuthenticationError::InvalidOrExpired
            })?;

        let (client_id, subject, audience, scope, expires_at) = record.access_context();
        detail.stage = "expiry_check";
        if expires_at <= Utc::now() {
            detail.reason = "token_expired";
            return Err(AccessTokenAuthenticationError::InvalidOrExpired);
        }
        // A stored token is not active after its client registration is
        // removed, even if a stale token row survives a partial cleanup.
        detail.stage = "client_lookup";
        let client = self
            .store
            .get_one::<ProductOSOIDCClientStore>(&ProductOSOIDCClientStore::relational_query_basic(
                product_os_store::Fields::All,
                Some(product_os_store::Expression::EqualTo(
                    "client_id".to_string(),
                    client_id.clone(),
                )),
            ))
            .await
            .map_err(|error| {
                detail.reason = "client_lookup_failed";
                detail.cause = Some(error.diagnostic_detail());
                AccessTokenAuthenticationError::StorageUnavailable
            })?;
        if client.is_none() {
            detail.reason = "client_unregistered";
            return Err(AccessTokenAuthenticationError::InvalidOrExpired);
        }

        detail.stage = "validated";
        detail.reason = "token_active";
        Ok(ProductOSOIDCAccessToken {
            client_id,
            subject,
            audience,
            scope,
            issuer: None,
            expires_at,
        })
    }

    pub async fn get_transaction_lifetime(&self, client_id: &str) -> Result<Duration, ()> {
        match self
            .store
            .get_one::<ProductOSOIDCClientStore>(&ProductOSOIDCClientStore::relational_query_basic(
                product_os_store::Fields::SpecificString(vec!["transaction_lifetime".to_string()]),
                Some(product_os_store::Expression::EqualTo(
                    "client_id".to_string(),
                    client_id.to_string(),
                )),
            ))
            .await
        {
            Ok(res) => match res {
                None => Err(()),
                Some(app) => Ok(Duration::minutes(
                    i64::try_from(app.transaction_lifetime).unwrap(),
                )),
            },
            Err(_e) => Err(()),
        }
    }

    pub async fn get_grant_lifetime(&self, client_id: &str) -> Result<Duration, ()> {
        match self
            .store
            .get_one::<ProductOSOIDCClientStore>(&ProductOSOIDCClientStore::relational_query_basic(
                product_os_store::Fields::SpecificString(vec!["grant_lifetime".to_string()]),
                Some(product_os_store::Expression::EqualTo(
                    "client_id".to_string(),
                    client_id.to_string(),
                )),
            ))
            .await
        {
            Ok(res) => match res {
                None => Err(()),
                Some(app) => Ok(Duration::minutes(
                    i64::try_from(app.grant_lifetime).unwrap(),
                )),
            },
            Err(_e) => Err(()),
        }
    }

    pub async fn get_refresh_lifetime(&self, client_id: &str) -> Result<Duration, ()> {
        match self
            .store
            .get_one::<ProductOSOIDCClientStore>(&ProductOSOIDCClientStore::relational_query_basic(
                product_os_store::Fields::SpecificString(vec!["refresh_lifetime".to_string()]),
                Some(product_os_store::Expression::EqualTo(
                    "client_id".to_string(),
                    client_id.to_string(),
                )),
            ))
            .await
        {
            Ok(res) => match res {
                None => Err(()),
                Some(app) => Ok(Duration::minutes(
                    i64::try_from(app.refresh_lifetime).unwrap(),
                )),
            },
            Err(_e) => Err(()),
        }
    }

    pub async fn get_consent_url(&self, client_id: &str) -> Result<Url, ()> {
        match self
            .store
            .get_one::<ProductOSOIDCApplicationStore>(
                &ProductOSOIDCApplicationStore::relational_query_advanced(
                    product_os_store::Fields::SpecificString(vec!["consent_url".to_string()]),
                    Some(product_os_store::Join::InnerJoin(
                        product_os_store::Table::Table("ProductOSOIDCClientStore".to_string()),
                        "ProductOSOIDCApplicationStore.app_id".to_string(),
                        "ProductOSOIDCClientStore.app_id".to_string(),
                    )),
                    Some(product_os_store::Expression::EqualTo(
                        "ProductOSOIDCClientStore.client_id".to_string(),
                        client_id.to_string(),
                    )),
                    None,
                    None,
                    None,
                ),
            )
            .await
        {
            Ok(res) => match res {
                None => Err(()),
                Some(app) => match Url::parse(app.consent_url.as_str()) {
                    Ok(url) => Ok(url),
                    Err(_) => Err(()),
                },
            },
            Err(_e) => Err(()),
        }
    }

    pub async fn bound_redirect<'a>(
        &self,
        bound: ClientUrl<'a>,
    ) -> Result<BoundClient<'a>, RegistrarError> {
        let client = match self.get_client(bound.client_id.as_ref()).await {
            Ok(cli) => match cli {
                None => return Err(RegistrarError::Unspecified),
                Some(c) => c,
            },
            Err(_) => return Err(RegistrarError::Unspecified),
        };

        // Perform exact matching as motivated in the rfc
        match bound.redirect_uri {
            None => return Err(RegistrarError::Unspecified),
            Some(provided_url) => {
                let provided = provided_url.as_ref().to_url();
                let exact = client.redirect_uris.binary_search(&provided).ok();
                let loopback_match = if exact.is_none() {
                    client.redirect_uris.iter().position(|registered| {
                        matches_loopback_redirect_except_port(registered, &provided)
                    })
                } else {
                    None
                };
                if let Some(pos) = exact {
                    Ok(BoundClient {
                        client_id: bound.client_id,
                        redirect_uri: Cow::Owned(RegisteredUrl::from(
                            client.redirect_uris.get(pos).unwrap().to_owned().to_owned(),
                        )),
                    })
                } else if loopback_match.is_some() {
                    // RFC 8252 allows a native client to select a fresh port on
                    // the loopback interface for each authorization attempt.
                    Ok(BoundClient {
                        client_id: bound.client_id,
                        redirect_uri: Cow::Owned(RegisteredUrl::from(provided)),
                    })
                } else {
                    Err(RegistrarError::Unspecified)
                }
            }
        }
    }

    pub async fn negotiate(
        &self,
        bound_client: BoundClient<'_>,
        scope: Option<Scope>,
    ) -> Result<PreGrant, RegistrarError> {
        let client = match self.get_client(bound_client.client_id.as_ref()).await {
            Ok(cli) => match cli {
                None => return Err(RegistrarError::PrimitiveError),
                Some(c) => c,
            },
            Err(_) => return Err(RegistrarError::PrimitiveError),
        };

        let scope = match scope {
            Some(scope) if !client.permits_scope(&scope) => {
                return Err(RegistrarError::Unspecified)
            }
            Some(scope) => scope,
            None => {
                let scope = client.default_scope.to_owned();
                if !client.permits_scope(&scope) {
                    return Err(RegistrarError::Unspecified);
                }
                scope
            }
        };
        Ok(PreGrant {
            client_id: bound_client.client_id.into_owned(),
            redirect_uri: bound_client.redirect_uri.into_owned(),
            scope,
        })
    }

    pub async fn device_pre_grant(
        &self,
        client_id: &str,
        scope: Option<Scope>,
    ) -> Result<PreGrant, RegistrarError> {
        let client = match self.get_client(client_id).await {
            Ok(cli) => match cli {
                None => return Err(RegistrarError::PrimitiveError),
                Some(c) => c,
            },
            Err(_) => return Err(RegistrarError::PrimitiveError),
        };

        let scope = match scope {
            Some(scope) if !client.permits_scope(&scope) => {
                return Err(RegistrarError::Unspecified)
            }
            Some(scope) => scope,
            None => {
                let scope = client.default_scope.to_owned();
                if !client.permits_scope(&scope) {
                    return Err(RegistrarError::Unspecified);
                }
                scope
            }
        };
        match client.redirect_uris.get(0) {
            None => return Err(RegistrarError::Unspecified),
            Some(redirect_uri) => Ok(PreGrant {
                client_id: client.client_id,
                redirect_uri: RegisteredUrl::from(redirect_uri.to_owned()),
                scope,
            }),
        }
    }

    pub async fn check(
        &self,
        client_id: &str,
        client_secret: Option<&[u8]>,
    ) -> Result<(), RegistrarError> {
        match self.get_client(client_id).await {
            Err(_) => Err(RegistrarError::Unspecified),
            Ok(cli) => match cli {
                Some(client) => match client_secret {
                    None => Ok(()),
                    Some(secret) => match client.verify_secret(secret) {
                        Ok(_) => Ok(()),
                        Err(_) => Err(RegistrarError::Unspecified),
                    },
                },
                None => Err(RegistrarError::Unspecified),
            },
        }
    }
}
