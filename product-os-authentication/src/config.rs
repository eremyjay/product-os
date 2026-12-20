//! Authentication configuration structures.

use core::default::Default;
use core::fmt;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

use product_os_configuration::{ConfigError, ProductOSConfig};

use crate::email_allowlist::EmailAllowlistSettings;
use crate::ephemeral_code::{ActivationCodeSettings, EphemeralCodeFlowSettings};

/// Built-in identity provider id for password authentication.
pub const PROVIDER_PASSWORD: &str = "password";

/// Built-in identity provider id for email-token authentication.
pub const PROVIDER_EMAIL: &str = "email";

/// Built-in identity provider id for one-time code authentication.
pub const PROVIDER_ONE_TIME_CODE: &str = "one_time_code";

/// Settings for one-time code (OTP/PIN) login.
pub type OneTimeCodeSettings = EphemeralCodeFlowSettings;

/// Settings for email code (magic link / long token) login.
pub type EmailCodeSettings = EphemeralCodeFlowSettings;

/// Authentication configuration
#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Authentication {
    /// Application identifier
    pub app_id: String,
    /// OAuth2/OIDC client ID
    pub client_id: String,
    /// OAuth2/OIDC client secret (sensitive)
    pub client_secret: String,
    /// Issuer identifier used by first-party signed authentication tokens.
    #[serde(default)]
    pub issuer: String,
    /// Key identifier for the configured ML-DSA-65 token signing key.
    #[serde(default)]
    pub token_signing_key_id: String,
    /// Base64-encoded AWS-LC ML-DSA-65 PKCS#8 private key.
    /// Keep this value in a secret manager, never in source control.
    #[serde(default)]
    pub token_signing_private_key: String,
    /// Default OAuth2 scope
    pub default_scope: String,
    /// JWT audience claim
    pub audience: String,
    /// Explicit scopes granted to signed end-user access tokens. Empty by default.
    #[serde(default)]
    pub user_access_scopes: Vec<String>,
    /// Token lifetime in seconds
    pub token_lifetime: u32,
    /// Available OAuth2 scopes with descriptions
    pub scopes: BTreeMap<String, String>,
    /// Configured external identity providers. Enabled providers require a supported integration.
    #[serde(default)]
    pub federation: AuthenticationFederation,
    /// One-time code (OTP/PIN) login settings
    #[serde(default = "default_one_time_code_settings")]
    pub one_time_code: OneTimeCodeSettings,
    /// Email code login settings
    #[serde(default = "default_email_code_settings")]
    pub email_code: EmailCodeSettings,
    /// Optional exact-address allowlist capability shared by login methods.
    #[serde(default)]
    pub email_allowlist: EmailAllowlistSettings,
    /// Account activation code settings (`create` / `activate`)
    #[serde(default)]
    pub activation: ActivationCodeSettings,
}

fn default_one_time_code_settings() -> OneTimeCodeSettings {
    OneTimeCodeSettings::one_time_code_defaults()
}

fn default_email_code_settings() -> EmailCodeSettings {
    EmailCodeSettings::email_code_defaults()
}

impl Default for Authentication {
    fn default() -> Self {
        Self {
            app_id: String::new(),
            client_id: String::new(),
            client_secret: String::new(),
            issuer: String::new(),
            token_signing_key_id: String::new(),
            token_signing_private_key: String::new(),
            default_scope: String::new(),
            audience: String::new(),
            user_access_scopes: Vec::new(),
            token_lifetime: 3600,
            scopes: BTreeMap::new(),
            federation: AuthenticationFederation::default(),
            one_time_code: OneTimeCodeSettings::one_time_code_defaults(),
            email_code: EmailCodeSettings::email_code_defaults(),
            email_allowlist: EmailAllowlistSettings::default(),
            activation: ActivationCodeSettings::default(),
        }
    }
}

/// Federation (OIDC + SAML) configuration
#[derive(Clone, Debug, Deserialize, Serialize, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct AuthenticationFederation {
    /// Configured federation providers
    pub providers: Vec<FederationProvider>,
    /// OIDC redirect URI after authentication
    pub redirect_uri: String,
    /// Base URL path for SAML ACS/metadata endpoints
    pub acs_base_path: String,
}

/// Shared fields for all federation providers
#[derive(Clone, Debug, Deserialize, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct FederationProviderBase {
    /// Unique provider identifier (e.g. "google", "okta")
    pub id: String,
    /// Whether this provider is enabled
    pub enabled: bool,
    /// Human-readable display name
    pub display_name: String,
    /// Automatically activate users on first federated login
    pub auto_activate: bool,
    /// Restrict login to these email domains (empty = any)
    pub allowed_email_domains: Vec<String>,
    /// Link federated identity to existing account by email
    pub link_by_email: bool,
    /// Just-in-time provision new users on first login
    pub jit_provisioning: bool,
}

