//! Tenant and test-run scoped relay policy.

use std::collections::BTreeSet;

use crate::error::{RelayError, RelayErrorCode};

/// Ten gibibytes, the non-negotiable maximum for either transfer direction.
pub const HARD_MAX_DIRECTION_BYTES: u64 = 10 * 1024 * 1024 * 1024;

/// Limits applied to an individual relay operation.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RelayLimits {
    /// Maximum accepted JSON frame size.
    pub max_frame_bytes: usize,
    /// Maximum body bytes in each direction, capped at ten GiB.
    pub max_direction_bytes: u64,
    /// Maximum end-to-end operation duration in milliseconds.
    pub request_timeout_ms: u64,
    /// Maximum idle interval in milliseconds.
    pub idle_timeout_ms: u64,
}

impl Default for RelayLimits {
    fn default() -> Self {
        Self {
            max_frame_bytes: 1024 * 1024,
            max_direction_bytes: HARD_MAX_DIRECTION_BYTES,
            request_timeout_ms: 30_000,
            idle_timeout_ms: 10_000,
        }
    }
}

/// Policy belonging to exactly one tenant and optional isolated test run.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RelayPolicy {
    /// Owning tenant identifier.
    pub tenant_id: String,
    /// Optional test-run identifier; it never matches a different run.
    pub test_run_id: Option<String>,
    /// Exact browser origins permitted to use this policy.
    pub allowed_origins: BTreeSet<String>,
    /// Uppercase HTTP methods permitted by this policy.
    pub allowed_methods: BTreeSet<String>,
    /// Request headers that may cross the relay boundary, stored lowercase.
    pub safe_headers: BTreeSet<String>,
    /// Egress labels permitted to this tenant/run.
    pub egress_labels: BTreeSet<String>,
    /// OS-asserted source application identities permitted to open raw relay flows.
    ///
    /// An empty set retains legacy ingress compatibility. Production transparent capture
    /// policies should always contain the explicit bundle/package identifiers to allow.
    pub allowed_source_applications: BTreeSet<String>,
    /// Per-operation limits.
    pub limits: RelayLimits,
}

impl RelayPolicy {
    /// Builds a deny-by-default policy for a tenant and optional test run.
    pub fn new(tenant_id: impl Into<String>, test_run_id: Option<String>) -> Self {
        Self {
            tenant_id: tenant_id.into(),
            test_run_id,
            allowed_origins: BTreeSet::new(),
            allowed_methods: BTreeSet::new(),
            safe_headers: default_safe_headers(),
            egress_labels: BTreeSet::new(),
            allowed_source_applications: BTreeSet::new(),
            limits: RelayLimits::default(),
        }
    }

    /// Returns whether another policy has the exact same isolation scope.
    pub fn same_scope(&self, tenant_id: &str, test_run_id: Option<&str>) -> bool {
        self.tenant_id == tenant_id && self.test_run_id.as_deref() == test_run_id
    }

    /// Validates an origin, method, and egress label against this policy.
    pub fn permits(
        &self,
        origin: &str,
        method: &str,
        egress_label: &str,
    ) -> Result<(), RelayError> {
        if !self.allowed_origins.contains(origin) {
            return Err(RelayError::new(
                RelayErrorCode::PolicyDenied,
                "origin is not allowed",
            ));
        }
        if !self.allowed_methods.contains(&method.to_ascii_uppercase()) {
            return Err(RelayError::new(
                RelayErrorCode::PolicyDenied,
                "method is not allowed",
            ));
        }
        if !self.egress_labels.contains(egress_label) {
            return Err(RelayError::new(
                RelayErrorCode::PolicyDenied,
                "egress label is not allowed",
            ));
        }
        Ok(())
    }

    /// Validates an optional transparent-provider application identity.
    pub fn permits_source_application(
        &self,
        source_application_id: Option<&str>,
    ) -> Result<(), RelayError> {
        if self.allowed_source_applications.is_empty() {
            return Ok(());
        }
        if source_application_id.is_some_and(|id| self.allowed_source_applications.contains(id)) {
            return Ok(());
        }
        Err(RelayError::new(
            RelayErrorCode::PolicyDenied,
            "source application is not allowed",
        ))
    }

    /// Filters headers to the configured safe allowlist, case-insensitively.
    pub fn filter_headers<I, K, V>(&self, headers: I) -> Vec<(String, V)>
    where
        I: IntoIterator<Item = (K, V)>,
        K: AsRef<str>,
    {
        headers
            .into_iter()
            .filter_map(|(name, value)| {
                let name = name.as_ref().to_ascii_lowercase();
                self.safe_headers.contains(&name).then_some((name, value))
            })
            .collect()
    }

    /// Validates that a proposed directional transfer size obeys both limits.
    pub fn validate_direction_bytes(&self, bytes: u64) -> Result<(), RelayError> {
        let limit = self
            .limits
            .max_direction_bytes
            .min(HARD_MAX_DIRECTION_BYTES);
        if bytes > limit {
            Err(RelayError::new(
                RelayErrorCode::SizeLimitExceeded,
                "directional transfer exceeds policy limit",
            ))
        } else {
            Ok(())
        }
    }
}

impl Default for RelayPolicy {
    fn default() -> Self {
        Self::new("unset", None)
    }
}

/// Returns headers safe to opt in by default; callers may further reduce this set.
pub fn default_safe_headers() -> BTreeSet<String> {
    [
        "accept",
        "accept-language",
        "content-language",
        "content-type",
    ]
    .into_iter()
    .map(String::from)
    .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn scopes_and_policy_are_isolated() {
        let mut p = RelayPolicy::new("a", Some("run-1".into()));
        p.allowed_origins.insert("https://app.example".into());
        p.allowed_methods.insert("GET".into());
        p.egress_labels.insert("public-api".into());
        assert!(p.same_scope("a", Some("run-1")));
        assert!(!p.same_scope("a", Some("run-2")));
        assert!(p
            .permits("https://app.example", "get", "public-api")
            .is_ok());
        assert!(p.permits("https://other", "GET", "public-api").is_err());
        p.allowed_source_applications
            .insert("com.google.Chrome".into());
        assert!(p
            .permits_source_application(Some("com.google.Chrome"))
            .is_ok());
        assert!(p
            .permits_source_application(Some("org.mozilla.firefox"))
            .is_err());
    }
    #[test]
    fn filters_and_caps_headers_and_size() {
        let p = RelayPolicy::default();
        assert_eq!(
            p.filter_headers([("Cookie", "x"), ("Accept", "json")]),
            vec![("accept".into(), "json")]
        );
        assert!(p
            .validate_direction_bytes(HARD_MAX_DIRECTION_BYTES + 1)
            .is_err());
    }
}
