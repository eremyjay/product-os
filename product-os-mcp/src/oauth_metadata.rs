//! RFC 9728 metadata and bearer challenge helpers for remote MCP services.

use serde::Serialize;
use url::Url;

/// OAuth Protected Resource Metadata for an HTTP MCP resource.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ProtectedResourceMetadata {
    /// The canonical resource identifier used as the access-token audience.
    pub resource: String,
    /// OAuth authorization-server issuer URLs that can issue tokens for this resource.
    pub authorization_servers: Vec<String>,
    /// Public keys belonging to the protected resource itself (for example,
    /// response-signing keys), not the authorization server's token keys.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub jwks_uri: Option<String>,
    /// OAuth scopes supported by the resource.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub scopes_supported: Vec<String>,
    /// Bearer token presentation methods supported by the resource.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub bearer_methods_supported: Vec<String>,
    /// Human-readable name for the resource.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resource_name: Option<String>,
    /// Human-facing documentation URL for the resource.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resource_documentation: Option<String>,
    /// Human-facing resource usage policy URL.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resource_policy_uri: Option<String>,
    /// Human-facing resource terms-of-service URL.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resource_tos_uri: Option<String>,
    /// Whether the resource accepts mutual-TLS-bound access tokens.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tls_client_certificate_bound_access_tokens: Option<bool>,
    /// Authorization Details `type` values supported by this resource.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub authorization_details_types_supported: Vec<String>,
    /// DPoP proof signing algorithms accepted by this resource.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub dpop_signing_alg_values_supported: Vec<String>,
    /// Whether this resource requires DPoP-bound access tokens.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dpop_bound_access_tokens_required: Option<bool>,
    /// Resource response-signing algorithms supported, if any.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub resource_signing_alg_values_supported: Vec<String>,
    /// Signed metadata document when the resource publishes one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub signed_metadata: Option<String>,
}

impl ProtectedResourceMetadata {
    /// Construct metadata for an absolute HTTP(S) resource URI and issuers.
    ///
    /// Localhost HTTP URLs are accepted for development. Resource identifiers
    /// cannot contain a query or fragment because those components do not
    /// participate in RFC 9728 well-known URL construction.
    pub fn new(
        resource: impl Into<String>,
        authorization_servers: Vec<String>,
    ) -> Result<Self, OAuthMetadataError> {
        let resource = resource.into();
        validate_absolute_http_url(&resource, true)?;
        for issuer in &authorization_servers {
            validate_issuer_url(issuer)?;
        }
        Ok(Self {
            resource,
            authorization_servers,
            jwks_uri: None,
            scopes_supported: Vec::new(),
            bearer_methods_supported: vec!["header".to_string()],
            resource_name: None,
            resource_documentation: None,
            resource_policy_uri: None,
            resource_tos_uri: None,
            tls_client_certificate_bound_access_tokens: None,
            authorization_details_types_supported: Vec::new(),
            dpop_signing_alg_values_supported: Vec::new(),
            dpop_bound_access_tokens_required: None,
            resource_signing_alg_values_supported: Vec::new(),
            signed_metadata: None,
        })
    }

    /// Set the scopes supported by the resource.
    pub fn with_scopes<I, S>(mut self, scopes: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.scopes_supported = scopes.into_iter().map(Into::into).collect();
        self
    }

    /// Set the human-readable resource name.
    pub fn with_resource_name(mut self, name: impl Into<String>) -> Self {
        self.resource_name = Some(name.into());
        self
    }

    /// Set the human-facing documentation URL.
    pub fn with_resource_documentation(
        mut self,
        documentation_url: impl Into<String>,
    ) -> Result<Self, OAuthMetadataError> {
        let documentation_url = documentation_url.into();
        validate_absolute_http_url(&documentation_url, false)?;
        self.resource_documentation = Some(documentation_url);
        Ok(self)
    }

    /// Set the public JWK Set URL for keys belonging to the resource itself.
    pub fn with_jwks_uri(
        mut self,
        jwks_uri: impl Into<String>,
    ) -> Result<Self, OAuthMetadataError> {
        let jwks_uri = jwks_uri.into();
        validate_absolute_https_url(&jwks_uri)?;
        self.jwks_uri = Some(jwks_uri);
        Ok(self)
    }

    /// Set the resource policy URL.
    pub fn with_resource_policy_uri(
        mut self,
        policy_uri: impl Into<String>,
    ) -> Result<Self, OAuthMetadataError> {
        let policy_uri = policy_uri.into();
        validate_absolute_http_url(&policy_uri, false)?;
        self.resource_policy_uri = Some(policy_uri);
        Ok(self)
    }