/// OIDC provider-specific configuration
#[derive(Clone, Deserialize, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct OidcProviderConfig {
    #[serde(flatten)]
    pub base: FederationProviderBase,
    /// OAuth2 client ID
    pub client: String,
    /// OAuth2 client secret (sensitive)
    pub secret: String,
    /// OAuth2 scopes to request
    pub scope: Vec<String>,
    /// OIDC issuer endpoint URL
    pub issuer_endpoint: String,
    /// OAuth2 authorization endpoint (optional if using discovery)
    pub auth_endpoint: Option<String>,
    /// OAuth2 token endpoint (optional if using discovery)
    pub token_endpoint: Option<String>,
    /// OAuth2 token revocation endpoint
    pub revoke_endpoint: Option<String>,
}

/// SAML provider-specific configuration
#[derive(Clone, Deserialize, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct SamlProviderConfig {
    #[serde(flatten)]
    pub base: FederationProviderBase,
    /// SP entity ID
    pub entity_id: String,
    /// IdP metadata XML or URL
    pub idp_metadata: String,
    /// SP signing certificate (PEM)
    pub certificate: String,
    /// SP private key (PEM)
    pub private_key: String,
    /// Attribute name for email in SAML assertion
    pub email_attribute: String,
    /// Attribute name for subject/name_id mapping
    pub name_id_attribute: Option<String>,
}

/// Federation provider tagged by protocol
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "protocol", rename_all = "camelCase")]
pub enum FederationProvider {
    Oidc(OidcProviderConfig),
    Saml(SamlProviderConfig),
}

impl FederationProvider {
    pub fn base(&self) -> &FederationProviderBase {
        match self {
            FederationProvider::Oidc(c) => &c.base,
            FederationProvider::Saml(c) => &c.base,
        }
    }

    pub fn id(&self) -> &str {
        &self.base().id
    }

    pub fn enabled(&self) -> bool {
        self.base().enabled
    }
}

impl fmt::Debug for OidcProviderConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OidcProviderConfig")
            .field("base", &self.base)
            .field("client", &self.client)
            .field("secret", &"[REDACTED]")
            .finish_non_exhaustive()
    }
}

impl fmt::Debug for SamlProviderConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SamlProviderConfig")
            .field("base", &self.base)
            .field("entity_id", &self.entity_id)
            .field("certificate", &"[REDACTED]")
            .field("private_key", &"[REDACTED]")
            .finish_non_exhaustive()
    }
}

impl ProductOSConfig for Authentication {
    const SECTION_KEY: &'static str = "authentication";

    fn validate(&self) -> Result<(), ConfigError> {
        if self.app_id.is_empty() {
            return Err(ConfigError::ValidationError(vec![
                "app_id is required".to_string()
            ]));
        }
        if self.client_id.is_empty() {
            return Err(ConfigError::ValidationError(vec![
                "client_id is required".to_string()
            ]));
        }
        if self.token_lifetime == 0 {
            return Err(ConfigError::ValidationError(vec![
                "token_lifetime must be greater than 0".to_string(),
            ]));
        }

        let mut user_scopes = std::collections::HashSet::new();
        if self.user_access_scopes.iter().any(|scope| {
            scope.is_empty()
                || !scope
                    .bytes()
                    .all(|b| b == 0x21 || (0x23..=0x5b).contains(&b) || (0x5d..=0x7e).contains(&b))
                || !user_scopes.insert(scope.as_str())
        }) {
            return Err(ConfigError::ValidationError(vec![
                "user_access_scopes must contain unique OAuth scope tokens".into(),
            ]));
        }

        #[cfg(feature = "issue_token")]
        if self.audience.trim().is_empty() {
            return Err(ConfigError::ValidationError(vec![
                "audience is required for user access tokens".into(),
            ]));
        }

        #[cfg(feature = "capabilities_integration")]
        {
            use base64::engine::general_purpose::STANDARD;
            use base64::Engine as _;

            if self.token_signing_private_key.is_empty() {
                return Err(ConfigError::ValidationError(vec![
                    "token_signing_private_key is required for token issuance".to_string(),
                ]));
            }
            let private_key = STANDARD
                .decode(self.token_signing_private_key.as_bytes())
                .map_err(|_| {
                    ConfigError::ValidationError(vec![
                        "token_signing_private_key must be valid standard base64".to_string(),
                    ])
                })?;
            product_os_security::keys::get_public_key(&private_key).map_err(|_| {
                ConfigError::ValidationError(vec![
                    "token_signing_private_key must be an ML-DSA-65 PKCS#8 key".to_string(),
                ])
            })?;
            if self.token_signing_key_id.trim().is_empty() {
                return Err(ConfigError::ValidationError(vec![
                    "token_signing_key_id is required for token issuance".to_string(),
                ]));
            }
        }

        self.one_time_code
            .validate("one_time_code")
            .map_err(|msg| ConfigError::ValidationError(vec![msg]))?;
        self.email_code
            .validate("email_code")
            .map_err(|msg| ConfigError::ValidationError(vec![msg]))?;
        self.email_allowlist
            .validate()
            .map_err(|msg| ConfigError::ValidationError(vec![msg]))?;
        self.activation
            .validate()
            .map_err(|msg| ConfigError::ValidationError(vec![msg]))?;

        self.validate_federation()?;

        Ok(())
    }
}

