//! Constrained OAuth 2.0 Dynamic Client Registration for public clients.

use super::*;
use serde::Deserialize;
use std::collections::BTreeSet;

/// Server policy for public MCP clients using Dynamic Client Registration.
#[derive(Clone)]
pub struct DcrPolicy {
    /// Existing application registration whose consent page serves this issuer.
    pub application: ProductOSOIDC2Application,
    /// Absolute URL advertised in Authorization Server Metadata.
    pub registration_endpoint: String,
    /// Exact HTTPS redirect URIs permitted for dynamically registered clients.
    pub allowed_redirect_uris: Vec<String>,
    /// Upper bound of OAuth scopes a dynamically registered client may request.
    pub allowed_scopes: String,
    /// Maximum authorization transaction lifetime, in minutes.
    pub transaction_lifetime_minutes: u32,
    /// Access-token lifetime, in minutes.
    pub grant_lifetime_minutes: u32,
    /// Reserved for a future public-client refresh-token rotation policy.
    /// Public-client refresh tokens are currently disabled because the issuer
    /// does not yet rotate them with replay detection.
    pub refresh_lifetime_minutes: u32,
}

/// Successful public-client registration result returned by the DCR endpoint.
#[derive(Debug, Clone)]
pub struct DcrClientRegistration {
    /// The OAuth registration response metadata to return to the client.
    pub metadata: serde_json::Value,
    /// Generated public client identifier.
    pub client_id: String,
    /// Validated display name, when supplied.
    pub client_name: String,
    /// Validated publisher URL, when supplied.
    pub client_uri: Option<String>,
    /// Exact redirect URIs bound to the client.
    pub redirect_uris: Vec<String>,
}

