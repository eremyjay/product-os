//! User account model and lifecycle status types.

use std::collections::HashMap;

use chrono::{DateTime, Utc};
use product_os_store_macros::ProductOSRelational;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::config::PROVIDER_PASSWORD;
use crate::error::ProductOSAuthError;

const SESSION_DIGEST_PREFIX: &[u8] = b"sha256-v1:";

/// Store a domain-separated one-way verifier rather than a bearer credential.
pub(crate) fn session_token_digest(token: &str) -> Vec<u8> {
    let digest =
        Sha256::digest([b"product-os-auth-session-v1:".as_slice(), token.as_bytes()].concat());
    let mut value = Vec::with_capacity(SESSION_DIGEST_PREFIX.len() + digest.len() * 2);
    value.extend_from_slice(SESSION_DIGEST_PREFIX);
    for byte in digest {
        const HEX: &[u8; 16] = b"0123456789abcdef";
        value.push(HEX[usize::from(byte >> 4)]);
        value.push(HEX[usize::from(byte & 0x0f)]);
    }
    value
}

pub(crate) fn is_session_token_digest(value: &[u8]) -> bool {
    value.len() == SESSION_DIGEST_PREFIX.len() + 64
        && value.starts_with(SESSION_DIGEST_PREFIX)
        && value[SESSION_DIGEST_PREFIX.len()..]
            .iter()
            .all(u8::is_ascii_hexdigit)
}

/// User account status wrapper.
#[derive(Clone, Serialize, Deserialize)]
pub struct ProductOSUserStatus {
    pub status: ProductOSUserStatusType,
}

impl Default for ProductOSUserStatus {
    fn default() -> Self {
        Self {
            status: ProductOSUserStatusType::Created("".to_string()),
        }
    }
}

/// Represents the lifecycle status of a user account.
#[derive(Clone, Serialize, Deserialize)]
pub enum ProductOSUserStatusType {
    Created(String),
    Provisioned,
    Active,
    Locked(ProductOSLockedReason),
}

/// Reason why a user account is locked.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum ProductOSLockedReason {
    Suspended,
    PasswordExpired,
    PasswordRetries,
}

/// User account model with authentication and profile data.
#[derive(ProductOSRelational)]
pub struct ProductOSUser {
    #[primary_key]
    pub(crate) user_id: Uuid,

    #[unique]
    pub(crate) email: String,
    #[unique]
    pub(crate) phone: Option<u64>,

    pub(crate) identities: HashMap<String, String>,
    pub(crate) identity_secrets: HashMap<String, Vec<u8>>,

    pub(crate) status: ProductOSUserStatus,
    pub(crate) profile: serde_json::Value,

    pub(crate) sessions: Vec<Vec<u8>>,

    pub(crate) last_login: Option<DateTime<Utc>>,
    pub(crate) last_login_failure: Option<DateTime<Utc>>,
    pub(crate) login_failure_count: u8,

    pub(crate) created_at: DateTime<Utc>,
    pub(crate) updated_at: DateTime<Utc>,
}

impl std::fmt::Debug for ProductOSUserStatusType {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Created(_) => formatter.write_str("Created([REDACTED])"),
            Self::Provisioned => formatter.write_str("Provisioned"),
            Self::Active => formatter.write_str("Active"),
            Self::Locked(reason) => formatter.debug_tuple("Locked").field(reason).finish(),
        }
    }
}

impl std::fmt::Debug for ProductOSUserStatus {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("ProductOSUserStatus")
            .field("status", &self.status)
            .finish()
    }
}

impl std::fmt::Debug for ProductOSUser {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("ProductOSUser")
            .field("user_id", &self.user_id)
            .field("identity_count", &self.identities.len())
            .field("identity_secret_count", &self.identity_secrets.len())
            .field("session_count", &self.sessions.len())
            .field("status", &self.status)
            .field("created_at", &self.created_at)
            .field("updated_at", &self.updated_at)
            .finish()
    }
}

impl Default for ProductOSUser {
    fn default() -> Self {
        Self {
            user_id: Default::default(),
            email: "".to_string(),
            phone: None,
            identities: Default::default(),
            identity_secrets: Default::default(),
            status: ProductOSUserStatus::default(),
            profile: serde_json::Value::Object(serde_json::Map::new()),
            sessions: vec![],
            last_login: None,
            last_login_failure: None,
            login_failure_count: 0,
            created_at: Utc::now(),
            updated_at: Utc::now(),
        }
    }
}

