//! Error types for OAuth and OIDC operations.
//!
//! Error handling for all OAuth/OIDC operations,
//! replacing the previous `Result<T, ()>` pattern with descriptive error types.

use std::fmt;

/// Errors that can occur during OAuth/OIDC operations.
///
/// This enum covers all error cases from client registration, authorization,
/// token issuance, and validation.
#[derive(Debug, Clone)]
pub enum OAuthOidcError {
    /// Client with the given ID was not found
    ClientNotFound(String),

    /// Client authentication failed
    ClientAuthenticationFailed,

    /// Invalid client secret provided
    InvalidClientSecret,

    /// Client has no secret configured
    NoClientSecret,

    /// Redirect URI validation failed
    InvalidRedirectUri(String),

    /// Authorization code not found or expired
    InvalidAuthorizationCode,

    /// Token not found or invalid
    InvalidToken,

    /// Refresh token not found or expired
    InvalidRefreshToken,

    /// Requested scope is invalid or not allowed
    InvalidScope(String),

    /// PKCE challenge validation failed
    PkceValidationFailed,

    /// Transaction not found or expired
    TransactionNotFound(String),

    /// Transaction in invalid state for the requested operation
    InvalidTransactionState,

    /// Database operation failed
    DatabaseError(String),

    /// Failed to generate or parse JWT
    JwtError(String),

    /// Invalid or missing required parameter
    InvalidParameter(String),

    /// Configuration error
    ConfigurationError(String),

    /// Internal server error
    InternalError(String),

    /// Operation not supported
    NotSupported(String),
}

impl fmt::Display for OAuthOidcError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ClientNotFound(id) => write!(f, "Client not found: {}", id),
            Self::ClientAuthenticationFailed => write!(f, "Client authentication failed"),
            Self::InvalidClientSecret => write!(f, "Invalid client secret"),
            Self::NoClientSecret => write!(f, "Client has no secret configured"),
            Self::InvalidRedirectUri(uri) => write!(f, "Invalid redirect URI: {}", uri),
            Self::InvalidAuthorizationCode => write!(f, "Invalid or expired authorization code"),
            Self::InvalidToken => write!(f, "Invalid or expired token"),
            Self::InvalidRefreshToken => write!(f, "Invalid or expired refresh token"),
            Self::InvalidScope(scope) => write!(f, "Invalid scope: {}", scope),
            Self::PkceValidationFailed => write!(f, "PKCE validation failed"),
            Self::TransactionNotFound(id) => write!(f, "Transaction not found: {}", id),
            Self::InvalidTransactionState => write!(f, "Transaction in invalid state"),
            Self::DatabaseError(msg) => write!(f, "Database error: {}", msg),
            Self::JwtError(msg) => write!(f, "JWT error: {}", msg),
            Self::InvalidParameter(param) => write!(f, "Invalid parameter: {}", param),
            Self::ConfigurationError(msg) => write!(f, "Configuration error: {}", msg),
            Self::InternalError(msg) => write!(f, "Internal error: {}", msg),
            Self::NotSupported(msg) => write!(f, "Not supported: {}", msg),
        }
    }
}

impl std::error::Error for OAuthOidcError {}

/// Specialized Result type for OAuth/OIDC operations.
pub type Result<T> = std::result::Result<T, OAuthOidcError>;

impl From<product_os_store::ProductOSStoreError> for OAuthOidcError {
    fn from(err: product_os_store::ProductOSStoreError) -> Self {
        Self::DatabaseError(format!("{:?}", err))
    }
}