    /// Set the resource terms-of-service URL.
    pub fn with_resource_tos_uri(
        mut self,
        tos_uri: impl Into<String>,
    ) -> Result<Self, OAuthMetadataError> {
        let tos_uri = tos_uri.into();
        validate_absolute_http_url(&tos_uri, false)?;
        self.resource_tos_uri = Some(tos_uri);
        Ok(self)
    }

    /// Declare Authorization Details types accepted by this resource.
    pub fn with_authorization_details_types<I, S>(mut self, types: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.authorization_details_types_supported = types.into_iter().map(Into::into).collect();
        self
    }

    /// Declare DPoP proof signing algorithms accepted by this resource.
    pub fn with_dpop_signing_algorithms<I, S>(mut self, algorithms: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.dpop_signing_alg_values_supported = algorithms.into_iter().map(Into::into).collect();
        self
    }

    /// Declare whether this resource requires DPoP-bound access tokens.
    pub fn with_dpop_bound_access_tokens_required(mut self, required: bool) -> Self {
        self.dpop_bound_access_tokens_required = Some(required);
        self
    }

    /// Declare mutual-TLS-bound access-token support.
    pub fn with_tls_client_certificate_bound_access_tokens(mut self, supported: bool) -> Self {
        self.tls_client_certificate_bound_access_tokens = Some(supported);
        self
    }

    /// Declare resource-response signing algorithms.
    pub fn with_resource_signing_algorithms<I, S>(mut self, algorithms: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.resource_signing_alg_values_supported =
            algorithms.into_iter().map(Into::into).collect();
        self
    }

    /// Attach a signed metadata JWT.
    pub fn with_signed_metadata(mut self, jwt: impl Into<String>) -> Self {
        self.signed_metadata = Some(jwt.into());
        self
    }

    /// Validate the public fields before publishing this metadata document.
    ///
    /// The fields remain public for serialization and configuration loading,
    /// so callers that deserialize or construct the struct directly should
    /// validate it before mounting.
    pub fn validate(&self) -> Result<(), OAuthMetadataError> {
        validate_absolute_http_url(&self.resource, true)?;
        if self.authorization_servers.is_empty() {
            return Err(OAuthMetadataError::InvalidConfiguration);
        }
        for issuer in &self.authorization_servers {
            validate_issuer_url(issuer)?;
        }
        if let Some(uri) = &self.jwks_uri {
            validate_absolute_https_url(uri)?;
        }
        for uri in [
            self.resource_documentation.as_deref(),
            self.resource_policy_uri.as_deref(),
            self.resource_tos_uri.as_deref(),
        ]
        .into_iter()
        .flatten()
        {
            validate_absolute_http_url(uri, false)?;
        }
        Ok(())
    }

    /// Return the RFC 9728 metadata URL corresponding to this resource URI.
    pub fn metadata_url(&self) -> Result<String, OAuthMetadataError> {
        let resource = parse_http_url(&self.resource, true)?;
        let origin = resource.origin().ascii_serialization();
        Ok(format!(
            "{origin}/.well-known/oauth-protected-resource{}",
            resource.path()
        ))
    }

    /// Return the request path for the metadata URL.
    pub fn metadata_path(&self) -> Result<String, OAuthMetadataError> {
        let metadata_url =
            Url::parse(&self.metadata_url()?).map_err(|_| OAuthMetadataError::InvalidUrl)?;
        Ok(metadata_url.path().to_string())
    }

    /// Build a WWW-Authenticate Bearer challenge pointing to this resource's metadata.
    pub fn bearer_challenge(
        &self,
        error: Option<&str>,
        scopes: Option<&str>,
    ) -> Result<String, OAuthMetadataError> {
        self.bearer_challenge_with_description(error, scopes, None)
    }

    /// Build a Bearer challenge with an optional RFC 6750 error description.
    pub fn bearer_challenge_with_description(
        &self,
        error: Option<&str>,
        scopes: Option<&str>,
        description: Option<&str>,
    ) -> Result<String, OAuthMetadataError> {
        let mut parameters = Vec::new();
        if let Some(error) = error {
            parameters.push(format!("error={}", quote_auth_parameter(error)?));
        }
        if let Some(scopes) = scopes {
            parameters.push(format!("scope={}", quote_auth_parameter(scopes)?));
        }
        if let Some(description) = description {
            parameters.push(format!(
                "error_description={}",
                quote_auth_parameter(description)?
            ));
        }
        parameters.push(format!(
            "resource_metadata={}",
            quote_auth_parameter(&self.metadata_url()?)?
        ));
        Ok(format!("Bearer {}", parameters.join(", ")))
    }
}