impl ProductOSUser {
    pub fn new(email: String, activation_token: String, profile: serde_json::Value) -> Self {
        Self {
            user_id: Uuid::new_v4(),
            email,
            phone: None,
            identities: Default::default(),
            identity_secrets: Default::default(),
            status: ProductOSUserStatus {
                status: ProductOSUserStatusType::Created(activation_token),
            },
            profile,
            sessions: vec![],
            last_login: None,
            last_login_failure: None,
            login_failure_count: 0,
            created_at: Utc::now(),
            updated_at: Utc::now(),
        }
    }

    pub fn new_with_password(
        email: String,
        activation_token: String,
        profile: serde_json::Value,
        password: String,
    ) -> Result<Self, ProductOSAuthError> {
        let password_hash = match product_os_security::password_hash(password.as_bytes()) {
            Ok(p) => p,
            Err(e) => return Err(ProductOSAuthError::PasswordError(e.to_string())),
        };

        let mut identities = HashMap::new();
        identities.insert(PROVIDER_PASSWORD.to_string(), email.clone());

        let mut identity_secrets = HashMap::new();
        identity_secrets.insert(PROVIDER_PASSWORD.to_string(), password_hash);

        Ok(Self {
            user_id: Uuid::new_v4(),
            email,
            phone: None,
            identities,
            identity_secrets,
            status: ProductOSUserStatus {
                status: ProductOSUserStatusType::Created(activation_token),
            },
            profile,
            sessions: vec![],
            last_login: None,
            last_login_failure: None,
            login_failure_count: 0,
            created_at: Utc::now(),
            updated_at: Utc::now(),
        })
    }

    pub fn link_federated_identity(
        &mut self,
        provider_id: &str,
        subject: String,
        secret: Option<Vec<u8>>,
    ) {
        self.identities.insert(provider_id.to_string(), subject);
        if let Some(s) = secret {
            self.identity_secrets.insert(provider_id.to_string(), s);
        }
    }

    pub fn check_password(&self, supplied_password: &str) -> Result<bool, ProductOSAuthError> {
        let password_hash = match self.identity_secrets.get(PROVIDER_PASSWORD) {
            None => {
                return Err(ProductOSAuthError::PasswordError(
                    "Password is not a valid login method for this user".to_string(),
                ))
            }
            Some(ph) => ph.to_vec(),
        };

        match product_os_security::password_verify(
            password_hash.as_slice(),
            supplied_password.as_bytes(),
        ) {
            true => Ok(true),
            false => Err(ProductOSAuthError::PasswordError(
                "Password is not valid".to_string(),
            )),
        }
    }

    pub fn get_user_id(&self) -> Uuid {
        self.user_id
    }

    pub fn get_email(&self) -> &str {
        &self.email
    }

    pub fn get_profile(&self) -> serde_json::Value {
        self.profile.clone()
    }

    pub fn get_identity(&self, provider_id: &str) -> Result<String, ProductOSAuthError> {
        match self.identities.get(provider_id) {
            None => Err(ProductOSAuthError::IdentityError(
                "Identity is not a valid type for this user".to_string(),
            )),
            Some(i) => Ok(i.to_owned()),
        }
    }

    pub fn get_identity_secret(&self, provider_id: &str) -> Result<Vec<u8>, ProductOSAuthError> {
        match self.identity_secrets.get(provider_id) {
            None => Err(ProductOSAuthError::IdentityError(
                "No valid identity secret for this user".to_string(),
            )),
            Some(i) => Ok(i.to_vec()),
        }
    }

    pub fn update_status(&mut self, new_status: ProductOSUserStatus) {
        self.status = new_status;
    }

    pub fn get_status(&self) -> &ProductOSUserStatus {
        &self.status
    }

    pub fn can_login(&self) -> bool {
        match self.status.status {
            ProductOSUserStatusType::Created(_) => false,
            ProductOSUserStatusType::Provisioned => true,
            ProductOSUserStatusType::Active => true,
            ProductOSUserStatusType::Locked(_) => false,
        }
    }

    pub(crate) fn set_identity_ephemeral_code(
        &mut self,
        provider_id: &str,
        email: &str,
        token: Vec<u8>,
    ) {
        self.identities
            .insert(provider_id.to_string(), email.to_string());
        self.identity_secrets.insert(provider_id.to_string(), token);
    }

    pub(crate) fn take_identity_ephemeral_code(&mut self, provider_id: &str) -> Option<Vec<u8>> {
        self.identity_secrets.remove(provider_id)
    }
}
