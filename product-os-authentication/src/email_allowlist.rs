//! Exact email-address allowlisting shared by authentication flows.

use serde::{Deserialize, Serialize};

/// Exact email-address allowlisting for authentication and account creation.
///
/// When enabled, the list is matched case-insensitively after trimming
/// surrounding whitespace. Entries are never expanded into domain rules.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct EmailAllowlistSettings {
    /// Turn exact address filtering on or off.
    #[serde(default)]
    pub enabled: bool,
    /// Email addresses permitted to authenticate or be provisioned.
    #[serde(default)]
    pub emails: Vec<String>,
}

impl Default for EmailAllowlistSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            emails: Vec::new(),
        }
    }
}

impl EmailAllowlistSettings {
    /// Returns whether an address is admitted by this exact allowlist.
    pub fn allows(&self, email: &str) -> bool {
        if !self.enabled {
            return true;
        }
        let email = normalize_email(email);
        !email.is_empty()
            && self
                .emails
                .iter()
                .any(|allowed| normalize_email(allowed) == email)
    }

    pub fn validate(&self) -> Result<(), String> {
        if !self.enabled {
            return Ok(());
        }
        if self.emails.is_empty() {
            return Err("email_allowlist must contain at least one address when enabled".into());
        }
        let mut normalized = std::collections::HashSet::new();
        for email in &self.emails {
            let email = normalize_email(email);
            let Some((local, domain)) = email.split_once('@') else {
                return Err("email_allowlist entries must be email addresses".into());
            };
            if local.is_empty()
                || domain.is_empty()
                || domain.contains('@')
                || domain.starts_with('.')
                || domain.ends_with('.')
                || email.bytes().any(|byte| byte.is_ascii_whitespace())
                || !normalized.insert(email)
            {
                return Err("email_allowlist contains an invalid or duplicate address".into());
            }
        }
        Ok(())
    }
}

fn normalize_email(email: &str) -> String {
    email.trim().to_ascii_lowercase()
}
