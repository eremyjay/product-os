//! # Product OS Authentication
//!
//! Authentication and user management framework for Product OS applications.
//!
//! ## Features
//!
//! - `core_authentication` (default): User models, password auth, store, config
//! - `passkeys`: ML-DSA-65 WebAuthn-compatible passkey flows
//! - `capabilities_integration`: HTTP Feature registry with product-os-router
//! - `platform`: Full stack for product-os-server `authentication` feature
//! - `authentication_layer`: Middleware for request authentication (opt-in)
//! - `issue_token`: JWT token issuance via OIDC server integration

#[cfg(feature = "core_authentication")]
mod config;
#[cfg(feature = "core_authentication")]
mod email_allowlist;
#[cfg(feature = "core_authentication")]
pub mod ephemeral_code;
#[cfg(feature = "core_authentication")]
mod error;
#[cfg(feature = "core_authentication")]
pub mod events;
#[cfg(feature = "core_authentication")]
mod rate_limit;
#[cfg(feature = "core_authentication")]
mod relational_store;
#[cfg(feature = "core_authentication")]
mod service;
#[cfg(feature = "core_authentication")]
mod user;

#[cfg(feature = "passkeys")]
pub mod passkeys;

#[cfg(all(feature = "core_authentication", feature = "capabilities_integration"))]
mod handlers;

#[cfg(any(
    feature = "capabilities_integration",
    feature = "authentication_layer",
    feature = "issue_token",
    feature = "passkeys"
))]
pub mod auth_handler;

#[cfg(feature = "core_authentication")]
pub use config::{
    Authentication, AuthenticationFederation, EmailCodeSettings, FederationProvider,
    FederationProviderBase, OidcProviderConfig, OneTimeCodeSettings, SamlProviderConfig,
    PROVIDER_EMAIL, PROVIDER_ONE_TIME_CODE, PROVIDER_PASSWORD,
};
#[cfg(any(feature = "core_authentication", feature = "passkeys"))]
pub use email_allowlist::EmailAllowlistSettings;

#[cfg(feature = "core_authentication")]
pub use ephemeral_code::{
    ActivationCodeSettings, EphemeralCodeFlowSettings, EphemeralCodeInitResult,
};
#[cfg(feature = "core_authentication")]
pub use error::ProductOSAuthError;
#[cfg(feature = "outbound_messaging")]
pub use product_os_messaging::{
    DeliveryReceipt, EmailMessage, MessagingError, OutboundMessage, OutboundProvider,
    SmtpEmailConfig, SmtpEmailProvider, SmtpTlsMode,
};
#[cfg(feature = "core_authentication")]
pub use relational_store::setup_auth_store;
#[cfg(feature = "core_authentication")]
pub use service::ProductOSAuthentication;
#[cfg(feature = "core_authentication")]
pub use user::{
    ProductOSLockedReason, ProductOSUser, ProductOSUserStatus, ProductOSUserStatusType,
};

#[cfg(feature = "passkeys")]
pub use passkeys::{
    require_passkey_session, CredentialSummary, LoginOptions, PasskeyAuth, PasskeyConfig,
    PasskeyError, PasskeyIdentity, PasskeyRelyingParty, RegistrationOptions, SessionIssue,
};
