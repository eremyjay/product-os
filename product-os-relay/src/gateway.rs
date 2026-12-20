//! Enrollment gateway and optional Axum WSS endpoint.

use std::collections::HashMap;
#[cfg(feature = "gateway")]
use std::collections::VecDeque;
#[cfg(feature = "gateway")]
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use crate::direct::{DirectAssignment, DirectSessionGrantAuthority};
use crate::error::{RelayError, RelayErrorCode};
use crate::policy::RelayPolicy;
use crate::protocol::{Capabilities, ClientKind, RelayMessage};
use crate::proxy::GatewayDataPlane;
use crate::registry::{
    AvailabilityLease, AvailabilityStatus, ClientEnrollment, ClientStatus, ConsentStatus,
    EgressEnricher, LiveClientRegistry, ManagedAvailabilityUpdate, RelayScope,
};
use crate::routing::{DispatchRequest, RelayRouter};
use crate::token::{EnrollmentClaims, EnrollmentJwtVerifier, EnrollmentValidation};
use crate::vm::{
    VmAttachAction, VmAttachGrantAuthority, VmConsoleDisplayFrame, VmConsoleInputFrame,
};
use sha2::{Digest, Sha256};

/// Dedicated WSS endpoint path exposed by the optional gateway router.
pub const GATEWAY_WSS_PATH: &str = "/v1/relay";
/// Public endpoint path for gateway signing-key discovery.
pub const GATEWAY_JWKS_PATH: &str = "/.well-known/jwks.json";
/// Metrics endpoint path for a host-mounted relay Prometheus scrape router.
pub const GATEWAY_METRICS_PATH: &str = "/metrics";
/// Health endpoint path for deployment load balancers. It reports only router availability.
pub const GATEWAY_HEALTH_PATH: &str = "/healthz";
/// Authenticated bootstrap endpoint used by mobile relay participants.
///
/// A participant supplies only the canonical HTTPS relay-server URL and a short-lived bootstrap
/// credential. The relay host validates that credential (OAuth can replace a temporary shared
/// token without changing the mobile contract) and returns the immutable native configuration.
pub const MOBILE_RELAY_BOOTSTRAP_PATH: &str = "/v1/mobile-relay/bootstrap";
/// Authenticated endpoint for a short-lived, VM-bound attachment grant.
pub const VM_ATTACH_GRANT_PATH: &str = "/v1/mobile-vm/attach-grant";
/// Authenticated endpoint prefix for the constrained mobile VM console.
pub const VM_CONSOLE_PATH: &str = "/v1/mobile-vm/console";
/// Authenticated endpoint for a browser agent's relay-MITM signing bundle.
///
/// This endpoint is opt-in at the embedding host. It returns a short-lived, per-agent signing
/// certificate and key, never the relay root private key.
pub const RELAY_MITM_BUNDLE_PATH: &str = "/v1/relay-mitm/bundle";

/// Immutable configuration issued by a relay server to one mobile participant.
///
/// The enrollment bearer is deliberately returned only by the authenticated bootstrap endpoint;
/// callers must not log or persist this value outside platform secure storage.
#[derive(Clone, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MobileRelayBootstrap {
    /// Canonical secure WebSocket endpoint for the relay data plane.
    pub gateway_url: String,
    /// Canonical HTTPS JWKS endpoint used to verify enrollment and dispatch tokens.
    pub jwks_url: String,
    /// Required enrollment-token issuer.
    pub issuer: String,
    /// Required enrollment-token audience.
    pub audience: String,
    /// Optional private CA supplied by a trusted bootstrap deployment.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub relay_ca_pem: Option<String>,
    /// Optional gateway-approved reachable host for this relay's direct QUIC
    /// listener. This is deployment metadata, never a target chosen by the app.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub direct_relay_advertise_host: Option<String>,
    /// Optional UDP/QUIC port paired with `direct_relay_advertise_host`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub direct_relay_advertise_port: Option<u16>,
    /// Audience expected by native browser-pair direct grants.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub direct_grant_audience: Option<String>,
    /// Issuer expected by native browser-pair direct grants.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub direct_grant_issuer: Option<String>,
    /// Short-lived signed enrollment bearer for this participant.
    pub enrollment_bearer: String,
}

/// Host-owned authorization source for mobile relay bootstrap credentials.
///
/// This boundary intentionally accepts an opaque bearer. A deployment may validate a temporary
/// agreed token now and later delegate the same operation to `product-os-oauth`.
pub trait MobileRelayBootstrapProvider: Send + Sync {
    /// Validates a bootstrap bearer and returns the exact configuration for that participant.
    fn bootstrap(&self, bearer: &str) -> Result<MobileRelayBootstrap, RelayError>;
}

/// Bounded request for a host-registered VM attachment grant.
#[derive(Clone, Debug, Eq, PartialEq, serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct VmAttachGrantRequest {
    /// Opaque registered VM identity; this is not a host path or command.
    pub vm_id: String,
    /// Requested constrained session actions.
    pub actions: Vec<VmAttachAction>,
}

/// Short-lived attachment authorization returned only to the native host.
#[derive(Clone, Debug, Eq, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VmAttachGrantResponse {
    /// Gateway-signed, device- and VM-bound compact grant.
    pub attach_grant: String,
}

/// Host-owned authorization source for VM attachment-grant requests.
///
/// The provider validates the bearer, derives the device identity from it, and
/// delegates to [`Gateway::request_vm_attachment_grant`]. It must not trust an
/// identity supplied in the request body.
pub trait VmAttachGrantProvider: Send + Sync {
    /// Authenticates the request and issues a short-lived constrained grant.
    fn issue(
        &self,
        bearer: &str,
        request: VmAttachGrantRequest,
    ) -> Result<VmAttachGrantResponse, RelayError>;
}

/// Request to consume one short-lived attach grant and open a constrained VM
/// console. The grant is never included in later input or display requests.
#[derive(Clone, Debug, Eq, PartialEq, serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct VmConsoleAttachRequest {
    /// Gateway-signed, device-bound and one-time attach grant.
    pub attach_grant: String,
}

/// Credential-free result of opening one constrained VM console session.
#[derive(Clone, Debug, Eq, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VmConsoleSession {
    /// Opaque host-issued session ID for typed input/display operations.
    pub session_id: String,
    /// Whether the consumed grant permits HID input for this session.
    pub input_enabled: bool,
}

/// Bounded request for the next encoded display frame in a console session.
#[derive(Clone, Debug, Eq, PartialEq, serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct VmConsolePollRequest {
    /// Opaque host-issued console session identifier.
    pub session_id: String,
    /// Maximum encoded frame bytes the native client will accept.
    pub maximum_bytes: u32,
}

/// Request to close an attached console session.
#[derive(Clone, Debug, Eq, PartialEq, serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct VmConsoleCloseRequest {
    /// Opaque host-issued console session identifier.
    pub session_id: String,
}

/// Deployment-owned bridge between the public gateway and the host's fixed
/// console/control sockets.
///
/// Implementations authenticate every request, bind the authenticated device
/// to the grant/session, and enforce [`crate::vm::VmConsoleStreamState`] before
/// they touch the local host adapter. They must not interpret any request as a
/// network destination, shell command, path, image, or environment override.
pub trait VmConsoleProvider: Send + Sync {
    /// Authenticates and consumes one attach grant to open a console session.
    fn attach(
        &self,
        bearer: &str,
        request: VmConsoleAttachRequest,
    ) -> Result<VmConsoleSession, RelayError>;
    /// Delivers one validated HID-style input frame to an existing session.
    fn send_input(&self, bearer: &str, frame: VmConsoleInputFrame) -> Result<(), RelayError>;
    /// Returns at most one bounded host display frame for an existing session.
    fn poll_display(
        &self,
        bearer: &str,
        request: VmConsolePollRequest,
    ) -> Result<Option<VmConsoleDisplayFrame>, RelayError>;
    /// Closes one existing session and releases its fixed local console socket.
    fn close(&self, bearer: &str, request: VmConsoleCloseRequest) -> Result<(), RelayError>;
}

/// Deployment-owned policy for VM attachment grants.
///
/// The gateway delegates ownership and product-specific consent decisions to
/// this boundary. A grant request must be rejected unless the authenticated
/// device is allowed to attach to the requested registered VM with precisely
/// the requested constrained actions.
pub trait VmAttachmentPolicy: Send + Sync {
    /// Authorizes the bounded VM attachment request.
    fn authorize(
        &self,
        device_id: &str,
        vm_id: &str,
        actions: &[VmAttachAction],
    ) -> Result<(), RelayError>;
}

/// Per-agent signing material issued by a relay-MITM authority.
///
/// The certificate is an agent-specific CA/intermediate, while the relay root remains solely at
/// the authority. `sha256` is the lower-case SHA-256 checksum over the length-prefixed bundle
/// fields (`bundle_id`, expiry, certificate PEM, and key PEM), allowing clients to reject damaged
/// or mixed mirror responses before they replace active signing material. `signature` is an
/// HMAC-SHA-256 over those same canonical fields using the scoped delivery credential.
#[derive(Clone, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RelayMitmSigningBundle {
    /// Stable identifier for this issued bundle.
    pub bundle_id: String,
    /// Unix expiry timestamp in milliseconds.
    pub expires_at_ms: u64,
    /// PEM-encoded agent-specific signing certificate or intermediate chain.
    pub certificate_pem: String,
    /// PEM-encoded private key matching `certificate_pem`.
    pub private_key_pem: String,
    /// Lower-case SHA-256 checksum of this bundle's canonical fields.
    pub sha256: String,
    /// Lower-case HMAC-SHA-256 over the canonical fields using the scoped bearer credential.
    pub signature: String,
}

impl RelayMitmSigningBundle {
    /// Returns the canonical lower-case SHA-256 digest expected by relay-MITM agents.
    #[must_use]
    pub fn digest(&self) -> String {
        let mut digest = Sha256::new();
        digest.update(self.canonical_bytes());
        format!("{:x}", digest.finalize())
    }

    /// Signs the canonical fields with the agent-scoped bundle delivery credential.
    ///
    /// Hosts call this after setting all bundle fields and immediately before returning the
    /// response. It provides an exact interoperable encoding for gateway and approved mirror
    /// implementations; it is not a replacement for HTTPS or bearer authorization.
    pub fn sign_for_bearer(&mut self, bearer: &str) {
        self.sha256 = self.digest();
        self.signature = relay_mitm_hmac(bearer.as_bytes(), &self.canonical_bytes());
    }

    /// Verifies integrity, credential binding, and a future expiry timestamp.
    pub fn verify_for_bearer(&self, bearer: &str, now_ms: u64) -> Result<(), RelayError> {
        if self.bundle_id.trim().is_empty() || self.expires_at_ms <= now_ms {
            return Err(RelayError::new(
                RelayErrorCode::InvalidMessage,
                "relay MITM bundle identifier or expiry is invalid",
            ));
        }
        if !constant_time_eq(
            self.digest().as_bytes(),
            self.sha256.trim().to_ascii_lowercase().as_bytes(),
        ) {
            return Err(RelayError::new(
                RelayErrorCode::InvalidMessage,
                "relay MITM bundle digest does not match",
            ));
        }
        if !constant_time_eq(
            relay_mitm_hmac(bearer.as_bytes(), &self.canonical_bytes()).as_bytes(),
            self.signature.trim().to_ascii_lowercase().as_bytes(),
        ) {
            return Err(RelayError::new(
                RelayErrorCode::InvalidToken,
                "relay MITM bundle signature does not match",
            ));
        }
        Ok(())
    }

    fn canonical_bytes(&self) -> Vec<u8> {
        let mut bytes = Vec::new();
        for field in [
            self.bundle_id.as_bytes(),
            &self.expires_at_ms.to_be_bytes(),
            self.certificate_pem.as_bytes(),
            self.private_key_pem.as_bytes(),
        ] {
            bytes.extend_from_slice(&(field.len() as u64).to_be_bytes());
            bytes.extend_from_slice(field);
        }
        bytes
    }
}

fn relay_mitm_hmac(key: &[u8], message: &[u8]) -> String {
    const BLOCK_SIZE: usize = 64;
    let mut normalized_key = [0_u8; BLOCK_SIZE];
    if key.len() > BLOCK_SIZE {
        normalized_key[..32].copy_from_slice(&Sha256::digest(key));
    } else {
        normalized_key[..key.len()].copy_from_slice(key);
    }
    let mut inner = Sha256::new();
    inner.update(normalized_key.map(|byte| byte ^ 0x36));
    inner.update(message);
    let inner_digest = inner.finalize();
    let mut outer = Sha256::new();
    outer.update(normalized_key.map(|byte| byte ^ 0x5c));
    outer.update(inner_digest);
    format!("{:x}", outer.finalize())
}

fn constant_time_eq(left: &[u8], right: &[u8]) -> bool {
    left.len() == right.len()
        && left
            .iter()
            .zip(right)
            .fold(0_u8, |difference, (a, b)| difference | (a ^ b))
            == 0
}

/// Host-owned authorization and issuance boundary for relay-MITM signing bundles.
///
/// A production implementation authenticates a scoped agent credential, binds the returned
/// bundle to that agent and tenant, and rotates the signing certificate before expiry. The relay
/// core deliberately does not generate or persist CA private keys.
pub trait RelayMitmBundleProvider: Send + Sync {
    /// Validates a bearer and returns signing material for exactly that browser agent.
    fn bundle(&self, bearer: &str) -> Result<RelayMitmSigningBundle, RelayError>;
}

#[cfg(feature = "gateway")]
/// Builds the authenticated mobile bootstrap endpoint.
///
/// Hosts should merge this router with [`host_router`] and apply their normal TLS, rate-limit, and
/// audit middleware. The response is never cacheable because it contains an enrollment bearer.
pub fn mobile_relay_bootstrap_router(
    provider: Arc<dyn MobileRelayBootstrapProvider>,
) -> axum::Router {
    mobile_relay_bootstrap_router_with_log_trace(provider, product_os_log_trace::LogTrace::noop())
}

#[cfg(feature = "gateway")]
/// Builds the mobile bootstrap endpoint with a host-owned event hook.
pub fn mobile_relay_bootstrap_router_with_log_trace(
    provider: Arc<dyn MobileRelayBootstrapProvider>,
    log_trace: product_os_log_trace::LogTrace,
) -> axum::Router {
    use axum::{
        http::{header::AUTHORIZATION, HeaderMap, StatusCode},
        response::IntoResponse,
        routing::post,
        Json, Router,
    };

    async fn bootstrap(
        headers: HeaderMap,
        axum::extract::State((provider, trace)): axum::extract::State<(
            Arc<dyn MobileRelayBootstrapProvider>, product_os_log_trace::LogTrace,
        )>,
    ) -> axum::response::Response {
        let bearer = headers
            .get(AUTHORIZATION)
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.strip_prefix("Bearer "))
            .filter(|value| !value.is_empty());
        let Some(bearer) = bearer else {
            crate::diagnostics::emit(
                &trace,
                &crate::diagnostics::REJECTED,
                "bootstrap_authentication",
                "credential_missing",
                "The bootstrap credential was missing or malformed. Check the authorization header.",
                None,
                None,
            );
            return (
                StatusCode::UNAUTHORIZED,
                "missing relay bootstrap credential",
            )
                .into_response();
        };
        match provider.bootstrap(bearer) {
            Ok(configuration) => {
                crate::diagnostics::emit(
                    &trace,
                    &crate::diagnostics::COMPLETED,
                    "bootstrap",
                    "configuration_returned",
                    "The provider returned a bootstrap configuration. Response delivery has not been confirmed.",
                    None,
                    None,
                );
                (
                    [(axum::http::header::CACHE_CONTROL, "no-store")],
                    Json(configuration),
                )
                    .into_response()
            }
            Err(_) => {
                crate::diagnostics::emit(
                    &trace,
                    &crate::diagnostics::REJECTED,
                    "bootstrap_authentication",
                    "credential_rejected",
                    "The bootstrap provider rejected the credential. Check its issuer, scope and expiry.",
                    None,
                    None,
                );
                (
                    StatusCode::UNAUTHORIZED,
                    "relay bootstrap credential rejected",
                )
                    .into_response()
            }
        }
    }

    Router::new()
        .route(MOBILE_RELAY_BOOTSTRAP_PATH, post(bootstrap))
        .with_state((provider, log_trace))
}

#[cfg(feature = "gateway")]
/// Builds the authenticated VM attachment-grant endpoint.
///
/// Hosts should install this beside the normal relay router with their TLS,
/// rate limit, audit, and authenticated provider implementation. Responses are
/// always `no-store` because a grant is a short-lived bearer artifact.
pub fn vm_attach_grant_router(provider: Arc<dyn VmAttachGrantProvider>) -> axum::Router {
    use axum::{
        http::{header::AUTHORIZATION, HeaderMap, StatusCode},
        response::IntoResponse,
        routing::post,
        Json, Router,
    };

    async fn issue(
        headers: HeaderMap,
        axum::extract::State(provider): axum::extract::State<Arc<dyn VmAttachGrantProvider>>,
        Json(request): Json<VmAttachGrantRequest>,
    ) -> axum::response::Response {
        let bearer = headers
            .get(AUTHORIZATION)
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.strip_prefix("Bearer "))
            .filter(|value| !value.is_empty());
        let Some(bearer) = bearer else {
            return (
                StatusCode::UNAUTHORIZED,
                "VM attachment credential is missing",
            )
                .into_response();
        };
        match provider.issue(bearer, request) {
            Ok(response) => (
                [(axum::http::header::CACHE_CONTROL, "no-store")],
                Json(response),
            )
                .into_response(),
            Err(error)
                if error.code == RelayErrorCode::Unauthorized
                    || error.code == RelayErrorCode::InvalidToken =>
            {
                (
                    StatusCode::UNAUTHORIZED,
                    "VM attachment authorization was rejected",
                )
                    .into_response()
            }
            Err(_) => (StatusCode::FORBIDDEN, "VM attachment is unavailable").into_response(),
        }
    }

    Router::new()
        .route(VM_ATTACH_GRANT_PATH, post(issue))
        .with_state(provider)
}

#[cfg(feature = "gateway")]
/// Builds the authenticated, constrained mobile VM console endpoints.
///
/// The four operations are attach, HID input, display poll, and close. Every
/// operation requires the native caller's bearer; the provider derives the
/// device identity and owns all session state. The routes deliberately have no
/// generic forwarding, URL destination, command, or raw-byte tunnel surface.
pub fn vm_console_router(provider: Arc<dyn VmConsoleProvider>) -> axum::Router {
    use axum::{
        http::{header::AUTHORIZATION, HeaderMap, StatusCode},
        response::IntoResponse,
        routing::post,
        Json, Router,
    };

    fn bearer(headers: &HeaderMap) -> Option<&str> {
        headers
            .get(AUTHORIZATION)
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.strip_prefix("Bearer "))
            .filter(|value| !value.is_empty())
    }

    fn rejected(error: RelayError) -> axum::response::Response {
        if matches!(
            error.code,
            RelayErrorCode::Unauthorized | RelayErrorCode::InvalidToken
        ) {
            (
                StatusCode::UNAUTHORIZED,
                "VM console authorization was rejected",
            )
                .into_response()
        } else {
            (StatusCode::FORBIDDEN, "VM console is unavailable").into_response()
        }
    }

    async fn attach(
        headers: HeaderMap,
        axum::extract::State(provider): axum::extract::State<Arc<dyn VmConsoleProvider>>,
        Json(request): Json<VmConsoleAttachRequest>,
    ) -> axum::response::Response {
        let Some(bearer) = bearer(&headers) else {
            return (StatusCode::UNAUTHORIZED, "VM console credential is missing").into_response();
        };
        match provider.attach(bearer, request) {
            Ok(session) => (
                [(axum::http::header::CACHE_CONTROL, "no-store")],
                Json(session),
            )
                .into_response(),
            Err(error) => rejected(error),
        }
    }

    async fn input(
        headers: HeaderMap,
        axum::extract::State(provider): axum::extract::State<Arc<dyn VmConsoleProvider>>,
        Json(frame): Json<VmConsoleInputFrame>,
    ) -> axum::response::Response {
        let Some(bearer) = bearer(&headers) else {
            return (StatusCode::UNAUTHORIZED, "VM console credential is missing").into_response();
        };
        match provider.send_input(bearer, frame) {
            Ok(()) => StatusCode::NO_CONTENT.into_response(),
            Err(error) => rejected(error),
        }
    }

    async fn display(
        headers: HeaderMap,
        axum::extract::State(provider): axum::extract::State<Arc<dyn VmConsoleProvider>>,
        Json(request): Json<VmConsolePollRequest>,
    ) -> axum::response::Response {
        let Some(bearer) = bearer(&headers) else {
            return (StatusCode::UNAUTHORIZED, "VM console credential is missing").into_response();
        };
        match provider.poll_display(bearer, request) {
            Ok(Some(frame)) => (
                [(axum::http::header::CACHE_CONTROL, "no-store")],
                Json(frame),
            )
                .into_response(),
            Ok(None) => StatusCode::NO_CONTENT.into_response(),
            Err(error) => rejected(error),
        }
    }

    async fn close(
        headers: HeaderMap,
        axum::extract::State(provider): axum::extract::State<Arc<dyn VmConsoleProvider>>,
        Json(request): Json<VmConsoleCloseRequest>,
    ) -> axum::response::Response {
        let Some(bearer) = bearer(&headers) else {
            return (StatusCode::UNAUTHORIZED, "VM console credential is missing").into_response();
        };
        match provider.close(bearer, request) {
            Ok(()) => StatusCode::NO_CONTENT.into_response(),
            Err(error) => rejected(error),
        }
    }

    Router::new()
        .route("/v1/mobile-vm/console/attach", post(attach))
        .route("/v1/mobile-vm/console/input", post(input))
        .route("/v1/mobile-vm/console/display", post(display))
        .route("/v1/mobile-vm/console/close", post(close))
        .with_state(provider)
}

#[cfg(feature = "gateway")]
/// Builds the authenticated relay-MITM signing-bundle endpoint.
///
/// Responses are always `no-store`; callers must keep private key material only in their local
/// owner-restricted relay-agent storage.
pub fn relay_mitm_bundle_router(provider: Arc<dyn RelayMitmBundleProvider>) -> axum::Router {
    use axum::{
        http::{header::AUTHORIZATION, HeaderMap, StatusCode},
        response::IntoResponse,
        routing::get,
        Json, Router,
    };

    async fn bundle(
        headers: HeaderMap,
        axum::extract::State(provider): axum::extract::State<Arc<dyn RelayMitmBundleProvider>>,
    ) -> axum::response::Response {
        let bearer = headers
            .get(AUTHORIZATION)
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.strip_prefix("Bearer "))
            .filter(|value| !value.is_empty());
        let Some(bearer) = bearer else {
            return (StatusCode::UNAUTHORIZED, "missing relay MITM credential").into_response();
        };
        match provider.bundle(bearer) {
            Ok(bundle) => (
                [(axum::http::header::CACHE_CONTROL, "no-store")],
                Json(bundle),
            )
                .into_response(),
            Err(error) => {
                let status = match error.code {
                    RelayErrorCode::CapabilityDenied | RelayErrorCode::InvalidToken => {
                        StatusCode::FORBIDDEN
                    }
                    _ => StatusCode::SERVICE_UNAVAILABLE,
                };
                (status, "relay MITM bundle unavailable").into_response()
            }
        }
    }

    Router::new()
        .route(RELAY_MITM_BUNDLE_PATH, get(bundle))
        .with_state(provider)
}

/// TLS-termination requirements for a deployment gateway host.
///
/// The relay never accepts a plaintext public origin. When TLS is terminated upstream, that
/// proxy must overwrite (not merely append) `X-Forwarded-Proto` before this policy is applied.
/// This deliberately keeps trust in forwarded headers at the deployment boundary rather than
/// treating a client-provided header as proof of transport security.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DeploymentTlsPolicy {
    /// Canonical public HTTPS origin advertised to relay participants.
    pub public_origin: String,
    /// Whether the host must reject requests not marked HTTPS by its trusted TLS terminator.
    pub require_forwarded_https: bool,
}

impl DeploymentTlsPolicy {
    /// Validates a policy before the host begins serving traffic.
    pub fn new(
        public_origin: impl Into<String>,
        require_forwarded_https: bool,
    ) -> Result<Self, RelayError> {
        let public_origin = public_origin.into();
        if !public_origin.starts_with("https://") || public_origin[8..].is_empty() {
            return Err(RelayError::new(
                RelayErrorCode::PolicyDenied,
                "relay deployment public origin must use HTTPS",
            ));
        }
        Ok(Self {
            public_origin,
            require_forwarded_https,
        })
    }

    /// Validates the scheme supplied by a trusted TLS-termination boundary.
    pub fn validate_forwarded_proto(
        &self,
        forwarded_proto: Option<&str>,
    ) -> Result<(), RelayError> {
        if self.require_forwarded_https && !matches!(forwarded_proto, Some("https" | "HTTPS")) {
            return Err(RelayError::new(
                RelayErrorCode::PolicyDenied,
                "relay gateway requires HTTPS at the trusted TLS termination boundary",
            ));
        }
        Ok(())
    }
}

