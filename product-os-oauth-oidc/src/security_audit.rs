//! Durable security-decision audit contract for OAuth/OIDC hosts.

use product_os_log_trace::Identifier;
use sha2::{Digest, Sha256};

/// Final outcome of an authentication or authorization decision.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SecurityDecisionOutcome {
    /// The credential or requested capability was accepted.
    Allowed,
    /// The credential or requested capability was rejected.
    Denied,
    /// A dependency or internal failure prevented a decision.
    Error,
}

impl SecurityDecisionOutcome {
    /// Stable storage value for this outcome.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Allowed => "allowed",
            Self::Denied => "denied",
            Self::Error => "error",
        }
    }
}

/// Metadata-only OAuth security decision. All categories are static code
/// values; credentials, request bodies, subject data, and raw errors cannot be
/// represented by this contract.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SecurityDecisionRecord {
    /// Stable ID supplied or derived at the decision boundary. Hosts persist
    /// this as the unique audit key so retry delivery is idempotent.
    pub decision_id: Identifier,
    /// Bounded route or authentication boundary category.
    pub operation: &'static str,
    /// Final decision outcome.
    pub outcome: SecurityDecisionOutcome,
    /// Bounded internal reason category.
    pub reason: &'static str,
    /// Authentication mechanism category, never a credential.
    pub auth_method: &'static str,
    /// HTTP response status when the decision belongs to an HTTP request.
    pub status: Option<u16>,
    /// Host-validated request correlation identifier, if available.
    pub request_id: Option<Identifier>,
    /// Restricted internal actor identifier, when resolved by the host.
    pub actor_id: Option<Identifier>,
    /// Restricted internal target/resource identifier, when resolved.
    pub target_id: Option<Identifier>,
}

impl SecurityDecisionRecord {
    /// Builds one decision record with a deterministic key for a request ID
    /// and operation. Requests without a host correlation ID receive a fresh
    /// opaque key; callers that need retry idempotency should supply one.
    pub fn new(
        operation: &'static str,
        outcome: SecurityDecisionOutcome,
        reason: &'static str,
        auth_method: &'static str,
        status: Option<u16>,
        request_id: Option<Identifier>,
    ) -> Self {
        let decision_id = request_id.map_or_else(
            || Identifier(*uuid::Uuid::new_v4().as_bytes()),
            |request_id| {
                let mut digest = Sha256::new();
                digest.update(b"product-os-security-decision-v1\0");
                digest.update(request_id.0);
                digest.update(operation.as_bytes());
                digest.update(outcome.as_str().as_bytes());
                digest.update(reason.as_bytes());
                let digest = digest.finalize();
                let mut bytes = [0; 16];
                bytes.copy_from_slice(&digest[..16]);
                Identifier(bytes)
            },
        );
        Self {
            decision_id,
            operation,
            outcome,
            reason,
            auth_method,
            status,
            request_id,
            actor_id: None,
            target_id: None,
        }
    }

    /// Attaches host-resolved opaque internal identifiers for restricted audit
    /// storage. These fields are not intended for operational event output.
    pub fn with_internal_identifiers(
        mut self,
        actor_id: Option<Identifier>,
        target_id: Option<Identifier>,
    ) -> Self {
        self.actor_id = actor_id;
        self.target_id = target_id;
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn request_decisions_have_stable_distinct_retry_keys() {
        let request_id = Identifier([7; 16]);
        let first = SecurityDecisionRecord::new(
            "relay_bootstrap",
            SecurityDecisionOutcome::Allowed,
            "decision_allowed",
            "oauth_access_token",
            Some(200),
            Some(request_id),
        );
        let retry = SecurityDecisionRecord::new(
            "relay_bootstrap",
            SecurityDecisionOutcome::Allowed,
            "decision_allowed",
            "oauth_access_token",
            Some(200),
            Some(request_id),
        );
        let denied = SecurityDecisionRecord::new(
            "relay_bootstrap",
            SecurityDecisionOutcome::Denied,
            "scope_denied",
            "oauth_access_token",
            Some(403),
            Some(request_id),
        );

        assert_eq!(first.decision_id, retry.decision_id);
        assert_ne!(first.decision_id, denied.decision_id);
    }
}

/// Failure to commit a security decision to durable audit storage.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SecurityAuditError;

/// Acknowledged durable writer injected by the consuming application.
#[async_trait::async_trait]
pub trait SecurityDecisionAuditor: Send + Sync {
    /// Commits one decision before the host releases a credential or protected
    /// response to its caller.
    async fn record_decision(
        &self,
        record: SecurityDecisionRecord,
    ) -> Result<(), SecurityAuditError>;
}
