//! Enrollment and dispatch relay-token claim contracts.

use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use serde::{Deserialize, Serialize};
use std::sync::Mutex;

use crate::error::{RelayError, RelayErrorCode};
use crate::protocol::{Capabilities, ClientKind};

/// Claims required in a signed enrollment JWT.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct EnrollmentClaims {
    /// JWT issuer.
    pub iss: String,
    /// JWT audience.
    pub aud: Audience,
    /// Expiry as Unix seconds.
    pub exp: i64,
    /// Tenant to which this enrollment belongs.
    pub tenant_id: String,
    /// Optional test-run boundary.
    pub test_run_id: Option<String>,
    /// Enrolled client identifier.
    pub client_id: String,
    /// Enrolled client kind.
    pub client_kind: ClientKind,
    /// Capabilities approved by enrollment.
    pub capabilities: Capabilities,
}

/// JWT audience, accepting the standard one-or-many representation.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(untagged)]
pub enum Audience {
    /// One audience.
    One(String),
    /// One or more audiences.
    Many(Vec<String>),
}

impl Audience {
    /// Returns whether this audience includes a value.
    pub fn contains(&self, expected: &str) -> bool {
        match self {
            Self::One(value) => value == expected,
            Self::Many(values) => values.iter().any(|value| value == expected),
        }
    }
}

/// Expected values used after a JWT signature verifier has accepted a token.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct EnrollmentValidation {
    /// Required issuer.
    pub issuer: String,
    /// Required audience.
    pub audience: String,
    /// Current Unix time in seconds.
    pub now_unix_seconds: i64,
}

impl EnrollmentClaims {
    /// Validates issuer, audience, expiry, tenant scope, and capability coherence.
    pub fn validate(
        &self,
        expected: &EnrollmentValidation,
        tenant_id: &str,
        test_run_id: Option<&str>,
    ) -> Result<(), RelayError> {
        if self.iss != expected.issuer
            || !self.aud.contains(&expected.audience)
            || self.exp <= expected.now_unix_seconds
        {
            return Err(RelayError::new(
                RelayErrorCode::InvalidToken,
                "issuer, audience, or expiry is invalid",
            ));
        }
        if self.tenant_id != tenant_id || self.test_run_id.as_deref() != test_run_id {
            return Err(RelayError::new(
                RelayErrorCode::InvalidToken,
                "enrollment token scope does not match",
            ));
        }
        if !self.capabilities.valid_for(self.client_kind) {
            return Err(RelayError::new(
                RelayErrorCode::InvalidToken,
                "enrollment capabilities do not match client kind",
            ));
        }
        Ok(())
    }
}

/// Verifies the signature of an enrollment JWT and returns its claims.
pub trait EnrollmentJwtVerifier: Send + Sync {
    /// Performs algorithm, signature, and key validation. Claim validation is separate and deterministic.
    fn verify(&self, jwt: &str) -> Result<EnrollmentClaims, RelayError>;
}

/// A parser for fixtures only; it deliberately does not verify signatures.
///
/// This type does not implement [`EnrollmentJwtVerifier`] and must never be used to admit a
/// client. Gateway code must supply a signature-verifying implementation, normally one backed
/// by its configured issuer's JWKS.
#[derive(Clone, Copy, Debug, Default)]
pub struct UnverifiedEnrollmentJwtParser;

impl UnverifiedEnrollmentJwtParser {
    /// Decodes fixture claims without verifying a JWT signature.
    pub fn decode_claims(jwt: &str) -> Result<EnrollmentClaims, RelayError> {
        let payload = jwt
            .split('.')
            .nth(1)
            .ok_or_else(|| RelayError::new(RelayErrorCode::InvalidToken, "JWT has no payload"))?;
        let bytes = URL_SAFE_NO_PAD.decode(payload).map_err(|_| {
            RelayError::new(RelayErrorCode::InvalidToken, "JWT payload is not base64url")
        })?;
        serde_json::from_slice(&bytes)
            .map_err(|_| RelayError::new(RelayErrorCode::InvalidToken, "JWT claims are invalid"))
    }
}

/// Claims to bind a short-lived relay token to exactly one dispatch attempt.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct RelayTokenClaims {
    /// Token issuer.
    pub iss: String,
    /// Token audience.
    pub aud: Audience,
    /// Expiry as Unix seconds.
    pub exp: i64,
    /// Tenant scope.
    pub tenant_id: String,
    /// Optional test-run scope.
    pub test_run_id: Option<String>,
    /// Target client identifier.
    pub client_id: String,
    /// Bound dispatch identifier.
    pub dispatch_id: String,
    /// Bound dispatch retry attempt.
    pub attempt: u32,
    /// Exact uppercase HTTP method.
    pub method: String,
    /// Exact request path.
    pub path: String,
}

/// Mints a signed per-dispatch relay token in a gateway implementation.
pub trait RelayTokenIssuer: Send + Sync {
    /// Signs and returns a short-lived relay token for these immutable claims.
    fn issue(&self, claims: &RelayTokenClaims) -> Result<String, RelayError>;
}

/// Verifies a relay token and returns its bound claims.
pub trait RelayTokenVerifier: Send + Sync {
    /// Verifies the signature and returns claims for deterministic validation.
    fn verify(&self, token: &str) -> Result<RelayTokenClaims, RelayError>;
}