/// Returns the public JWKS document for the supplied rotation publisher.
///
/// Hosts should expose this value unchanged at [`GATEWAY_JWKS_PATH`] and cache it for less than
/// the configured overlap period.
pub fn gateway_jwks(
    publisher: &crate::token::JwksPublisher,
    now_ms: u64,
) -> crate::token::JsonWebKeySet {
    publisher.jwks(now_ms)
}

#[cfg(feature = "gateway")]
/// Builds a JWKS-only router at [`GATEWAY_JWKS_PATH`]. The application may merge it with its
/// gateway router or mount it on the public gateway host.
pub fn jwks_router(publisher: Arc<crate::token::JwksPublisher>) -> axum::Router {
    use axum::{routing::get, Json, Router};
    Router::new().route(
        GATEWAY_JWKS_PATH,
        get(move || {
            let publisher = Arc::clone(&publisher);
            async move {
                let now_ms = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map_or(0, |duration| {
                        duration.as_millis().try_into().unwrap_or(u64::MAX)
                    });
                Json(gateway_jwks(&publisher, now_ms))
            }
        }),
    )
}

#[cfg(feature = "gateway")]
/// Builds a Prometheus-text metrics router. Hosts should apply their own network policy and
/// authentication before exposing this router outside the deployment control plane.
pub fn metrics_router(metrics: Arc<crate::metrics::RelayMetrics>) -> axum::Router {
    use axum::{http::header::CONTENT_TYPE, response::IntoResponse, routing::get, Router};
    Router::new().route(
        GATEWAY_METRICS_PATH,
        get(move || {
            let metrics = Arc::clone(&metrics);
            async move {
                (
                    [(CONTENT_TYPE, "text/plain; version=0.0.4; charset=utf-8")],
                    metrics.prometheus(),
                )
                    .into_response()
            }
        }),
    )
}

#[cfg(feature = "gateway")]
/// Builds the complete relay gateway host router.
///
/// This mounts the authenticated relay WebSocket endpoint together with the public signing-key
/// discovery and operational metrics endpoints. The embedding deployment remains responsible for
/// TLS termination and applying its network, origin, and rate-limit policy before serving this
/// router.
pub fn host_router(
    gateway: Gateway,
    publisher: Arc<crate::token::JwksPublisher>,
    metrics: Arc<crate::metrics::RelayMetrics>,
) -> axum::Router {
    wss::router(gateway)
        .merge(jwks_router(publisher))
        .merge(metrics_router(metrics))
}

#[cfg(feature = "gateway")]
/// Builds the complete host router after validating the deployment TLS policy.
///
/// This constructor validates the canonical external origin at startup. The embedding proxy or
/// TLS listener must call [`DeploymentTlsPolicy::validate_forwarded_proto`] only after it has
/// replaced untrusted forwarded headers; this makes the trust boundary explicit for hosts that
/// use a CDN, ingress, or service mesh.
pub fn host_router_with_tls_policy(
    gateway: Gateway,
    publisher: Arc<crate::token::JwksPublisher>,
    metrics: Arc<crate::metrics::RelayMetrics>,
    policy: &DeploymentTlsPolicy,
) -> Result<axum::Router, RelayError> {
    DeploymentTlsPolicy::new(policy.public_origin.clone(), policy.require_forwarded_https)?;
    Ok(host_router(gateway, publisher, metrics).route(
        GATEWAY_HEALTH_PATH,
        axum::routing::get(|| async { axum::http::StatusCode::NO_CONTENT }),
    ))
}

#[cfg(feature = "product-os-routing")]
/// Builds the complete gateway as a [`product_os_routing::ProductOSRouter`].
///
/// This adapter keeps framework conversion inside the relay/router integration boundary, so an
/// embedding application can compose and serve the gateway through `product-os-routing` and
/// `product-os-server` without importing Axum itself.
pub fn host_product_os_routing(
    gateway: Gateway,
    publisher: Arc<crate::token::JwksPublisher>,
    metrics: Arc<crate::metrics::RelayMetrics>,
) -> product_os_routing::ProductOSRouter<()> {
    product_os_routing::ProductOSRouter::from_axum_router(host_router(gateway, publisher, metrics))
}

#[cfg(feature = "product-os-routing")]
/// Builds the TLS-policy-validated gateway as a [`product_os_routing::ProductOSRouter`].
///
/// See [`host_router_with_tls_policy`] for the policy requirements enforced before the router is
/// returned.
pub fn host_product_os_routing_with_tls_policy(
    gateway: Gateway,
    publisher: Arc<crate::token::JwksPublisher>,
    metrics: Arc<crate::metrics::RelayMetrics>,
    policy: &DeploymentTlsPolicy,
) -> Result<product_os_routing::ProductOSRouter<()>, RelayError> {
    host_router_with_tls_policy(gateway, publisher, metrics, policy)
        .map(product_os_routing::ProductOSRouter::from_axum_router)
}

#[cfg(test)]
mod deployment_policy_tests {
    use super::*;

    #[test]
    fn tls_policy_rejects_plaintext_origins_and_untrusted_plaintext_forwarding() {
        assert!(DeploymentTlsPolicy::new("http://relay.example", true).is_err());
        let policy = DeploymentTlsPolicy::new("https://relay.example", true).unwrap();
        assert!(policy.validate_forwarded_proto(Some("https")).is_ok());
        assert!(policy.validate_forwarded_proto(Some("http")).is_err());
        assert!(policy.validate_forwarded_proto(None).is_err());
    }
}

#[cfg(all(test, feature = "gateway"))]
mod mobile_bootstrap_tests {
    use super::*;
    use axum::{
        body::Body,
        http::{header::AUTHORIZATION, Request, StatusCode},
    };
    use tower::Service;

    struct Bootstrap;

    impl MobileRelayBootstrapProvider for Bootstrap {
        fn bootstrap(&self, bearer: &str) -> Result<MobileRelayBootstrap, RelayError> {
            if bearer != "agreed-token" {
                return Err(RelayError::new(
                    RelayErrorCode::InvalidToken,
                    "unexpected token",
                ));
            }
            Ok(MobileRelayBootstrap {
                gateway_url: "wss://relay.example/v1/relay".into(),
                jwks_url: "https://relay.example/.well-known/jwks.json".into(),
                issuer: "product-os".into(),
                audience: "product-os-relay".into(),
                relay_ca_pem: None,
                direct_relay_advertise_host: None,
                direct_relay_advertise_port: None,
                direct_grant_audience: Some("product-os-relay-direct".into()),
                direct_grant_issuer: Some("product-os-relay-grants".into()),
                enrollment_bearer: "signed-enrollment".into(),
            })
        }
    }

    struct VmProvider;

    impl VmAttachGrantProvider for VmProvider {
        fn issue(
            &self,
            bearer: &str,
            request: VmAttachGrantRequest,
        ) -> Result<VmAttachGrantResponse, RelayError> {
            if bearer != "agreed-token" || request.vm_id != "owner_vm-1" {
                return Err(RelayError::new(
                    RelayErrorCode::Unauthorized,
                    "unexpected VM attachment request",
                ));
            }
            Ok(VmAttachGrantResponse {
                attach_grant: "signed-vm-grant".into(),
            })
        }
    }

    struct ConsoleProvider;

    impl VmConsoleProvider for ConsoleProvider {
        fn attach(
            &self,
            bearer: &str,
            request: VmConsoleAttachRequest,
        ) -> Result<VmConsoleSession, RelayError> {
            if bearer != "agreed-token" || request.attach_grant != "signed-vm-grant" {
                return Err(RelayError::new(
                    RelayErrorCode::Unauthorized,
                    "unexpected VM console attachment",
                ));
            }
            Ok(VmConsoleSession {
                session_id: "console-session-1".into(),
                input_enabled: true,
            })
        }

        fn send_input(&self, bearer: &str, _frame: VmConsoleInputFrame) -> Result<(), RelayError> {
            (bearer == "agreed-token")
                .then_some(())
                .ok_or_else(|| RelayError::new(RelayErrorCode::Unauthorized, "unexpected bearer"))
        }

        fn poll_display(
            &self,
            bearer: &str,
            _request: VmConsolePollRequest,
        ) -> Result<Option<VmConsoleDisplayFrame>, RelayError> {
            (bearer == "agreed-token")
                .then_some(None)
                .ok_or_else(|| RelayError::new(RelayErrorCode::Unauthorized, "unexpected bearer"))
        }

        fn close(&self, bearer: &str, _request: VmConsoleCloseRequest) -> Result<(), RelayError> {
            (bearer == "agreed-token")
                .then_some(())
                .ok_or_else(|| RelayError::new(RelayErrorCode::Unauthorized, "unexpected bearer"))
        }
    }