impl Authentication {
    fn validate_federation(&self) -> Result<(), ConfigError> {
        let mut ids = std::collections::HashSet::new();
        for provider in &self.federation.providers {
            let base = provider.base();
            if base.id.trim().is_empty() || !ids.insert(base.id.as_str()) {
                return Err(ConfigError::ValidationError(vec![
                    "federation provider IDs must be nonempty and unique".into(),
                ]));
            }
            if base.enabled {
                return Err(ConfigError::ValidationError(vec![
                    "enabled federation providers require a supported, explicitly scoped integration".into(),
                ]));
            }
        }

        Ok(())
    }
}

impl fmt::Debug for Authentication {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Authentication")
            .field("app_id", &self.app_id)
            .field("client_id", &self.client_id)
            .field("client_secret", &"[REDACTED]")
            .field("issuer", &self.issuer)
            .field("token_signing_key_id", &self.token_signing_key_id)
            .field("token_signing_private_key", &"[REDACTED]")
            .field("default_scope", &self.default_scope)
            .field("audience", &self.audience)
            .field("user_access_scopes", &self.user_access_scopes)
            .field("token_lifetime", &self.token_lifetime)
            .field("scopes", &self.scopes)
            .field("federation", &self.federation)
            .field("one_time_code", &self.one_time_code)
            .field("email_code", &self.email_code)
            .field("email_allowlist", &self.email_allowlist)
            .field("activation", &self.activation)
            .finish()
    }
}

#[cfg(test)]
mod federation_config_tests {
    use super::*;

    #[test]
    fn legacy_federation_configuration_deserializes() {
        let provider: FederationProvider = serde_json::from_value(serde_json::json!({
            "protocol": "oidc",
            "id": "enterprise",
            "enabled": false,
            "displayName": "Enterprise",
            "autoActivate": false,
            "allowedEmailDomains": ["example.com"],
            "linkByEmail": false,
            "jitProvisioning": false,
            "client": "client-id",
            "secret": "client-secret",
            "scope": ["openid"],
            "issuerEndpoint": "https://identity.example.com",
            "authEndpoint": null,
            "tokenEndpoint": null,
            "revokeEndpoint": null
        }))
        .unwrap();
        assert_eq!(provider.id(), "enterprise");
        assert!(!provider.enabled());
        let FederationProvider::Oidc(config) = provider else {
            panic!("expected OIDC provider");
        };
        assert_eq!(config.client, "client-id");
        assert_eq!(config.base.allowed_email_domains, ["example.com"]);
    }

    #[test]
    fn federation_configuration_round_trips_without_exposing_secrets_in_debug() {
        let mut auth = Authentication::default();
        auth.federation
            .providers
            .push(FederationProvider::Oidc(OidcProviderConfig {
                base: FederationProviderBase {
                    id: "test-idp".into(),
                    ..Default::default()
                },
                secret: "sensitive-oidc-secret".into(),
                ..Default::default()
            }));
        auth.federation
            .providers
            .push(FederationProvider::Saml(SamlProviderConfig {
                base: FederationProviderBase {
                    id: "test-saml".into(),
                    ..Default::default()
                },
                private_key: "sensitive-saml-key".into(),
                ..Default::default()
            }));
        let encoded = serde_json::to_string(&auth).unwrap();
        let decoded: Authentication = serde_json::from_str(&encoded).unwrap();
        assert_eq!(decoded.federation.providers.len(), 2);
        let debug = format!("{decoded:?}");
        assert!(!debug.contains("sensitive-oidc-secret"));
        assert!(!debug.contains("sensitive-saml-key"));
        assert!(decoded.validate_federation().is_ok());
    }

    #[test]
    fn enabled_unsupported_and_duplicate_providers_are_rejected() {
        let mut auth = Authentication::default();
        let mut provider = OidcProviderConfig::default();
        provider.base.id = "test-idp".into();
        provider.base.enabled = true;
        auth.federation
            .providers
            .push(FederationProvider::Oidc(provider.clone()));
        assert!(auth.validate_federation().is_err());
        provider.base.enabled = false;
        auth.federation.providers = vec![
            FederationProvider::Oidc(provider.clone()),
            FederationProvider::Oidc(provider),
        ];
        assert!(auth.validate_federation().is_err());
    }
}