/// Errors returned while creating metadata or an authentication challenge.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum OAuthMetadataError {
    /// A URL is not a valid absolute HTTP(S) URL for the requested field.
    #[error("URL must be an absolute HTTP(S) URL without credentials or fragments")]
    InvalidUrl,
    /// OAuth metadata does not match the configured HTTP MCP mount.
    #[error("protected-resource metadata must identify the configured MCP path and at least one authorization server")]
    InvalidConfiguration,
    /// A challenge parameter contained a control character.
    #[error("authentication challenge value contains a control character")]
    InvalidChallengeValue,
}

fn validate_absolute_http_url(value: &str, resource: bool) -> Result<(), OAuthMetadataError> {
    parse_http_url(value, resource).map(|_| ())
}

fn validate_absolute_https_url(value: &str) -> Result<(), OAuthMetadataError> {
    let url = Url::parse(value).map_err(|_| OAuthMetadataError::InvalidUrl)?;
    if url.scheme() != "https"
        || url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.fragment().is_some()
    {
        return Err(OAuthMetadataError::InvalidUrl);
    }
    Ok(())
}

fn validate_issuer_url(value: &str) -> Result<(), OAuthMetadataError> {
    let url = parse_http_url(value, false)?;
    if url.query().is_some() {
        return Err(OAuthMetadataError::InvalidUrl);
    }
    Ok(())
}

fn parse_http_url(value: &str, resource: bool) -> Result<Url, OAuthMetadataError> {
    let url = Url::parse(value).map_err(|_| OAuthMetadataError::InvalidUrl)?;
    if !matches!(url.scheme(), "http" | "https")
        || url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.fragment().is_some()
        || (resource && url.query().is_some())
        || (url.scheme() == "http"
            && !url.host_str().map_or(false, |host| {
                host.eq_ignore_ascii_case("localhost")
                    || host == "127.0.0.1"
                    || host == "::1"
                    || host == "[::1]"
            }))
    {
        return Err(OAuthMetadataError::InvalidUrl);
    }
    Ok(url)
}

fn quote_auth_parameter(value: &str) -> Result<String, OAuthMetadataError> {
    if value.bytes().any(|byte| byte < 0x20 || byte > 0x7e) {
        return Err(OAuthMetadataError::InvalidChallengeValue);
    }
    let escaped = value.replace('\\', "\\\\").replace('"', "\\\"");
    Ok(format!("\"{escaped}\""))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resource_path_maps_to_rfc_9728_metadata_path() {
        let metadata = ProtectedResourceMetadata::new(
            "https://mcp.example.test/mcp",
            vec!["https://auth.example.test".to_string()],
        )
        .unwrap();
        assert_eq!(
            metadata.metadata_url().unwrap(),
            "https://mcp.example.test/.well-known/oauth-protected-resource/mcp"
        );
    }

    #[test]
    fn metadata_serializes_optional_documentation_and_scope_fields() {
        let metadata = ProtectedResourceMetadata::new(
            "https://mcp.example.test/mcp",
            vec!["https://auth.example.test".to_string()],
        )
        .unwrap()
        .with_scopes(["events:read"])
        .with_resource_name("Example MCP")
        .with_resource_documentation("https://mcp.example.test/integrations/mcp")
        .unwrap();
        let value = serde_json::to_value(metadata).unwrap();
        assert_eq!(value["resource"], "https://mcp.example.test/mcp");
        assert_eq!(value["scopes_supported"][0], "events:read");
        assert_eq!(value["bearer_methods_supported"][0], "header");
        assert_eq!(
            value["resource_documentation"],
            "https://mcp.example.test/integrations/mcp"
        );
    }

    #[test]
    fn bearer_challenge_escapes_values_and_rejects_line_breaks() {
        let metadata = ProtectedResourceMetadata::new(
            "https://mcp.example.test/mcp",
            vec!["https://auth.example.test".to_string()],
        )
        .unwrap();
        assert_eq!(
            metadata
                .bearer_challenge(Some("invalid_token"), Some("events:read tasks:write"))
                .unwrap(),
            "Bearer error=\"invalid_token\", scope=\"events:read tasks:write\", resource_metadata=\"https://mcp.example.test/.well-known/oauth-protected-resource/mcp\""
        );
        assert_eq!(
            metadata.bearer_challenge(Some("invalid\ntoken"), None),
            Err(OAuthMetadataError::InvalidChallengeValue)
        );
    }

    #[test]
    fn rejects_http_resource_outside_localhost() {
        assert_eq!(
            ProtectedResourceMetadata::new(
                "http://mcp.example.test/mcp",
                vec!["https://auth.example.test".to_string()],
            ),
            Err(OAuthMetadataError::InvalidUrl)
        );
    }
}
