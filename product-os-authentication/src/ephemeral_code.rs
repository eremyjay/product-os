//! Shared ephemeral code generation, storage, and verification.

use chrono::{DateTime, Duration, Utc};
use product_os_security::RandomGeneratorTemplate;
use serde::{Deserialize, Serialize};

use crate::error::ProductOSAuthError;
use crate::user::{ProductOSUser, ProductOSUserStatusType};

/// Default charset for numeric one-time codes.
pub const DEFAULT_OTP_CHARACTERS: &str = "0123456789";

/// Default charset for email / activation codes (alphanumeric).
pub const DEFAULT_PRINTABLE_CHARACTERS: &str =
    "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789";

/// Result returned when an ephemeral code is issued.
#[derive(Clone, Serialize)]
pub struct EphemeralCodeInitResult {
    pub code: String,
    pub expires_at: DateTime<Utc>,
    pub user_created: bool,
}

impl std::fmt::Debug for EphemeralCodeInitResult {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("EphemeralCodeInitResult")
            .field("code", &"[REDACTED]")
            .field("expires_at", &self.expires_at)
            .field("user_created", &self.user_created)
            .finish()
    }
}

/// Configurable settings for ephemeral login codes.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct EphemeralCodeFlowSettings {
    pub length: u32,
    pub characters: String,
    pub expiry_minutes: u32,
    pub allow_user_creation: bool,
}

/// Configurable settings for account activation codes.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ActivationCodeSettings {
    pub length: u32,
    pub characters: String,
    pub expiry_minutes: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct StoredEphemeralCode {
    pub code_hash: Vec<u8>,
    pub expires_at: DateTime<Utc>,
}

#[derive(Clone, PartialEq, Eq)]
pub struct StoredActivationCode {
    pub code: String,
    pub expires_at: DateTime<Utc>,
}

impl std::fmt::Debug for StoredActivationCode {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("StoredActivationCode")
            .field("code", &"[REDACTED]")
            .field("expires_at", &self.expires_at)
            .finish()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
struct StoredActivationCodeHash {
    pub code_hash: Vec<u8>,
    pub expires_at: DateTime<Utc>,
}

pub fn generate_code(
    settings: &EphemeralCodeFlowSettings,
    generator: &mut impl RandomGeneratorTemplate,
) -> String {
    let len = settings.length as usize;
    if settings.characters.is_empty() {
        return String::new();
    }
    generator.get_random_from_characters(len, settings.characters.as_str())
}

pub fn generate_activation_code(
    settings: &ActivationCodeSettings,
    generator: &mut impl RandomGeneratorTemplate,
) -> StoredActivationCode {
    let code = generator
        .get_random_from_characters(settings.length as usize, settings.characters.as_str());
    StoredActivationCode {
        code,
        expires_at: Utc::now() + Duration::minutes(i64::from(settings.expiry_minutes)),
    }
}

pub fn ephemeral_expires_at(settings: &EphemeralCodeFlowSettings) -> DateTime<Utc> {
    Utc::now() + Duration::minutes(i64::from(settings.expiry_minutes))
}

pub fn store_ephemeral_code(
    user: &mut ProductOSUser,
    provider_id: &str,
    email: &str,
    code: &str,
    expires_at: DateTime<Utc>,
) -> Result<(), ProductOSAuthError> {
    let stored = StoredEphemeralCode {
        code_hash: hash_code(code)?,
        expires_at,
    };
    let bytes = serde_json::to_vec(&stored).map_err(|_| {
        ProductOSAuthError::StorageError("Failed to store sign-in code".to_string())
    })?;
    user.set_identity_ephemeral_code(provider_id, email, bytes);
    Ok(())
}

/// Internal diagnostic categories; never contain code or identity material.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum CodeRejection {
    Missing,
    InvalidStoredPayload,
    Expired,
    Mismatch,
}
impl CodeRejection {
    pub(crate) fn reason(&self) -> &'static str {
        match self {
            Self::Missing => "code_missing",
            Self::InvalidStoredPayload => "code_payload_invalid",
            Self::Expired => "code_expired",
            Self::Mismatch => "code_mismatch",
        }
    }
}

pub fn verify_and_consume_ephemeral_code(
    user: &mut ProductOSUser,
    provider_id: &str,
    supplied: &str,
) -> Result<(), ProductOSAuthError> {
    verify_ephemeral_diagnostic(user, provider_id, supplied).map_err(|_| {
        ProductOSAuthError::PasswordError("Incorrect username or password".to_string())
    })
}

pub(crate) fn verify_ephemeral_diagnostic(
    user: &mut ProductOSUser,
    provider_id: &str,
    supplied: &str,
) -> Result<(), CodeRejection> {
    let bytes = user
        .take_identity_ephemeral_code(provider_id)
        .ok_or(CodeRejection::Missing)?;
    let stored = parse_stored_ephemeral(&bytes).map_err(|_| CodeRejection::InvalidStoredPayload)?;
    if stored.expires_at < Utc::now() {
        return Err(CodeRejection::Expired);
    }
    if !verify_code_hash(&stored.code_hash, supplied) {
        return Err(CodeRejection::Mismatch);
    }
    Ok(())
}