/// Public signing-key metadata published at the gateway JWKS endpoint.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct JsonWebKey {
    /// Key identifier referenced by JWT headers.
    pub kid: String,
    /// Key type. Product OS gateway signing keys use `ML-DSA`.
    pub kty: String,
    /// Public key algorithm. Product OS gateway signing keys use `ML-DSA-65`.
    pub alg: String,
    /// JWT use; gateway keys are always `sig`.
    #[serde(rename = "use")]
    pub use_: String,
    /// Public JWK material, deliberately opaque to this contract crate.
    #[serde(flatten)]
    pub public: serde_json::Map<String, serde_json::Value>,
}

/// Standard JWKS document returned by a gateway HTTP endpoint.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct JsonWebKeySet {
    /// All active and overlapping previous verification keys.
    pub keys: Vec<JsonWebKey>,
}

/// Key rotation publisher retaining the old public key until its configured overlap ends.
pub struct JwksPublisher {
    active: Mutex<(JsonWebKey, Option<(JsonWebKey, u64)>)>,
}
impl JwksPublisher {
    /// Creates a publisher with one active signing key.
    pub fn new(active: JsonWebKey) -> Self {
        Self {
            active: Mutex::new((active, None)),
        }
    }
    /// Rotates signing to `next` and retains the prior public key through `overlap_until_ms`.
    pub fn rotate(&self, next: JsonWebKey, overlap_until_ms: u64) {
        if let Ok(mut current) = self.active.lock() {
            let old = current.0.clone();
            *current = (next, Some((old, overlap_until_ms)));
        }
    }
    /// Returns the public JWKS, including a non-expired overlap key.
    pub fn jwks(&self, now_ms: u64) -> JsonWebKeySet {
        self.active
            .lock()
            .map(|mut state| {
                if state.1.as_ref().is_some_and(|(_, until)| now_ms >= *until) {
                    state.1 = None;
                }
                let mut keys = vec![state.0.clone()];
                if let Some((old, _)) = &state.1 {
                    keys.push(old.clone());
                }
                JsonWebKeySet { keys }
            })
            .unwrap_or(JsonWebKeySet { keys: Vec::new() })
    }
}

/// Immutable request values a relay token must bind to exactly.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DispatchBinding<'a> {
    /// Tenant scope.
    pub tenant_id: &'a str,
    /// Optional test-run scope.
    pub test_run_id: Option<&'a str>,
    /// Dispatch identifier.
    pub dispatch_id: &'a str,
    /// Retry attempt.
    pub attempt: u32,
    /// HTTP method.
    pub method: &'a str,
    /// Exact request path.
    pub path: &'a str,
}

impl RelayTokenClaims {
    /// Validates issuer, audience, expiry, and exact dispatch binding.
    pub fn validate_dispatch(
        &self,
        expected: &EnrollmentValidation,
        binding: DispatchBinding<'_>,
    ) -> Result<(), RelayError> {
        if self.iss != expected.issuer
            || !self.aud.contains(&expected.audience)
            || self.exp <= expected.now_unix_seconds
            || self.tenant_id != binding.tenant_id
            || self.test_run_id.as_deref() != binding.test_run_id
            || self.dispatch_id != binding.dispatch_id
            || self.attempt != binding.attempt
            || self.method != binding.method.to_ascii_uppercase()
            || self.path != binding.path
        {
            return Err(RelayError::new(
                RelayErrorCode::InvalidToken,
                "relay token claims do not match dispatch",
            ));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn enrollment() -> EnrollmentClaims {
        EnrollmentClaims {
            iss: "issuer".into(),
            aud: Audience::One("relay".into()),
            exp: 11,
            tenant_id: "tenant".into(),
            test_run_id: Some("run".into()),
            client_id: "client".into(),
            client_kind: ClientKind::Web,
            capabilities: Capabilities {
                web_http: true,
                ..Capabilities::default()
            },
        }
    }
    #[test]
    fn enrollment_claims_enforce_scope() {
        let c = enrollment();
        let e = EnrollmentValidation {
            issuer: "issuer".into(),
            audience: "relay".into(),
            now_unix_seconds: 10,
        };
        assert!(c.validate(&e, "tenant", Some("run")).is_ok());
        assert!(c.validate(&e, "other", Some("run")).is_err());
    }
    #[test]
    fn relay_claims_bind_attempt() {
        let c = RelayTokenClaims {
            iss: "issuer".into(),
            aud: Audience::One("relay".into()),
            exp: 11,
            tenant_id: "tenant".into(),
            test_run_id: None,
            client_id: "client".into(),
            dispatch_id: "d".into(),
            attempt: 1,
            method: "GET".into(),
            path: "/x".into(),
        };
        let e = EnrollmentValidation {
            issuer: "issuer".into(),
            audience: "relay".into(),
            now_unix_seconds: 10,
        };
        let b = DispatchBinding {
            tenant_id: "tenant",
            test_run_id: None,
            dispatch_id: "d",
            attempt: 1,
            method: "get",
            path: "/x",
        };
        assert!(c.validate_dispatch(&e, b).is_ok());
        assert!(c
            .validate_dispatch(&e, DispatchBinding { attempt: 2, ..b })
            .is_err());
    }
}