    #[tokio::test]
    async fn mobile_bootstrap_requires_a_bearer_and_disables_response_caching() {
        let mut router = mobile_relay_bootstrap_router(Arc::new(Bootstrap));
        let missing = router
            .call(
                Request::post(MOBILE_RELAY_BOOTSTRAP_PATH)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(missing.status(), StatusCode::UNAUTHORIZED);

        let accepted = router
            .call(
                Request::post(MOBILE_RELAY_BOOTSTRAP_PATH)
                    .header(AUTHORIZATION, "Bearer agreed-token")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(accepted.status(), StatusCode::OK);
        assert_eq!(
            accepted.headers()[axum::http::header::CACHE_CONTROL],
            "no-store"
        );
        let body = axum::body::to_bytes(accepted.into_body(), 64 * 1024)
            .await
            .unwrap();
        let response: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(response["directGrantAudience"], "product-os-relay-direct");
    }

    #[tokio::test]
    async fn bootstrap_diagnostics_exclude_credentials() {
        use product_os_log_trace::{EmitError, Event, EventHook, LogTrace};
        #[derive(Default)]
        struct Capture(Mutex<Vec<String>>);
        impl EventHook for Capture {
            fn emit(&self, event: &Event<'_>) -> Result<(), EmitError> {
                event.validate().unwrap();
                let fields: Vec<_> = event.fields.iter().map(|field| {
                    format!("{}={:?}", field.key, field.value)
                }).collect();
                self.0.lock().unwrap().push(format!("{} {fields:?}", event.descriptor.code.as_str()));
                Ok(())
            }
        }
        let capture = Arc::new(Capture::default());
        let mut router = mobile_relay_bootstrap_router_with_log_trace(
            Arc::new(Bootstrap), LogTrace::from_arc(capture.clone()),
        );
        for credential in ["private-invalid-credential", "agreed-token"] {
            let _ = router.call(Request::post(MOBILE_RELAY_BOOTSTRAP_PATH)
                .header(AUTHORIZATION, format!("Bearer {credential}"))
                .body(Body::empty()).unwrap()).await.unwrap();
        }
        let records = capture.0.lock().unwrap();
        assert_eq!(records.len(), 2);
        let output = format!("{records:?}");
        assert!(output.contains("credential_rejected"));
        assert!(output.contains("configuration_returned"));
        assert!(!output.contains("private-invalid-credential"));
        assert!(!output.contains("agreed-token"));
    }

    #[tokio::test]
    async fn vm_attachment_endpoint_requires_bearer_and_disables_response_caching() {
        let mut router = vm_attach_grant_router(Arc::new(VmProvider));
        let missing = router
            .call(
                Request::post(VM_ATTACH_GRANT_PATH)
                    .header("content-type", "application/json")
                    .body(Body::from(r#"{"vmId":"owner_vm-1","actions":["attach"]}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(missing.status(), StatusCode::UNAUTHORIZED);
        let accepted = router
            .call(
                Request::post(VM_ATTACH_GRANT_PATH)
                    .header(AUTHORIZATION, "Bearer agreed-token")
                    .header("content-type", "application/json")
                    .body(Body::from(r#"{"vmId":"owner_vm-1","actions":["attach"]}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(accepted.status(), StatusCode::OK);
        assert_eq!(
            accepted.headers()[axum::http::header::CACHE_CONTROL],
            "no-store"
        );
    }

    #[tokio::test]
    async fn vm_console_endpoint_requires_bearer_and_never_caches_a_session() {
        let mut router = vm_console_router(Arc::new(ConsoleProvider));
        let missing = router
            .call(
                Request::post("/v1/mobile-vm/console/attach")
                    .header("content-type", "application/json")
                    .body(Body::from(r#"{"attachGrant":"signed-vm-grant"}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(missing.status(), StatusCode::UNAUTHORIZED);
        let accepted = router
            .call(
                Request::post("/v1/mobile-vm/console/attach")
                    .header(AUTHORIZATION, "Bearer agreed-token")
                    .header("content-type", "application/json")
                    .body(Body::from(r#"{"attachGrant":"signed-vm-grant"}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(accepted.status(), StatusCode::OK);
        assert_eq!(
            accepted.headers()[axum::http::header::CACHE_CONTROL],
            "no-store"
        );
    }
}

#[cfg(test)]
mod direct_assignment_tests {
    use super::*;
    use crate::direct::{
        AgentRelayClientBinding, DirectPeerEndpoint, DirectPeerIdentity,
        DirectPeerIdentityRegistry, DirectSessionGrant, DirectSessionGrantAuthority,
        DirectSessionGrantIssuer, IngressAgentBindingRegistry, IngressAgentBindings,
    };
    use crate::proxy::{ByteStream, OutboundRequest, OutboundResponse, RelayClientTransport};
    use crate::registry::{ClientEnrollment, ConsentStatus, EgressMetadata};
    use crate::routing::{DispatchRequest, RelayOperation, StreamLimits};
    use crate::token::{RelayTokenClaims, RelayTokenIssuer};
    use crate::vm::{VmAttachAction, VmAttachGrant, VmAttachGrantAuthority, VmAttachGrantIssuer};
    use std::sync::Mutex;

    struct UnusedEnrollmentVerifier;
    impl EnrollmentJwtVerifier for UnusedEnrollmentVerifier {
        fn verify(&self, _value: &str) -> Result<EnrollmentClaims, RelayError> {
            Err(RelayError::new(
                RelayErrorCode::InvalidToken,
                "not used by direct test",
            ))
        }
    }
    struct TestSessions;
    impl GatewaySessionIssuer for TestSessions {
        fn issue(&self, _claims: &GatewaySessionClaims) -> Result<String, RelayError> {
            Ok("test-session".into())
        }
    }
    struct TestPolicies;
    impl RelayPolicyProvider for TestPolicies {
        fn policy(&self, _scope: &RelayScope) -> Option<RelayPolicy> {
            None
        }
    }
    struct TestEnricher;
    impl EgressEnricher for TestEnricher {
        fn enrich(&self, _source_ip: std::net::IpAddr) -> EgressMetadata {
            EgressMetadata {
                country: None,
                region: None,
                asn: None,
                network_group: None,
            }
        }
    }
    struct TestRelayTokenIssuer;
    impl RelayTokenIssuer for TestRelayTokenIssuer {
        fn issue(&self, _claims: &RelayTokenClaims) -> Result<String, RelayError> {
            Ok("route-token".into())
        }
    }
    struct TestDirectGrantIssuer;
    impl DirectSessionGrantIssuer for TestDirectGrantIssuer {
        fn issue(&self, _grant: &DirectSessionGrant) -> Result<String, RelayError> {
            Ok("direct-grant".into())
        }
    }
    struct TestVmGrantIssuer(Mutex<Option<VmAttachGrant>>);
    impl VmAttachGrantIssuer for TestVmGrantIssuer {
        fn issue(&self, grant: &VmAttachGrant) -> Result<String, RelayError> {
            *self.0.lock().expect("VM grant issuer mutex") = Some(grant.clone());
            Ok("signed-vm-grant".into())
        }
    }
    struct TestVmPolicy;
    impl VmAttachmentPolicy for TestVmPolicy {
        fn authorize(
            &self,
            device_id: &str,
            vm_id: &str,
            actions: &[VmAttachAction],
        ) -> Result<(), RelayError> {
            if device_id == "device-1"
                && vm_id == "owner_vm-1"
                && actions == [VmAttachAction::Attach]
            {
                Ok(())
            } else {
                Err(RelayError::new(
                    RelayErrorCode::Unauthorized,
                    "VM attachment is not authorized",
                ))
            }
        }
    }

    /// Any call to a legacy payload method is a test failure. Direct
    /// assignments are permitted to deliver only the rendezvous control frame.
    #[derive(Default)]
    struct ControlOnlyTransport {
        controls: Mutex<Vec<RelayMessage>>,
    }
    impl RelayClientTransport for ControlOnlyTransport {
        fn control(&self, message: RelayMessage) -> Result<(), RelayError> {
            self.controls.lock().unwrap().push(message);
            Ok(())
        }
        fn request(
            &self,
            _assignment: &crate::routing::DispatchAssignment,
            _request: OutboundRequest,
        ) -> Result<OutboundResponse, RelayError> {
            panic!("a direct assignment must not use gateway request payload transport")
        }
        fn stream(
            &self,
            _assignment: &crate::routing::DispatchAssignment,
            _authority: &str,
        ) -> Result<Box<dyn ByteStream>, RelayError> {
            panic!("a direct assignment must not use gateway byte-stream payload transport")
        }
    }

    #[test]
    fn direct_assignment_is_issued_only_to_the_dialing_agent() {
        let scope = RelayScope::new("tenant-direct", Some("run-direct".into()));
        let registry = LiveClientRegistry::default();
        registry
            .enroll(
                ClientEnrollment {
                    scope: scope.clone(),
                    client_id: "device-1".into(),
                    client_kind: ClientKind::Native,
                    capabilities: Capabilities {
                        native_tcp: true,
                        native_udp: true,
                        ..Capabilities::default()
                    },
                    consent: ConsentStatus::Granted,
                    capacity: 2,
                    egress: EgressMetadata {
                        country: None,
                        region: None,
                        asn: None,
                        network_group: None,
                    },
                },
                1_000,
            )
            .unwrap();
        let router = Arc::new(RelayRouter::new(
            registry.clone(),
            Arc::new(TestRelayTokenIssuer),
            "issuer-direct",
            "audience-direct",
            StreamLimits::default(),
        ));
        let bindings = Arc::new(IngressAgentBindingRegistry::default());
        bindings
            .install(IngressAgentBindings {
                scope: scope.clone(),
                agent_id: "agent-1".into(),
                revision: 4,
                dial_role: crate::direct::DirectDialRole::AgentDialsRelay,
                clients: vec![AgentRelayClientBinding {
                    client_id: "device-1".into(),
                    egress_labels: vec!["egress-1".into()],
                    capabilities: vec!["native_tcp".into(), "native_udp".into()],
                    priority: 1,
                    enabled: true,
                }],
            })
            .unwrap();
        let identities = DirectPeerIdentityRegistry::default();
        identities
            .register(
                scope.clone(),
                DirectPeerIdentity {
                    peer_id: "agent-1".into(),
                    public_key_fingerprint: "a".repeat(64),
                },
            )
            .unwrap();
        identities
            .register(
                scope.clone(),
                DirectPeerIdentity {
                    peer_id: "device-1".into(),
                    public_key_fingerprint: "b".repeat(64),
                },
            )
            .unwrap();
        identities
            .register_endpoint(
                scope.clone(),
                "device-1",
                DirectPeerEndpoint {
                    host: "relay.example".into(),
                    port: 4433,
                },
            )
            .unwrap();
        let authority = Arc::new(
            DirectSessionGrantAuthority::new(
                "issuer-direct",
                "audience-direct",
                60_000,
                4,
                1024,
                bindings,
                identities,
                Arc::new(TestDirectGrantIssuer),
            )
            .unwrap(),
        );
        let gateway = Gateway::new(
            GatewayConfig::default(),
            Arc::new(UnusedEnrollmentVerifier),
            Arc::new(TestSessions),
            Arc::new(TestPolicies),
            Arc::new(TestEnricher),
            registry,
        )
        .with_router(router)
        .with_direct_grant_authority(authority);
        let direct = gateway
            .request_direct_assignment(
                "agent-1",
                &DispatchRequest {
                    dispatch_id: "dispatch-1".into(),
                    scope,
                    operation: RelayOperation::RawTcp,
                    method: "CONNECT".into(),
                    path: "target.example:443".into(),
                    egress_label: "egress-1".into(),
                    source_application_id: None,
                    required_capabilities: vec!["native_tcp".into()],
                    affinity_client_id: None,
                    avoid_network_group: None,
                    at_least_once: false,
                    origin: None,
                },
                1_000,
            )
            .unwrap();
        assert_eq!(direct.encoded_grant, "direct-grant");
        assert_eq!(direct.relay_endpoint.host, "relay.example");
    }

    #[test]
    fn vm_attachment_grants_require_deployment_owned_policy() {
        let issuer = Arc::new(TestVmGrantIssuer(Mutex::new(None)));
        let authority = Arc::new(
            VmAttachGrantAuthority::new("gateway", "product-os-vm", 30, issuer.clone())
                .expect("VM authority"),
        );
        let gateway = Gateway::new(
            GatewayConfig::default(),
            Arc::new(UnusedEnrollmentVerifier),
            Arc::new(TestSessions),
            Arc::new(TestPolicies),
            Arc::new(TestEnricher),
            LiveClientRegistry::default(),
        )
        .with_vm_attach_grant_authority(authority, Arc::new(TestVmPolicy));
        assert_eq!(
            gateway
                .request_vm_attachment_grant(
                    "device-1",
                    "owner_vm-1",
                    vec![VmAttachAction::Attach],
                    100,
                )
                .expect("grant"),
            "signed-vm-grant"
        );
        assert_eq!(
            issuer
                .0
                .lock()
                .expect("VM grant issuer mutex")
                .as_ref()
                .expect("issued grant")
                .device_id,
            "device-1"
        );
        assert!(gateway
            .request_vm_attachment_grant(
                "other-device",
                "owner_vm-1",
                vec![VmAttachAction::Attach],
                100,
            )
            .is_err());
    }
}

#[cfg(all(test, feature = "gateway"))]
mod relay_mitm_bundle_tests {
    use super::*;
    use axum::{
        body::Body,
        http::{header::AUTHORIZATION, Request, StatusCode},
    };
    use tower::Service;

    struct Provider;

    impl RelayMitmBundleProvider for Provider {
        fn bundle(&self, bearer: &str) -> Result<RelayMitmSigningBundle, RelayError> {
            if bearer != "agent-scoped-token" {
                return Err(RelayError::new(
                    RelayErrorCode::InvalidToken,
                    "unexpected token",
                ));
            }
            Ok(RelayMitmSigningBundle {
                bundle_id: "bundle-for-agent-a".into(),
                expires_at_ms: 4_000_000_000_000,
                certificate_pem: "-----BEGIN CERTIFICATE-----\nfixture\n-----END CERTIFICATE-----"
                    .into(),
                private_key_pem: "-----BEGIN PRIVATE KEY-----\nfixture\n-----END PRIVATE KEY-----"
                    .into(),
                sha256: "00".repeat(32),
                signature: "00".repeat(32),
            })
        }
    }

    #[tokio::test]
    async fn relay_mitm_bundle_requires_a_bearer_and_is_never_cacheable() {
        let mut router = relay_mitm_bundle_router(Arc::new(Provider));
        let missing = router
            .call(
                Request::get(RELAY_MITM_BUNDLE_PATH)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(missing.status(), StatusCode::UNAUTHORIZED);

        let accepted = router
            .call(
                Request::get(RELAY_MITM_BUNDLE_PATH)
                    .header(AUTHORIZATION, "Bearer agent-scoped-token")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(accepted.status(), StatusCode::OK);
        assert_eq!(
            accepted.headers()[axum::http::header::CACHE_CONTROL],
            "no-store"
        );
    }

    #[test]
    fn relay_mitm_bundle_uses_one_canonical_host_and_agent_signature() {
        let mut bundle = RelayMitmSigningBundle {
            bundle_id: "bundle-for-agent-a".into(),
            expires_at_ms: 4_000_000_000_000,
            certificate_pem: "-----BEGIN CERTIFICATE-----\nfixture\n-----END CERTIFICATE-----"
                .into(),
            private_key_pem: "-----BEGIN PRIVATE KEY-----\nfixture\n-----END PRIVATE KEY-----"
                .into(),
            sha256: String::new(),
            signature: String::new(),
        };
        bundle.sign_for_bearer("agent-scoped-token");
        assert!(bundle.verify_for_bearer("agent-scoped-token", 1).is_ok());
        assert!(bundle.verify_for_bearer("different-token", 1).is_err());
        bundle.certificate_pem.push_str("changed");
        assert!(bundle.verify_for_bearer("agent-scoped-token", 1).is_err());
    }
}

/// Lookup interface for a policy selected by verified enrollment scope.
pub trait RelayPolicyProvider: Send + Sync {
    /// Returns the exact tenant/test-run policy, if it exists.
    fn policy(&self, scope: &RelayScope) -> Option<RelayPolicy>;
}

/// Claims used to create a short-lived post-enrollment gateway session.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct GatewaySessionClaims {
    /// Session issuer.
    pub issuer: String,
    /// Session audience.
    pub audience: String,
    /// Expiry in Unix milliseconds.
    pub expires_at_ms: u64,
    /// Client scope.
    pub scope: RelayScope,
    /// Enrolled client identifier.
    pub client_id: String,
}

/// Issues an opaque or signed gateway session after a successful enrollment.
pub trait GatewaySessionIssuer: Send + Sync {
    /// Issues a session bound to one enrolled client and returns the token.
    fn issue(&self, claims: &GatewaySessionClaims) -> Result<String, RelayError>;
}

/// Gateway settings that are independent of deployment transport.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct GatewayConfig {
    /// Required enrollment JWT issuer.
    pub enrollment_issuer: String,
    /// Required enrollment JWT audience.
    pub enrollment_audience: String,
    /// Duration of issued gateway sessions.
    pub session_ttl_ms: u64,
    /// Allowed silence before a client is expired.
    pub heartbeat_ttl_ms: u64,
    /// Maximum WSS upgrade attempts accepted from one source address during the configured window.
    ///
    /// Set this to zero to reject all new WSS upgrades while retaining the host's existing
    /// connections for a controlled maintenance window.
    pub max_wss_connections_per_source: u32,
    /// Rolling source-address WSS upgrade rate-limit window in milliseconds.
    pub wss_connection_window_ms: u64,
    /// Upper bound for a direct assignment retained while an explicitly
    /// selected participant is waking. Zero disables queued assignment.
    pub pending_direct_assignment_ttl_ms: u64,
}

impl Default for GatewayConfig {
    fn default() -> Self {
        Self {
            enrollment_issuer: "product-os".into(),
            enrollment_audience: "product-os-relay".into(),
            session_ttl_ms: 15 * 60 * 1000,
            heartbeat_ttl_ms: 45 * 1000,
            max_wss_connections_per_source: 60,
            wss_connection_window_ms: 60 * 1000,
            pending_direct_assignment_ttl_ms: 2 * 60 * 1000,
        }
    }
}

/// Metadata passed to a deployment-owned wake integration. It never contains
/// a target address, traffic, token, or direct-session grant.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AgentWakeRequest {
    /// Tenant/test-run scope.
    pub scope: RelayScope,
    /// Wakeable participant identity.
    pub client_id: String,
    /// Opaque operator-provisioned wake handle.
    pub wake_handle: String,
    /// Time after which the requested work will no longer be retained.
    pub expires_at_ms: u64,
}

/// Deployment adapter for APNs, FCM, a workload scheduler, or another wake
/// channel. The core gateway has no dependency on a particular push provider.
pub trait AgentWakeDispatcher: Send + Sync {
    /// Requests a best-effort wake. A successful return is not a claim that
    /// the participant has reconnected.
    fn wake(&self, request: AgentWakeRequest) -> Result<(), RelayError>;
}

/// JSON/TOML-deserializable availability configuration owned by a gateway
/// deployment. Secrets are not represented here: `wake_handle` identifies a
/// credential held by the deployment's wake dispatcher.
#[derive(Clone, Debug, Eq, PartialEq, serde::Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub struct GatewayAvailabilityConfiguration {
    /// Per-participant leases and desired connected state.
    pub participants: Vec<ManagedParticipantAvailability>,
}

/// One managed participant entry in [`GatewayAvailabilityConfiguration`].
#[derive(Clone, Debug, Eq, PartialEq, serde::Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub struct ManagedParticipantAvailability {
    /// Tenant/test-run boundary.
    pub scope: RelayScope,
    /// Stable enrolled identity.
    pub client_id: String,
    /// Optional replacement availability lease.
    #[serde(default)]
    pub lease: Option<AvailabilityLease>,
    /// Whether a currently connected participant should decline fresh work.
    #[serde(default)]
    pub idle: Option<bool>,
}

/// Result of asking the gateway to allocate a direct tunnel.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum DirectAssignmentResult {
    /// A live peer was selected and the grant has been issued.
    Assigned(DirectAssignment),
    /// The exact affinity peer is leased, wakeable, and the request is held
    /// until it returns or the stated deadline elapses.
    Queued {
        /// Stable identifier of the deferred request.
        dispatch_id: String,
        /// Exact wakeable participant for which it is retained.
        client_id: String,
        /// Unix millisecond deadline for the queue entry.
        expires_at_ms: u64,
    },
}

/// Validated hello state required before accepting enrollment.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct HelloState {
    /// Client-declared kind.
    pub client_kind: ClientKind,
    /// Client-declared capabilities.
    pub capabilities: Capabilities,
}

/// Transport and local-state data accompanying an enrollment JWT.
#[derive(Clone, Copy, Debug)]
pub struct EnrollmentRequest<'a> {
    /// Signed enrollment JWT frame content.
    pub enrollment_jwt: &'a str,
    /// Browser Origin supplied during WSS upgrade.
    pub origin: &'a str,
    /// Transport source address, used only for enrichment.
    pub source_ip: std::net::IpAddr,
    /// Current local consent state.
    pub consent: ConsentStatus,
    /// Client-declared maximum concurrent work.
    pub capacity: u32,
    /// Current Unix time in milliseconds.
    pub now_ms: u64,
}

/// The accepted enrollment result returned to a WSS client.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct EnrollmentAccepted {
    /// Opaque or signed short-lived session.
    pub gateway_session: String,
    /// Session expiry in Unix milliseconds.
    pub expires_at_ms: u64,
    /// Verified tenant/test-run scope retained by the transport, not sent on the wire.
    pub scope: RelayScope,
    /// Public registry status for the enrolled client.
    pub status: ClientStatus,
}

/// Gateway service that authenticates enrollment and manages client lifecycle state.
#[derive(Clone)]
pub struct Gateway {
    config: GatewayConfig,
    log_trace: product_os_log_trace::LogTrace,
    enrollment_verifier: Arc<dyn EnrollmentJwtVerifier>,
    session_issuer: Arc<dyn GatewaySessionIssuer>,
    policies: Arc<dyn RelayPolicyProvider>,
    egress_enricher: Arc<dyn EgressEnricher>,
    registry: LiveClientRegistry,
    data_plane: Arc<GatewayDataPlane>,
    metrics: Arc<crate::metrics::RelayMetrics>,
    #[cfg(feature = "gateway")]
    connection_sequence: Arc<AtomicU64>,
    router: Option<Arc<RelayRouter>>,
    direct_grant_authority: Option<Arc<DirectSessionGrantAuthority>>,
    vm_attach_grant_authority: Option<Arc<VmAttachGrantAuthority>>,
    vm_attachment_policy: Option<Arc<dyn VmAttachmentPolicy>>,
    direct_assignments: Arc<Mutex<HashMap<String, DirectAssignmentLease>>>,
    wake_dispatcher: Option<Arc<dyn AgentWakeDispatcher>>,
    pending_direct_assignments: Arc<Mutex<HashMap<String, PendingDirectAssignmentRecord>>>,
    pending_direct_assignment_store: Option<Arc<dyn PendingDirectAssignmentStore>>,
    #[cfg(feature = "gateway")]
    wss_connection_attempts: Arc<Mutex<HashMap<std::net::IpAddr, VecDeque<u64>>>>,
}

/// Gateway-owned lifecycle record for a direct assignment.
///
/// It contains no grant, endpoint, target, or payload data. It lets either
/// participant's control-plane loss release the router's capacity lease.
#[derive(Clone)]
struct DirectAssignmentLease {
    scope: RelayScope,
    agent_id: String,
    client_id: String,
}

/// Private record for a wake-backed assignment that remains pending while its
/// exact affinity relay is dormant.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PendingDirectAssignmentRecord {
    /// Ingress agent that must still be authenticated when the relay returns.
    pub agent_id: String,
    /// Original request. This is private control-plane data and must not be
    /// exposed through metrics, logs, or unprotected configuration files.
    pub request: DispatchRequest,
    /// Exact dormant relay participant selected by affinity.
    pub target_client_id: String,
    /// Queue deadline in Unix milliseconds.
    pub expires_at_ms: u64,
}

/// Private durable store for queued direct assignments.
///
/// Implementations must atomically insert/delete records and protect the
/// serialized request as control-plane data. The core deliberately has no
/// plaintext filesystem implementation.
pub trait PendingDirectAssignmentStore: Send + Sync {
    /// Persists a newly accepted wake-backed assignment.
    fn insert(&self, record: &PendingDirectAssignmentRecord) -> Result<(), RelayError>;
    /// Deletes a terminal, expired, or successfully resolved assignment.
    fn remove(&self, dispatch_id: &str) -> Result<(), RelayError>;
}

impl Gateway {
    /// Creates an embeddable gateway service; it does not start a listener.
    pub fn new(
        config: GatewayConfig,
        enrollment_verifier: Arc<dyn EnrollmentJwtVerifier>,
        session_issuer: Arc<dyn GatewaySessionIssuer>,
        policies: Arc<dyn RelayPolicyProvider>,
        egress_enricher: Arc<dyn EgressEnricher>,
        registry: LiveClientRegistry,
    ) -> Self {
        Self {
            config,
            log_trace: product_os_log_trace::LogTrace::noop(),
            enrollment_verifier,
            session_issuer,
            policies,
            egress_enricher,
            registry,
            data_plane: Arc::new(GatewayDataPlane::default()),
            metrics: Arc::new(crate::metrics::RelayMetrics::default()),
            #[cfg(feature = "gateway")]
            connection_sequence: Arc::new(AtomicU64::new(1)),
            router: None,
            direct_grant_authority: None,
            vm_attach_grant_authority: None,
            vm_attachment_policy: None,
            direct_assignments: Arc::new(Mutex::new(HashMap::new())),
            wake_dispatcher: None,
            pending_direct_assignments: Arc::new(Mutex::new(HashMap::new())),
            pending_direct_assignment_store: None,
            #[cfg(feature = "gateway")]
            wss_connection_attempts: Arc::new(Mutex::new(HashMap::new())),
        }
    }
    /// Attach the host's event hook to gateway operations and WSS sessions.
    pub fn with_log_trace(mut self, log_trace: product_os_log_trace::LogTrace) -> Self {
        self.log_trace = log_trace;
        self
    }
    /// Attaches the Phase 03 routing engine used by the WSS transport.
    pub fn with_router(mut self, router: Arc<RelayRouter>) -> Self {
        self.router = Some(router);
        self
    }
    /// Attaches the host's shared operational metrics recorder.
    pub fn with_metrics(mut self, metrics: Arc<crate::metrics::RelayMetrics>) -> Self {
        self.metrics = metrics;
        self
    }
    /// Attaches the protected durable queue store used for wake-backed work.
    pub fn with_pending_direct_assignment_store(
        mut self,
        store: Arc<dyn PendingDirectAssignmentStore>,
    ) -> Self {
        self.pending_direct_assignment_store = Some(store);
        self
    }
    /// Restores unexpired queue records after a gateway restart.
    ///
    /// Restoring a record never makes either peer online. It is resolved only
    /// once the original agent and exact relay have independently enrolled.
    pub fn restore_pending_direct_assignments(
        &self,
        records: Vec<PendingDirectAssignmentRecord>,
        now_ms: u64,
    ) -> Result<(), RelayError> {
        let mut queue = self.pending_direct_assignments.lock().map_err(|_| {
            RelayError::new(
                RelayErrorCode::ClientUnavailable,
                "pending direct-assignment store unavailable",
            )
        })?;
        for record in records {
            if record.expires_at_ms <= now_ms {
                continue;
            }
            if record.request.dispatch_id.is_empty()
                || record.agent_id.is_empty()
                || record.target_client_id.is_empty()
                || record.request.affinity_client_id.as_deref() != Some(&record.target_client_id)
            {
                return Err(RelayError::new(
                    RelayErrorCode::InvalidMessage,
                    "persisted direct-assignment record is invalid",
                ));
            }
            queue.insert(record.request.dispatch_id.clone(), record);
        }
        Ok(())
    }
    /// Attaches the gateway-owned direct-session grant authority.
    ///
    /// The authority signs grants only after this gateway's routing engine has
    /// selected a participant for an authenticated ingress agent.
    pub fn with_direct_grant_authority(
        mut self,
        authority: Arc<DirectSessionGrantAuthority>,
    ) -> Self {
        self.direct_grant_authority = Some(authority);
        self
    }
    /// Enables issuing VM attachment grants after deployment-owned ownership
    /// policy has approved the authenticated device and registered VM.
    pub fn with_vm_attach_grant_authority(
        mut self,
        authority: Arc<VmAttachGrantAuthority>,
        policy: Arc<dyn VmAttachmentPolicy>,
    ) -> Self {
        self.vm_attach_grant_authority = Some(authority);
        self.vm_attachment_policy = Some(policy);
        self
    }
    /// Attaches the deployment-owned wake mechanism for dormant agents.
    pub fn with_agent_wake_dispatcher(mut self, dispatcher: Arc<dyn AgentWakeDispatcher>) -> Self {
        self.wake_dispatcher = Some(dispatcher);
        self
    }
    /// Returns the attached routing engine, if relay dispatch is enabled.
    pub fn router_engine(&self) -> Option<&Arc<RelayRouter>> {
        self.router.as_ref()
    }

    /// Selects an authorized device and returns a signed direct QUIC session
    /// grant for an already authenticated ingress agent.
    ///
    /// The embedding WSS/HTTPS control-plane handler must bind `agent_id` to
    /// the authenticated gateway session before calling this method. It never
    /// opens a target socket or carries direct tunnel payloads.
    pub fn request_direct_assignment(
        &self,
        agent_id: &str,
        request: &DispatchRequest,
        now_ms: u64,
    ) -> Result<DirectAssignment, RelayError> {
        let router = self.router.as_ref().ok_or_else(|| {
            RelayError::new(
                RelayErrorCode::ClientUnavailable,
                "relay routing is not configured",
            )
        })?;
        let authority = self.direct_grant_authority.as_ref().ok_or_else(|| {
            RelayError::new(
                RelayErrorCode::CapabilityDenied,
                "direct relay transport is not configured",
            )
        })?;
        let assignment = router.dispatch_for_agent(agent_id, request, now_ms)?;
        match authority.issue(agent_id, request, assignment.clone(), now_ms) {
            Ok(direct) => {
                if let Err(error) = self.track_direct_assignment(agent_id, &direct.assignment) {
                    let _ = router.cancel(&assignment.dispatch_id);
                    return Err(error);
                }
                Ok(direct)
            }
            Err(error) => {
                let _ = router.cancel(&assignment.dispatch_id);
                Err(error)
            }
        }
    }

    /// Issues one short-lived, signed VM attachment grant for an already
    /// authenticated device. The caller must derive `device_id` from its
    /// authenticated gateway session, never from WebView-supplied input.
    pub fn request_vm_attachment_grant(
        &self,
        device_id: &str,
        vm_id: &str,
        actions: Vec<VmAttachAction>,
        now_unix_seconds: u64,
    ) -> Result<String, RelayError> {
        let authority = self.vm_attach_grant_authority.as_ref().ok_or_else(|| {
            RelayError::new(
                RelayErrorCode::CapabilityDenied,
                "VM attachment grants are not configured",
            )
        })?;
        let policy = self.vm_attachment_policy.as_ref().ok_or_else(|| {
            RelayError::new(
                RelayErrorCode::CapabilityDenied,
                "VM attachment policy is not configured",
            )
        })?;
        policy.authorize(device_id, vm_id, &actions)?;
        authority.issue(vm_id, device_id, actions, now_unix_seconds)
    }

    /// Allocates immediately, or queues work for a specific leased affinity
    /// participant and asks the configured integration to wake it.  The
    /// participant remains ineligible until it reconnects; no synthetic live
    /// entry is created.
    pub fn request_or_queue_direct_assignment(
        &self,
        agent_id: &str,
        request: &DispatchRequest,
        now_ms: u64,
    ) -> Result<DirectAssignmentResult, RelayError> {
        match self.request_direct_assignment(agent_id, request, now_ms) {
            Ok(assignment) => Ok(DirectAssignmentResult::Assigned(assignment)),
            Err(error) if error.code == RelayErrorCode::ClientUnavailable => {
                let target_client_id = request
                    .affinity_client_id
                    .clone()
                    .ok_or_else(|| error.clone())?;
                let dispatcher = self.wake_dispatcher.as_ref().ok_or_else(|| error.clone())?;
                if self.config.pending_direct_assignment_ttl_ms == 0 {
                    return Err(error);
                }
                let lease =
                    self.registry
                        .request_wake(&request.scope, &target_client_id, now_ms)?;
                let expires_at_ms = now_ms
                    .saturating_add(self.config.pending_direct_assignment_ttl_ms)
                    .min(lease.expires_at_ms);
                let record = PendingDirectAssignmentRecord {
                    agent_id: agent_id.into(),
                    request: request.clone(),
                    target_client_id: target_client_id.clone(),
                    expires_at_ms,
                };
                if let Some(store) = &self.pending_direct_assignment_store {
                    store.insert(&record)?;
                }
                if let Err(wake_error) = dispatcher.wake(AgentWakeRequest {
                    scope: request.scope.clone(),
                    client_id: target_client_id.clone(),
                    wake_handle: lease.wake_handle,
                    expires_at_ms,
                }) {
                    if let Some(store) = &self.pending_direct_assignment_store {
                        let _ = store.remove(&request.dispatch_id);
                    }
                    return Err(wake_error);
                }
                self.pending_direct_assignments
                    .lock()
                    .map_err(|_| {
                        RelayError::new(
                            RelayErrorCode::ClientUnavailable,
                            "pending direct-assignment store unavailable",
                        )
                    })?
                    .insert(request.dispatch_id.clone(), record);
                Ok(DirectAssignmentResult::Queued {
                    dispatch_id: request.dispatch_id.clone(),
                    client_id: target_client_id,
                    expires_at_ms,
                })
            }
            Err(error) => Err(error),
        }
    }

    /// Resolves unexpired assignments after the named participant has fully
    /// re-enrolled. The caller must register its control transport first.
    pub fn resolve_queued_direct_assignments(
        &self,
        scope: &RelayScope,
        client_id: &str,
        now_ms: u64,
    ) -> Vec<(PendingDirectAssignmentRecord, DirectAssignment)> {
        let pending = match self.pending_direct_assignments.lock() {
            Ok(mut pending) => {
                let ids: Vec<_> = pending
                    .iter()
                    .filter(|(_, item)| {
                        item.request.scope == *scope
                            && (item.target_client_id == client_id || item.agent_id == client_id)
                    })
                    .map(|(id, _)| id.clone())
                    .collect();
                ids.into_iter()
                    .filter_map(|id| pending.remove(&id))
                    .collect::<Vec<_>>()
            }
            Err(_) => return Vec::new(),
        };
        let mut resolved = Vec::new();
        for item in pending {
            if item.expires_at_ms <= now_ms {
                if let Some(store) = &self.pending_direct_assignment_store {
                    if store.remove(&item.request.dispatch_id).is_err() {
                        if let Ok(mut queue) = self.pending_direct_assignments.lock() {
                            queue.insert(item.request.dispatch_id.clone(), item);
                        }
                    }
                }
                continue;
            }
            // The requester may have left while its chosen peer slept. Do
            // not issue a grant or reserve capacity unless that agent still
            // has a real control transport to receive it.
            if !self
                .data_plane
                .has_client(&item.request.scope, &item.agent_id)
            {
                if let Ok(mut queue) = self.pending_direct_assignments.lock() {
                    queue.insert(item.request.dispatch_id.clone(), item);
                }
                continue;
            }
            match self.request_direct_assignment(&item.agent_id, &item.request, now_ms) {
                Ok(direct) => {
                    // Keep the durable row until the WSS control sender has
                    // accepted this command. A process crash or a closed
                    // sender in that narrow window must leave work retryable.
                    resolved.push((item, direct));
                }
                Err(_) => {
                    // The target is live but still lacks capacity or the
                    // ingress agent disconnected. Retain it only until the
                    // original deadline; it will be retried on re-enrollment.
                    if let Ok(mut queue) = self.pending_direct_assignments.lock() {
                        queue.insert(item.request.dispatch_id.clone(), item);
                    }
                }
            }
        }
        resolved
    }

    #[cfg(feature = "gateway")]
    fn queued_assignment_delivered(&self, dispatch_id: &str) -> Result<(), RelayError> {
        if let Some(store) = &self.pending_direct_assignment_store {
            store.remove(dispatch_id)?;
        }
        Ok(())
    }

    #[cfg(feature = "gateway")]
    fn queued_assignment_delivery_failed(
        &self,
        record: PendingDirectAssignmentRecord,
        dispatch_id: &str,
    ) {
        self.release_direct_assignment(dispatch_id);
        if let Ok(mut queue) = self.pending_direct_assignments.lock() {
            queue.insert(record.request.dispatch_id.clone(), record);
        }
    }

    /// Registers an explicit dormant-availability lease. This is an operator
    /// control-plane action, not something an untrusted client can self-issue.
    pub fn set_agent_availability_lease(
        &self,
        scope: &RelayScope,
        client_id: &str,
        lease: AvailabilityLease,
        now_ms: u64,
    ) -> Result<(), RelayError> {
        self.registry
            .set_availability_lease(scope, client_id, lease, now_ms)
    }

    /// Applies a validated start-time or runtime configuration snapshot. It
    /// only changes availability policy; it cannot create an online client,
    /// move active flows, or alter direct tunnel grants.
    pub fn apply_availability_configuration(
        &self,
        configuration: &GatewayAvailabilityConfiguration,
        now_ms: u64,
    ) -> Result<(), RelayError> {
        let updates: Vec<_> = configuration
            .participants
            .iter()
            .map(|participant| ManagedAvailabilityUpdate {
                scope: participant.scope.clone(),
                client_id: participant.client_id.clone(),
                lease: participant.lease.clone(),
                idle: participant.idle,
            })
            .collect();
        self.registry
            .apply_managed_availability_updates(&updates, now_ms)
    }

    /// Returns availability without exposing wake credentials or endpoints.
    pub fn agent_availability(
        &self,
        scope: &RelayScope,
        client_id: &str,
        now_ms: u64,
    ) -> AvailabilityStatus {
        self.registry.availability(scope, client_id, now_ms)
    }

    /// Stores an enrolled relay's reachable listener endpoint. The caller has
    /// already authenticated the WSS session, while the direct authority
    /// ensures the peer has a corresponding direct mTLS identity.
    pub fn advertise_direct_endpoint(
        &self,
        scope: RelayScope,
        relay_id: &str,
        endpoint: crate::direct::DirectPeerEndpoint,
    ) -> Result<(), RelayError> {
        endpoint.validate()?;
        self.direct_grant_authority
            .as_ref()
            .ok_or_else(|| {
                RelayError::new(
                    RelayErrorCode::CapabilityDenied,
                    "direct relay transport is not configured",
                )
            })?
            .register_relay_endpoint(scope, relay_id, endpoint)
    }

    fn track_direct_assignment(
        &self,
        agent_id: &str,
        assignment: &crate::routing::DispatchAssignment,
    ) -> Result<(), RelayError> {
        let mut assignments = self.direct_assignments.lock().map_err(|_| {
            RelayError::new(
                RelayErrorCode::ClientUnavailable,
                "direct-assignment lifecycle store unavailable",
            )
        })?;
        if assignments.contains_key(&assignment.dispatch_id) {
            return Err(RelayError::new(
                RelayErrorCode::InvalidMessage,
                "direct assignment identifier is already active",
            ));
        }
        assignments.insert(
            assignment.dispatch_id.clone(),
            DirectAssignmentLease {
                scope: assignment.scope.clone(),
                agent_id: agent_id.into(),
                client_id: assignment.client_id.clone(),
            },
        );
        Ok(())
    }

    /// Returns whether an active direct assignment belongs to the authenticated
    /// ingress agent. This lets a queued assignment be acknowledged after the
    /// requester receives it on a later control-plane turn.
    #[cfg(feature = "gateway")]
    fn direct_assignment_owned_by(&self, agent_id: &str, dispatch_id: &str) -> bool {
        self.direct_assignments
            .lock()
            .ok()
            .and_then(|assignments| assignments.get(dispatch_id).cloned())
            .is_some_and(|lease| lease.agent_id == agent_id)
    }

    /// Releases an active direct assignment and returns whether it owned the
    /// supplied dispatch identifier.
    fn release_direct_assignment(&self, dispatch_id: &str) -> bool {
        let removed = self
            .direct_assignments
            .lock()
            .ok()
            .and_then(|mut assignments| assignments.remove(dispatch_id));
        if removed.is_some() {
            if let Some(router) = &self.router {
                let _ = router.direct_tunnel_closed(dispatch_id);
            }
            true
        } else {
            false
        }
    }

    /// Rejects the retired agent-owned TURN allocation handshake.
    ///
    /// TURN credentials are now assignment material delivered to the dialing
    /// agent. A relay never dials an agent, so there is no peer offer to
    /// defer or forward through the gateway.
    pub fn direct_turn_relay_ready(
        &self,
        agent_id: &str,
        dispatch_id: &str,
        relay_endpoint: crate::direct::DirectPeerEndpoint,
    ) -> Result<(), RelayError> {
        let _ = (agent_id, dispatch_id, relay_endpoint);
        Err(RelayError::new(
            RelayErrorCode::CapabilityDenied,
            "agent-owned TURN relay allocation is retired; agents dial the relay listener",
        ))
    }

    fn release_direct_assignments_for_peer(&self, scope: &RelayScope, peer_id: &str) {
        let dispatches = self
            .direct_assignments
            .lock()
            .ok()
            .map(|assignments| {
                assignments
                    .iter()
                    .filter(|(_, lease)| {
                        &lease.scope == scope
                            && (lease.agent_id == peer_id || lease.client_id == peer_id)
                    })
                    .map(|(dispatch_id, _)| dispatch_id.clone())
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        for dispatch_id in dispatches {
            let _ = self.release_direct_assignment(&dispatch_id);
        }
    }

    /// Validates a first `hello` frame and returns handshake state.
    pub fn begin_handshake(&self, message: RelayMessage) -> Result<HelloState, RelayError> {
        match message {
            RelayMessage::Hello {
                client_kind,
                capabilities,
            } if capabilities.valid_for(client_kind) => Ok(HelloState {
                client_kind,
                capabilities,
            }),
            RelayMessage::Hello { .. } => Err(RelayError::new(
                RelayErrorCode::CapabilityDenied,
                "hello capabilities do not match client kind",
            )),
            _ => Err(RelayError::new(
                RelayErrorCode::InvalidMessage,
                "hello must be the first gateway frame",
            )),
        }
    }

    /// Verifies an enrollment JWT, checks WSS origin policy, and creates live-client state.
    pub fn enroll(
        &self,
        hello: &HelloState,
        request: EnrollmentRequest<'_>,
    ) -> Result<EnrollmentAccepted, RelayError> {
        self.enroll_inner(hello, request, None)
    }

    fn enroll_inner(
        &self,
        hello: &HelloState,
        request: EnrollmentRequest<'_>,
        connection_id: Option<u64>,
    ) -> Result<EnrollmentAccepted, RelayError> {
        let claims = self.enrollment_verifier.verify(request.enrollment_jwt)?;
        self.validate_claims(&claims, hello, request.now_ms / 1000)?;
        let scope = RelayScope::new(claims.tenant_id.clone(), claims.test_run_id.clone());
        let policy = self.policies.policy(&scope).ok_or_else(|| {
            RelayError::new(
                RelayErrorCode::PolicyDenied,
                "no relay policy exists for enrollment scope",
            )
        })?;
        if !policy.allowed_origins.contains(request.origin) {
            return Err(RelayError::new(
                RelayErrorCode::PolicyDenied,
                "WSS origin is not allowed",
            ));
        }
        let expires_at_ms = request.now_ms.saturating_add(self.config.session_ttl_ms);
        let gateway_session = self.session_issuer.issue(&GatewaySessionClaims {
            issuer: self.config.enrollment_issuer.clone(),
            audience: self.config.enrollment_audience.clone(),
            expires_at_ms,
            scope: scope.clone(),
            client_id: claims.client_id.clone(),
        })?;
        let enrollment = ClientEnrollment {
            scope: scope.clone(),
            client_id: claims.client_id.clone(),
            client_kind: claims.client_kind,
            capabilities: claims.capabilities.clone(),
            consent: request.consent,
            capacity: request.capacity,
            egress: self.egress_enricher.enrich(request.source_ip),
        };
        let status = match connection_id {
            Some(connection_id) => {
                self.registry
                    .enroll_connection(enrollment, request.now_ms, connection_id)?
            }
            None => self.registry.enroll(enrollment, request.now_ms)?,
        };
        Ok(EnrollmentAccepted {
            gateway_session,
            expires_at_ms,
            scope,
            status,
        })
    }

    /// Records a heartbeat from a client in its verified scope.
    pub fn heartbeat(
        &self,
        scope: &RelayScope,
        client_id: &str,
        now_ms: u64,
    ) -> Result<(), RelayError> {
        self.registry.heartbeat(scope, client_id, now_ms)
    }
    /// Updates web-client visibility and drains hidden clients.
    pub fn visibility(
        &self,
        scope: &RelayScope,
        client_id: &str,
        visible: bool,
        now_ms: u64,
    ) -> Result<(), RelayError> {
        self.registry
            .set_visibility(scope, client_id, visible, now_ms)
    }
    /// Removes a client after its WSS connection ends.
    pub fn disconnect(
        &self,
        scope: &RelayScope,
        client_id: &str,
        now_ms: u64,
    ) -> Result<(), RelayError> {
        self.registry.disconnect(scope, client_id, now_ms)?;
        self.data_plane.unregister(scope, client_id);
        self.release_direct_assignments_for_peer(scope, client_id);
        Ok(())
    }
    #[cfg(feature = "gateway")]
    fn next_connection_id(&self) -> u64 {
        self.connection_sequence.fetch_add(1, Ordering::Relaxed)
    }
    #[cfg(feature = "gateway")]
    fn disconnect_connection(
        &self,
        scope: &RelayScope,
        client_id: &str,
        connection_id: u64,
        now_ms: u64,
    ) -> Result<(), RelayError> {
        self.data_plane
            .unregister_connection(scope, client_id, connection_id);
        let _ = self
            .registry
            .disconnect_connection(scope, client_id, connection_id, now_ms)?;
        self.release_direct_assignments_for_peer(scope, client_id);
        Ok(())
    }
    /// Removes a client after explicit local stop.
    pub fn local_stop(
        &self,
        scope: &RelayScope,
        client_id: &str,
        now_ms: u64,
    ) -> Result<(), RelayError> {
        self.registry.local_stop(scope, client_id, now_ms)?;
        self.data_plane.unregister(scope, client_id);
        self.release_direct_assignments_for_peer(scope, client_id);
        Ok(())
    }
    /// Expires stale heartbeat records.
    pub fn expire_heartbeats(&self, now_ms: u64) -> Vec<(RelayScope, String)> {
        let expired = self
            .registry
            .expire_heartbeats(now_ms, self.config.heartbeat_ttl_ms);
        for (scope, client_id) in &expired {
            self.data_plane.unregister(scope, client_id);
            self.release_direct_assignments_for_peer(scope, client_id);
        }
        expired
    }
    /// Lists clients only in the requested tenant/test-run scope.
    pub fn list_clients(&self, scope: &RelayScope) -> Vec<ClientStatus> {
        self.registry.list(scope)
    }
    /// Revokes a client only in the requested tenant/test-run scope.
    pub fn revoke_client(
        &self,
        scope: &RelayScope,
        client_id: &str,
        now_ms: u64,
    ) -> Result<(), RelayError> {
        self.registry.revoke(scope, client_id, now_ms)?;
        self.data_plane.unregister(scope, client_id);
        self.release_direct_assignments_for_peer(scope, client_id);
        Ok(())
    }
    /// Returns the live registry for host-side status and selection APIs.
    pub fn registry(&self) -> &LiveClientRegistry {
        &self.registry
    }
    /// Returns the gateway data plane used to attach active relay-client transports.
    pub fn data_plane(&self) -> &Arc<GatewayDataPlane> {
        &self.data_plane
    }

    #[cfg(feature = "gateway")]
    fn admit_wss_connection(
        &self,
        source_ip: std::net::IpAddr,
        now_ms: u64,
    ) -> Result<(), RelayError> {
        let mut attempts = self.wss_connection_attempts.lock().map_err(|_| {
            RelayError::new(
                RelayErrorCode::ClientUnavailable,
                "gateway WSS rate-limit state is unavailable",
            )
        })?;
        let window_start = now_ms.saturating_sub(self.config.wss_connection_window_ms);
        let source_attempts = attempts.entry(source_ip).or_default();
        while source_attempts
            .front()
            .is_some_and(|attempt| *attempt <= window_start)
        {
            source_attempts.pop_front();
        }
        if source_attempts.len()
            >= usize::try_from(self.config.max_wss_connections_per_source).unwrap_or(usize::MAX)
        {
            return Err(RelayError::new(
                RelayErrorCode::QuotaExceeded,
                "WSS connection rate limit exceeded for source address",
            ));
        }
        source_attempts.push_back(now_ms);
        Ok(())
    }

    fn validate_claims(
        &self,
        claims: &EnrollmentClaims,
        hello: &HelloState,
        now_seconds: u64,
    ) -> Result<(), RelayError> {
        let scope = RelayScope::new(claims.tenant_id.clone(), claims.test_run_id.clone());
        claims.validate(
            &EnrollmentValidation {
                issuer: self.config.enrollment_issuer.clone(),
                audience: self.config.enrollment_audience.clone(),
                now_unix_seconds: i64::try_from(now_seconds).map_err(|_| {
                    RelayError::new(RelayErrorCode::InvalidToken, "clock out of range")
                })?,
            },
            &scope.tenant_id,
            scope.test_run_id.as_deref(),
        )?;
        if claims.client_kind != hello.client_kind || claims.capabilities != hello.capabilities {
            return Err(RelayError::new(
                RelayErrorCode::CapabilityDenied,
                "hello does not match enrollment claims",
            ));
        }
        Ok(())
    }
}

#[cfg(feature = "gateway")]
pub mod wss {
    //! Axum WebSocket endpoint implementation, enabled by the `gateway` feature.
    use super::{DirectAssignmentResult, EnrollmentRequest, Gateway, GATEWAY_WSS_PATH};
    use crate::protocol::{
        RawTcpOperation, RelayMessage, StreamDirection, WebSocketFrame, DEFAULT_MAX_FRAME_BYTES,
        MAX_UDP_DATAGRAM_BYTES,
    };
    use crate::proxy::{
        ByteStream, ByteStreamOutboundTransport, DatagramOutboundTransport, DatagramSocket,
        OutboundRequest, OutboundResponse, RelayClientTransport, WebSocketStream,
    };
    use crate::registry::ConsentStatus;
    use crate::routing::{DispatchRequest, RelayOperation};
    use axum::{
        extract::{
            ws::{Message, WebSocket, WebSocketUpgrade},
            ConnectInfo, State,
        },
        http::{header::ORIGIN, HeaderMap},
        response::Response,
        routing::any,
        Router,
    };
    use base64::{engine::general_purpose::STANDARD, Engine};
    use futures_util::{Sink, SinkExt, Stream, StreamExt};
    use std::collections::HashMap;
    use std::sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc, Mutex,
    };
    use std::time::Duration;
    use tokio::sync::mpsc::{unbounded_channel, UnboundedSender};

    struct PendingResponse {
        sender: mpsc::Sender<Result<OutboundResponse, crate::RelayError>>,
        metadata: Option<(u16, Vec<(String, String)>)>,
        body: Vec<u8>,
    }

    type ResultSender<T> = mpsc::Sender<Result<T, crate::RelayError>>;
    type PendingOpen = Arc<Mutex<HashMap<String, ResultSender<()>>>>;
    type PendingTcpReads = Arc<Mutex<HashMap<String, ResultSender<Vec<u8>>>>>;
    type PendingUdpReads = Arc<Mutex<HashMap<String, ResultSender<Vec<u8>>>>>;
    /// A bounded per-association receive queue.  UDP may be bursty (especially
    /// HTTP/3), so a count-only limit is insufficient: a peer could otherwise
    /// retain many maximum-sized datagrams while the SOCKS side is briefly
    /// stalled.
    #[derive(Default)]
    struct UdpReceiveQueue {
        datagrams: std::collections::VecDeque<Vec<u8>>,
        buffered_bytes: usize,
    }
    const MAX_UDP_QUEUED_DATAGRAMS: usize = 256;
    const MAX_UDP_QUEUED_BYTES: usize = 4 * 1024 * 1024;
    const MAX_PENDING_BROWSER_CONTROL_REQUESTS: usize = 256;
    impl UdpReceiveQueue {
        fn push(&mut self, bytes: Vec<u8>) -> Result<(), crate::RelayError> {
            let next_bytes = self.buffered_bytes.saturating_add(bytes.len());
            if self.datagrams.len() >= MAX_UDP_QUEUED_DATAGRAMS {
                return Err(crate::RelayError::new(
                    crate::RelayErrorCode::QuotaExceeded,
                    "UDP receive queue has too many datagrams",
                ));
            }
            if next_bytes > MAX_UDP_QUEUED_BYTES {
                return Err(crate::RelayError::new(
                    crate::RelayErrorCode::QuotaExceeded,
                    "UDP receive queue exceeds its byte budget",
                ));
            }
            self.buffered_bytes = next_bytes;
            self.datagrams.push_back(bytes);
            Ok(())
        }

        fn pop_front(&mut self) -> Option<Vec<u8>> {
            let bytes = self.datagrams.pop_front()?;
            self.buffered_bytes = self.buffered_bytes.saturating_sub(bytes.len());
            Some(bytes)
        }
    }
    type QueuedUdpDatagrams = Arc<Mutex<HashMap<String, UdpReceiveQueue>>>;
    type PendingWebSocketReads = Arc<Mutex<HashMap<String, ResultSender<Option<WebSocketFrame>>>>>;

    /// Native iOS Packet Tunnel commands can be delayed while the extension is scheduled after
    /// an otherwise healthy WSS heartbeat. Give target-open operations a bounded, configurable
    /// window rather than rejecting them at the old 30-second boundary.
    fn native_open_timeout() -> Duration {
        let seconds = std::env::var("RELAY_NATIVE_OPEN_TIMEOUT_SECS")
            .ok()
            .and_then(|value| value.parse::<u64>().ok())
            .unwrap_or(120)
            .clamp(30, 300);
        Duration::from_secs(seconds)
    }

    /// Synchronous gateway data-plane adapter backed by one active WSS client session.
    struct WssClientTransport {
        log_trace: product_os_log_trace::LogTrace,
        outbound: UnboundedSender<RelayMessage>,
        router: Option<Arc<crate::routing::RelayRouter>>,
        pending: Mutex<HashMap<String, PendingResponse>>,
        browser_control_pending: Arc<Mutex<HashMap<String, mpsc::Sender<RelayMessage>>>>,
        browser_view_subscribers:
            Arc<Mutex<HashMap<String, std::sync::mpsc::SyncSender<RelayMessage>>>>,
        tcp_open: PendingOpen,
        tcp_reads: PendingTcpReads,
        udp_open: PendingOpen,
        udp_reads: PendingUdpReads,
        udp_datagrams: QueuedUdpDatagrams,
        websocket_open: PendingOpen,
        websocket_reads: PendingWebSocketReads,
        websocket_request_sequences: Arc<Mutex<HashMap<String, u64>>>,
        websocket_response_sequences: Arc<Mutex<HashMap<String, u64>>>,
    }
    struct WssByteStream {
        log_trace: product_os_log_trace::LogTrace,
        outbound: UnboundedSender<RelayMessage>,
        router: Option<Arc<crate::routing::RelayRouter>>,
        dispatch_id: String,
        reads: PendingTcpReads,
        sequence: u64,
    }
    struct WssWebSocketStream {
        outbound: UnboundedSender<RelayMessage>,
        router: Option<Arc<crate::routing::RelayRouter>>,
        dispatch_id: String,
        reads: PendingWebSocketReads,
        sequences: Arc<Mutex<HashMap<String, u64>>>,
        response_sequences: Arc<Mutex<HashMap<String, u64>>>,
        terminal: bool,
    }
    struct WssDatagramSocket {
        outbound: UnboundedSender<RelayMessage>,
        dispatch_id: String,
        reads: PendingUdpReads,
        datagrams: QueuedUdpDatagrams,
        closed: Arc<AtomicBool>,
        // Datagram associations may be driven by a background worker.  Keep the wire sequence
        // shared across clones so a second packet cannot accidentally restart at zero.
        request_sequence: Arc<Mutex<u64>>,
    }
    impl DatagramSocket for WssDatagramSocket {
        fn send(&mut self, bytes: &[u8]) -> Result<(), crate::RelayError> {
            if self.closed.load(Ordering::Acquire) {
                return Err(crate::RelayError::new(
                    crate::RelayErrorCode::ClientUnavailable,
                    "UDP association is closed",
                ));
            }
            if bytes.len() > MAX_UDP_DATAGRAM_BYTES {
                return Err(crate::RelayError::new(
                    crate::RelayErrorCode::FrameTooLarge,
                    "UDP datagram exceeds maximum payload",
                ));
            }
            let sequence = {
                let mut next = self.request_sequence.lock().map_err(|_| {
                    crate::RelayError::new(
                        crate::RelayErrorCode::ClientUnavailable,
                        "WSS UDP sequence lock poisoned",
                    )
                })?;
                let sequence = *next;
                *next = next.saturating_add(1);
                sequence
            };
            self.outbound
                .send(RelayMessage::UdpDatagram {
                    dispatch_id: self.dispatch_id.clone(),
                    direction: StreamDirection::Request,
                    sequence,
                    data_base64: STANDARD.encode(bytes),
                })
                .map_err(|_| {
                    crate::RelayError::new(
                        crate::RelayErrorCode::ClientUnavailable,
                        "relay client WSS session is closed",
                    )
                })?;
            Ok(())
        }
        fn receive(&mut self, maximum: usize) -> Result<Vec<u8>, crate::RelayError> {
            if self.closed.load(Ordering::Acquire) {
                return Err(crate::RelayError::new(
                    crate::RelayErrorCode::ClientUnavailable,
                    "UDP association is closed",
                ));
            }
            let queued = {
                self.datagrams
                    .lock()
                    .map_err(|_| {
                        crate::RelayError::new(
                            crate::RelayErrorCode::ClientUnavailable,
                            "WSS UDP queue lock poisoned",
                        )
                    })?
                    .get_mut(&self.dispatch_id)
                    .and_then(UdpReceiveQueue::pop_front)
            };
            if let Some(bytes) = queued {
                return Ok(bytes.into_iter().take(maximum).collect());
            }
            let (sender, receiver) = mpsc::channel();
            let previous = self
                .reads
                .lock()
                .map_err(|_| {
                    crate::RelayError::new(
                        crate::RelayErrorCode::ClientUnavailable,
                        "WSS UDP-read lock poisoned",
                    )
                })?
                .insert(self.dispatch_id.clone(), sender);
            if previous.is_some() {
                return Err(crate::RelayError::new(
                    crate::RelayErrorCode::StreamError,
                    "UDP dispatch already has a pending receive",
                ));
            }
            // A response can arrive between the first queue check and installing the waiter.
            // Recheck after registration; subsequent responses observe the waiter and wake it.
            let queued = {
                self.datagrams
                    .lock()
                    .map_err(|_| {
                        crate::RelayError::new(
                            crate::RelayErrorCode::ClientUnavailable,
                            "WSS UDP queue lock poisoned",
                        )
                    })?
                    .get_mut(&self.dispatch_id)
                    .and_then(UdpReceiveQueue::pop_front)
            };
            if let Some(bytes) = queued {
                if let Ok(mut reads) = self.reads.lock() {
                    reads.remove(&self.dispatch_id);
                }
                return Ok(bytes.into_iter().take(maximum).collect());
            }
            match receiver.recv_timeout(Duration::from_secs(30)) {
                Ok(result) => result.map(|bytes| bytes.into_iter().take(maximum).collect()),
                Err(_) => {
                    if let Ok(mut reads) = self.reads.lock() {
                        reads.remove(&self.dispatch_id);
                    }
                    Err(crate::RelayError::new(
                        crate::RelayErrorCode::Timeout,
                        "relay UDP receive timed out",
                    ))
                }
            }
        }
        fn try_clone(&self) -> Result<Box<dyn DatagramSocket>, crate::RelayError> {
            Ok(Box::new(Self {
                outbound: self.outbound.clone(),
                dispatch_id: self.dispatch_id.clone(),
                reads: Arc::clone(&self.reads),
                datagrams: Arc::clone(&self.datagrams),
                closed: Arc::clone(&self.closed),
                request_sequence: Arc::clone(&self.request_sequence),
            }))
        }
        fn close(&mut self) -> Result<(), crate::RelayError> {
            if self.closed.swap(true, Ordering::AcqRel) {
                return Ok(());
            }
            if let Ok(mut reads) = self.reads.lock() {
                if let Some(sender) = reads.remove(&self.dispatch_id) {
                    let _ = sender.send(Err(crate::RelayError::new(
                        crate::RelayErrorCode::ClientUnavailable,
                        "UDP association closed",
                    )));
                }
            }
            if let Ok(mut datagrams) = self.datagrams.lock() {
                datagrams.remove(&self.dispatch_id);
            }
            self.outbound
                .send(RelayMessage::Cancel {
                    dispatch_id: self.dispatch_id.clone(),
                    reason: Some("UDP association closed".into()),
                })
                .map_err(|_| {
                    crate::RelayError::new(
                        crate::RelayErrorCode::ClientUnavailable,
                        "relay client WSS session is closed",
                    )
                })
        }
    }
    impl WssWebSocketStream {
        fn cleanup(&self) {
            if let Ok(mut reads) = self.reads.lock() {
                reads.remove(&self.dispatch_id);
            }
            if let Ok(mut sequences) = self.sequences.lock() {
                sequences.remove(&self.dispatch_id);
            }
            if let Ok(mut sequences) = self.response_sequences.lock() {
                sequences.remove(&self.dispatch_id);
            }
        }
    }
    impl WebSocketStream for WssWebSocketStream {
        fn send(&mut self, mut frame: WebSocketFrame) -> Result<(), crate::RelayError> {
            if self.terminal {
                return Err(crate::RelayError::new(
                    crate::RelayErrorCode::StreamError,
                    "WebSocket is closed",
                ));
            }
            frame.dispatch_id = self.dispatch_id.clone();
            frame.validate(DEFAULT_MAX_FRAME_BYTES)?;
            let mut sequences = self.sequences.lock().map_err(|_| {
                crate::RelayError::new(
                    crate::RelayErrorCode::StreamError,
                    "WSS WebSocket sequence lock poisoned",
                )
            })?;
            let expected = sequences.get(&self.dispatch_id).copied().unwrap_or(0);
            if frame.sequence != expected {
                return Err(crate::RelayError::new(
                    crate::RelayErrorCode::StreamError,
                    "WebSocket request frame sequence is invalid",
                ));
            }
            if let Some(router) = &self.router {
                let payload = STANDARD.decode(&frame.payload_base64).map_err(|_| {
                    crate::RelayError::new(
                        crate::RelayErrorCode::StreamError,
                        "WebSocket request payload is not base64",
                    )
                })?;
                router.grant_credit(
                    &self.dispatch_id,
                    crate::protocol::StreamDirection::Request,
                    u64::try_from(payload.len()).unwrap_or(u64::MAX),
                    now_ms(),
                )?;
                router.push_chunk(
                    &self.dispatch_id,
                    crate::protocol::StreamDirection::Request,
                    frame.sequence,
                    payload,
                    now_ms(),
                )?;
                let _ = router
                    .pop_chunk(&self.dispatch_id, crate::protocol::StreamDirection::Request)?;
            }
            sequences.insert(self.dispatch_id.clone(), expected.saturating_add(1));
            self.terminal = frame.terminal;
            self.outbound
                .send(RelayMessage::WebSocketFrame { frame })
                .map_err(|_| {
                    crate::RelayError::new(
                        crate::RelayErrorCode::ClientUnavailable,
                        "relay client WSS session is closed",
                    )
                })
        }
        fn receive(&mut self) -> Result<Option<WebSocketFrame>, crate::RelayError> {
            if self.terminal {
                return Ok(None);
            }
            let (sender, receiver) = mpsc::channel();
            if let Some(router) = &self.router {
                router.grant_credit(
                    &self.dispatch_id,
                    crate::protocol::StreamDirection::Response,
                    u64::try_from(DEFAULT_MAX_FRAME_BYTES).unwrap_or(u64::MAX),
                    now_ms(),
                )?;
            }
            self.reads
                .lock()
                .map_err(|_| {
                    crate::RelayError::new(
                        crate::RelayErrorCode::ClientUnavailable,
                        "WSS WebSocket-read lock poisoned",
                    )
                })?
                .insert(self.dispatch_id.clone(), sender);
            let frame = match receiver.recv_timeout(Duration::from_secs(30)) {
                Ok(result) => result?,
                Err(_) => {
                    self.cleanup();
                    if let Some(router) = &self.router {
                        let _ = router.cancel(&self.dispatch_id);
                    }
                    return Err(crate::RelayError::new(
                        crate::RelayErrorCode::Timeout,
                        "relay WebSocket read timed out",
                    ));
                }
            };
            if frame.as_ref().is_some_and(|frame| frame.terminal) {
                self.terminal = true;
                self.cleanup();
            }
            Ok(frame)
        }
        fn try_clone(&self) -> Result<Box<dyn WebSocketStream>, crate::RelayError> {
            Ok(Box::new(Self {
                outbound: self.outbound.clone(),
                router: self.router.clone(),
                dispatch_id: self.dispatch_id.clone(),
                reads: Arc::clone(&self.reads),
                sequences: Arc::clone(&self.sequences),
                response_sequences: Arc::clone(&self.response_sequences),
                terminal: self.terminal,
            }))
        }
        fn close(&mut self, reason: Option<String>) -> Result<(), crate::RelayError> {
            if self.terminal {
                return Ok(());
            }
            self.terminal = true;
            self.cleanup();
            self.outbound
                .send(RelayMessage::Cancel {
                    dispatch_id: self.dispatch_id.clone(),
                    reason,
                })
                .map_err(|_| {
                    crate::RelayError::new(
                        crate::RelayErrorCode::ClientUnavailable,
                        "relay client WSS session is closed",
                    )
                })
        }
    }
    impl ByteStream for WssByteStream {
        fn write(&mut self, bytes: &[u8]) -> Result<(), crate::RelayError> {
            if let Some(router) = &self.router {
                router.raw_tcp(&self.dispatch_id, RawTcpOperation::Write)?;
                // Proxy-originated bytes are accounted for before they are admitted to the WSS
                // session. This prevents a connected client from bypassing byte quotas merely
                // because this direction is gateway-to-client.
                router.grant_credit(
                    &self.dispatch_id,
                    crate::protocol::StreamDirection::Request,
                    u64::try_from(bytes.len()).unwrap_or(u64::MAX),
                    now_ms(),
                )?;
                router.push_chunk(
                    &self.dispatch_id,
                    crate::protocol::StreamDirection::Request,
                    self.sequence,
                    bytes.to_vec(),
                    now_ms(),
                )?;
                let _ = router
                    .pop_chunk(&self.dispatch_id, crate::protocol::StreamDirection::Request)?;
            }
            self.outbound
                .send(RelayMessage::StreamChunk {
                    dispatch_id: self.dispatch_id.clone(),
                    direction: crate::protocol::StreamDirection::Request,
                    sequence: self.sequence,
                    data_base64: STANDARD.encode(bytes),
                })
                .map_err(|_| {
                    crate::RelayError::new(
                        crate::RelayErrorCode::ClientUnavailable,
                        "relay client WSS session is closed",
                    )
                })?;
            self.sequence = self.sequence.saturating_add(1);
            crate::diagnostics::emit(
                &self.log_trace,
                &crate::diagnostics::COMPLETED,
                "tcp_write",
                "queued",
                "Request bytes were queued for the relay session. Peer delivery is unconfirmed.",
                None,
                Some(bytes.len() as u64),
            );
            Ok(())
        }
        fn read(&mut self, _maximum: usize) -> Result<Vec<u8>, crate::RelayError> {
            crate::diagnostics::emit(
                &self.log_trace,
                &crate::diagnostics::OBSERVED,
                "tcp_read",
                "requested",
                "A bounded TCP response read was requested.",
                None,
                None,
            );
            if let Some(router) = &self.router {
                router.raw_tcp(&self.dispatch_id, RawTcpOperation::Read)?;
                router.grant_credit(
                    &self.dispatch_id,
                    crate::protocol::StreamDirection::Response,
                    u64::try_from(_maximum).unwrap_or(u64::MAX),
                    now_ms(),
                )?;
            }
            let (sender, receiver) = mpsc::channel();
            let previous = self
                .reads
                .lock()
                .map_err(|_| {
                    crate::RelayError::new(
                        crate::RelayErrorCode::ClientUnavailable,
                        "WSS TCP-read lock poisoned",
                    )
                })?
                .insert(self.dispatch_id.clone(), sender);
            if previous.is_some() {
                return Err(crate::RelayError::new(
                    crate::RelayErrorCode::StreamError,
                    "raw TCP dispatch already has a pending read",
                ));
            }
            self.outbound
                .send(RelayMessage::RawTcp {
                    dispatch_id: self.dispatch_id.clone(),
                    operation: RawTcpOperation::Read,
                })
                .map_err(|_| {
                    crate::RelayError::new(
                        crate::RelayErrorCode::ClientUnavailable,
                        "relay client WSS session is closed",
                    )
                })?;
            let result = match receiver.recv_timeout(Duration::from_secs(30)) {
                Ok(result) => result,
                Err(_) => {
                    if let Ok(mut reads) = self.reads.lock() {
                        reads.remove(&self.dispatch_id);
                    }
                    if let Some(router) = &self.router {
                        let _ = router.cancel(&self.dispatch_id);
                    }
                    return Err(crate::RelayError::new(
                        crate::RelayErrorCode::Timeout,
                        "relay TCP read timed out",
                    ));
                }
            };
            if result.is_err() {
                if let Ok(mut reads) = self.reads.lock() {
                    reads.remove(&self.dispatch_id);
                }
            }
            result
        }
        fn try_clone(&self) -> Result<Box<dyn ByteStream>, crate::RelayError> {
            Ok(Box::new(Self {
                log_trace: self.log_trace.clone(),
                outbound: self.outbound.clone(),
                router: self.router.clone(),
                dispatch_id: self.dispatch_id.clone(),
                reads: Arc::clone(&self.reads),
                sequence: self.sequence,
            }))
        }
        fn shutdown_write(&mut self) -> Result<(), crate::RelayError> {
            if let Some(router) = &self.router {
                router.raw_tcp(&self.dispatch_id, RawTcpOperation::HalfCloseWrite)?;
            }
            self.outbound
                .send(RelayMessage::RawTcp {
                    dispatch_id: self.dispatch_id.clone(),
                    operation: RawTcpOperation::HalfCloseWrite,
                })
                .map_err(|_| {
                    crate::RelayError::new(
                        crate::RelayErrorCode::ClientUnavailable,
                        "relay client WSS session is closed",
                    )
                })
        }
        fn close(&mut self) -> Result<(), crate::RelayError> {
            if let Some(router) = &self.router {
                router.raw_tcp(&self.dispatch_id, RawTcpOperation::Close)?;
                router.complete(&self.dispatch_id)?;
            }
            if let Ok(mut reads) = self.reads.lock() {
                reads.remove(&self.dispatch_id);
            }
            self.outbound
                .send(RelayMessage::RawTcp {
                    dispatch_id: self.dispatch_id.clone(),
                    operation: RawTcpOperation::Close,
                })
                .map_err(|_| {
                    crate::RelayError::new(
                        crate::RelayErrorCode::ClientUnavailable,
                        "relay client WSS session is closed",
                    )
                })
        }
    }
    impl WssClientTransport {
        /// Fails and removes every pending operation when the backing WSS session ends.
        fn fail_all(&self, error: crate::RelayError) {
            if let Ok(mut pending) = self.browser_control_pending.lock() {
                for (request_id, sender) in pending.drain() {
                    let _ = sender.send(RelayMessage::BrowserControlResponse {
                        request_id,
                        result_json: "{}".into(),
                        error: Some(error.message.clone()),
                    });
                }
            }
            if let Ok(mut subscribers) = self.browser_view_subscribers.lock() {
                subscribers.clear();
            }
            if let Ok(mut pending) = self.pending.lock() {
                for (_, response) in pending.drain() {
                    let _ = response.sender.send(Err(error.clone()));
                }
            }
            if let Ok(mut pending) = self.tcp_open.lock() {
                for (_, sender) in pending.drain() {
                    let _ = sender.send(Err(error.clone()));
                }
            }
            if let Ok(mut pending) = self.tcp_reads.lock() {
                for (_, sender) in pending.drain() {
                    let _ = sender.send(Err(error.clone()));
                }
            }
            if let Ok(mut pending) = self.udp_open.lock() {
                for (_, sender) in pending.drain() {
                    let _ = sender.send(Err(error.clone()));
                }
            }
            if let Ok(mut pending) = self.udp_reads.lock() {
                for (_, sender) in pending.drain() {
                    let _ = sender.send(Err(error.clone()));
                }
            }
            if let Ok(mut datagrams) = self.udp_datagrams.lock() {
                datagrams.clear();
            }
            if let Ok(mut pending) = self.websocket_open.lock() {
                for (_, sender) in pending.drain() {
                    let _ = sender.send(Err(error.clone()));
                }
            }
            if let Ok(mut pending) = self.websocket_reads.lock() {
                for (_, sender) in pending.drain() {
                    let _ = sender.send(Err(error.clone()));
                }
            }
            if let Ok(mut sequences) = self.websocket_request_sequences.lock() {
                sequences.clear();
            }
            if let Ok(mut sequences) = self.websocket_response_sequences.lock() {
                sequences.clear();
            }
        }
        fn fail(&self, dispatch_id: &str, error: crate::RelayError) {
            if let Ok(mut pending) = self.pending.lock() {
                if let Some(response) = pending.remove(dispatch_id) {
                    let _ = response.sender.send(Err(error.clone()));
                }
            }
            for pending in [&self.tcp_open, &self.udp_open, &self.websocket_open] {
                if let Ok(mut pending) = pending.lock() {
                    if let Some(sender) = pending.remove(dispatch_id) {
                        let _ = sender.send(Err(error.clone()));
                    }
                }
            }
            if let Ok(mut pending) = self.tcp_reads.lock() {
                if let Some(sender) = pending.remove(dispatch_id) {
                    let _ = sender.send(Err(error.clone()));
                }
            }
            if let Ok(mut pending) = self.udp_reads.lock() {
                if let Some(sender) = pending.remove(dispatch_id) {
                    let _ = sender.send(Err(error.clone()));
                }
            }
            if let Ok(mut datagrams) = self.udp_datagrams.lock() {
                datagrams.remove(dispatch_id);
            }
            if let Ok(mut pending) = self.websocket_reads.lock() {
                if let Some(sender) = pending.remove(dispatch_id) {
                    let _ = sender.send(Err(error));
                }
            }
            if let Ok(mut sequences) = self.websocket_request_sequences.lock() {
                sequences.remove(dispatch_id);
            }
            if let Ok(mut sequences) = self.websocket_response_sequences.lock() {
                sequences.remove(dispatch_id);
            }
        }
        fn metadata(&self, dispatch_id: String, status: u16, headers: Vec<(String, String)>) {
            if let Ok(mut pending) = self.pending.lock() {
                if let Some(response) = pending.get_mut(&dispatch_id) {
                    response.metadata = Some((status, headers));
                }
            }
        }
        fn chunk(&self, dispatch_id: &str, bytes: Vec<u8>) -> Result<(), crate::RelayError> {
            let mut pending = self.pending.lock().map_err(|_| {
                crate::RelayError::new(
                    crate::RelayErrorCode::ClientUnavailable,
                    "WSS pending-response lock poisoned",
                )
            })?;
            let response = pending.get_mut(dispatch_id).ok_or_else(|| {
                crate::RelayError::new(
                    crate::RelayErrorCode::InvalidMessage,
                    "response chunk has no pending dispatch",
                )
            })?;
            if response.metadata.is_none() {
                return Err(crate::RelayError::new(
                    crate::RelayErrorCode::StreamError,
                    "response bytes arrived before metadata",
                ));
            }
            let response_limit = self.router.as_ref().map_or(64 * 1024 * 1024, |router| {
                router.max_http_response_body_bytes()
            });
            if u64::try_from(response.body.len())
                .unwrap_or(u64::MAX)
                .saturating_add(u64::try_from(bytes.len()).unwrap_or(u64::MAX))
                > response_limit
            {
                return Err(crate::RelayError::new(
                    crate::RelayErrorCode::SizeLimitExceeded,
                    "HTTP response body exceeds configured relay limit",
                ));
            }
            response.body.extend_from_slice(&bytes);
            Ok(())
        }
        fn complete(&self, dispatch_id: &str) -> Result<(), crate::RelayError> {
            let mut pending = self.pending.lock().map_err(|_| {
                crate::RelayError::new(
                    crate::RelayErrorCode::ClientUnavailable,
                    "WSS pending-response lock poisoned",
                )
            })?;
            let response = pending.remove(dispatch_id).ok_or_else(|| {
                crate::RelayError::new(
                    crate::RelayErrorCode::InvalidMessage,
                    "completion has no pending dispatch",
                )
            })?;
            let (status, headers) = response.metadata.ok_or_else(|| {
                crate::RelayError::new(
                    crate::RelayErrorCode::StreamError,
                    "completion arrived before response metadata",
                )
            })?;
            let _ = response.sender.send(Ok(OutboundResponse {
                status,
                headers,
                body: response.body,
            }));
            Ok(())
        }
        fn tcp_opened(&self, dispatch_id: &str) {
            if let Ok(mut pending) = self.tcp_open.lock() {
                if let Some(sender) = pending.remove(dispatch_id) {
                    let _ = sender.send(Ok(()));
                }
            }
        }
        fn tcp_chunk(&self, dispatch_id: &str, bytes: Vec<u8>) -> Result<(), crate::RelayError> {
            let mut reads = self.tcp_reads.lock().map_err(|_| {
                crate::RelayError::new(
                    crate::RelayErrorCode::ClientUnavailable,
                    "WSS TCP-read lock poisoned",
                )
            })?;
            let sender = reads.remove(dispatch_id).ok_or_else(|| {
                crate::RelayError::new(
                    crate::RelayErrorCode::StreamError,
                    "raw TCP response has no pending read",
                )
            })?;
            let _ = sender.send(Ok(bytes));
            Ok(())
        }
        fn udp_opened(&self, dispatch_id: &str) {
            if let Ok(mut pending) = self.udp_open.lock() {
                if let Some(sender) = pending.remove(dispatch_id) {
                    let _ = sender.send(Ok(()));
                }
            }
        }
        fn udp_datagram(&self, dispatch_id: &str, bytes: Vec<u8>) -> Result<(), crate::RelayError> {
            let mut reads = self.udp_reads.lock().map_err(|_| {
                crate::RelayError::new(
                    crate::RelayErrorCode::ClientUnavailable,
                    "WSS UDP-read lock poisoned",
                )
            })?;
            if let Some(sender) = reads.remove(dispatch_id) {
                let _ = sender.send(Ok(bytes));
                return Ok(());
            }
            drop(reads);
            let mut datagrams = self.udp_datagrams.lock().map_err(|_| {
                crate::RelayError::new(
                    crate::RelayErrorCode::ClientUnavailable,
                    "WSS UDP queue lock poisoned",
                )
            })?;
            let queue = datagrams.entry(dispatch_id.into()).or_default();
            queue.push(bytes)
        }
        fn websocket_opened(&self, dispatch_id: &str, status: u16) {
            if let Ok(mut pending) = self.websocket_open.lock() {
                if let Some(sender) = pending.remove(dispatch_id) {
                    let _ = sender.send(if status == 101 {
                        Ok(())
                    } else {
                        Err(crate::RelayError::new(
                            crate::RelayErrorCode::StreamError,
                            "relay client rejected WebSocket handshake",
                        ))
                    });
                }
            }
        }
        fn websocket_frame(&self, frame: WebSocketFrame) -> Result<(), crate::RelayError> {
            frame.validate(DEFAULT_MAX_FRAME_BYTES)?;
            let mut sequences = self.websocket_response_sequences.lock().map_err(|_| {
                crate::RelayError::new(
                    crate::RelayErrorCode::StreamError,
                    "WSS WebSocket sequence lock poisoned",
                )
            })?;
            let expected = sequences.get(&frame.dispatch_id).copied().unwrap_or(0);
            if frame.sequence != expected {
                return Err(crate::RelayError::new(
                    crate::RelayErrorCode::StreamError,
                    "WebSocket response frame sequence is invalid",
                ));
            }
            sequences.insert(frame.dispatch_id.clone(), expected.saturating_add(1));
            drop(sequences);
            let mut reads = self.websocket_reads.lock().map_err(|_| {
                crate::RelayError::new(
                    crate::RelayErrorCode::ClientUnavailable,
                    "WSS WebSocket-read lock poisoned",
                )
            })?;
            let sender = reads.remove(&frame.dispatch_id).ok_or_else(|| {
                crate::RelayError::new(
                    crate::RelayErrorCode::StreamError,
                    "WebSocket frame has no pending receive",
                )
            })?;
            let _ = sender.send(Ok(Some(frame)));
            Ok(())
        }
        fn browser_control_response(&self, message: RelayMessage) -> Result<(), crate::RelayError> {
            let RelayMessage::BrowserControlResponse { request_id, .. } = &message else {
                return Err(crate::RelayError::new(
                    crate::RelayErrorCode::InvalidMessage,
                    "expected browser control response",
                ));
            };
            let sender = self
                .browser_control_pending
                .lock()
                .map_err(|_| {
                    crate::RelayError::new(
                        crate::RelayErrorCode::ClientUnavailable,
                        "browser control response map poisoned",
                    )
                })?
                .remove(request_id)
                .ok_or_else(|| {
                    crate::RelayError::new(
                        crate::RelayErrorCode::InvalidMessage,
                        "browser control response has no pending request",
                    )
                })?;
            let _ = sender.send(message);
            Ok(())
        }
        fn browser_view_event(&self, message: RelayMessage) -> Result<(), crate::RelayError> {
            let stream_id = match &message {
                RelayMessage::BrowserViewFrame { stream_id, .. }
                | RelayMessage::BrowserViewStatus { stream_id, .. } => stream_id.clone(),
                _ => {
                    return Err(crate::RelayError::new(
                        crate::RelayErrorCode::InvalidMessage,
                        "expected browser view frame or status",
                    ));
                }
            };
            let mut subscribers = self.browser_view_subscribers.lock().map_err(|_| {
                crate::RelayError::new(
                    crate::RelayErrorCode::ClientUnavailable,
                    "browser view subscription map poisoned",
                )
            })?;
            let sender = subscribers.get(&stream_id).ok_or_else(|| {
                crate::RelayError::new(
                    crate::RelayErrorCode::InvalidMessage,
                    "browser view event has no active subscription",
                )
            })?;
            let terminal = matches!(
                &message,
                RelayMessage::BrowserViewStatus {
                    retryable: false,
                    ..
                }
            );
            let result = sender.try_send(message);
            let disconnected =
                matches!(&result, Err(std::sync::mpsc::TrySendError::Disconnected(_)));
            let full = matches!(&result, Err(std::sync::mpsc::TrySendError::Full(_)));
            if (terminal && result.is_ok()) || disconnected || full {
                subscribers.remove(&stream_id);
            }
            drop(subscribers);
            if disconnected || full {
                let reason = if full {
                    "browser view subscriber backpressure"
                } else {
                    "browser view subscriber disconnected"
                };
                let _ = self.outbound.send(RelayMessage::BrowserViewCancel {
                    stream_id,
                    reason: Some(reason.into()),
                });
                return Ok(());
            }
            result.map_err(|error| {
                let message = match error {
                    std::sync::mpsc::TrySendError::Full(_) => {
                        "browser view subscriber is applying backpressure"
                    }
                    std::sync::mpsc::TrySendError::Disconnected(_) => {
                        "browser view subscriber disconnected"
                    }
                };
                crate::RelayError::new(crate::RelayErrorCode::QuotaExceeded, message)
            })
        }
    }
    impl RelayClientTransport for WssClientTransport {
        fn control(&self, message: RelayMessage) -> Result<(), crate::RelayError> {
            self.outbound.send(message).map_err(|_| {
                crate::RelayError::new(
                    crate::RelayErrorCode::ClientUnavailable,
                    "relay client WSS session is closed",
                )
            })
        }

        fn request_control(
            &self,
            message: RelayMessage,
        ) -> Result<std::sync::mpsc::Receiver<RelayMessage>, crate::RelayError> {
            let RelayMessage::BrowserControlRequest { request_id, .. } = &message else {
                return Err(crate::RelayError::new(
                    crate::RelayErrorCode::InvalidMessage,
                    "expected browser control request",
                ));
            };
            let request_id = request_id.clone();
            let (sender, receiver) = mpsc::channel();
            let mut pending = self.browser_control_pending.lock().map_err(|_| {
                crate::RelayError::new(
                    crate::RelayErrorCode::ClientUnavailable,
                    "browser control request map poisoned",
                )
            })?;
            if pending.len() >= MAX_PENDING_BROWSER_CONTROL_REQUESTS {
                return Err(crate::RelayError::new(
                    crate::RelayErrorCode::QuotaExceeded,
                    "relay browser control request capacity is full",
                ));
            }
            if pending.insert(request_id.clone(), sender).is_some() {
                return Err(crate::RelayError::new(
                    crate::RelayErrorCode::InvalidMessage,
                    "browser control request identifier is already pending",
                ));
            }
            drop(pending);
            if self.outbound.send(message).is_err() {
                self.browser_control_pending
                    .lock()
                    .ok()
                    .and_then(|mut pending| pending.remove(&request_id));
                return Err(crate::RelayError::new(
                    crate::RelayErrorCode::ClientUnavailable,
                    "relay client WSS session is closed",
                ));
            }
            Ok(receiver)
        }

        fn subscribe_browser_view(
            &self,
            message: RelayMessage,
        ) -> Result<mpsc::Receiver<RelayMessage>, crate::RelayError> {
            let RelayMessage::BrowserViewSubscribe { stream_id, .. } = &message else {
                return Err(crate::RelayError::new(
                    crate::RelayErrorCode::InvalidMessage,
                    "expected browser view subscription",
                ));
            };
            let stream_id = stream_id.clone();
            let (sender, receiver) = std::sync::mpsc::sync_channel(2);
            let mut subscribers = self.browser_view_subscribers.lock().map_err(|_| {
                crate::RelayError::new(
                    crate::RelayErrorCode::ClientUnavailable,
                    "browser view subscription map poisoned",
                )
            })?;
            if subscribers.len() >= MAX_PENDING_BROWSER_CONTROL_REQUESTS {
                return Err(crate::RelayError::new(
                    crate::RelayErrorCode::QuotaExceeded,
                    "relay browser view subscription capacity is full",
                ));
            }
            if subscribers.contains_key(&stream_id) {
                return Err(crate::RelayError::new(
                    crate::RelayErrorCode::InvalidMessage,
                    "browser view stream identifier is already active",
                ));
            }
            subscribers.insert(stream_id.clone(), sender);
            drop(subscribers);
            if self.outbound.send(message).is_err() {
                self.browser_view_subscribers
                    .lock()
                    .ok()
                    .and_then(|mut pending| pending.remove(&stream_id));
                return Err(crate::RelayError::new(
                    crate::RelayErrorCode::ClientUnavailable,
                    "relay client WSS session is closed",
                ));
            }
            Ok(receiver)
        }

        fn cancel_browser_view(&self, stream_id: &str) -> Result<(), crate::RelayError> {
            let removed = self
                .browser_view_subscribers
                .lock()
                .map_err(|_| {
                    crate::RelayError::new(
                        crate::RelayErrorCode::ClientUnavailable,
                        "browser view subscription map poisoned",
                    )
                })?
                .remove(stream_id)
                .is_some();
            if !removed {
                return Ok(());
            }
            self.outbound
                .send(RelayMessage::BrowserViewCancel {
                    stream_id: stream_id.to_owned(),
                    reason: Some("gateway subscriber disconnected".into()),
                })
                .map_err(|_| {
                    crate::RelayError::new(
                        crate::RelayErrorCode::ClientUnavailable,
                        "relay client WSS session is closed",
                    )
                })
        }

        fn browser_view_event(&self, message: RelayMessage) -> Result<(), crate::RelayError> {
            WssClientTransport::browser_view_event(self, message)
        }

        fn request(
            &self,
            assignment: &crate::routing::DispatchAssignment,
            request: OutboundRequest,
        ) -> Result<OutboundResponse, crate::RelayError> {
            let request_limit = self.router.as_ref().map_or(64 * 1024 * 1024, |router| {
                router.max_http_request_body_bytes()
            });
            if u64::try_from(request.body.len()).unwrap_or(u64::MAX) > request_limit {
                return Err(crate::RelayError::new(
                    crate::RelayErrorCode::SizeLimitExceeded,
                    "HTTP request body exceeds configured relay limit",
                ));
            }
            if let Some(router) = &self.router {
                // The synchronous transport collects one bounded response. Credit must cover the
                // configured response size: the old one-frame grant silently stopped at 1 MiB.
                router.grant_credit(
                    &assignment.dispatch_id,
                    crate::protocol::StreamDirection::Response,
                    router.max_http_response_body_bytes(),
                    now_ms(),
                )?;
            }
            let (sender, receiver) = mpsc::channel();
            self.pending
                .lock()
                .map_err(|_| {
                    crate::RelayError::new(
                        crate::RelayErrorCode::ClientUnavailable,
                        "WSS pending-response lock poisoned",
                    )
                })?
                .insert(
                    assignment.dispatch_id.clone(),
                    PendingResponse {
                        sender,
                        metadata: None,
                        body: Vec::new(),
                    },
                );
            const MAX_INLINE_REQUEST_BODY_BYTES: usize = 512 * 1024;
            let body_length = if request.body.len() > MAX_INLINE_REQUEST_BODY_BYTES {
                let body_length = u64::try_from(request.body.len()).unwrap_or(u64::MAX);
                for (sequence, chunk) in request
                    .body
                    .chunks(crate::protocol::MAX_HTTP_BODY_CHUNK_BYTES)
                    .enumerate()
                {
                    if self
                        .outbound
                        .send(RelayMessage::RequestBodyChunk {
                            dispatch_id: assignment.dispatch_id.clone(),
                            sequence: u64::try_from(sequence).unwrap_or(u64::MAX),
                            data_base64: STANDARD.encode(chunk),
                        })
                        .is_err()
                    {
                        self.fail(
                            &assignment.dispatch_id,
                            crate::RelayError::new(
                                crate::RelayErrorCode::ClientUnavailable,
                                "relay client WSS session is closed",
                            ),
                        );
                        return Err(crate::RelayError::new(
                            crate::RelayErrorCode::ClientUnavailable,
                            "relay client WSS session is closed",
                        ));
                    }
                }
                Some(body_length)
            } else {
                None
            };
            let command = RelayMessage::ExecuteRequest {
                dispatch_id: assignment.dispatch_id.clone(),
                relay_token: assignment.relay_token.clone(),
                method: request.method,
                target: request.target,
                headers: request.headers,
                body_base64: if body_length.is_some() {
                    String::new()
                } else {
                    STANDARD.encode(request.body)
                },
                body_length,
                websocket: request.websocket,
                deadline_ms: now_ms().saturating_add(30_000),
            };
            if self.outbound.send(command).is_err() {
                self.fail(
                    &assignment.dispatch_id,
                    crate::RelayError::new(
                        crate::RelayErrorCode::ClientUnavailable,
                        "relay client WSS session is closed",
                    ),
                );
            }
            match receiver.recv_timeout(Duration::from_secs(30)) {
                Ok(result) => {
                    // `RelayMessage::Complete` resolves the waiting response through
                    // `WssClientTransport::complete`, but that path deliberately does not
                    // own the router. Release the selected participant here once the caller
                    // has received the terminal response; otherwise a capacity-one mobile
                    // relay remains permanently in flight after its first HTTP request.
                    if result.is_ok() {
                        if let Some(router) = &self.router {
                            let _ = router.complete(&assignment.dispatch_id);
                        }
                    }
                    result
                }
                Err(_) => {
                    self.fail(
                        &assignment.dispatch_id,
                        crate::RelayError::new(
                            crate::RelayErrorCode::Timeout,
                            "relay client response timed out",
                        ),
                    );
                    if let Some(router) = &self.router {
                        let _ = router.cancel(&assignment.dispatch_id);
                    }
                    Err(crate::RelayError::new(
                        crate::RelayErrorCode::Timeout,
                        "relay client response timed out",
                    ))
                }
            }
        }
        fn stream(
            &self,
            assignment: &crate::routing::DispatchAssignment,
            authority: &str,
        ) -> Result<Box<dyn ByteStream>, crate::RelayError> {
            if let Some(router) = &self.router {
                router.raw_tcp(&assignment.dispatch_id, RawTcpOperation::Open)?;
            }
            let (sender, receiver) = mpsc::channel();
            let previous = self
                .tcp_open
                .lock()
                .map_err(|_| {
                    crate::RelayError::new(
                        crate::RelayErrorCode::ClientUnavailable,
                        "WSS TCP-open lock poisoned",
                    )
                })?
                .insert(assignment.dispatch_id.clone(), sender);
            if previous.is_some() {
                return Err(crate::RelayError::new(
                    crate::RelayErrorCode::StreamError,
                    "raw TCP dispatch is already opening",
                ));
            }
            let open_timeout = native_open_timeout();
            self.outbound
                .send(RelayMessage::OpenTcp {
                    dispatch_id: assignment.dispatch_id.clone(),
                    relay_token: assignment.relay_token.clone(),
                    authority: authority.into(),
                    deadline_ms: now_ms().saturating_add(
                        u64::try_from(open_timeout.as_millis()).unwrap_or(u64::MAX),
                    ),
                })
                .map_err(|_| {
                    crate::RelayError::new(
                        crate::RelayErrorCode::ClientUnavailable,
                        "relay client WSS session is closed",
                    )
                })?;
            crate::diagnostics::emit(
                &self.log_trace,
                &crate::diagnostics::OBSERVED,
                "tcp_open",
                "queued",
                "A TCP open was queued for the participant. The target has not confirmed it.",
                None,
                None,
            );
            let opened = match receiver.recv_timeout(open_timeout) {
                Ok(result) => result,
                Err(_) => Err(crate::RelayError::new(
                    crate::RelayErrorCode::Timeout,
                    "relay TCP open timed out",
                )),
            };
            if opened.is_err() {
                if let Ok(mut pending) = self.tcp_open.lock() {
                    pending.remove(&assignment.dispatch_id);
                }
                if let Some(router) = &self.router {
                    let _ = router.cancel(&assignment.dispatch_id);
                }
            }
            opened?;
            Ok(Box::new(WssByteStream {
                log_trace: self.log_trace.clone(),
                outbound: self.outbound.clone(),
                router: self.router.clone(),
                dispatch_id: assignment.dispatch_id.clone(),
                reads: self.tcp_reads.clone(),
                sequence: 0,
            }))
        }
        fn datagram(
            &self,
            assignment: &crate::routing::DispatchAssignment,
            authority: &str,
        ) -> Result<Box<dyn DatagramSocket>, crate::RelayError> {
            let (sender, receiver) = mpsc::channel();
            let previous = self
                .udp_open
                .lock()
                .map_err(|_| {
                    crate::RelayError::new(
                        crate::RelayErrorCode::ClientUnavailable,
                        "WSS UDP-open lock poisoned",
                    )
                })?
                .insert(assignment.dispatch_id.clone(), sender);
            if previous.is_some() {
                return Err(crate::RelayError::new(
                    crate::RelayErrorCode::StreamError,
                    "UDP dispatch is already opening",
                ));
            }
            let open_timeout = native_open_timeout();
            self.outbound
                .send(RelayMessage::OpenUdp {
                    dispatch_id: assignment.dispatch_id.clone(),
                    relay_token: assignment.relay_token.clone(),
                    authority: authority.into(),
                    deadline_ms: now_ms().saturating_add(
                        u64::try_from(open_timeout.as_millis()).unwrap_or(u64::MAX),
                    ),
                })
                .map_err(|_| {
                    crate::RelayError::new(
                        crate::RelayErrorCode::ClientUnavailable,
                        "relay client WSS session is closed",
                    )
                })?;
            match receiver.recv_timeout(open_timeout) {
                Ok(result) => result?,
                Err(_) => {
                    return Err(crate::RelayError::new(
                        crate::RelayErrorCode::Timeout,
                        "relay UDP open timed out",
                    ))
                }
            };
            Ok(Box::new(WssDatagramSocket {
                outbound: self.outbound.clone(),
                dispatch_id: assignment.dispatch_id.clone(),
                reads: self.udp_reads.clone(),
                datagrams: self.udp_datagrams.clone(),
                closed: Arc::new(AtomicBool::new(false)),
                request_sequence: Arc::new(Mutex::new(0)),
            }))
        }
        fn websocket(
            &self,
            assignment: &crate::routing::DispatchAssignment,
            request: OutboundRequest,
        ) -> Result<Box<dyn WebSocketStream>, crate::RelayError> {
            if let Some(router) = &self.router {
                // Permit one bounded target frame immediately after the successful handshake;
                // subsequent receives replenish this allowance.
                router.grant_credit(
                    &assignment.dispatch_id,
                    crate::protocol::StreamDirection::Response,
                    u64::try_from(DEFAULT_MAX_FRAME_BYTES).unwrap_or(u64::MAX),
                    now_ms(),
                )?;
            }
            let (sender, receiver) = mpsc::channel();
            self.websocket_open
                .lock()
                .map_err(|_| {
                    crate::RelayError::new(
                        crate::RelayErrorCode::ClientUnavailable,
                        "WSS WebSocket-open lock poisoned",
                    )
                })?
                .insert(assignment.dispatch_id.clone(), sender);
            self.outbound
                .send(RelayMessage::ExecuteRequest {
                    dispatch_id: assignment.dispatch_id.clone(),
                    relay_token: assignment.relay_token.clone(),
                    method: request.method,
                    target: request.target,
                    headers: request.headers,
                    body_base64: STANDARD.encode(request.body),
                    body_length: None,
                    websocket: true,
                    deadline_ms: now_ms().saturating_add(30_000),
                })
                .map_err(|_| {
                    crate::RelayError::new(
                        crate::RelayErrorCode::ClientUnavailable,
                        "relay client WSS session is closed",
                    )
                })?;
            match receiver.recv_timeout(Duration::from_secs(30)) {
                Ok(result) => result?,
                Err(_) => {
                    if let Ok(mut pending) = self.websocket_open.lock() {
                        pending.remove(&assignment.dispatch_id);
                    }
                    if let Some(router) = &self.router {
                        let _ = router.cancel(&assignment.dispatch_id);
                    }
                    return Err(crate::RelayError::new(
                        crate::RelayErrorCode::Timeout,
                        "relay WebSocket handshake timed out",
                    ));
                }
            };
            Ok(Box::new(WssWebSocketStream {
                outbound: self.outbound.clone(),
                router: self.router.clone(),
                dispatch_id: assignment.dispatch_id.clone(),
                reads: self.websocket_reads.clone(),
                sequences: self.websocket_request_sequences.clone(),
                response_sequences: self.websocket_response_sequences.clone(),
                terminal: false,
            }))
        }
    }

    /// Builds the WSS-only router. The host application is responsible for TLS and serving it.
    pub fn router(gateway: Gateway) -> Router {
        Router::new()
            // `any` accepts HTTP/1.1 GET upgrades and RFC 8441 HTTP/2 extended CONNECT.
            .route(GATEWAY_WSS_PATH, any(upgrade))
            .with_state(gateway)
    }
    async fn upgrade(
        State(gateway): State<Gateway>,
        ConnectInfo(peer): ConnectInfo<std::net::SocketAddr>,
        headers: HeaderMap,
        socket: WebSocketUpgrade,
    ) -> Response {
        let origin = headers
            .get(ORIGIN)
            .and_then(|value| value.to_str().ok())
            .unwrap_or("")
            .to_owned();
        let source_ip = peer.ip();
        socket.on_upgrade(move |socket| serve(socket, gateway, origin, source_ip))
    }
    async fn serve(
        mut socket: WebSocket,
        gateway: Gateway,
        origin: String,
        source_ip: std::net::IpAddr,
    ) {
        crate::diagnostics::emit(
            &gateway.log_trace,
            &crate::diagnostics::OBSERVED,
            "wss_accept",
            "upgraded",
            "The WebSocket upgrade reached the gateway. Enrollment is still required.",
            None,
            None,
        );
        if let Err(error) = gateway.admit_wss_connection(source_ip, now_ms()) {
            crate::diagnostics::emit(
                &gateway.log_trace,
                &crate::diagnostics::REJECTED,
                "wss_admission",
                crate::diagnostics::reason(&error.code),
                "The gateway rejected the WSS admission. Check source limits and the configured window.",
                None,
                None,
            );
            let _ = send_error(&mut socket, error).await;
            return;
        }
        let hello = match receive(&mut socket)
            .await
            .and_then(|message| gateway.begin_handshake(message))
        {
            Ok(hello) => hello,
            Err(error) => {
                crate::diagnostics::emit(
                    &gateway.log_trace,
                    &crate::diagnostics::REJECTED,
                    "hello",
                    crate::diagnostics::reason(&error.code),
                    "The peer hello could not be accepted. Check the protocol version and frame shape.",
                    None,
                    None,
                );
                let _ = send_error(&mut socket, error).await;
                return;
            }
        };
        // Browser traffic commonly opens several independent TCP connections in parallel.
        // Keep this bounded and deployment-configurable; the native client performs target I/O
        // on per-stream workers, so one slow read no longer blocks the others.
        let client_capacity = std::env::var("RELAY_CLIENT_CAPACITY")
            .ok()
            .and_then(|value| value.parse::<u32>().ok())
            .filter(|value| *value > 0)
            .unwrap_or(6);
        let connection_id = gateway.next_connection_id();
        let enrolled = match receive(&mut socket).await {
            Ok(RelayMessage::Enroll { enrollment_jwt }) => gateway.enroll_inner(
                &hello,
                EnrollmentRequest {
                    enrollment_jwt: &enrollment_jwt,
                    origin: &origin,
                    source_ip,
                    consent: ConsentStatus::Granted,
                    capacity: client_capacity,
                    now_ms: now_ms(),
                },
                Some(connection_id),
            ),
            Ok(_) => Err(crate::RelayError::new(
                crate::RelayErrorCode::InvalidMessage,
                "enroll must follow hello",
            )),
            Err(error) => Err(error),
        };
        let accepted = match enrolled {
            Ok(accepted) => accepted,
            Err(error) => {
                crate::diagnostics::emit(
                    &gateway.log_trace,
                    &crate::diagnostics::REJECTED,
                    "enrollment",
                    crate::diagnostics::reason(&error.code),
                    "The enrollment was rejected. Check the token issuer, audience, expiry and origin policy.",
                    Some(connection_id),
                    None,
                );
                let _ = send_error(&mut socket, error).await;
                return;
            }
        };
        let scope = accepted.scope;
        let client_id = accepted.status.client_id.clone();
        let is_ingress_agent = hello.capabilities.agent_ingress;
        // This is deliberately metadata-only: it makes a live relay diagnosis
        // distinguish an active heartbeat connection from one that is actually
        // eligible to accept native TCP/UDP work, without logging tokens,
        // destinations or payloads.
        crate::diagnostics::emit(
            &gateway.log_trace,
            &crate::diagnostics::OBSERVED,
            "enrollment",
            "status_available",
            "The enrolled participant has a registry status. Transport registration is still pending.",
            Some(connection_id),
            None,
        );
        crate::diagnostics::emit(
            &gateway.log_trace,
            &crate::diagnostics::COMPLETED,
            "enrollment",
            "accepted",
            "Enrollment returned a gateway session. The acceptance frame has yet to be sent.",
            Some(connection_id),
            None,
        );
        let gateway_session = accepted.gateway_session.clone();
        let mut next_session_sequence = 0_u64;
        // These maps exist only for an authenticated ingress-agent session.  The agent is never
        // eligible as an egress: it has no native egress capabilities.  Keeping assignments
        // server-side prevents a browser from choosing an arbitrary relay-token/client pair.
        let mut ingress_assignments = HashMap::new();
        let mut ingress_streams: HashMap<String, Box<dyn ByteStream>> = HashMap::new();
        // A UDP association has a single worker which serialises send/receive pairs.  In
        // particular, the WSS reader must never wait in `DatagramSocket::receive`: that reader
        // is also responsible for accepting the phone's UdpDatagram response and heartbeats.
        // Bound ingress writes so a local high-rate UDP application cannot retain unbounded
        // datagrams while the phone's target socket applies back-pressure.
        let mut ingress_datagrams: HashMap<String, mpsc::SyncSender<Vec<u8>>> = HashMap::new();
        let accepted_frame = RelayMessage::EnrollmentAccepted {
            gateway_session: gateway_session.clone(),
            expires_at_ms: accepted.expires_at_ms,
        };
        if send(&mut socket, accepted_frame).await.is_err() {
            crate::diagnostics::emit(
                &gateway.log_trace,
                &crate::diagnostics::FAILED,
                "enrollment_write",
                "write_failed",
                "The enrollment acceptance frame could not be sent. The session cannot continue.",
                Some(connection_id),
                None,
            );
            return;
        }
        let (outbound_tx, mut outbound_rx) = unbounded_channel();
        // Split the authenticated socket so a congested payload write cannot prevent the reader
        // from receiving the mobile heartbeat or a terminal stream frame. Control messages have
        // priority over data-plane commands at the one and only WSS writer.
        let (mut socket_writer, mut socket_reader) = socket.split();
        let (control_tx, mut control_rx) = unbounded_channel::<RelayMessage>();
        let (writer_failure_tx, writer_failure_rx) = tokio::sync::oneshot::channel::<String>();
        let writer_trace = gateway.log_trace.clone();
        let writer_task = tokio::spawn(async move {
            let mut writer_failure_tx = Some(writer_failure_tx);
            loop {
                let Some(message) = (tokio::select! {
                    biased;
                    control = control_rx.recv() => control,
                    data = outbound_rx.recv() => data,
                }) else {
                    break;
                };
                let heartbeat_probe = matches!(&message, RelayMessage::GatewayHeartbeat { .. });
                let heartbeat_acknowledgement =
                    matches!(&message, RelayMessage::HeartbeatAck { .. });
                if matches!(&message, RelayMessage::OpenTcp { .. })
                {
                    crate::diagnostics::emit(
                        &writer_trace,
                        &crate::diagnostics::OBSERVED,
                        "tcp_open",
                        "forwarding",
                        "The gateway is forwarding a TCP open to the participant.",
                        Some(connection_id),
                        None,
                    );
                }
                // One unresponsive mobile peer must not leave its server-to-device stream stuck
                // forever. A WebSocket frame cannot be pre-empted mid-write, so bound it and
                // retire the whole session; the mobile watchdog then reconnects cleanly.
                let write = tokio::time::timeout(
                    std::time::Duration::from_secs(8),
                    send_to_sink(&mut socket_writer, message),
                )
                .await;
                match write {
                    Ok(Ok(())) if heartbeat_probe => {
                        crate::diagnostics::emit(
                            &writer_trace,
                            &crate::diagnostics::COMPLETED,
                            "heartbeat_probe",
                            "sink_sent",
                            "The heartbeat probe was sent to the local WebSocket sink. Peer acknowledgement is pending.",
                            Some(connection_id),
                            None,
                        );
                    }
                    Ok(Ok(())) if heartbeat_acknowledgement => {
                        crate::diagnostics::emit(
                            &writer_trace,
                            &crate::diagnostics::COMPLETED,
                            "heartbeat_ack",
                            "sink_sent",
                            "The heartbeat acknowledgement was sent to the local WebSocket sink.",
                            Some(connection_id),
                            None,
                        );
                    }
                    Ok(Ok(())) => {}
                    Ok(Err(())) => {
                        let _ = writer_failure_tx
                            .take()
                            .map(|sender| sender.send("WSS writer closed".into()));
                        break;
                    }
                    Err(_) => {
                        let _ = writer_failure_tx
                            .take()
                            .map(|sender| sender.send("WSS outbound write timed out".into()));
                        break;
                    }
                }
            }
        });
        // The reader must stop as soon as its paired writer cannot make progress. Otherwise a
        // half-open session can still accept phone heartbeats while silently dropping every
        // gateway-to-phone command and acknowledgement.
        let mut writer_failed = Box::pin(async move { writer_failure_rx.await.ok() });
        let queue_error = |error: crate::RelayError| {
            control_tx.send(RelayMessage::Error {
                dispatch_id: None,
                code: error.code,
                message: error.message,
            })
        };
        let transport = Arc::new(WssClientTransport {
            log_trace: gateway.log_trace.clone(),
            outbound: outbound_tx.clone(),
            router: gateway.router_engine().cloned(),
            pending: Mutex::new(HashMap::new()),
            browser_control_pending: Arc::new(Mutex::new(HashMap::new())),
            browser_view_subscribers: Arc::new(Mutex::new(HashMap::new())),
            tcp_open: Arc::new(Mutex::new(HashMap::new())),
            tcp_reads: Arc::new(Mutex::new(HashMap::new())),
            udp_open: Arc::new(Mutex::new(HashMap::new())),
            udp_reads: Arc::new(Mutex::new(HashMap::new())),
            udp_datagrams: Arc::new(Mutex::new(HashMap::new())),
            websocket_open: Arc::new(Mutex::new(HashMap::new())),
            websocket_reads: Arc::new(Mutex::new(HashMap::new())),
            websocket_request_sequences: Arc::new(Mutex::new(HashMap::new())),
            websocket_response_sequences: Arc::new(Mutex::new(HashMap::new())),
        });
        if gateway
            .data_plane()
            .register(
                scope.clone(),
                client_id.clone(),
                connection_id,
                transport.clone(),
            )
            .is_err()
        {
            crate::diagnostics::emit(
                &gateway.log_trace,
                &crate::diagnostics::FAILED,
                "transport_registration",
                "registration_failed",
                "The enrolled transport could not be registered. Check the data-plane registry.",
                Some(connection_id),
                None,
            );
            return;
        }
        crate::diagnostics::emit(
            &gateway.log_trace,
            &crate::diagnostics::COMPLETED,
            "transport_registration",
            "registered",
            "The transport was registered with the gateway data plane.",
            Some(connection_id),
            None,
        );
        // A leased participant becomes eligible only now: enrollment and its
        // replacement WSS control transport have both completed.  Deliver any
        // deferred grant to the still-connected ingress agent; no data ever
        // transits the gateway.
        for (record, direct) in
            gateway.resolve_queued_direct_assignments(&scope, &client_id, now_ms())
        {
            let dispatch_id = direct.assignment.dispatch_id.clone();
            if let Err(error) = gateway.data_plane().control_client(
                &scope,
                &record.agent_id,
                RelayMessage::DirectAssignment {
                    dispatch_id: direct.assignment.dispatch_id,
                    client_id: direct.assignment.client_id,
                    encoded_grant: direct.encoded_grant,
                    dial_role: direct.dial_role,
                    relay_endpoint_host: direct.relay_endpoint.host,
                    relay_endpoint_port: direct.relay_endpoint.port,
                    candidates: direct.candidates,
                    turn_credentials: direct.turn_credentials,
                },
            ) {
                crate::diagnostics::emit(
                    &gateway.log_trace,
                    &crate::diagnostics::FAILED,
                    "direct_assignment_delivery",
                    crate::diagnostics::reason(&error.code),
                    "Queued direct assignment delivery failed. The assignment may remain pending.",
                    Some(connection_id),
                    None,
                );
                gateway.queued_assignment_delivery_failed(record, &dispatch_id);
            } else if let Err(error) = gateway.queued_assignment_delivered(&dispatch_id) {
                crate::diagnostics::emit(
                    &gateway.log_trace,
                    &crate::diagnostics::FAILED,
                    "direct_assignment_ack",
                    crate::diagnostics::reason(&error.code),
                    "The queued assignment acknowledgement failed. Check the pending assignment store.",
                    Some(connection_id),
                    None,
                );
                gateway.release_direct_assignment(&dispatch_id);
            }
        }
        let mut gateway_heartbeat = tokio::time::interval(std::time::Duration::from_secs(20));
        gateway_heartbeat.tick().await;
        // Dispatch reservations consume a participant-capacity slot before a
        // target socket is opened. Sweep their startup/idle deadlines even
        // when the ingress peer has not disconnected; otherwise abandoned
        // browser flows can permanently exhaust a mock or mobile client.
        let mut route_timeout_sweep = tokio::time::interval(std::time::Duration::from_secs(1));
        route_timeout_sweep.tick().await;
        let mut pending_gateway_probe: Option<(u64, u64)> = None;
        loop {
            // A client may have a sustained stream-output queue while a target is downloading.
            // Always drain an already-arrived inbound control frame before sending another queued
            // payload command. In particular, a mobile heartbeat must never be starved behind
            // StreamChunk traffic: it is the liveness signal on which dispatch eligibility rests.
            // `biased` is intentional here; its branch order is the session control priority.
            let message = tokio::select! {
                biased;
                failure = &mut writer_failed => {
                    if failure.is_some() {
                        crate::diagnostics::emit(
                            &gateway.log_trace,
                            &crate::diagnostics::FAILED,
                            "wss_write",
                            "writer_failed",
                            "The WSS writer stopped before delivery was confirmed. The session is being closed.",
                            Some(connection_id),
                            None,
                        );
                    }
                    break;
                }
                incoming = receive(&mut socket_reader) => match incoming {
                    Ok(message) => message,
                    Err(error) => {
                        // Keep the peer-visible failure generic, but leave a bounded operational
                        // reason in the gateway log. This distinguishes a client-initiated
                        // WebSocket close from a TLS/socket loss after successful enrollment.
                        crate::diagnostics::emit(
                            &gateway.log_trace,
                            &crate::diagnostics::OBSERVED,
                            "wss_read",
                            crate::diagnostics::reason(&error.code),
                            "The WSS reader ended before the session completed. Check peer connectivity and frame validity.",
                            Some(connection_id),
                            None,
                        );
                        break;
                    }
                },
                _ = route_timeout_sweep.tick() => {
                    if let Some(router) = gateway.router_engine() {
                        for dispatch_id in router.expire_timeouts(now_ms()) {
                            // This session may own the browser-facing half of
                            // the expired reservation. Remove local handles
                            // and make the failure explicit rather than
                            // leaving the agent waiting on a dead assignment.
                            ingress_assignments.remove(&dispatch_id);
                            ingress_streams.remove(&dispatch_id);
                            ingress_datagrams.remove(&dispatch_id);
                            let _ = control_tx.send(RelayMessage::Error {
                                dispatch_id: Some(dispatch_id),
                                code: crate::RelayErrorCode::Timeout,
                                message: "relay dispatch timed out and was released".into(),
                            });
                        }
                    }
                    continue;
                },
                _ = gateway_heartbeat.tick() => {
                    let sent_at_ms = now_ms();
                    if let Some((_, sent_at)) = pending_gateway_probe {
                        if sent_at_ms.saturating_sub(sent_at) > 45_000 {
                            crate::diagnostics::emit(
                                &gateway.log_trace,
                                &crate::diagnostics::TIMED_OUT,
                                "heartbeat",
                                "ack_timeout",
                                "The participant did not acknowledge within the heartbeat window. The session is being retired.",
                                Some(connection_id),
                                None,
                            );
                            break;
                        }
                        // Do not overwrite the timestamp of an outstanding probe. Doing so
                        // would postpone timeout detection forever on a half-open connection.
                        continue;
                    }
                    let nonce = sent_at_ms;
                    if control_tx.send(RelayMessage::GatewayHeartbeat { nonce, sent_at_ms }).is_err() {
                        break;
                    }
                    pending_gateway_probe = Some((nonce, sent_at_ms));
                    crate::diagnostics::emit(
                        &gateway.log_trace,
                        &crate::diagnostics::OBSERVED,
                        "heartbeat_probe",
                        "queued",
                        "The gateway queued a heartbeat probe. Delivery is pending.",
                        Some(connection_id),
                        None,
                    );
                    continue;
                }
            };
            let message = match message {
                RelayMessage::Session {
                    gateway_session: presented_session,
                    sequence,
                    message,
                } if presented_session == gateway_session && sequence == next_session_sequence => {
                    next_session_sequence = next_session_sequence.saturating_add(1);
                    *message
                }
                RelayMessage::Session {
                    gateway_session: presented_session,
                    ..
                } if presented_session == gateway_session => {
                    let _ = queue_error(crate::RelayError::new(
                        crate::RelayErrorCode::InvalidMessage,
                        "gateway session sequence is replayed or out of order",
                    ));
                    continue;
                }
                RelayMessage::Session { .. } => {
                    let _ = queue_error(crate::RelayError::new(
                        crate::RelayErrorCode::InvalidToken,
                        "gateway session does not match the enrolled WSS client",
                    ));
                    continue;
                }
                _ => {
                    let _ = queue_error(crate::RelayError::new(
                        crate::RelayErrorCode::InvalidToken,
                        "post-enrollment messages require the gateway session",
                    ));
                    continue;
                }
            };
            match message {
                RelayMessage::Heartbeat { .. } => {
                    let acknowledged_at_ms = now_ms();
                    if gateway
                        .heartbeat(&scope, &client_id, acknowledged_at_ms)
                        .is_ok()
                    {
                        if control_tx
                            .send(RelayMessage::HeartbeatAck { acknowledged_at_ms })
                            .is_err()
                        {
                            crate::diagnostics::emit(
                                &gateway.log_trace,
                                &crate::diagnostics::FAILED,
                                "heartbeat_ack",
                                "queue_failed",
                                "The heartbeat acknowledgement could not be queued. Check the session writer.",
                                Some(connection_id),
                                None,
                            );
                            break;
                        }
                        crate::diagnostics::emit(
                            &gateway.log_trace,
                            &crate::diagnostics::OBSERVED,
                            "heartbeat_ack",
                            "queued",
                            "The gateway queued a heartbeat acknowledgement. Delivery is pending.",
                            Some(connection_id),
                            None,
                        );
                    }
                }
                RelayMessage::GatewayHeartbeatAck { nonce, .. }
                    if pending_gateway_probe.is_some_and(|(expected, _)| expected == nonce) =>
                {
                    pending_gateway_probe = None;
                    let acknowledged_at_ms = now_ms();
                    if gateway
                        .heartbeat(&scope, &client_id, acknowledged_at_ms)
                        .is_ok()
                    {
                        crate::diagnostics::emit(
                            &gateway.log_trace,
                            &crate::diagnostics::COMPLETED,
                            "heartbeat_ack",
                            "received",
                            "The gateway received the participant heartbeat acknowledgement.",
                            Some(connection_id),
                            None,
                        );
                    }
                }
                RelayMessage::Visibility { visible } => {
                    let _ = gateway.visibility(&scope, &client_id, visible, now_ms());
                }
                response @ RelayMessage::BrowserControlResponse { .. } if is_ingress_agent => {
                    if let Err(error) = transport.browser_control_response(response) {
                        let _ = queue_error(error);
                    }
                }
                response @ (RelayMessage::BrowserViewFrame { .. }
                | RelayMessage::BrowserViewStatus { .. })
                    if is_ingress_agent =>
                {
                    if let Err(error) = gateway
                        .data_plane()
                        .browser_view_event(&scope, &client_id, response)
                    {
                        let _ = queue_error(error);
                    }
                }
                RelayMessage::BrowserViewSubscribe { .. }
                | RelayMessage::BrowserViewCancel { .. }
                | RelayMessage::BrowserViewFrame { .. }
                | RelayMessage::BrowserViewStatus { .. } => {
                    let _ = queue_error(crate::RelayError::new(
                        crate::RelayErrorCode::CapabilityDenied,
                        "browser view stream messages are gateway-to-agent only",
                    ));
                }
                RelayMessage::BrowserControlRequest { .. } => {
                    let _ = queue_error(crate::RelayError::new(
                        crate::RelayErrorCode::CapabilityDenied,
                        "browser control requests are gateway-to-agent only",
                    ));
                }
                RelayMessage::AdvertiseDirectEndpoint { endpoint } if !is_ingress_agent => {
                    if let Err(error) =
                        gateway.advertise_direct_endpoint(scope.clone(), &client_id, endpoint)
                    {
                        let _ = queue_error(error);
                    } else {
                        crate::diagnostics::emit(
                            &gateway.log_trace,
                            &crate::diagnostics::OBSERVED,
                            "direct_endpoint",
                            "advertised",
                            "The participant advertised a direct endpoint. Reachability remains unconfirmed.",
                            Some(connection_id),
                            None,
                        );
                        // A returning relay can publish a changed reflexive
                        // endpoint after WSS registration. Retry deferred
                        // work here as well as at registration time.
                        for (record, direct) in
                            gateway.resolve_queued_direct_assignments(&scope, &client_id, now_ms())
                        {
                            let dispatch_id = direct.assignment.dispatch_id.clone();
                            if let Err(error) = gateway.data_plane().control_client(
                                &scope,
                                &record.agent_id,
                                RelayMessage::DirectAssignment {
                                    dispatch_id: direct.assignment.dispatch_id,
                                    client_id: direct.assignment.client_id,
                                    encoded_grant: direct.encoded_grant,
                                    dial_role: direct.dial_role,
                                    relay_endpoint_host: direct.relay_endpoint.host,
                                    relay_endpoint_port: direct.relay_endpoint.port,
                                    candidates: direct.candidates,
                                    turn_credentials: direct.turn_credentials,
                                },
                            ) {
                                crate::diagnostics::emit(
                                    &gateway.log_trace,
                                    &crate::diagnostics::FAILED,
                                    "direct_assignment_delivery",
                                    crate::diagnostics::reason(&error.code),
                                    "Queued direct assignment delivery failed. The assignment may remain pending.",
                                    Some(connection_id),
                                    None,
                                );
                                gateway.queued_assignment_delivery_failed(record, &dispatch_id);
                            } else if let Err(error) =
                                gateway.queued_assignment_delivered(&dispatch_id)
                            {
                                crate::diagnostics::emit(
                                    &gateway.log_trace,
                                    &crate::diagnostics::FAILED,
                                    "direct_assignment_ack",
                                    crate::diagnostics::reason(&error.code),
                                    "The queued assignment acknowledgement failed. Check the pending assignment store.",
                                    Some(connection_id),
                                    None,
                                );
                                gateway.release_direct_assignment(&dispatch_id);
                            }
                        }
                    }
                }
                RelayMessage::RequestDirectAssignment {
                    dispatch_id,
                    method,
                    path,
                    egress_label,
                    source_application_id,
                    affinity_client_id,
                } => {
                    crate::diagnostics::emit(
                        &gateway.log_trace,
                        &crate::diagnostics::OBSERVED,
                        "direct_assignment",
                        "requested",
                        "An ingress participant requested a direct assignment.",
                        Some(connection_id),
                        None,
                    );
                    if !is_ingress_agent {
                        let _ = queue_error(crate::RelayError::new(
                            crate::RelayErrorCode::CapabilityDenied,
                            "only an enrolled ingress agent may request a direct assignment",
                        ));
                        continue;
                    }
                    let operation = match method.as_str() {
                        "CONNECT" => RelayOperation::RawTcp,
                        "UDP" => RelayOperation::RawUdp,
                        _ => {
                            let _ = queue_error(crate::RelayError::new(
                                crate::RelayErrorCode::InvalidMessage,
                                "direct assignments support only CONNECT and UDP",
                            ));
                            continue;
                        }
                    };
                    let request = DispatchRequest {
                        dispatch_id,
                        scope: scope.clone(),
                        operation,
                        method,
                        path,
                        egress_label,
                        source_application_id,
                        required_capabilities: Vec::new(),
                        affinity_client_id,
                        avoid_network_group: None,
                        at_least_once: false,
                        origin: Some(origin.clone()),
                    };
                    match gateway.request_or_queue_direct_assignment(&client_id, &request, now_ms())
                    {
                        Ok(DirectAssignmentResult::Assigned(direct)) => {
                            crate::diagnostics::emit(
                                &gateway.log_trace,
                                &crate::diagnostics::COMPLETED,
                                "direct_assignment",
                                "issued",
                                "The gateway issued a direct assignment. Peer establishment remains unconfirmed.",
                                Some(connection_id),
                                None,
                            );
                            // A direct assignment still owns a selected-relay
                            // capacity lease. Keep it bound to this ingress
                            // control session so disconnect cleanup can release
                            // the lease even though payload bypasses WSS.
                            ingress_assignments.insert(
                                direct.assignment.dispatch_id.clone(),
                                direct.assignment.clone(),
                            );
                            let _ = control_tx.send(RelayMessage::DirectAssignment {
                                dispatch_id: direct.assignment.dispatch_id,
                                client_id: direct.assignment.client_id,
                                encoded_grant: direct.encoded_grant,
                                dial_role: direct.dial_role,
                                relay_endpoint_host: direct.relay_endpoint.host,
                                relay_endpoint_port: direct.relay_endpoint.port,
                                candidates: direct.candidates,
                                turn_credentials: direct.turn_credentials,
                            });
                        }
                        Ok(DirectAssignmentResult::Queued {
                            dispatch_id,
                            client_id: target_client_id,
                            expires_at_ms,
                        }) => {
                            crate::diagnostics::emit(
                                &gateway.log_trace,
                                &crate::diagnostics::OBSERVED,
                                "direct_assignment",
                                "queued",
                                "The assignment is waiting for the selected participant to wake.",
                                Some(connection_id),
                                None,
                            );
                            let _ = control_tx.send(RelayMessage::DirectAssignmentQueued {
                                dispatch_id,
                                client_id: target_client_id,
                                expires_at_ms,
                            });
                        }
                        Err(error) => {
                            crate::diagnostics::emit(
                                &gateway.log_trace,
                                &crate::diagnostics::REJECTED,
                                "direct_assignment",
                                crate::diagnostics::reason(&error.code),
                                "The gateway rejected the direct assignment. Check policy and participant availability.",
                                Some(connection_id),
                                None,
                            );
                            let _ = queue_error(error);
                        }
                    }
                }
                RelayMessage::DirectTunnelOpened { dispatch_id, path } if is_ingress_agent => {
                    let result = (ingress_assignments.contains_key(&dispatch_id)
                        || gateway.direct_assignment_owned_by(&client_id, &dispatch_id))
                    .then_some(())
                    .ok_or_else(|| {
                        crate::RelayError::new(
                            crate::RelayErrorCode::InvalidToken,
                            "ingress agent has no matching direct assignment",
                        )
                    })
                    .and_then(|()| {
                        gateway
                            .router_engine()
                            .ok_or_else(|| {
                                crate::RelayError::new(
                                    crate::RelayErrorCode::ClientUnavailable,
                                    "relay routing is not configured",
                                )
                            })?
                            .direct_tunnel_opened(&dispatch_id)
                    });
                    match result {
                        Ok(()) => gateway.metrics.direct_tunnel_opened_path(path),
                        Err(error) => {
                            let _ = queue_error(error);
                        }
                    }
                }
                RelayMessage::DirectTurnRelayReady {
                    dispatch_id: _,
                    relay_endpoint: _,
                } if is_ingress_agent => {
                    // Retained only as a wire-compatibility shape. A relay
                    // never dials an agent: the agent's own TURN allocation
                    // sends encrypted QUIC to the selected relay listener,
                    // so no agent allocation endpoint is forwarded here.
                    let _ = queue_error(crate::RelayError::new(
                        crate::RelayErrorCode::CapabilityDenied,
                        "agent TURN-ready offers are retired; agents dial relay listeners directly or through TURN",
                    ));
                }
                RelayMessage::DirectTunnelClosed {
                    dispatch_id,
                    reason: _,
                } if is_ingress_agent => {
                    if ingress_assignments.remove(&dispatch_id).is_none() {
                        let _ = queue_error(crate::RelayError::new(
                            crate::RelayErrorCode::InvalidToken,
                            "ingress agent has no matching direct assignment",
                        ));
                    } else {
                        gateway.release_direct_assignment(&dispatch_id);
                    }
                }
                RelayMessage::Dispatch {
                    dispatch_id,
                    attempt: _,
                    method,
                    path,
                    egress_label,
                    source_application_id,
                    affinity_client_id,
                } => {
                    if is_ingress_agent {
                        crate::diagnostics::emit(
                            &gateway.log_trace,
                            &crate::diagnostics::OBSERVED,
                            "dispatch",
                            "requested",
                            "The ingress participant requested a dispatch. Target details are excluded.",
                            Some(connection_id),
                            None,
                        );
                    }
                    let result = gateway
                        .router_engine()
                        .ok_or_else(|| {
                            crate::RelayError::new(
                                crate::RelayErrorCode::ClientUnavailable,
                                "relay routing is not configured",
                            )
                        })
                        .and_then(|router| {
                            let request = DispatchRequest {
                                dispatch_id: dispatch_id.clone(),
                                scope: scope.clone(),
                                operation: match method.as_str() {
                                    "CONNECT" => RelayOperation::RawTcp,
                                    "UDP" if is_ingress_agent => RelayOperation::RawUdp,
                                    _ => RelayOperation::Http,
                                },
                                method,
                                path,
                                egress_label,
                                source_application_id,
                                required_capabilities: Vec::new(),
                                affinity_client_id: if is_ingress_agent {
                                    affinity_client_id
                                } else {
                                    None
                                },
                                avoid_network_group: None,
                                at_least_once: false,
                                origin: Some(origin.clone()),
                            };
                            if is_ingress_agent {
                                router.dispatch_for_agent(&client_id, &request, now_ms())
                            } else {
                                router.dispatch(&request, now_ms())
                            }
                        });
                    match result {
                        Ok(assignment) => {
                            if is_ingress_agent {
                                crate::diagnostics::emit(
                                    &gateway.log_trace,
                                    &crate::diagnostics::COMPLETED,
                                    "dispatch",
                                    "assigned",
                                    "The gateway selected a participant for the dispatch. Target I/O is unconfirmed.",
                                    Some(connection_id),
                                    None,
                                );
                                ingress_assignments
                                    .insert(assignment.dispatch_id.clone(), assignment.clone());
                            }
                            let _ = control_tx.send(RelayMessage::DispatchAssigned {
                                dispatch_id: assignment.dispatch_id,
                                client_id: assignment.client_id,
                                attempt: assignment.attempt,
                                relay_token: assignment.relay_token,
                                at_least_once: assignment.at_least_once,
                            });
                        }
                        Err(error) => {
                            let _ = queue_error(error);
                        }
                    }
                }
                RelayMessage::OpenTcp {
                    dispatch_id,
                    relay_token,
                    authority,
                    ..
                } if is_ingress_agent => {
                    let assignment = ingress_assignments
                        .get(&dispatch_id)
                        .filter(|assignment| assignment.relay_token == relay_token)
                        .cloned()
                        .ok_or_else(|| {
                            crate::RelayError::new(
                                crate::RelayErrorCode::InvalidToken,
                                "ingress agent has no matching TCP dispatch assignment",
                            )
                        });
                    // `GatewayDataPlane::open_stream` intentionally has a synchronous API for
                    // its non-async proxy callers. It waits for `RawTcpOpened`; doing that wait
                    // on this WSS reader task deadlocks an ingress agent because this same
                    // connection's writer must first forward the OpenTcp frame to the mobile
                    // participant. Keep the wait off the async executor so writer and reader
                    // continue to make progress independently.
                    let result = match assignment {
                        Ok(assignment) => {
                            let data_plane = gateway.data_plane().clone();
                            tokio::task::spawn_blocking(move || {
                                data_plane.open_stream(&assignment, &authority)
                            })
                            .await
                            .unwrap_or_else(|_| {
                                Err(crate::RelayError::new(
                                    crate::RelayErrorCode::ClientUnavailable,
                                    "relay TCP-open worker stopped unexpectedly",
                                ))
                            })
                        }
                        Err(error) => Err(error),
                    };
                    match result {
                        Ok(stream) => {
                            let response_tx = outbound_tx.clone();
                            let response_id = dispatch_id.clone();
                            if let Ok(mut reader) = stream.try_clone() {
                                std::thread::spawn(move || {
                                    let mut sequence = 0_u64;
                                    loop {
                                        match reader.read(DEFAULT_MAX_FRAME_BYTES) {
                                            Ok(bytes) if bytes.is_empty() => {
                                                let _ = response_tx.send(RelayMessage::Complete {
                                                    dispatch_id: response_id.clone(),
                                                    status: None,
                                                });
                                                break;
                                            }
                                            Ok(bytes) => {
                                                if response_tx.send(RelayMessage::StreamChunk {
                                                    dispatch_id: response_id.clone(),
                                                    direction: crate::protocol::StreamDirection::Response,
                                                    sequence,
                                                    data_base64: STANDARD.encode(bytes),
                                                }).is_err() { break; }
                                                sequence = sequence.saturating_add(1);
                                            }
                                            Err(error) => {
                                                let _ = response_tx.send(RelayMessage::Error {
                                                    dispatch_id: Some(response_id.clone()),
                                                    code: error.code,
                                                    message: error.message,
                                                });
                                                break;
                                            }
                                        }
                                    }
                                    let _ = reader.close();
                                });
                            }
                            ingress_streams.insert(dispatch_id.clone(), stream);
                            let _ = control_tx.send(RelayMessage::RawTcpOpened { dispatch_id });
                        }
                        Err(error) => {
                            let _ = queue_error(error);
                        }
                    }
                }
                RelayMessage::OpenUdp {
                    dispatch_id,
                    relay_token,
                    authority,
                    ..
                } if is_ingress_agent => {
                    let assignment = ingress_assignments
                        .get(&dispatch_id)
                        .filter(|assignment| assignment.relay_token == relay_token)
                        .cloned()
                        .ok_or_else(|| {
                            crate::RelayError::new(
                                crate::RelayErrorCode::InvalidToken,
                                "ingress agent has no matching UDP dispatch assignment",
                            )
                        });
                    // See the TCP path above: opening an association synchronously waits for a
                    // participant response and must never block this connection's WSS reader.
                    let result = match assignment {
                        Ok(assignment) => {
                            let data_plane = gateway.data_plane().clone();
                            tokio::task::spawn_blocking(move || {
                                data_plane.open_datagram(&assignment, &authority)
                            })
                            .await
                            .unwrap_or_else(|_| {
                                Err(crate::RelayError::new(
                                    crate::RelayErrorCode::ClientUnavailable,
                                    "relay UDP-open worker stopped unexpectedly",
                                ))
                            })
                        }
                        Err(error) => Err(error),
                    };
                    match result {
                        Ok(mut association) => {
                            let mut reader = match association.try_clone() {
                                Ok(reader) => reader,
                                Err(error) => {
                                    let _ = association.close();
                                    let _ = queue_error(error);
                                    continue;
                                }
                            };
                            let (datagram_tx, datagram_rx) = mpsc::sync_channel::<Vec<u8>>(256);
                            // Publish the open acknowledgement before the reader can forward
                            // a target-initiated datagram on the same control channel.
                            if control_tx
                                .send(RelayMessage::UdpOpened {
                                    dispatch_id: dispatch_id.clone(),
                                })
                                .is_err()
                            {
                                let _ = association.close();
                                continue;
                            }
                            let read_response_tx = control_tx.clone();
                            let udp_read_trace = gateway.log_trace.clone();
                            let response_id = dispatch_id.clone();
                            // A UDP socket is not a request/response protocol.  Keep a dedicated
                            // receive loop alive so server-initiated packets (including QUIC
                            // control and retransmission traffic) flow back even when the local
                            // application has not sent another datagram.
                            std::thread::spawn(move || {
                                let mut sequence = 0_u64;
                                loop {
                                    match reader.receive(MAX_UDP_DATAGRAM_BYTES) {
                                        Ok(bytes) => {
                                            crate::diagnostics::emit(
                                                &udp_read_trace,
                                                &crate::diagnostics::OBSERVED,
                                                "udp_receive",
                                                "datagram_received",
                                                "A target-initiated UDP datagram was received. Forwarding is still pending.",
                                                Some(connection_id),
                                                Some(bytes.len() as u64),
                                            );
                                            if read_response_tx
                                                .send(RelayMessage::UdpDatagram {
                                                    dispatch_id: response_id.clone(),
                                                    direction:
                                                        crate::protocol::StreamDirection::Response,
                                                    sequence,
                                                    data_base64: STANDARD.encode(bytes),
                                                })
                                                .is_err()
                                            {
                                                break;
                                            }
                                            sequence = sequence.saturating_add(1);
                                        }
                                        Err(error)
                                            if error.code == crate::RelayErrorCode::Timeout =>
                                        {
                                            continue
                                        }
                                        Err(error) => {
                                            let _ = read_response_tx.send(RelayMessage::Error {
                                                dispatch_id: Some(response_id.clone()),
                                                code: error.code,
                                                message: error.message,
                                            });
                                            break;
                                        }
                                    }
                                }
                                let _ = reader.close();
                            });
                            let write_response_tx = control_tx.clone();
                            let udp_write_trace = gateway.log_trace.clone();
                            let write_response_id = dispatch_id.clone();
                            std::thread::spawn(move || {
                                let mut association = association;
                                while let Ok(bytes) = datagram_rx.recv() {
                                    let byte_count = bytes.len();
                                    if let Err(error) = association.send(&bytes) {
                                        let _ = write_response_tx.send(RelayMessage::Error {
                                            dispatch_id: Some(write_response_id.clone()),
                                            code: error.code,
                                            message: error.message,
                                        });
                                        break;
                                    }
                                    crate::diagnostics::emit(
                                        &udp_write_trace,
                                        &crate::diagnostics::COMPLETED,
                                        "udp_send",
                                        "datagram_sent",
                                        "The participant UDP send returned. Remote receipt is unconfirmed.",
                                        Some(connection_id),
                                        Some(byte_count as u64),
                                    );
                                }
                                let _ = association.close();
                            });
                            ingress_datagrams.insert(dispatch_id.clone(), datagram_tx);
                        }
                        Err(error) => {
                            let _ = queue_error(error);
                        }
                    }
                }
                RelayMessage::StreamChunk {
                    dispatch_id,
                    direction: crate::protocol::StreamDirection::Request,
                    data_base64,
                    ..
                } if is_ingress_agent => {
                    let result = STANDARD
                        .decode(data_base64)
                        .map_err(|_| {
                            crate::RelayError::new(
                                crate::RelayErrorCode::InvalidMessage,
                                "ingress agent stream chunk is not base64",
                            )
                        })
                        .and_then(|bytes| {
                            let stream =
                                ingress_streams.get_mut(&dispatch_id).ok_or_else(|| {
                                    crate::RelayError::new(
                                        crate::RelayErrorCode::StreamError,
                                        "ingress agent stream is not open",
                                    )
                                })?;
                            stream.write(&bytes)
                        });
                    if let Err(error) = result {
                        let _ = queue_error(error);
                    }
                }
                RelayMessage::RawTcp {
                    dispatch_id,
                    operation,
                } if is_ingress_agent => {
                    if let Some(mut stream) = ingress_streams.remove(&dispatch_id) {
                        let _ = match operation {
                            RawTcpOperation::HalfCloseWrite => stream.shutdown_write(),
                            RawTcpOperation::Close => stream.close(),
                            RawTcpOperation::Open
                            | RawTcpOperation::Read
                            | RawTcpOperation::Write => Err(crate::RelayError::new(
                                crate::RelayErrorCode::InvalidMessage,
                                "ingress agent supplied an invalid raw TCP lifecycle operation",
                            )),
                        };
                    }
                    ingress_assignments.remove(&dispatch_id);
                }
                RelayMessage::UdpDatagram {
                    dispatch_id,
                    direction: crate::protocol::StreamDirection::Request,
                    sequence: _,
                    data_base64,
                } if is_ingress_agent => {
                    let result = STANDARD.decode(data_base64).map_err(|_| crate::RelayError::new(
                        crate::RelayErrorCode::InvalidMessage,
                        "ingress agent UDP datagram is not base64",
                    )).and_then(|bytes| {
                        let byte_count = bytes.len();
                        let sender = ingress_datagrams.get(&dispatch_id).ok_or_else(|| crate::RelayError::new(
                            crate::RelayErrorCode::StreamError,
                            "ingress agent UDP association is not open",
                        ))?;
                        sender.try_send(bytes).map_err(|error| match error {
                            mpsc::TrySendError::Full(_) => crate::RelayError::new(
                                crate::RelayErrorCode::QuotaExceeded,
                                "ingress agent UDP send queue is full",
                            ),
                            mpsc::TrySendError::Disconnected(_) => crate::RelayError::new(
                                crate::RelayErrorCode::ClientUnavailable,
                                "ingress agent UDP worker is no longer available",
                            ),
                        }).map(|()| {
                            crate::diagnostics::emit(
                                &gateway.log_trace,
                                &crate::diagnostics::OBSERVED,
                                "udp_send",
                                "queued",
                                "A UDP request was queued for the participant. Target delivery is pending.",
                                Some(connection_id),
                                Some(byte_count as u64),
                            );
                        })
                    });
                    if let Err(error) = result {
                        let _ = queue_error(error);
                    }
                }
                RelayMessage::StreamCredit {
                    dispatch_id,
                    direction,
                    bytes,
                } => {
                    if let Some(router) = gateway.router_engine() {
                        if let Err(error) =
                            router.grant_credit(&dispatch_id, direction, bytes, now_ms())
                        {
                            let _ = queue_error(error);
                        }
                    }
                }
                RelayMessage::StreamChunk {
                    dispatch_id,
                    direction,
                    sequence,
                    data_base64,
                } => {
                    if direction == crate::protocol::StreamDirection::Response {
                        let result = STANDARD
                            .decode(&data_base64)
                            .map_err(|_| {
                                crate::RelayError::new(
                                    crate::RelayErrorCode::StreamError,
                                    "invalid response chunk encoding",
                                )
                            })
                            .and_then(|bytes| {
                                if let Some(router) = gateway.router_engine() {
                                    router.push_chunk(
                                        &dispatch_id,
                                        direction,
                                        sequence,
                                        bytes,
                                        now_ms(),
                                    )?;
                                    router.pop_chunk(&dispatch_id, direction)?.ok_or_else(|| {
                                        crate::RelayError::new(
                                            crate::RelayErrorCode::StreamError,
                                            "accepted response chunk is missing from the stream queue",
                                        )
                                    })
                                } else {
                                    Ok(bytes)
                                }
                            })
                            .and_then(|bytes| match transport.chunk(&dispatch_id, bytes.clone()) {
                                Ok(()) => Ok(()),
                                Err(_) => transport.tcp_chunk(&dispatch_id, bytes),
                            });
                        if let Err(error) = result {
                            let _ = queue_error(error);
                        } else {
                            crate::diagnostics::emit(
                                &gateway.log_trace,
                                &crate::diagnostics::OBSERVED,
                                "stream_receive",
                                "bytes_received",
                                "Response bytes were received from the participant.",
                                Some(connection_id),
                                Some(STANDARD.decode(&data_base64).map_or(0, |bytes| bytes.len()) as u64),
                            );
                        }
                        continue;
                    }
                    let result = STANDARD
                        .decode(data_base64)
                        .map_err(|_| {
                            crate::RelayError::new(
                                crate::RelayErrorCode::StreamError,
                                "invalid stream chunk encoding",
                            )
                        })
                        .and_then(|bytes| {
                            gateway
                                .router_engine()
                                .ok_or_else(|| {
                                    crate::RelayError::new(
                                        crate::RelayErrorCode::ClientUnavailable,
                                        "relay routing is not configured",
                                    )
                                })
                                .and_then(|router| {
                                    router.push_chunk(
                                        &dispatch_id,
                                        direction,
                                        sequence,
                                        bytes,
                                        now_ms(),
                                    )
                                })
                        });
                    match result {
                        Ok(()) => {
                            if let Some(router) = gateway.router_engine() {
                                if let Ok(Some(bytes)) = router.pop_chunk(&dispatch_id, direction) {
                                    let _ = control_tx.send(RelayMessage::StreamChunk {
                                        dispatch_id,
                                        direction,
                                        sequence,
                                        data_base64: STANDARD.encode(bytes),
                                    });
                                }
                            }
                        }
                        Err(error) => {
                            let _ = queue_error(error);
                        }
                    }
                }
                RelayMessage::RawTcp {
                    dispatch_id,
                    operation,
                } => {
                    if let Some(router) = gateway.router_engine() {
                        if let Err(error) = router.raw_tcp(&dispatch_id, operation) {
                            let _ = queue_error(error);
                        } else if operation == RawTcpOperation::Close {
                            if let Err(error) = router.complete(&dispatch_id) {
                                let _ = queue_error(error);
                            }
                        }
                    }
                }
                RelayMessage::Cancel { dispatch_id, .. } => {
                    // Dropping the bounded sender lets the dedicated UDP writer close its
                    // phone-side association.  This is required for long-lived datagram pipes,
                    // which do not have a TCP half-close event.
                    ingress_datagrams.remove(&dispatch_id);
                    ingress_assignments.remove(&dispatch_id);
                    if let Some(router) = gateway.router_engine() {
                        if let Err(error) = router.cancel(&dispatch_id) {
                            let _ = queue_error(error);
                        }
                    }
                }
                RelayMessage::Complete { dispatch_id, .. } => {
                    if transport.complete(&dispatch_id).is_ok() {
                        continue;
                    }
                    if let Some(router) = gateway.router_engine() {
                        if let Err(error) = router.complete(&dispatch_id) {
                            let _ = queue_error(error);
                        }
                    }
                }
                RelayMessage::ResponseMetadata {
                    dispatch_id,
                    status,
                    headers,
                } => {
                    if let Some(router) = gateway.router_engine() {
                        if let Err(error) = router.mark_response_started(&dispatch_id) {
                            let _ = queue_error(error);
                            continue;
                        }
                    }
                    transport.websocket_opened(&dispatch_id, status);
                    transport.metadata(dispatch_id, status, headers);
                }
                RelayMessage::WebSocketFrame { frame } => {
                    if frame.direction != crate::protocol::WebSocketDirection::Response {
                        let _ = queue_error(crate::RelayError::new(
                            crate::RelayErrorCode::InvalidMessage,
                            "gateway accepts only target-to-proxy WebSocket frames",
                        ));
                    } else {
                        let dispatch_id = frame.dispatch_id.clone();
                        let result = if let Some(router) = gateway.router_engine() {
                            let payload = STANDARD.decode(&frame.payload_base64).map_err(|_| {
                                crate::RelayError::new(
                                    crate::RelayErrorCode::StreamError,
                                    "WebSocket response payload is not base64",
                                )
                            });
                            payload.and_then(|payload| {
                                router.push_chunk(
                                    &frame.dispatch_id,
                                    crate::protocol::StreamDirection::Response,
                                    frame.sequence,
                                    payload,
                                    now_ms(),
                                )?;
                                let _ = router.pop_chunk(
                                    &frame.dispatch_id,
                                    crate::protocol::StreamDirection::Response,
                                )?;
                                Ok(())
                            })
                        } else {
                            Ok(())
                        };
                        if let Err(error) = result.and_then(|()| transport.websocket_frame(frame)) {
                            transport.fail(&dispatch_id, error.clone());
                            if let Some(router) = gateway.router_engine() {
                                let _ = router.cancel(&dispatch_id);
                            }
                            let _ = queue_error(error);
                        }
                    }
                }
                RelayMessage::RawTcpOpened { dispatch_id } => {
                    crate::diagnostics::emit(
                        &gateway.log_trace,
                        &crate::diagnostics::COMPLETED,
                        "tcp_open",
                        "target_opened",
                        "The participant confirmed the raw TCP target opened.",
                        Some(connection_id),
                        None,
                    );
                    transport.tcp_opened(&dispatch_id)
                }
                RelayMessage::UdpOpened { dispatch_id } => {
                    crate::diagnostics::emit(
                        &gateway.log_trace,
                        &crate::diagnostics::COMPLETED,
                        "udp_open",
                        "target_opened",
                        "The participant confirmed the UDP association opened.",
                        Some(connection_id),
                        None,
                    );
                    transport.udp_opened(&dispatch_id)
                }
                RelayMessage::UdpDatagram {
                    dispatch_id,
                    direction,
                    data_base64,
                    ..
                } => {
                    if direction != StreamDirection::Response {
                        let _ = queue_error(crate::RelayError::new(
                            crate::RelayErrorCode::InvalidMessage,
                            "gateway accepts only target-to-proxy UDP datagrams",
                        ));
                    } else {
                        let result = STANDARD
                            .decode(data_base64)
                            .map_err(|_| {
                                crate::RelayError::new(
                                    crate::RelayErrorCode::InvalidMessage,
                                    "invalid UDP datagram encoding",
                                )
                            })
                            .and_then(|bytes| transport.udp_datagram(&dispatch_id, bytes));
                        if let Err(error) = result {
                            transport.fail(&dispatch_id, error.clone());
                            let _ = queue_error(error);
                        }
                    }
                }
                RelayMessage::Error {
                    dispatch_id: Some(dispatch_id),
                    code,
                    message,
                } => {
                    crate::diagnostics::emit(
                        &gateway.log_trace,
                        &crate::diagnostics::REJECTED,
                        "dispatch",
                        "participant_rejected",
                        "The participant rejected a dispatch. Check the reviewed error category and participant health.",
                        Some(connection_id),
                        None,
                    );
                    transport.fail(&dispatch_id, crate::RelayError::new(code, message));
                }
                _ => {
                    let _ = queue_error(crate::RelayError::new(
                        crate::RelayErrorCode::InvalidMessage,
                        "message is not valid after enrollment",
                    ));
                }
            }
        }
        // An ingress agent owns the browser-facing half of each assignment in
        // `ingress_assignments`. If its WSS connection ends before it sends a
        // terminal Close/Cancel, those assignments must be cancelled here.
        // Otherwise their selected mobile participant retains in-flight
        // capacity forever, despite being healthy and still acknowledging
        // heartbeats.
        let abandoned_dispatches: Vec<String> = ingress_assignments.keys().cloned().collect();
        ingress_datagrams.clear();
        ingress_streams.clear();
        if let Some(router) = gateway.router_engine() {
            for dispatch_id in abandoned_dispatches {
                if !gateway.release_direct_assignment(&dispatch_id) {
                    let _ = router.cancel(&dispatch_id);
                }
            }
        }
        // Wake every caller and remove every per-dispatch map before unregistering the session.
        transport.fail_all(crate::RelayError::new(
            crate::RelayErrorCode::ClientUnavailable,
            "relay client disconnected",
        ));
        drop(control_tx);
        writer_task.abort();
        crate::diagnostics::emit(
            &gateway.log_trace,
            &crate::diagnostics::COMPLETED,
            "wss_close",
            "session_ended",
            "The gateway ended the WSS session. Cleanup follows this observation.",
            Some(connection_id),
            None,
        );
        let _ = gateway.disconnect_connection(&scope, &client_id, connection_id, now_ms());
    }
    fn now_ms() -> u64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| u64::try_from(duration.as_millis()).unwrap_or(u64::MAX))
            .unwrap_or(0)
    }
    async fn receive<S, E>(socket: &mut S) -> Result<RelayMessage, crate::RelayError>
    where
        S: Stream<Item = Result<Message, E>> + Unpin,
        E: std::fmt::Display,
    {
        match socket.next().await {
            Some(Ok(Message::Text(text))) => {
                RelayMessage::decode(text.as_bytes(), DEFAULT_MAX_FRAME_BYTES)
            }
            Some(Ok(Message::Binary(bytes))) => {
                RelayMessage::decode(&bytes, DEFAULT_MAX_FRAME_BYTES)
            }
            Some(Ok(Message::Close(_))) | None => Err(crate::RelayError::new(
                crate::RelayErrorCode::ClientUnavailable,
                "WSS peer closed the connection",
            )),
            Some(Err(error)) => {
                // Keep transport details out of peer-facing errors and diagnostics.
                let _ = error;
                Err(crate::RelayError::new(
                    crate::RelayErrorCode::ClientUnavailable,
                    "WSS transport receive failed",
                ))
            }
            Some(Ok(_)) => Err(crate::RelayError::new(
                crate::RelayErrorCode::MalformedFrame,
                "WSS frame is not text or binary",
            )),
        }
    }
    async fn send(socket: &mut WebSocket, message: RelayMessage) -> Result<(), ()> {
        send_to_sink(socket, message).await
    }
    async fn send_to_sink<S, E>(socket: &mut S, message: RelayMessage) -> Result<(), ()>
    where
        S: Sink<Message, Error = E> + Unpin,
    {
        socket
            .send(Message::Binary(message.encode().map_err(|_| ())?.into()))
            .await
            .map_err(|_| ())
    }
    async fn send_error(socket: &mut WebSocket, error: crate::RelayError) -> Result<(), ()> {
        send(
            socket,
            RelayMessage::Error {
                dispatch_id: None,
                code: error.code,
                message: error.message,
            },
        )
        .await
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn browser_control_request_is_correlated_to_authenticated_wss_response() {
            let (outbound, mut outbound_rx) = unbounded_channel();
            let transport = WssClientTransport {
                log_trace: product_os_log_trace::LogTrace::noop(),
                outbound,
                router: None,
                pending: Mutex::new(HashMap::new()),
                browser_control_pending: Arc::new(Mutex::new(HashMap::new())),
                browser_view_subscribers: Arc::new(Mutex::new(HashMap::new())),
                tcp_open: Arc::new(Mutex::new(HashMap::new())),
                tcp_reads: Arc::new(Mutex::new(HashMap::new())),
                udp_open: Arc::new(Mutex::new(HashMap::new())),
                udp_reads: Arc::new(Mutex::new(HashMap::new())),
                udp_datagrams: Arc::new(Mutex::new(HashMap::new())),
                websocket_open: Arc::new(Mutex::new(HashMap::new())),
                websocket_reads: Arc::new(Mutex::new(HashMap::new())),
                websocket_request_sequences: Arc::new(Mutex::new(HashMap::new())),
                websocket_response_sequences: Arc::new(Mutex::new(HashMap::new())),
            };
            let response = transport
                .request_control(RelayMessage::BrowserControlRequest {
                    request_id: "req-1".into(),
                    session_id: "session-1".into(),
                    lease_id: String::new(),
                    operation: "start".into(),
                    authorization: None,
                    payload_json: "{\"windowId\":\"tab-1\"}".into(),
                })
                .unwrap();
            assert!(
                matches!(outbound_rx.try_recv().unwrap(), RelayMessage::BrowserControlRequest { request_id, .. } if request_id == "req-1")
            );
            let reply = RelayMessage::BrowserControlResponse {
                request_id: "req-1".into(),
                result_json: "{\"ok\":true}".into(),
                error: None,
            };
            transport.browser_control_response(reply.clone()).unwrap();
            assert_eq!(response.recv().unwrap(), reply);
        }

        fn view_frame(stream_id: &str, sequence: u64) -> RelayMessage {
            RelayMessage::BrowserViewFrame {
                stream_id: stream_id.into(),
                sequence,
                session_id: "session-1".into(),
                selected_tab_id: "tab-1".into(),
                lease_id: "lease-1".into(),
                page_generation: 1,
                captured_at_ms: 10,
                width: 1,
                height: 1,
                encoding: "image/png".into(),
                data_base64: "AQ==".into(),
            }
        }

        #[test]
        fn browser_view_stream_routes_frames_and_releases_on_terminal_status() {
            let (outbound, mut outbound_rx) = unbounded_channel();
            let transport = WssClientTransport {
                log_trace: product_os_log_trace::LogTrace::noop(),
                outbound,
                router: None,
                pending: Mutex::new(HashMap::new()),
                browser_control_pending: Arc::new(Mutex::new(HashMap::new())),
                browser_view_subscribers: Arc::new(Mutex::new(HashMap::new())),
                tcp_open: Arc::new(Mutex::new(HashMap::new())),
                tcp_reads: Arc::new(Mutex::new(HashMap::new())),
                udp_open: Arc::new(Mutex::new(HashMap::new())),
                udp_reads: Arc::new(Mutex::new(HashMap::new())),
                udp_datagrams: Arc::new(Mutex::new(HashMap::new())),
                websocket_open: Arc::new(Mutex::new(HashMap::new())),
                websocket_reads: Arc::new(Mutex::new(HashMap::new())),
                websocket_request_sequences: Arc::new(Mutex::new(HashMap::new())),
                websocket_response_sequences: Arc::new(Mutex::new(HashMap::new())),
            };
            let frames = transport
                .subscribe_browser_view(RelayMessage::BrowserViewSubscribe {
                    stream_id: "stream-a".into(),
                    session_id: "session-1".into(),
                    lease_id: "lease-1".into(),
                    selected_tab_id: "tab-1".into(),
                    authorization: "capability".into(),
                    interval_ms: 1000,
                    max_frame_bytes: 448 * 1024,
                })
                .unwrap();
            assert!(
                matches!(outbound_rx.try_recv().unwrap(), RelayMessage::BrowserViewSubscribe { stream_id, .. } if stream_id == "stream-a")
            );

            let frame = view_frame("stream-a", 1);
            transport.browser_view_event(frame.clone()).unwrap();
            assert_eq!(frames.recv().unwrap(), frame);

            let terminal = RelayMessage::BrowserViewStatus {
                stream_id: "stream-a".into(),
                state: "lease_ended".into(),
                retryable: false,
                message: "lease ended".into(),
                last_frame_sequence: 1,
            };
            transport.browser_view_event(terminal.clone()).unwrap();
            assert_eq!(frames.recv().unwrap(), terminal);
            assert!(frames.recv().is_err());
            assert!(transport
                .browser_view_subscribers
                .lock()
                .unwrap()
                .is_empty());
        }

        #[test]
        fn browser_view_backpressure_cancels_and_drops_the_subscription() {
            let (outbound, mut outbound_rx) = unbounded_channel();
            let transport = WssClientTransport {
                log_trace: product_os_log_trace::LogTrace::noop(),
                outbound,
                router: None,
                pending: Mutex::new(HashMap::new()),
                browser_control_pending: Arc::new(Mutex::new(HashMap::new())),
                browser_view_subscribers: Arc::new(Mutex::new(HashMap::new())),
                tcp_open: Arc::new(Mutex::new(HashMap::new())),
                tcp_reads: Arc::new(Mutex::new(HashMap::new())),
                udp_open: Arc::new(Mutex::new(HashMap::new())),
                udp_reads: Arc::new(Mutex::new(HashMap::new())),
                udp_datagrams: Arc::new(Mutex::new(HashMap::new())),
                websocket_open: Arc::new(Mutex::new(HashMap::new())),
                websocket_reads: Arc::new(Mutex::new(HashMap::new())),
                websocket_request_sequences: Arc::new(Mutex::new(HashMap::new())),
                websocket_response_sequences: Arc::new(Mutex::new(HashMap::new())),
            };
            let _frames = transport
                .subscribe_browser_view(RelayMessage::BrowserViewSubscribe {
                    stream_id: "stream-b".into(),
                    session_id: "session-1".into(),
                    lease_id: "lease-1".into(),
                    selected_tab_id: "tab-1".into(),
                    authorization: "capability".into(),
                    interval_ms: 1000,
                    max_frame_bytes: 448 * 1024,
                })
                .unwrap();
            let _ = outbound_rx.try_recv().unwrap();

            transport
                .browser_view_event(view_frame("stream-b", 1))
                .unwrap();
            transport
                .browser_view_event(view_frame("stream-b", 2))
                .unwrap();
            transport
                .browser_view_event(view_frame("stream-b", 3))
                .unwrap();
            assert!(transport
                .browser_view_subscribers
                .lock()
                .unwrap()
                .is_empty());
            assert!(
                matches!(outbound_rx.try_recv().unwrap(), RelayMessage::BrowserViewCancel { stream_id, .. } if stream_id == "stream-b")
            );
        }

        #[test]
        fn failed_websocket_dispatch_wakes_waiters_and_cleans_sequence_state() {
            let (outbound, _) = unbounded_channel();
            let (sender, receiver) = mpsc::channel();
            let reads = Arc::new(Mutex::new(HashMap::from([(
                String::from("dispatch"),
                sender,
            )])));
            let request_sequences =
                Arc::new(Mutex::new(HashMap::from([(String::from("dispatch"), 1)])));
            let response_sequences =
                Arc::new(Mutex::new(HashMap::from([(String::from("dispatch"), 1)])));
            let transport = WssClientTransport {
                log_trace: product_os_log_trace::LogTrace::noop(),
                outbound,
                router: None,
                pending: Mutex::new(HashMap::new()),
                browser_control_pending: Arc::new(Mutex::new(HashMap::new())),
                browser_view_subscribers: Arc::new(Mutex::new(HashMap::new())),
                tcp_open: Arc::new(Mutex::new(HashMap::new())),
                tcp_reads: Arc::new(Mutex::new(HashMap::new())),
                udp_open: Arc::new(Mutex::new(HashMap::new())),
                udp_reads: Arc::new(Mutex::new(HashMap::new())),
                udp_datagrams: Arc::new(Mutex::new(HashMap::new())),
                websocket_open: Arc::new(Mutex::new(HashMap::new())),
                websocket_reads: Arc::clone(&reads),
                websocket_request_sequences: Arc::clone(&request_sequences),
                websocket_response_sequences: Arc::clone(&response_sequences),
            };

            transport.fail(
                "dispatch",
                crate::RelayError::new(crate::RelayErrorCode::StreamError, "bad frame sequence"),
            );

            assert_eq!(
                receiver.recv().unwrap().unwrap_err().code,
                crate::RelayErrorCode::StreamError
            );
            assert!(reads.lock().unwrap().is_empty());
            assert!(request_sequences.lock().unwrap().is_empty());
            assert!(response_sequences.lock().unwrap().is_empty());
        }

        #[test]
        fn udp_datagrams_are_queued_until_the_socks_receiver_is_ready() {
            let (outbound, _) = unbounded_channel();
            let datagrams = Arc::new(Mutex::new(HashMap::new()));
            let transport = WssClientTransport {
                log_trace: product_os_log_trace::LogTrace::noop(),
                outbound: outbound.clone(),
                router: None,
                pending: Mutex::new(HashMap::new()),
                browser_control_pending: Arc::new(Mutex::new(HashMap::new())),
                browser_view_subscribers: Arc::new(Mutex::new(HashMap::new())),
                tcp_open: Arc::new(Mutex::new(HashMap::new())),
                tcp_reads: Arc::new(Mutex::new(HashMap::new())),
                udp_open: Arc::new(Mutex::new(HashMap::new())),
                udp_reads: Arc::new(Mutex::new(HashMap::new())),
                udp_datagrams: Arc::clone(&datagrams),
                websocket_open: Arc::new(Mutex::new(HashMap::new())),
                websocket_reads: Arc::new(Mutex::new(HashMap::new())),
                websocket_request_sequences: Arc::new(Mutex::new(HashMap::new())),
                websocket_response_sequences: Arc::new(Mutex::new(HashMap::new())),
            };
            transport
                .udp_datagram("udp", b"server-initiated".to_vec())
                .unwrap();
            let mut socket = WssDatagramSocket {
                outbound,
                dispatch_id: "udp".into(),
                reads: transport.udp_reads.clone(),
                datagrams,
                closed: Arc::new(AtomicBool::new(false)),
                request_sequence: Arc::new(Mutex::new(0)),
            };
            assert_eq!(
                socket.receive(MAX_UDP_DATAGRAM_BYTES).unwrap(),
                b"server-initiated"
            );
        }

        #[test]
        fn udp_receive_queue_is_bounded_by_bytes_as_well_as_datagrams() {
            let (outbound, _) = unbounded_channel();
            let transport = WssClientTransport {
                log_trace: product_os_log_trace::LogTrace::noop(),
                outbound,
                router: None,
                pending: Mutex::new(HashMap::new()),
                browser_control_pending: Arc::new(Mutex::new(HashMap::new())),
                browser_view_subscribers: Arc::new(Mutex::new(HashMap::new())),
                tcp_open: Arc::new(Mutex::new(HashMap::new())),
                tcp_reads: Arc::new(Mutex::new(HashMap::new())),
                udp_open: Arc::new(Mutex::new(HashMap::new())),
                udp_reads: Arc::new(Mutex::new(HashMap::new())),
                udp_datagrams: Arc::new(Mutex::new(HashMap::new())),
                websocket_open: Arc::new(Mutex::new(HashMap::new())),
                websocket_reads: Arc::new(Mutex::new(HashMap::new())),
                websocket_request_sequences: Arc::new(Mutex::new(HashMap::new())),
                websocket_response_sequences: Arc::new(Mutex::new(HashMap::new())),
            };
            let payload = vec![0_u8; MAX_UDP_DATAGRAM_BYTES];
            for _ in 0..(MAX_UDP_QUEUED_BYTES / MAX_UDP_DATAGRAM_BYTES) {
                transport.udp_datagram("udp", payload.clone()).unwrap();
            }
            let error = transport.udp_datagram("udp", payload).unwrap_err();
            assert_eq!(error.code, crate::RelayErrorCode::QuotaExceeded);
        }

        #[test]
        fn closing_one_udp_clone_wakes_an_independent_blocked_reader() {
            let (outbound, mut outbound_rx) = unbounded_channel();
            let reads = Arc::new(Mutex::new(HashMap::new()));
            let datagrams = Arc::new(Mutex::new(HashMap::new()));
            let mut socket = WssDatagramSocket {
                outbound,
                dispatch_id: "udp".into(),
                reads: Arc::clone(&reads),
                datagrams,
                closed: Arc::new(AtomicBool::new(false)),
                request_sequence: Arc::new(Mutex::new(0)),
            };
            let mut reader = socket.try_clone().unwrap();
            let (result_tx, result_rx) = mpsc::channel();
            std::thread::spawn(move || {
                let _ = result_tx.send(reader.receive(MAX_UDP_DATAGRAM_BYTES));
            });
            for _ in 0..100 {
                if reads.lock().unwrap().contains_key("udp") {
                    break;
                }
                std::thread::sleep(Duration::from_millis(1));
            }
            socket.close().unwrap();
            assert_eq!(
                result_rx
                    .recv_timeout(Duration::from_secs(1))
                    .unwrap()
                    .unwrap_err()
                    .code,
                crate::RelayErrorCode::ClientUnavailable
            );
            assert!(matches!(
                outbound_rx.try_recv(),
                Ok(RelayMessage::Cancel { .. })
            ));
        }
    }
}