pub fn activation_payload(stored: &StoredActivationCode) -> Result<String, ProductOSAuthError> {
    let payload = StoredActivationCodeHash {
        code_hash: hash_code(&stored.code)?,
        expires_at: stored.expires_at.clone(),
    };
    serde_json::to_string(&payload).map_err(|_| {
        ProductOSAuthError::StorageError("Failed to store activation code".to_string())
    })
}

pub fn verify_activation_code(
    stored_payload: &str,
    supplied: &str,
) -> Result<(), ProductOSAuthError> {
    verify_activation_diagnostic(stored_payload, supplied).map_err(|_| {
        ProductOSAuthError::PasswordError("Incorrect username or activation code".to_string())
    })
}

pub(crate) fn verify_activation_diagnostic(
    stored_payload: &str,
    supplied: &str,
) -> Result<(), CodeRejection> {
    let stored = serde_json::from_str::<StoredActivationCodeHash>(stored_payload)
        .map_err(|_| CodeRejection::InvalidStoredPayload)?;
    if stored.expires_at < Utc::now() {
        return Err(CodeRejection::Expired);
    }
    if !verify_code_hash(&stored.code_hash, supplied) {
        return Err(CodeRejection::Mismatch);
    }
    Ok(())
}

fn parse_stored_ephemeral(bytes: &[u8]) -> Result<StoredEphemeralCode, ProductOSAuthError> {
    if let Ok(stored) = serde_json::from_slice::<StoredEphemeralCode>(bytes) {
        return Ok(stored);
    }

    Err(ProductOSAuthError::PasswordError(
        "Incorrect username or password".to_string(),
    ))
}

fn hash_code(code: &str) -> Result<Vec<u8>, ProductOSAuthError> {
    product_os_security::password_hash(code.as_bytes()).map_err(|_| {
        ProductOSAuthError::StorageError("Failed to protect authentication code".to_string())
    })
}

fn verify_code_hash(expected: &[u8], supplied: &str) -> bool {
    product_os_security::password_verify(expected, supplied.as_bytes())
}

impl Default for EphemeralCodeFlowSettings {
    fn default() -> Self {
        Self::one_time_code_defaults()
    }
}

impl EphemeralCodeFlowSettings {
    pub fn one_time_code_defaults() -> Self {
        Self {
            length: 6,
            characters: DEFAULT_OTP_CHARACTERS.to_string(),
            expiry_minutes: 8,
            allow_user_creation: false,
        }
    }

    pub fn email_code_defaults() -> Self {
        Self {
            length: 32,
            characters: DEFAULT_PRINTABLE_CHARACTERS.to_string(),
            expiry_minutes: 8,
            allow_user_creation: false,
        }
    }

    pub fn validate(&self, label: &str) -> Result<(), String> {
        if self.length == 0 || self.length > 256 {
            return Err(format!("{label}: length must be between 1 and 256"));
        }
        validate_code_space(self.length, &self.characters)?;
        if self.characters.trim().is_empty() {
            return Err(format!("{label}: characters must not be empty"));
        }
        if self.expiry_minutes == 0 || self.expiry_minutes > 10 {
            return Err(format!("{label}: expiry_minutes must be between 1 and 10"));
        }
        Ok(())
    }
}

impl Default for ActivationCodeSettings {
    fn default() -> Self {
        Self {
            length: 32,
            characters: DEFAULT_PRINTABLE_CHARACTERS.to_string(),
            expiry_minutes: 8,
        }
    }
}

impl ActivationCodeSettings {
    pub fn validate(&self) -> Result<(), String> {
        if self.length == 0 || self.length > 256 {
            return Err("activation: length must be between 1 and 256".to_string());
        }
        validate_code_space(self.length, &self.characters)?;
        if self.characters.trim().is_empty() {
            return Err("activation: characters must not be empty".to_string());
        }
        if self.expiry_minutes == 0 || self.expiry_minutes > 10 {
            return Err("activation: expiry_minutes must be between 1 and 10".to_string());
        }
        Ok(())
    }
}

// At least the search space of a uniformly generated six-digit OTP. Reject
// duplicate characters because they bias the generator's sampling distribution.
fn validate_code_space(length: u32, characters: &str) -> Result<(), String> {
    let unique: std::collections::HashSet<_> = characters.bytes().collect();
    if !characters.bytes().all(|c| c.is_ascii_alphanumeric())
        || unique.len() != characters.len()
        || unique.len() < 2
        || (unique.len() as u64).saturating_pow(length) < 1_000_000
    {
        return Err("codes require distinct ASCII alphanumeric characters and at least 1,000,000 possible values".into());
    }
    Ok(())
}