/// Dynamic registration failure categories. They intentionally contain no
/// attacker-controlled request data.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DcrError {
    /// Registration is disabled or the supplied client metadata is unsupported.
    InvalidClientMetadata(&'static str),
    /// The registration policy is unavailable or its persistence operation failed.
    Unavailable(&'static str),
}

#[derive(Deserialize)]
struct ClientMetadataRequest {
    redirect_uris: Vec<String>,
    client_name: Option<String>,
    client_uri: Option<String>,
    application_type: Option<String>,
    response_types: Option<Vec<String>>,
    grant_types: Option<Vec<String>>,
    token_endpoint_auth_method: Option<String>,
    client_secret: Option<String>,
    scope: Option<String>,
}

pub(super) async fn register_client(
    registrar: &ProductOSOIDC2Registrar,
    policy: &DcrPolicy,
    request: serde_json::Value,
    storage_detail: &mut Option<(&'static str, &'static str)>,
) -> Result<DcrClientRegistration, DcrError> {
    let request: ClientMetadataRequest =
        serde_json::from_value(request).map_err(|_| reject("invalid_metadata_shape"))?;
    if !valid_endpoint(&policy.registration_endpoint) {
        return Err(unavailable("invalid_registration_endpoint"));
    }
    if request.redirect_uris.is_empty() {
        return Err(reject("missing_redirect_uris"));
    }
    if request.redirect_uris.len() > 8 {
        return Err(reject_redirects(
            "too_many_redirect_uris",
            &request.redirect_uris,
        ));
    }
    if request.redirect_uris.iter().collect::<BTreeSet<_>>().len() != request.redirect_uris.len() {
        return Err(reject_redirects(
            "duplicate_redirect_uris",
            &request.redirect_uris,
        ));
    }
    if request
        .redirect_uris
        .iter()
        .any(|uri| !valid_https_url(uri))
    {
        return Err(reject_redirects(
            "invalid_redirect_uri",
            &request.redirect_uris,
        ));
    }
    if request
        .redirect_uris
        .iter()
        .any(|uri| !policy.allowed_redirect_uris.contains(uri))
    {
        return Err(reject_redirects(
            "redirect_uri_not_allowlisted",
            &request.redirect_uris,
        ));
    }
    let application_type = match request.application_type.as_deref() {
        None | Some("web") => "web",
        Some("native") => "native",
        Some(_) => return Err(reject_application_type()),
    };
    if request
        .response_types
        .as_ref()
        .is_some_and(|types| types.len() != 1 || types[0] != "code")
    {
        return Err(reject("unsupported_response_types"));
    }
    if request
        .token_endpoint_auth_method
        .as_deref()
        .is_some_and(|method| method != "none")
    {
        return Err(reject("unsupported_token_endpoint_auth_method"));
    }
    if request.client_secret.is_some() {
        return Err(reject("public_client_must_not_send_client_secret"));
    }

    let grant_types = request
        .grant_types
        .unwrap_or_else(|| vec!["authorization_code".to_string()]);
    let grant_set = grant_types
        .iter()
        .map(String::as_str)
        .collect::<BTreeSet<_>>();
    if !grant_set.contains("authorization_code")
        || grant_set
            .iter()
            .any(|grant| !["authorization_code", "refresh_token"].contains(grant))
        || grant_set.len() != grant_types.len()
    {
        return Err(reject("unsupported_or_duplicate_grant_types"));
    }
    if grant_set.contains("refresh_token") {
        return Err(reject("public_refresh_token_rotation_not_supported"));
    }

    let client_name = request
        .client_name
        .as_deref()
        .unwrap_or("MCP assistant")
        .trim();
    if client_name.is_empty()
        || client_name.len() > 120
        || client_name.chars().any(char::is_control)
    {
        return Err(reject("invalid_client_name"));
    }
    if request
        .client_uri
        .as_deref()
        .is_some_and(|uri| uri.len() > 2048 || !valid_https_url(uri))
    {
        return Err(reject("invalid_client_uri"));
    }

    let policy_scope_text = policy
        .allowed_scopes
        .split_ascii_whitespace()
        .filter(|scope| *scope != "offline_access")
        .collect::<Vec<_>>()
        .join(" ");
    let allowed_scopes =
        scope_set(&policy_scope_text).ok_or_else(|| unavailable("invalid_scope_policy"))?;
    let requested_scopes = match request.scope.as_deref() {
        Some(value) => scope_set(value).ok_or_else(|| reject("invalid_requested_scope"))?,
        None => allowed_scopes.clone(),
    };
    if requested_scopes.0.split_ascii_whitespace().any(|scope| {
        !allowed_scopes
            .0
            .split_ascii_whitespace()
            .any(|allowed| allowed == scope)
    }) {
        return Err(reject("requested_scope_not_allowed"));
    }

    registrar
        .register_application_with_cause(policy.application.clone())
        .await
        .map_err(|error| registration_error(error, true, storage_detail))?;

    let client_id = format!("dcr_{}", Uuid::new_v4().simple());
    let redirects = request.redirect_uris.clone();
    let redirect_urls = redirects
        .iter()
        .map(|uri| Url::parse(uri).map_err(|_| reject("invalid_redirect_uri")))
        .collect::<Result<Vec<_>, _>>()?;
    let mut client = ProductOSOIDC2Client::new_public(
        client_id.clone(),
        policy.application.app_id.clone(),
        redirect_urls[0].clone(),
        requested_scopes.1,
        Duration::minutes(i64::from(policy.transaction_lifetime_minutes)),
        Duration::minutes(i64::from(policy.grant_lifetime_minutes)),
        Duration::zero(),
    );
    for redirect in redirect_urls.iter().skip(1) {
        client.add_redirect_uri(redirect.clone());
    }
    client.mark_dcr();
    registrar
        .register_client_with_cause(client)
        .await
        .map_err(|error| registration_error(error, false, storage_detail))?;

    let mut metadata = serde_json::json!({
        "client_id": client_id.clone(),
        "client_id_issued_at": Utc::now().timestamp(),
        "client_name": client_name,
        "application_type": application_type,
        "redirect_uris": redirects.clone(),
        "grant_types": grant_types.clone(),
        "response_types": ["code"],
        "token_endpoint_auth_method": "none",
        "scope": requested_scopes.0.clone(),
    });
    if let Some(client_uri) = request.client_uri.as_ref() {
        metadata["client_uri"] = serde_json::Value::String(client_uri.clone());
    }
    Ok(DcrClientRegistration {
        metadata,
        client_id,
        client_name: client_name.to_string(),
        client_uri: request.client_uri,
        redirect_uris: redirects,
    })
}

fn registration_error(
    error: crate::registrar::RegistrationError,
    application: bool,
    storage_detail: &mut Option<(&'static str, &'static str)>,
) -> DcrError {
    *storage_detail = error.storage_detail();
    let reason = match error {
        crate::registrar::RegistrationError::Storage(_) if application => {
            "application_registration_store_failed"
        }
        crate::registrar::RegistrationError::Storage(_) => "client_registration_store_failed",
        crate::registrar::RegistrationError::Conflict if application => {
            "application_registration_conflict"
        }
        crate::registrar::RegistrationError::Conflict => "client_registration_conflict",
        crate::registrar::RegistrationError::SecretPreparation => {
            "client_secret_preparation_failed"
        }
    };
    unavailable(reason)
}

fn scope_set(value: &str) -> Option<(String, OAuthScope)> {
    let scopes = value.split_ascii_whitespace().collect::<BTreeSet<_>>();
    if scopes.is_empty() {
        return None;
    }
    let normalized = scopes.into_iter().collect::<Vec<_>>().join(" ");
    let parsed = OAuthScope::from_str(&normalized).ok()?;
    Some((normalized, parsed))
}

fn reject(reason: &'static str) -> DcrError {
    DcrError::InvalidClientMetadata(reason)
}

fn reject_application_type() -> DcrError {
    DcrError::InvalidClientMetadata("unsupported_application_type")
}

fn unavailable(reason: &'static str) -> DcrError {
    DcrError::Unavailable(reason)
}

fn reject_redirects(reason: &'static str, _redirect_uris: &[String]) -> DcrError {
    DcrError::InvalidClientMetadata(reason)
}

fn valid_endpoint(value: &str) -> bool {
    Url::parse(value).is_ok_and(|url| {
        (url.scheme() == "https" || is_local_http(&url))
            && url.host_str().is_some()
            && url.username().is_empty()
            && url.password().is_none()
            && url.query().is_none()
            && url.fragment().is_none()
    })
}

fn valid_https_url(value: &str) -> bool {
    Url::parse(value).is_ok_and(|url| {
        url.scheme() == "https"
            && url.host_str().is_some()
            && url.username().is_empty()
            && url.password().is_none()
            && url.fragment().is_none()
    })
}

fn is_local_http(url: &Url) -> bool {
    url.scheme() == "http"
        && url.host_str().is_some_and(|host| {
            host.eq_ignore_ascii_case("localhost") || host == "127.0.0.1" || host == "[::1]"
        })
}
