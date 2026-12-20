//! Authentication-related errors.

/// Authentication-related errors.
///
/// All authentication operations return this error type on failure.
/// Error messages should be treated carefully to avoid information leakage
/// about user existence or system internals.
#[derive(Debug)]
pub enum ProductOSAuthError {
    /// Database or storage system error
    StorageError(String),
    /// User identity or account error
    IdentityError(String),
    /// Password verification or validation error
    PasswordError(String),
    /// Federated provider communication error
    ProviderError(String),
    /// Configuration validation error
    ConfigError(String),
    /// Authentication request rate limit exceeded
    RateLimited,
}