pub fn can_complete_ephemeral_auth(user: &ProductOSUser) -> bool {
    match user.get_status().status {
        ProductOSUserStatusType::Created(_) => true,
        ProductOSUserStatusType::Provisioned | ProductOSUserStatusType::Active => true,
        ProductOSUserStatusType::Locked(_) => false,
    }
}

pub fn promote_after_ephemeral_complete(user: &mut ProductOSUser) {
    if matches!(
        user.get_status().status,
        ProductOSUserStatusType::Created(_)
    ) {
        // A pending account may have been preregistered by someone who does
        // not own this mailbox. Mailbox verification must not activate a
        // password that the mailbox owner never chose.
        user.identity_secrets
            .remove(crate::config::PROVIDER_PASSWORD);
        user.identities.remove(crate::config::PROVIDER_PASSWORD);
        user.update_status(crate::user::ProductOSUserStatus {
            status: ProductOSUserStatusType::Provisioned,
        });
    }
    user.last_login = Some(Utc::now());
    user.updated_at = Utc::now();
}

#[cfg(test)]
mod tests {
    use super::*;
    use product_os_security::{RandomGenerator, RandomGeneratorTemplate, SeedableRng, StdRng, RNG};

    #[test]
    fn generate_code_respects_length_and_charset() {
        let settings = EphemeralCodeFlowSettings {
            length: 6,
            characters: "01".to_string(),
            ..EphemeralCodeFlowSettings::one_time_code_defaults()
        };
        let mut gen = RandomGenerator::new(Some(RNG::Std(StdRng::from_entropy())));
        let code = generate_code(&settings, &mut gen);
        assert_eq!(code.len(), 6);
        assert!(code.chars().all(|c| c == '0' || c == '1'));
    }

    #[test]
    fn legacy_plain_token_is_rejected() {
        assert!(parse_stored_ephemeral(b"legacy-token").is_err());
    }

    #[test]
    fn expired_code_rejected() {
        let mut user =
            ProductOSUser::new("a@b.com".to_string(), String::new(), serde_json::json!({}));
        store_ephemeral_code(
            &mut user,
            crate::config::PROVIDER_ONE_TIME_CODE,
            "a@b.com",
            "123456",
            Utc::now() - Duration::minutes(1),
        )
        .expect("store code");
        let err = verify_and_consume_ephemeral_code(
            &mut user,
            crate::config::PROVIDER_ONE_TIME_CODE,
            "123456",
        );
        assert!(err.is_err());
    }

    #[test]
    fn diagnostic_ephemeral_rejections_preserve_public_error_and_consumption() {
        let provider = crate::config::PROVIDER_ONE_TIME_CODE;
        let mut user = ProductOSUser::new(
            "private@example.test".into(),
            String::new(),
            serde_json::json!({}),
        );
        assert_eq!(
            verify_ephemeral_diagnostic(&mut user, provider, "secret"),
            Err(CodeRejection::Missing)
        );
        user.set_identity_ephemeral_code(
            provider,
            "private@example.test",
            b"malformed private payload".to_vec(),
        );
        assert_eq!(
            verify_ephemeral_diagnostic(&mut user, provider, "secret"),
            Err(CodeRejection::InvalidStoredPayload)
        );
        store_ephemeral_code(
            &mut user,
            provider,
            "private@example.test",
            "secret",
            Utc::now() - Duration::minutes(1),
        )
        .unwrap();
        assert_eq!(
            verify_ephemeral_diagnostic(&mut user, provider, "secret"),
            Err(CodeRejection::Expired)
        );
        store_ephemeral_code(
            &mut user,
            provider,
            "private@example.test",
            "secret",
            Utc::now() + Duration::minutes(5),
        )
        .unwrap();
        assert_eq!(
            verify_ephemeral_diagnostic(&mut user, provider, "wrong"),
            Err(CodeRejection::Mismatch)
        );
        // The existing helper consumes the in-memory value even on rejection;
        // the service persists only after successful verification.
        assert_eq!(
            verify_ephemeral_diagnostic(&mut user, provider, "secret"),
            Err(CodeRejection::Missing)
        );
        store_ephemeral_code(
            &mut user,
            provider,
            "private@example.test",
            "secret",
            Utc::now() + Duration::minutes(5),
        )
        .unwrap();
        assert_eq!(
            verify_ephemeral_diagnostic(&mut user, provider, "secret"),
            Ok(())
        );
        match verify_and_consume_ephemeral_code(&mut user, provider, "secret") {
            Err(ProductOSAuthError::PasswordError(message)) => {
                assert_eq!(message, "Incorrect username or password")
            }
            _ => panic!("expected generic rejection"),
        }
    }

    #[test]
    fn activation_json_round_trip() {
        let stored = StoredActivationCode {
            code: "abc".to_string(),
            expires_at: Utc::now() + Duration::minutes(8),
        };
        let payload = activation_payload(&stored).expect("store activation");
        verify_activation_code(&payload, "abc").expect("valid activation");
    }
}
