//! Transport-neutral contracts for direct agent-to-relay tunnels.
//!
//! The gateway authorizes and selects peers, but a direct tunnel carries no
//! payload through the gateway. Concrete transports (for example QUIC) live
//! outside this contract crate and must validate a [`DirectSessionGrant`]
//! before accepting a tunnel or opening a target flow.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

pub use crate::turn::TurnRestCredentials;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::error::{RelayError, RelayErrorCode};
use crate::registry::RelayScope;
use crate::routing::{DispatchAssignment, DispatchRequest, RelayOperation};

/// A peer endpoint role in a direct relay tunnel.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DirectPeerRole {
    /// Host-owned SOCKS ingress agent.
    IngressAgent,
    /// Relay participant that accepts agent-initiated tunnels and opens target sockets.
    RelayParticipant,
}

/// The authenticated peer authorized to initiate a direct connection.
///
/// Existing target-bound assignments authorize the ingress agent to dial the
/// selected relay. Persistent browser pairings authorize the mobile relay to
/// dial the selected agent. This is a signed grant claim rather than a local
/// hint, so neither peer can reverse the path unilaterally.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DirectDialRole {
    /// The ingress agent dials the selected relay listener.
    AgentDialsRelay,
    /// The selected mobile relay dials the gateway-approved agent listener.
    RelayDialsAgent,
}

/// Returns the stable DNS name carried by a relay peer's direct mTLS
/// certificate. The identifier has already passed relay enrollment validation
/// before it is used to construct this name. Identifiers over the DNS label
/// limit are represented by a stable digest so their certificate names remain
/// valid without changing shorter existing names.
pub fn mobile_direct_tls_server_name(peer_id: &str) -> String {
    const DNS_SUFFIX: &str = "mobile-direct.product-os";
    let valid_peer_labels = peer_id.split('.').all(|label| {
        !label.is_empty()
            && label.len() <= 63
            && !label.starts_with('-')
            && !label.ends_with('-')
            && label
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
    });
    if valid_peer_labels && peer_id.len() + DNS_SUFFIX.len() + 1 <= 253 {
        return format!("{peer_id}.{DNS_SUFFIX}");
    }

    let mut hasher = Sha256::new();
    hasher.update(b"product-os-mobile-direct-tls-name-v1\0");
    hasher.update(peer_id.as_bytes());
    let digest = hasher.finalize();
    let suffix = digest[..28]
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    format!("m-{suffix}.hashed.{DNS_SUFFIX}")
}

/// A direct data-plane transport selected by policy.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PeerTransportKind {
    /// Existing gateway-carried WSS transport, retained only for migration.
    GatewayWssLegacy,
    /// Direct mutually authenticated QUIC peer transport.
    DirectQuic,
}

/// Routing behavior when a direct QUIC attempt cannot be established.
///
/// The gateway is always control-plane-only for these modes. A deployment
/// that needs reachability through incompatible NATs must use TURN as a
/// separate encrypted UDP relay, never a gateway-carried fallback.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DirectTunnelMode {
    /// Direct QUIC is mandatory; connection failure fails the local flow.
    StrictDirect,
    /// Attempt direct QUIC first, then permit an assignment-scoped TURN
    /// candidate when a configured TURN service is available.
    PreferDirectTurnFallback,
}

impl DirectTunnelMode {
    /// Returns whether a direct connectivity failure may use a separately
    /// configured TURN candidate.
    #[must_use]
    pub const fn permits_turn_fallback(self) -> bool {
        matches!(self, Self::PreferDirectTurnFallback)
    }
}

/// A direct-attempt outcome that can be considered for TURN fallback.
///
/// Authentication, grant-validation, policy, and target-authorization errors
/// are intentionally absent: they must fail closed and be investigated rather
/// than bypassed through another transport.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DirectConnectivityFailure {
    /// The selected peer endpoint could not be reached.
    PeerUnreachable,
    /// The bounded direct handshake did not complete.
    HandshakeTimeout,
}

/// An operation authorized on a direct peer tunnel.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DirectOperation {
    /// A raw TCP flow.
    Tcp,
    /// A connected UDP association.
    Udp,
    /// An inspectable HTTP request.
    Http,
    /// A persistent WebSocket connection.
    WebSocket,
}

/// A stable peer identifier and registered public-key fingerprint.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct DirectPeerIdentity {
    /// Stable enrolled agent or relay participant identifier.
    pub peer_id: String,
    /// Lowercase-hex SHA-256 fingerprint of the peer TLS certificate's
    /// SubjectPublicKeyInfo (SPKI).
    pub public_key_fingerprint: String,
}

/// A gateway-approved direct QUIC endpoint for a peer.
///
/// The endpoint is registration metadata, not an untrusted candidate supplied
/// by a local SOCKS caller. NAT-traversal candidates are a separate future
/// control-plane contract.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct DirectPeerEndpoint {
    /// Public or privately routed DNS name/IP address approved by deployment policy.
    pub host: String,
    /// UDP/QUIC port.
    pub port: u16,
}

impl DirectPeerEndpoint {
    /// Validates a reachable-agent direct endpoint before gateway registration.
    pub fn validate(&self) -> Result<(), RelayError> {
        if self.port == 0 || self.host.is_empty() || self.host.len() > 253 {
            return Err(RelayError::new(
                RelayErrorCode::InvalidMessage,
                "direct peer endpoint is invalid",
            ));
        }
        if let Ok(address) = self.host.parse::<std::net::IpAddr>() {
            if address.is_unspecified() || address.is_loopback() || address.is_multicast() {
                return Err(RelayError::new(
                    RelayErrorCode::PolicyDenied,
                    "direct peer endpoint address is not routable",
                ));
            }
            return Ok(());
        }
        let valid_hostname = self.host != "localhost"
            && self
                .host
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.'))
            && !self.host.starts_with('.')
            && !self.host.ends_with('.')
            && !self.host.contains("..");
        if valid_hostname {
            Ok(())
        } else {
            Err(RelayError::new(
                RelayErrorCode::InvalidMessage,
                "direct peer endpoint hostname is invalid",
            ))
        }
    }
}

/// The source of a gateway-authorized NAT traversal path.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DirectCandidateKind {
    /// A peer's directly reachable interface address.
    Host,
    /// A STUN-observed public mapping for a peer interface.
    ServerReflexive,
    /// An allocation on a separately operated TURN relay.
    TurnRelay,
}

/// One bounded, policy-approved UDP path candidate.
///
/// Candidates are gateway control-plane metadata. They are never derived from
/// a SOCKS request and do not authorize a target or a peer by themselves.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct DirectPathCandidate {
    /// Stable, assignment-local candidate label used during nomination.
    pub foundation: String,
    /// How the endpoint was discovered or allocated.
    pub kind: DirectCandidateKind,
    /// Candidate UDP endpoint.
    pub endpoint: DirectPeerEndpoint,
    /// Gateway policy ordering; larger values are preferred.
    pub priority: u32,
}

impl DirectPathCandidate {
    /// Validates bounded candidate metadata before forwarding it to a peer.
    pub fn validate(&self) -> Result<(), RelayError> {
        if self.foundation.is_empty()
            || self.foundation.len() > 64
            || !self
                .foundation
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
            || self.priority == 0
        {
            return Err(RelayError::new(
                RelayErrorCode::InvalidMessage,
                "direct path candidate is invalid",
            ));
        }
        self.endpoint.validate()
    }
}

/// Assignment-bound candidates exchanged through the gateway control plane.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct DirectCandidateSet {
    /// Gateway assignment that exclusively owns these candidates.
    pub assignment_id: String,
    /// Monotonic generation used after network-path changes or NAT rebinding.
    pub generation: u64,
    /// Candidate expiry in Unix milliseconds; it must not outlive the grant.
    pub expires_at_ms: u64,
    /// Bounded candidates authorized for the selected peer pair.
    pub candidates: Vec<DirectPathCandidate>,
}

impl DirectCandidateSet {
    /// Validates the candidate set independently of transport negotiation.
    pub fn validate(
        &self,
        grant_assignment_id: &str,
        grant_expires_at_ms: u64,
    ) -> Result<(), RelayError> {
        if self.assignment_id != grant_assignment_id
            || self.generation == 0
            || self.expires_at_ms == 0
            || self.expires_at_ms > grant_expires_at_ms
            || self.candidates.is_empty()
            || self.candidates.len() > 32
        {
            return Err(RelayError::new(
                RelayErrorCode::InvalidMessage,
                "direct candidate set is invalid",
            ));
        }
        let mut foundations = std::collections::HashSet::new();
        for candidate in &self.candidates {
            candidate.validate()?;
            if !foundations.insert(&candidate.foundation) {
                return Err(RelayError::new(
                    RelayErrorCode::InvalidMessage,
                    "direct candidate foundations must be unique",
                ));
            }
        }
        Ok(())
    }
}

/// One gateway-managed device-participant permission for an ingress agent.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct AgentRelayClientBinding {
    /// Selected relay participant identifier.
    pub client_id: String,
    /// Egress labels that this agent may use through the participant.
    pub egress_labels: Vec<String>,
    /// Capabilities the binding permits, such as `native_tcp` and `native_udp`.
    pub capabilities: Vec<String>,
    /// Higher priorities are preferred for new assignments.
    pub priority: u16,
    /// Whether the binding can receive new assignments.
    pub enabled: bool,
}

impl AgentRelayClientBinding {
    /// Returns whether this binding permits an operation requiring the supplied
    /// egress label and capabilities.
    pub fn permits(&self, egress_label: &str, required_capabilities: &[String]) -> bool {
        self.enabled
            && self.egress_labels.iter().any(|label| label == egress_label)
            && required_capabilities.iter().all(|capability| {
                self.capabilities
                    .iter()
                    .any(|approved| approved == capability)
            })
    }

    fn validate(&self) -> Result<(), RelayError> {
        valid_identifier(&self.client_id, "bound relay client identifier")?;
        if self.egress_labels.is_empty() || self.capabilities.is_empty() {
            return Err(RelayError::new(
                RelayErrorCode::InvalidMessage,
                "agent relay-client binding requires egress labels and capabilities",
            ));
        }
        for label in &self.egress_labels {
            valid_identifier(label, "bound egress label")?;
        }
        for capability in &self.capabilities {
            valid_identifier(capability, "bound capability")?;
        }
        Ok(())
    }
}

/// Gateway-managed bindings limiting an ingress agent to named relay participants.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct IngressAgentBindings {
    /// Exact tenant/test-run scope.
    pub scope: RelayScope,
    /// Enrolled ingress-agent identifier.
    pub agent_id: String,
    /// Monotonic gateway revision; changes invalidate new grants from old revisions.
    pub revision: u64,
    /// Peer that initiates direct QUIC for this ingress agent. Absent records
    /// preserve desktop-agent compatibility.
    #[serde(default = "default_direct_dial_role")]
    pub dial_role: DirectDialRole,
    /// Permitted relay participants.
    pub clients: Vec<AgentRelayClientBinding>,
}

fn default_direct_dial_role() -> DirectDialRole {
    DirectDialRole::AgentDialsRelay
}

impl IngressAgentBindings {
    /// Validates the binding set before gateway installation.
    pub fn validate(&self) -> Result<(), RelayError> {
        valid_identifier(&self.agent_id, "ingress agent identifier")?;
        if self.revision == 0 || self.clients.is_empty() {
            return Err(RelayError::new(
                RelayErrorCode::InvalidMessage,
                "ingress-agent bindings require a revision and at least one client",
            ));
        }
        let mut client_ids = std::collections::HashSet::new();
        for client in &self.clients {
            client.validate()?;
            if !client_ids.insert(client.client_id.as_str()) {
                return Err(RelayError::new(
                    RelayErrorCode::InvalidMessage,
                    "ingress-agent bindings contain a duplicate client",
                ));
            }
        }
        Ok(())
    }
}

/// Thread-safe control-plane store for scoped ingress-agent device bindings.
///
/// Durable persistence and administrative authorization are host concerns. This
/// contract store enforces the critical data-plane rule: an agent can only be
/// assigned an explicitly bound participant.
#[derive(Clone, Default)]
pub struct IngressAgentBindingRegistry {
    bindings: Arc<Mutex<HashMap<(RelayScope, String), IngressAgentBindings>>>,
}

/// Thread-safe registry of peer public identities, keyed by scope and enrolled
/// client ID. Private keys never enter this registry.
#[derive(Clone, Default)]
pub struct DirectPeerIdentityRegistry {
    identities: Arc<Mutex<HashMap<(RelayScope, String), DirectPeerIdentity>>>,
    endpoints: Arc<Mutex<HashMap<(RelayScope, String), DirectPeerEndpoint>>>,
}

impl DirectPeerIdentityRegistry {
    /// Registers or rotates a public peer identity after enrollment validation.
    pub fn register(
        &self,
        scope: RelayScope,
        identity: DirectPeerIdentity,
    ) -> Result<(), RelayError> {
        identity.validate()?;
        let mut identities = self.identities.lock().map_err(|_| {
            RelayError::new(
                RelayErrorCode::InvalidMessage,
                "peer-identity lock poisoned",
            )
        })?;
        identities.insert((scope, identity.peer_id.clone()), identity);
        Ok(())
    }

    /// Resolves the registered public identity for an enrolled peer.
    pub fn get(&self, scope: &RelayScope, peer_id: &str) -> Result<DirectPeerIdentity, RelayError> {
        self.identities
            .lock()
            .map_err(|_| {
                RelayError::new(
                    RelayErrorCode::InvalidMessage,
                    "peer-identity lock poisoned",
                )
            })?
            .get(&(scope.clone(), peer_id.to_owned()))
            .cloned()
            .ok_or_else(|| {
                RelayError::new(
                    RelayErrorCode::Unauthorized,
                    "direct peer has no registered public identity in this scope",
                )
            })
    }

    /// Registers a deployment-approved reachable direct endpoint for a peer.
    pub fn register_endpoint(
        &self,
        scope: RelayScope,
        peer_id: &str,
        endpoint: DirectPeerEndpoint,
    ) -> Result<(), RelayError> {
        endpoint.validate()?;
        self.get(&scope, peer_id)?;
        self.endpoints
            .lock()
            .map_err(|_| {
                RelayError::new(
                    RelayErrorCode::InvalidMessage,
                    "peer-endpoint lock poisoned",
                )
            })?
            .insert((scope, peer_id.to_owned()), endpoint);
        Ok(())
    }

    /// Returns the deployment-approved endpoint for a peer.
    pub fn endpoint(
        &self,
        scope: &RelayScope,
        peer_id: &str,
    ) -> Result<DirectPeerEndpoint, RelayError> {
        self.endpoints
            .lock()
            .map_err(|_| {
                RelayError::new(
                    RelayErrorCode::InvalidMessage,
                    "peer-endpoint lock poisoned",
                )
            })?
            .get(&(scope.clone(), peer_id.to_owned()))
            .cloned()
            .ok_or_else(|| {
                RelayError::new(
                    RelayErrorCode::ClientUnavailable,
                    "direct peer has no reachable endpoint in this scope",
                )
            })
    }
}

impl IngressAgentBindingRegistry {
    /// Installs a complete replacement binding set after administrative policy validation.
    pub fn install(&self, bindings: IngressAgentBindings) -> Result<(), RelayError> {
        bindings.validate()?;
        let key = (bindings.scope.clone(), bindings.agent_id.clone());
        let mut all = self.bindings.lock().map_err(|_| {
            RelayError::new(
                RelayErrorCode::InvalidMessage,
                "agent-binding lock poisoned",
            )
        })?;
        if all
            .get(&key)
            .is_some_and(|existing| bindings.revision <= existing.revision)
        {
            return Err(RelayError::new(
                RelayErrorCode::InvalidMessage,
                "ingress-agent binding revision must increase",
            ));
        }
        all.insert(key, bindings);
        Ok(())
    }

    /// Atomically replaces every agent-to-relay binding with a fully
    /// validated desired-state set.
    ///
    /// A removed binding immediately becomes ineligible for new assignments.
    /// Existing direct streams are unaffected; callers must apply an explicit
    /// revocation policy when they need to close them. Reinstalling an
    /// identical revision is idempotent, while a changed or lower revision is
    /// rejected to prevent an accidental stale-profile rollback.
    pub fn replace_all(&self, bindings: Vec<IngressAgentBindings>) -> Result<(), RelayError> {
        let mut replacement = HashMap::new();
        for binding in bindings {
            binding.validate()?;
            let key = (binding.scope.clone(), binding.agent_id.clone());
            if replacement.insert(key, binding).is_some() {
                return Err(RelayError::new(
                    RelayErrorCode::InvalidMessage,
                    "direct binding replacement contains a duplicate agent scope",
                ));
            }
        }
        let mut all = self.bindings.lock().map_err(|_| {
            RelayError::new(
                RelayErrorCode::InvalidMessage,
                "agent-binding lock poisoned",
            )
        })?;
        for (key, replacement_binding) in &replacement {
            if let Some(existing) = all.get(key) {
                if replacement_binding.revision < existing.revision
                    || (replacement_binding.revision == existing.revision
                        && replacement_binding != existing)
                {
                    return Err(RelayError::new(
                        RelayErrorCode::InvalidMessage,
                        "ingress-agent binding replacement must not lower or alter a revision",
                    ));
                }
            }
        }
        *all = replacement;
        Ok(())
    }

    /// Returns bindings eligible for a new assignment, sorted by descending
    /// priority and stable client identifier. It never returns an unbound client.
    pub fn eligible(
        &self,
        scope: &RelayScope,
        agent_id: &str,
        egress_label: &str,
        required_capabilities: &[String],
    ) -> Result<(u64, Vec<AgentRelayClientBinding>), RelayError> {
        let all = self.bindings.lock().map_err(|_| {
            RelayError::new(
                RelayErrorCode::InvalidMessage,
                "agent-binding lock poisoned",
            )
        })?;
        let bindings = all
            .get(&(scope.clone(), agent_id.to_owned()))
            .ok_or_else(|| {
                RelayError::new(
                    RelayErrorCode::Unauthorized,
                    "ingress agent has no relay-client bindings in this scope",
                )
            })?;
        let mut eligible: Vec<_> = bindings
            .clients
            .iter()
            .filter(|client| client.permits(egress_label, required_capabilities))
            .cloned()
            .collect();
        eligible.sort_by(|left, right| {
            right
                .priority
                .cmp(&left.priority)
                .then_with(|| left.client_id.cmp(&right.client_id))
        });
        if eligible.is_empty() {
            return Err(RelayError::new(
                RelayErrorCode::PolicyDenied,
                "ingress agent has no eligible relay-client binding for this route",
            ));
        }
        Ok((bindings.revision, eligible))
    }
}

impl DirectPeerIdentity {
    /// Verifies that the identity is non-empty and safe for control-plane use.
    pub fn validate(&self) -> Result<(), RelayError> {
        valid_identifier(&self.peer_id, "peer identifier")?;
        let fingerprint = self.public_key_fingerprint.as_bytes();
        if fingerprint.len() != 64 || !fingerprint.iter().all(u8::is_ascii_hexdigit) {
            return Err(RelayError::new(
                RelayErrorCode::InvalidToken,
                "peer key fingerprint is invalid",
            ));
        }
        Ok(())
    }
}

/// A gateway-authorized direct data-plane session.
///
/// This is a claim object, not an enrollment credential. A gateway signs it
/// through [`DirectSessionGrantIssuer`] and both peers verify it through
/// [`DirectSessionGrantVerifier`] before opening a direct connection or target
/// flow.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct DirectSessionGrant {
    /// Protocol version for this grant contract.
    pub version: u16,
    /// Signed grant identifier, unique per authorization issuance.
    pub grant_id: String,
    /// Stable assignment identifier shared by control and data planes.
    pub assignment_id: String,
    /// Gateway issuer identifier.
    pub issuer: String,
    /// Intended direct-tunnel audience.
    pub audience: String,
    /// Exact tenant/test-run boundary.
    pub scope: RelayScope,
    /// Authorized ingress agent identity.
    pub agent: DirectPeerIdentity,
    /// Authorized selected relay participant identity.
    pub relay: DirectPeerIdentity,
    /// Gateway-authorized initiator for the mutually authenticated QUIC connection.
    pub dial_role: DirectDialRole,
    /// Selected transport. Direct peers reject grants for another transport.
    pub transport: PeerTransportKind,
    /// Authorized operation.
    pub operation: DirectOperation,
    /// Gateway policy label for the target egress.
    pub egress_label: String,
    /// Exact target authority or request target binding.
    pub target: String,
    /// Optional platform-asserted application identity restriction.
    pub source_application_id: Option<String>,
    /// Maximum number of flows this grant permits on its peer connection.
    pub maximum_flows: u32,
    /// Maximum bytes in either direction for each authorized flow.
    pub maximum_direction_bytes: u64,
    /// Gateway-issued time in Unix milliseconds.
    pub issued_at_ms: u64,
    /// Earliest valid time in Unix milliseconds.
    pub not_before_ms: u64,
    /// Expiry in Unix milliseconds.
    pub expires_at_ms: u64,
    /// One-time opaque nonce used to prevent grant replay.
    pub nonce: String,
    /// Gateway revocation generation checked by both peers.
    pub revocation_generation: u64,
}

/// A bounded stream class allowed by a persistent browser-agent pairing.
///
/// Browser pairings use a distinct grant because they authorize a durable
/// control session and multiple policy-checked egress flows. They must never
/// be represented as a target-bound [`DirectSessionGrant`].
#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum BrowserPairStreamClass {
    /// Typed browser commands, observations, frames, and lifecycle events.
    Control,
    /// Browser-originated TCP or TLS-over-TCP flows opened at the relay.
    EgressTcp,
    /// Browser-originated UDP associations opened at the relay.
    EgressUdp,
}

/// Typed message carried over the persistent browser control stream.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum BrowserControlMessageKind {
    /// A user-directed browser command such as navigate, observe, or act.
    Command,
    /// A bounded semantic observation from the current browser generation.
    Observation,
    /// A screenshot or encoded frame for the remote browser view.
    Frame,
    /// The result of a previously dispatched action, including unknown outcomes.
    ActionOutcome,
    /// Browser instance lifecycle transition.
    InstanceLifecycle,
}

/// Destination limits enforced by the mobile relay for browser egress.
///
/// By default, hosts are exact lowercase DNS names. A policy may explicitly
/// allow every public DNS hostname while still constraining ports, flows, and
/// bytes. IP literals and suffix matching are unsupported.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct BrowserEgressPolicy {
    /// Exact lowercase DNS names the browser may reach.
    pub allowed_hosts: Vec<String>,
    /// Permit any DNS hostname whose resolved addresses pass the mobile
    /// relay's public-unicast checks. When true, `allowed_hosts` must be empty.
    #[serde(default)]
    pub allow_any_public_host: bool,
    /// Destination ports permitted by this policy.
    pub allowed_ports: Vec<u16>,
    /// Maximum concurrent TCP flows and UDP associations combined.
    pub maximum_flows: u32,
    /// Maximum bytes in either direction for one flow or association.
    pub maximum_direction_bytes: u64,
    /// Maximum aggregate bytes in either direction for this pairing.
    pub maximum_pair_bytes: u64,
}

impl BrowserEgressPolicy {
    /// Validates bounded destination policy before grant issuance or use.
    pub fn validate(&self) -> Result<(), RelayError> {
        if self.allowed_hosts.len() > 256
            || (self.allow_any_public_host && !self.allowed_hosts.is_empty())
            || (!self.allow_any_public_host && self.allowed_hosts.is_empty())
            || self.allowed_ports.is_empty()
            || self.allowed_ports.len() > 32
            || self.maximum_flows == 0
            || self.maximum_flows > 1_024
            || self.maximum_direction_bytes == 0
            || self.maximum_pair_bytes < self.maximum_direction_bytes
        {
            return Err(RelayError::new(
                RelayErrorCode::PolicyDenied,
                "browser egress policy limits are invalid",
            ));
        }
        let mut hosts = std::collections::HashSet::new();
        for host in &self.allowed_hosts {
            if host.is_empty()
                || host.len() > 253
                || host != &host.to_ascii_lowercase()
                || host.parse::<std::net::IpAddr>().is_ok()
                || host.starts_with('.')
                || host.ends_with('.')
                || host.contains("..")
                || !host
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.'))
                || !hosts.insert(host)
            {
                return Err(RelayError::new(
                    RelayErrorCode::PolicyDenied,
                    "browser egress host policy is invalid",
                ));
            }
        }
        let mut ports = std::collections::HashSet::new();
        if self
            .allowed_ports
            .iter()
            .any(|port| *port == 0 || !ports.insert(*port))
        {
            return Err(RelayError::new(
                RelayErrorCode::PolicyDenied,
                "browser egress port policy is invalid",
            ));
        }
        Ok(())
    }

    /// Returns whether a hostname and port are permitted by this policy.
    pub fn permits(&self, host: &str, port: u16) -> bool {
        (self.allow_any_public_host || self.allowed_hosts.iter().any(|allowed| allowed == host))
            && self.allowed_ports.contains(&port)
    }
}

/// Gateway-signed authorization for a persistent agent-to-mobile browser pair.
///
/// This capability is deliberately separate from [`DirectSessionGrant`]. It
/// binds both peer identities and typed stream classes, and bounds egress at
/// the phone relay for the complete pairing lifetime.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct BrowserAgentPairingGrant {
    /// Protocol version for this persistent-pair grant.
    pub version: u16,
    /// Unique grant identifier.
    pub grant_id: String,
    /// Stable pairing identifier shared by both peers.
    pub pairing_id: String,
    /// Gateway issuer identifier.
    pub issuer: String,
    /// Intended persistent browser-pair audience.
    pub audience: String,
    /// Exact tenant/test-run boundary.
    pub scope: RelayScope,
    /// Authenticated owner of the browser pair.
    pub owner_id: String,
    /// Authenticated mobile device identifier.
    pub device_id: String,
    /// Authorized browser agent identity.
    pub agent: DirectPeerIdentity,
    /// Authorized mobile relay identity.
    pub relay: DirectPeerIdentity,
    /// Authorized initiator; the mobile relay dials the gateway-approved agent endpoint.
    pub dial_role: DirectDialRole,
    /// Allowed logical stream classes.
    pub allowed_streams: Vec<BrowserPairStreamClass>,
    /// Enforced phone-side browser egress policy.
    pub egress: BrowserEgressPolicy,
    /// Gateway-issued time in Unix milliseconds.
    pub issued_at_ms: u64,
    /// Earliest valid time in Unix milliseconds.
    pub not_before_ms: u64,
    /// Expiry in Unix milliseconds; bounded refresh requires fresh rendezvous.
    pub expires_at_ms: u64,
    /// One-time nonce preventing grant replay.
    pub nonce: String,
    /// Gateway revocation generation checked during the handshake.
    pub revocation_generation: u64,
}

impl BrowserAgentPairingGrant {
    /// Current persistent browser-pair grant version.
    pub const VERSION: u16 = 1;

    /// Validates grant claims after signature verification.
    pub fn validate(&self, expected: &BrowserPairingGrantValidation<'_>) -> Result<(), RelayError> {
        let invalid = || {
            RelayError::new(
                RelayErrorCode::InvalidToken,
                "browser pairing grant is invalid",
            )
        };
        if self.version != Self::VERSION
            || self.issuer != expected.issuer
            || self.audience != expected.audience
            || &self.scope != expected.scope
            || self.expires_at_ms <= expected.now_ms
            || self.not_before_ms
                > expected
                    .now_ms
                    .saturating_add(expected.not_before_clock_skew_ms)
            || self.issued_at_ms > self.expires_at_ms
            || self.not_before_ms > self.expires_at_ms
            || self.revocation_generation != expected.revocation_generation
            || self.dial_role != DirectDialRole::RelayDialsAgent
            || self.allowed_streams.is_empty()
            || self.allowed_streams.len() > 3
        {
            return Err(invalid());
        }
        for identifier in [
            &self.grant_id,
            &self.pairing_id,
            &self.issuer,
            &self.audience,
            &self.owner_id,
            &self.device_id,
            &self.nonce,
        ] {
            valid_identifier(identifier, "browser pairing claim")?;
        }
        self.agent.validate()?;
        self.relay.validate()?;
        if self.agent == self.relay
            || self.owner_id.trim().is_empty()
            || self.device_id.trim().is_empty()
        {
            return Err(invalid());
        }
        let mut streams = std::collections::HashSet::new();
        if self
            .allowed_streams
            .iter()
            .any(|stream| !streams.insert(*stream))
        {
            return Err(invalid());
        }
        self.egress.validate()?;
        Ok(())
    }

    /// Validates the grant for a peer after signature verification.
    pub fn validate_peer(
        &self,
        expected: &BrowserPairingGrantValidation<'_>,
        role: DirectPeerRole,
        identity: &DirectPeerIdentity,
    ) -> Result<(), RelayError> {
        self.validate(expected)?;
        let granted = match role {
            DirectPeerRole::IngressAgent => &self.agent,
            DirectPeerRole::RelayParticipant => &self.relay,
        };
        if granted != identity {
            return Err(RelayError::new(
                RelayErrorCode::Unauthorized,
                "browser pairing grant is not bound to this peer",
            ));
        }
        Ok(())
    }

    /// Returns whether the grant allows a typed stream class.
    pub fn allows_stream(&self, stream: BrowserPairStreamClass) -> bool {
        self.allowed_streams.contains(&stream)
    }
}

/// Expected immutable values used to validate a persistent pairing grant.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct BrowserPairingGrantValidation<'a> {
    /// Expected gateway issuer.
    pub issuer: &'a str,
    /// Expected persistent-pair audience.
    pub audience: &'a str,
    /// Expected tenant/test-run scope.
    pub scope: &'a RelayScope,
    /// Current Unix milliseconds.
    pub now_ms: u64,
    /// Bounded tolerance for issuer clock skew on `not_before_ms` only.
    pub not_before_clock_skew_ms: u64,
    /// Current gateway revocation generation.
    pub revocation_generation: u64,
}

/// Issues signed persistent browser-pair grants.
pub trait BrowserAgentPairingGrantIssuer: Send + Sync {
    /// Signs and returns a compact pairing-grant representation.
    fn issue(&self, grant: &BrowserAgentPairingGrant) -> Result<String, RelayError>;
}

/// Verifies the signature of a persistent browser-pair grant.
pub trait BrowserAgentPairingGrantVerifier: Send + Sync {
    /// Verifies and decodes a compact signed pairing grant.
    fn verify(&self, encoded_grant: &str) -> Result<BrowserAgentPairingGrant, RelayError>;
}

/// Native-only browser-pair rendezvous material returned by the gateway.
///
/// The encoded grant and private agent endpoint must never be returned to the
/// app's WebView or included in discovery responses.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct BrowserAgentPairingAssignment {
    /// Opaque pairing identifier.
    pub pairing_id: String,
    /// Compact signed persistent-pair grant for native peer verification.
    pub encoded_grant: String,
    /// Gateway-registered agent endpoint to which the mobile relay dials.
    pub agent_endpoint: DirectPeerEndpoint,
    /// Grant expiry in Unix milliseconds.
    pub expires_at_ms: u64,
}

/// Gateway authority that issues persistent browser-pair grants from registered identities.
pub struct BrowserAgentPairingGrantAuthority {
    issuer: String,
    audience: String,
    ttl_ms: u64,
    allowed_streams: Vec<BrowserPairStreamClass>,
    egress: BrowserEgressPolicy,
    identities: DirectPeerIdentityRegistry,
    signer: Arc<dyn BrowserAgentPairingGrantIssuer>,
    sequence: AtomicU64,
}

impl BrowserAgentPairingGrantAuthority {
    /// Creates the grant authority with fixed deployment policy and bounded lifetime.
    pub fn new(
        issuer: impl Into<String>,
        audience: impl Into<String>,
        ttl_ms: u64,
        allowed_streams: Vec<BrowserPairStreamClass>,
        egress: BrowserEgressPolicy,
        identities: DirectPeerIdentityRegistry,
        signer: Arc<dyn BrowserAgentPairingGrantIssuer>,
    ) -> Result<Self, RelayError> {
        let issuer = issuer.into();
        let audience = audience.into();
        valid_identifier(&issuer, "browser pairing issuer")?;
        valid_identifier(&audience, "browser pairing audience")?;
        if ttl_ms == 0
            || ttl_ms > 24 * 60 * 60 * 1_000
            || allowed_streams.is_empty()
            || allowed_streams.len() > 3
        {
            return Err(RelayError::new(
                RelayErrorCode::InvalidMessage,
                "browser pairing authority limits are invalid",
            ));
        }
        let mut unique_streams = std::collections::HashSet::new();
        if allowed_streams
            .iter()
            .any(|stream| !unique_streams.insert(*stream))
        {
            return Err(RelayError::new(
                RelayErrorCode::InvalidMessage,
                "browser pairing stream policy contains duplicates",
            ));
        }
        egress.validate()?;
        Ok(Self {
            issuer,
            audience,
            ttl_ms,
            allowed_streams,
            egress,
            identities,
            signer,
            sequence: AtomicU64::new(1),
        })
    }

    /// Issues a one-time signed grant for gateway-authenticated identities.
    ///
    /// The caller must authenticate the owner, verify agent eligibility,
    /// reserve pairing capacity, and create `pairing_id` before calling this
    /// method. Peer identities and the agent endpoint come only from the
    /// gateway's registry.
    pub fn issue(
        &self,
        scope: RelayScope,
        owner_id: &str,
        device_id: &str,
        agent_peer_id: &str,
        relay_peer_id: &str,
        pairing_id: &str,
        now_ms: u64,
        revocation_generation: u64,
    ) -> Result<BrowserAgentPairingAssignment, RelayError> {
        valid_identifier(owner_id, "browser pairing owner")?;
        valid_identifier(device_id, "browser pairing device")?;
        valid_identifier(pairing_id, "browser pairing identifier")?;
        let agent = self.identities.get(&scope, agent_peer_id)?;
        let relay = self.identities.get(&scope, relay_peer_id)?;
        if agent == relay {
            return Err(RelayError::new(
                RelayErrorCode::Unauthorized,
                "browser pairing peers must be distinct",
            ));
        }
        let agent_endpoint = self.identities.endpoint(&scope, agent_peer_id)?;
        let sequence = self.sequence.fetch_add(1, Ordering::Relaxed);
        let expires_at_ms = now_ms.saturating_add(self.ttl_ms);
        let grant = BrowserAgentPairingGrant {
            version: BrowserAgentPairingGrant::VERSION,
            grant_id: format!("browser-pair-grant-{sequence}"),
            pairing_id: pairing_id.into(),
            issuer: self.issuer.clone(),
            audience: self.audience.clone(),
            scope: scope.clone(),
            owner_id: owner_id.into(),
            device_id: device_id.into(),
            agent,
            relay,
            dial_role: DirectDialRole::RelayDialsAgent,
            allowed_streams: self.allowed_streams.clone(),
            egress: self.egress.clone(),
            issued_at_ms: now_ms,
            not_before_ms: now_ms,
            expires_at_ms,
            nonce: format!("browser-pair-nonce-{sequence}-{revocation_generation}"),
            revocation_generation,
        };
        grant.validate(&BrowserPairingGrantValidation {
            issuer: &self.issuer,
            audience: &self.audience,
            scope: &scope,
            now_ms,
            not_before_clock_skew_ms: 0,
            revocation_generation,
        })?;
        let encoded_grant = self.signer.issue(&grant)?;
        Ok(BrowserAgentPairingAssignment {
            pairing_id: pairing_id.into(),
            encoded_grant,
            agent_endpoint,
            expires_at_ms,
        })
    }
}

impl DirectSessionGrant {
    /// Current grant wire version.
    pub const VERSION: u16 = 2;

    /// Validates invariant fields independent of signature verification.
    pub fn validate(&self, expected: &DirectGrantValidation<'_>) -> Result<(), RelayError> {
        // These diagnostics intentionally identify only the rejected claim
        // category, never its value or the signed grant.  A peer otherwise
        // has no actionable way to distinguish an expired grant from a stale
        // binding revision during a direct-path rendezvous.
        let claim_error = |detail| RelayError::new(RelayErrorCode::InvalidToken, detail);
        if self.version != Self::VERSION {
            return Err(claim_error("direct session grant version is unsupported"));
        }
        if self.issuer != expected.issuer || self.audience != expected.audience {
            return Err(claim_error(
                "direct session grant issuer or audience does not match",
            ));
        }
        if &self.scope != expected.scope {
            return Err(claim_error("direct session grant scope does not match"));
        }
        if self.transport != expected.transport {
            return Err(claim_error("direct session grant transport does not match"));
        }
        if self.expires_at_ms <= expected.now_ms {
            return Err(claim_error("direct session grant has expired"));
        }
        if self.not_before_ms
            > expected
                .now_ms
                .saturating_add(expected.not_before_clock_skew_ms)
        {
            return Err(claim_error("direct session grant is not yet valid"));
        }
        if self.issued_at_ms > self.expires_at_ms || self.not_before_ms > self.expires_at_ms {
            return Err(claim_error("direct session grant lifetime is invalid"));
        }
        if self.revocation_generation != expected.revocation_generation {
            return Err(claim_error(
                "direct session grant revocation generation does not match",
            ));
        }
        if self.maximum_flows == 0 || self.maximum_direction_bytes == 0 {
            return Err(claim_error("direct session grant limits are invalid"));
        }
        valid_identifier(&self.grant_id, "grant identifier")?;
        valid_identifier(&self.assignment_id, "assignment identifier")?;
        valid_identifier(&self.issuer, "grant issuer")?;
        valid_identifier(&self.audience, "grant audience")?;
        valid_identifier(&self.egress_label, "egress label")?;
        valid_identifier(&self.nonce, "grant nonce")?;
        if self.target.is_empty() || self.target.len() > 4_096 || self.target.contains('\0') {
            return Err(RelayError::new(
                RelayErrorCode::InvalidToken,
                "direct session target binding is invalid",
            ));
        }
        self.agent.validate()?;
        self.relay.validate()?;
        if self.agent == self.relay {
            return Err(RelayError::new(
                RelayErrorCode::InvalidToken,
                "direct session peers must be distinct",
            ));
        }
        if let Some(application) = &self.source_application_id {
            valid_identifier(application, "source application identifier")?;
        }
        Ok(())
    }

    /// Validates this grant for one endpoint after signature verification.
    pub fn validate_peer(
        &self,
        expected: &DirectGrantValidation<'_>,
        role: DirectPeerRole,
        identity: &DirectPeerIdentity,
    ) -> Result<(), RelayError> {
        self.validate(expected)?;
        let granted = match role {
            DirectPeerRole::IngressAgent => &self.agent,
            DirectPeerRole::RelayParticipant => &self.relay,
        };
        if granted != identity {
            return Err(RelayError::new(
                RelayErrorCode::Unauthorized,
                "direct session grant is not bound to this peer",
            ));
        }
        Ok(())
    }
}

/// Expected immutable values for direct-session grant validation.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DirectGrantValidation<'a> {
    /// Expected gateway issuer.
    pub issuer: &'a str,
    /// Expected tunnel audience.
    pub audience: &'a str,
    /// Expected tenant/test-run scope.
    pub scope: &'a RelayScope,
    /// Expected transport.
    pub transport: PeerTransportKind,
    /// Current Unix milliseconds.
    pub now_ms: u64,
    /// Bounded tolerance for an issuer clock ahead of this peer.  This affects
    /// only `not_before_ms`; expiration is always checked against `now_ms`.
    pub not_before_clock_skew_ms: u64,
    /// Current gateway revocation generation for the scope/peer binding.
    pub revocation_generation: u64,
}

/// Issues a signed direct-session grant.
pub trait DirectSessionGrantIssuer: Send + Sync {
    /// Signs and returns a compact grant representation.
    fn issue(&self, grant: &DirectSessionGrant) -> Result<String, RelayError>;
}

/// Verifies a signed direct-session grant.
pub trait DirectSessionGrantVerifier: Send + Sync {
    /// Verifies signature/key selection and returns the claims.
    fn verify(&self, encoded_grant: &str) -> Result<DirectSessionGrant, RelayError>;
}

/// A direct session assignment returned to an authenticated ingress agent.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DirectAssignment {
    /// Gateway routing assignment used for capacity accounting and audit.
    pub assignment: DispatchAssignment,
    /// Signed compact session grant delivered to both selected peers.
    pub encoded_grant: String,
    /// Signed policy for which peer initiates the direct QUIC connection.
    pub dial_role: DirectDialRole,
    /// Registered selected relay identity required by the peer transport.
    pub relay: DirectPeerIdentity,
    /// Gateway-approved endpoint for the peer selected by [`Self::dial_role`].
    ///
    pub relay_endpoint: DirectPeerEndpoint,
    /// Gateway-authorized direct, STUN-derived, or TURN path candidates.
    pub candidates: Vec<DirectPathCandidate>,
    /// Gateway-authorized candidates delivered to the relay peer. These may
    /// differ from `candidates` when a deployment exposes TURN through a
    /// public endpoint to devices and a private endpoint to its agents.
    pub relay_candidates: Vec<DirectPathCandidate>,
    /// Optional short-lived credentials for the assignment's TURN candidate.
    pub turn_credentials: Option<TurnRestCredentials>,
}

/// Transport material requested by relay policy after a direct assignment has
/// already been authorized.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DirectPathExtensionRequest<'a> {
    /// Stable authorized assignment identifier.
    pub assignment_id: &'a str,
    /// Selected relay-client peer identifier.
    pub relay_peer_id: &'a str,
    /// Grant expiry in Unix seconds.
    pub expires_at_seconds: u64,
    /// Current gateway time in Unix seconds.
    pub now_seconds: u64,
}

/// Transport candidates and credentials contributed by one relay extension.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DirectPathExtensionOffer {
    /// Candidates delivered to the agent.
    pub agent_candidates: Vec<DirectPathCandidate>,
    /// Candidates delivered to the relay peer.
    pub relay_candidates: Vec<DirectPathCandidate>,
    /// Optional credentials for the contributed candidate set.
    pub turn_credentials: Option<TurnRestCredentials>,
}

/// Optional direct-path capability provider for the relay.
///
/// Relay authorization remains independent of transport deployment. An
/// extension receives only an already-authorized assignment and can contribute
/// candidates; it cannot select peers, modify policy, or carry relay payloads.
pub trait DirectPathExtension: Send + Sync {
    /// Returns bounded transport material for one authorized assignment.
    fn offer(
        &self,
        request: DirectPathExtensionRequest<'_>,
    ) -> Result<DirectPathExtensionOffer, RelayError>;
}

/// Adapter that makes the deployment-neutral TURN/STUN crate a relay path extension.
#[derive(Clone, Debug)]
pub struct TurnStunRelayExtension {
    extension: crate::turn::TurnStunExtension,
}

impl TurnStunRelayExtension {
    /// Wraps a standalone TURN/STUN deployment extension for relay use.
    pub fn new(extension: crate::turn::TurnStunExtension) -> Self {
        Self { extension }
    }
}

impl DirectPathExtension for TurnStunRelayExtension {
    fn offer(
        &self,
        request: DirectPathExtensionRequest<'_>,
    ) -> Result<DirectPathExtensionOffer, RelayError> {
        let offer = self.extension.offer(
            request.assignment_id,
            request.relay_peer_id,
            request.expires_at_seconds,
            request.now_seconds,
        )?;
        Ok(DirectPathExtensionOffer {
            agent_candidates: vec![DirectPathCandidate {
                foundation: "assignment-turn-relay".into(),
                kind: DirectCandidateKind::TurnRelay,
                endpoint: DirectPeerEndpoint {
                    host: offer.agent.host,
                    port: offer.agent.port,
                },
                priority: 1,
            }],
            relay_candidates: vec![DirectPathCandidate {
                foundation: "assignment-turn-relay".into(),
                kind: DirectCandidateKind::TurnRelay,
                endpoint: DirectPeerEndpoint {
                    host: offer.device.host,
                    port: offer.device.port,
                },
                priority: 1,
            }],
            turn_credentials: Some(offer.credentials),
        })
    }
}

/// Gateway-owned authority that constructs and signs direct-session grants.
///
/// It intentionally consumes an already selected [`DispatchAssignment`]. This
/// keeps policy/capacity selection in the router and prevents a caller from
/// minting a direct grant for an arbitrary relay participant.
pub struct DirectSessionGrantAuthority {
    issuer: String,
    audience: String,
    ttl_ms: u64,
    maximum_flows: u32,
    maximum_direction_bytes: u64,
    bindings: Arc<IngressAgentBindingRegistry>,
    identities: DirectPeerIdentityRegistry,
    signer: Arc<dyn DirectSessionGrantIssuer>,
    nonce_sequence: AtomicU64,
    path_extension: Option<Arc<dyn DirectPathExtension>>,
}

impl DirectSessionGrantAuthority {
    /// Creates a direct grant authority with bounded grant and per-flow limits.
    pub fn new(
        issuer: impl Into<String>,
        audience: impl Into<String>,
        ttl_ms: u64,
        maximum_flows: u32,
        maximum_direction_bytes: u64,
        bindings: Arc<IngressAgentBindingRegistry>,
        identities: DirectPeerIdentityRegistry,
        signer: Arc<dyn DirectSessionGrantIssuer>,
    ) -> Result<Self, RelayError> {
        let issuer = issuer.into();
        let audience = audience.into();
        valid_identifier(&issuer, "direct grant issuer")?;
        valid_identifier(&audience, "direct grant audience")?;
        if ttl_ms == 0 || maximum_flows == 0 || maximum_direction_bytes == 0 {
            return Err(RelayError::new(
                RelayErrorCode::InvalidMessage,
                "direct grant authority limits must be non-zero",
            ));
        }
        Ok(Self {
            issuer,
            audience,
            ttl_ms,
            maximum_flows,
            maximum_direction_bytes,
            bindings,
            identities,
            signer,
            nonce_sequence: AtomicU64::new(1),
            path_extension: None,
        })
    }

    /// Enables assignment-scoped TURN fallback using a separately deployed
    /// coturn service. The secret is retained only by the gateway authority.
    pub fn with_turn_relay(
        mut self,
        endpoint: DirectPeerEndpoint,
        shared_secret: Vec<u8>,
    ) -> Result<Self, RelayError> {
        self.configure_turn_relay(endpoint, shared_secret, "product-os-relay".into())?;
        Ok(self)
    }

    /// Enables TURN fallback with the explicit coturn realm used by this
    /// deployment. Both peers receive this value with each short-lived
    /// assignment credential, avoiding a hidden realm convention.
    pub fn with_turn_relay_realm(
        mut self,
        endpoint: DirectPeerEndpoint,
        shared_secret: Vec<u8>,
        realm: impl Into<String>,
    ) -> Result<Self, RelayError> {
        self.configure_turn_relay(endpoint, shared_secret, realm.into())?;
        Ok(self)
    }

    /// Enables TURN fallback with an optional agent-private service endpoint.
    ///
    /// Both endpoints represent the same TURN service and use the same
    /// assignment-scoped REST credentials. This accommodates split-horizon
    /// networking without making the gateway a data-plane hop.
    pub fn with_turn_relay_endpoints_realm(
        self,
        relay_endpoint: DirectPeerEndpoint,
        agent_endpoint: DirectPeerEndpoint,
        shared_secret: Vec<u8>,
        realm: impl Into<String>,
    ) -> Result<Self, RelayError> {
        let extension = crate::turn::TurnStunExtension::new(
            crate::turn::TurnServiceEndpoints {
                device: crate::turn::TurnServiceEndpoint {
                    host: relay_endpoint.host,
                    port: relay_endpoint.port,
                },
                agent: crate::turn::TurnServiceEndpoint {
                    host: agent_endpoint.host,
                    port: agent_endpoint.port,
                },
            },
            shared_secret,
            realm,
        )?;
        Ok(self.with_path_extension(Arc::new(TurnStunRelayExtension::new(extension))))
    }

    fn configure_turn_relay(
        &mut self,
        endpoint: DirectPeerEndpoint,
        shared_secret: Vec<u8>,
        realm: String,
    ) -> Result<(), RelayError> {
        let agent_endpoint = endpoint.clone();
        let extension = crate::turn::TurnStunExtension::new(
            crate::turn::TurnServiceEndpoints {
                device: crate::turn::TurnServiceEndpoint {
                    host: endpoint.host,
                    port: endpoint.port,
                },
                agent: crate::turn::TurnServiceEndpoint {
                    host: agent_endpoint.host,
                    port: agent_endpoint.port,
                },
            },
            shared_secret,
            realm,
        )?;
        self.path_extension = Some(Arc::new(TurnStunRelayExtension::new(extension)));
        Ok(())
    }

    /// Installs an independent direct-path capability extension.
    pub fn with_path_extension(mut self, extension: Arc<dyn DirectPathExtension>) -> Self {
        self.path_extension = Some(extension);
        self
    }

    /// Registers or rotates a relay's public direct identity after the
    /// gateway has completed authenticated enrollment. This is deliberately
    /// limited to the configured scope and does not grant an agent binding or
    /// issue a dispatch by itself.
    pub fn register_relay_identity(
        &self,
        scope: RelayScope,
        identity: DirectPeerIdentity,
    ) -> Result<(), RelayError> {
        self.identities.register(scope, identity)
    }

    /// Registers a deployment-owned endpoint after an authenticated relay
    /// identity has been installed. This is intentionally coupled to the
    /// identity registry: callers cannot advertise a dial target without a
    /// corresponding certificate fingerprint bound to the same scope.
    pub fn register_relay_endpoint(
        &self,
        scope: RelayScope,
        peer_id: &str,
        endpoint: DirectPeerEndpoint,
    ) -> Result<(), RelayError> {
        self.identities.register_endpoint(scope, peer_id, endpoint)
    }

    /// Issues a signed direct QUIC grant for the gateway-selected assignment.
    pub fn issue(
        &self,
        agent_id: &str,
        request: &DispatchRequest,
        assignment: DispatchAssignment,
        now_ms: u64,
    ) -> Result<DirectAssignment, RelayError> {
        if request.scope != assignment.scope || request.dispatch_id != assignment.dispatch_id {
            return Err(RelayError::new(
                RelayErrorCode::InvalidMessage,
                "direct grant request does not match the router assignment",
            ));
        }
        let operation = match request.operation {
            RelayOperation::RawTcp => DirectOperation::Tcp,
            RelayOperation::RawUdp => DirectOperation::Udp,
            RelayOperation::Http => DirectOperation::Http,
            RelayOperation::WebSocket => DirectOperation::WebSocket,
        };
        let required_capabilities = operation_capabilities(operation);
        let (revision, permitted) = self.bindings.eligible(
            &request.scope,
            agent_id,
            &request.egress_label,
            &required_capabilities,
        )?;
        if !permitted
            .iter()
            .any(|binding| binding.client_id == assignment.client_id)
        {
            return Err(RelayError::new(
                RelayErrorCode::Unauthorized,
                "router selected a device that is not bound to this ingress agent",
            ));
        }
        let agent = self.identities.get(&request.scope, agent_id)?;
        let relay = self.identities.get(&request.scope, &assignment.client_id)?;
        let dial_role = self
            .bindings
            .bindings
            .lock()
            .map_err(|_| {
                RelayError::new(
                    RelayErrorCode::InvalidMessage,
                    "agent-binding lock poisoned",
                )
            })?
            .get(&(request.scope.clone(), agent_id.to_owned()))
            .map(|bindings| bindings.dial_role)
            .ok_or_else(|| {
                RelayError::new(
                    RelayErrorCode::Unauthorized,
                    "ingress agent has no relay-client bindings in this scope",
                )
            })?;
        let relay_endpoint = self
            .identities
            .endpoint(&request.scope, &assignment.client_id)?;
        let sequence = self.nonce_sequence.fetch_add(1, Ordering::Relaxed);
        let grant = DirectSessionGrant {
            version: DirectSessionGrant::VERSION,
            grant_id: format!("direct-grant-{sequence}"),
            // This identifier crosses the WSS control plane as `dispatch_id`
            // and keys the agent's pending QUIC tunnel pool.  It therefore
            // must be byte-for-byte identical to the assignment dispatch ID;
            // the routing attempt remains available on `DirectAssignment` for
            // audit/capacity accounting and must not leak into this rendezvous
            // key.
            assignment_id: assignment.dispatch_id.clone(),
            issuer: self.issuer.clone(),
            audience: self.audience.clone(),
            scope: request.scope.clone(),
            agent,
            relay: relay.clone(),
            dial_role,
            transport: PeerTransportKind::DirectQuic,
            operation,
            egress_label: request.egress_label.clone(),
            target: request.path.clone(),
            source_application_id: request.source_application_id.clone(),
            maximum_flows: self.maximum_flows,
            maximum_direction_bytes: self.maximum_direction_bytes,
            issued_at_ms: now_ms,
            not_before_ms: now_ms,
            expires_at_ms: now_ms.saturating_add(self.ttl_ms),
            nonce: format!("direct-nonce-{revision}-{sequence}"),
            revocation_generation: revision,
        };
        grant.validate(&DirectGrantValidation {
            issuer: &self.issuer,
            audience: &self.audience,
            scope: &request.scope,
            transport: PeerTransportKind::DirectQuic,
            now_ms,
            not_before_clock_skew_ms: 0,
            revocation_generation: revision,
        })?;
        let encoded_grant = self.signer.issue(&grant)?;
        let mut candidates = vec![DirectPathCandidate {
            foundation: "registered-dial-endpoint".into(),
            kind: DirectCandidateKind::Host,
            endpoint: relay_endpoint.clone(),
            priority: 100,
        }];
        let mut relay_candidates = candidates.clone();
        let turn_credentials = self
            .path_extension
            .as_ref()
            .map(|extension| {
                extension.offer(DirectPathExtensionRequest {
                    assignment_id: &grant.assignment_id,
                    relay_peer_id: &relay.peer_id,
                    expires_at_seconds: grant.expires_at_ms / 1_000,
                    now_seconds: now_ms / 1_000,
                })
            })
            .transpose()?
            .map(|offer| {
                candidates.extend(offer.agent_candidates);
                relay_candidates.extend(offer.relay_candidates);
                offer.turn_credentials
            })
            .flatten();
        Ok(DirectAssignment {
            assignment,
            encoded_grant,
            dial_role,
            relay,
            relay_endpoint,
            candidates,
            relay_candidates,
            turn_credentials,
        })
    }
}

fn operation_capabilities(operation: DirectOperation) -> Vec<String> {
    match operation {
        DirectOperation::Tcp => vec!["native_tcp".into()],
        DirectOperation::Udp => vec!["native_udp".into()],
        DirectOperation::Http => vec!["native_http".into()],
        DirectOperation::WebSocket => vec!["native_websocket".into()],
    }
}

/// Metadata-only status reported by a direct peer transport.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DirectTunnelStatus {
    /// Tunnel assignment identifier.
    pub assignment_id: String,
    /// Selected transport.
    pub transport: PeerTransportKind,
    /// Whether mutual peer authentication completed.
    pub authenticated: bool,
    /// Number of active TCP flows.
    pub active_tcp_flows: u32,
    /// Number of active UDP associations.
    pub active_udp_associations: u32,
    /// Aggregate agent-to-relay bytes.
    pub agent_to_device_bytes: u64,
    /// Aggregate device-to-agent bytes.
    pub device_to_agent_bytes: u64,
}

/// A direct peer connection that may multiplex authorized flows.
pub trait DirectPeerConnection: Send {
    /// Returns metadata-only status for the authenticated connection.
    fn status(&self) -> Result<DirectTunnelStatus, RelayError>;
    /// Opens one token-bound TCP flow. Implementations must not connect directly
    /// until the grant and peer identity have been validated.
    fn open_tcp(
        &mut self,
        grant: &DirectSessionGrant,
    ) -> Result<Box<dyn DirectTcpFlow>, RelayError>;
    /// Opens one token-bound UDP association. Implementations must not connect
    /// directly until the grant and peer identity have been validated.
    fn open_udp(
        &mut self,
        grant: &DirectSessionGrant,
    ) -> Result<Box<dyn DirectUdpAssociation>, RelayError>;
    /// Closes the peer connection and every active flow.
    fn close(&mut self) -> Result<(), RelayError>;
}

/// A full-duplex TCP flow inside a direct peer connection.
pub trait DirectTcpFlow: Send {
    /// Writes agent-to-relay or relay-to-agent bytes according to the peer role.
    fn write(&mut self, bytes: &[u8]) -> Result<(), RelayError>;
    /// Reads up to `maximum` bytes; an empty vector denotes EOF.
    fn read(&mut self, maximum: usize) -> Result<Vec<u8>, RelayError>;
    /// Half-closes the local write direction while retaining reads.
    fn shutdown_write(&mut self) -> Result<(), RelayError>;
    /// Cancels and closes the flow.
    fn close(&mut self) -> Result<(), RelayError>;
}

/// A datagram-preserving UDP association inside a direct peer connection.
pub trait DirectUdpAssociation: Send {
    /// Sends exactly one datagram.
    fn send(&mut self, datagram: &[u8]) -> Result<(), RelayError>;
    /// Receives exactly one datagram, bounded by `maximum`.
    fn receive(&mut self, maximum: usize) -> Result<Vec<u8>, RelayError>;
    /// Closes the association.
    fn close(&mut self) -> Result<(), RelayError>;
}

fn valid_identifier(value: &str, label: &str) -> Result<(), RelayError> {
    let valid = !value.is_empty()
        && value.len() <= 255
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b':'));
    if valid {
        Ok(())
    } else {
        Err(RelayError::new(
            RelayErrorCode::InvalidToken,
            format!("{label} is invalid"),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn identity(id: &str, marker: char) -> DirectPeerIdentity {
        DirectPeerIdentity {
            peer_id: id.into(),
            public_key_fingerprint: marker.to_string().repeat(64),
        }
    }

    fn scope() -> RelayScope {
        RelayScope::new("tenant", Some("run".into()))
    }

    fn browser_pairing_grant() -> BrowserAgentPairingGrant {
        BrowserAgentPairingGrant {
            version: BrowserAgentPairingGrant::VERSION,
            grant_id: "browser-grant-1".into(),
            pairing_id: "pairing-1".into(),
            issuer: "gateway".into(),
            audience: "relay-browser-pair".into(),
            scope: scope(),
            owner_id: "user-1".into(),
            device_id: "device-1".into(),
            agent: identity("agent-1", 'a'),
            relay: identity("relay-1", 'b'),
            dial_role: DirectDialRole::RelayDialsAgent,
            allowed_streams: vec![
                BrowserPairStreamClass::Control,
                BrowserPairStreamClass::EgressTcp,
                BrowserPairStreamClass::EgressUdp,
            ],
            egress: BrowserEgressPolicy {
                allowed_hosts: vec!["chatgpt.com".into(), "auth.openai.com".into()],
                allow_any_public_host: false,
                allowed_ports: vec![443],
                maximum_flows: 8,
                maximum_direction_bytes: 16 * 1024 * 1024,
                maximum_pair_bytes: 128 * 1024 * 1024,
            },
            issued_at_ms: 10,
            not_before_ms: 10,
            expires_at_ms: 20,
            nonce: "nonce-1".into(),
            revocation_generation: 4,
        }
    }

    fn browser_pairing_validation<'a>(scope: &'a RelayScope) -> BrowserPairingGrantValidation<'a> {
        BrowserPairingGrantValidation {
            issuer: "gateway",
            audience: "relay-browser-pair",
            scope,
            now_ms: 15,
            not_before_clock_skew_ms: 0,
            revocation_generation: 4,
        }
    }

    #[test]
    fn browser_pairing_grant_binds_peers_and_explicit_egress_policy() {
        let grant = browser_pairing_grant();
        let scope = scope();
        let expected = browser_pairing_validation(&scope);
        assert!(grant
            .validate_peer(&expected, DirectPeerRole::IngressAgent, &grant.agent)
            .is_ok());
        assert!(grant
            .validate_peer(&expected, DirectPeerRole::RelayParticipant, &grant.relay)
            .is_ok());
        assert!(grant.allows_stream(BrowserPairStreamClass::Control));
        assert!(grant.egress.permits("chatgpt.com", 443));
        assert!(!grant.egress.permits("example.org", 443));
        assert!(!grant.egress.permits("chatgpt.com", 80));

        let wrong_peer = identity("other-agent", 'c');
        assert!(grant
            .validate_peer(&expected, DirectPeerRole::IngressAgent, &wrong_peer)
            .is_err());
        let mut revoked = expected.clone();
        revoked.revocation_generation += 1;
        assert!(grant.validate(&revoked).is_err());
    }

    #[test]
    fn browser_egress_policy_rejects_wildcards_ip_literals_and_unbounded_limits() {
        let mut policy = browser_pairing_grant().egress;
        policy.allowed_hosts = vec!["*.example.com".into()];
        assert!(policy.validate().is_err());
        policy.allowed_hosts = vec!["127.0.0.1".into()];
        assert!(policy.validate().is_err());
        policy.allowed_hosts = vec!["example.com".into()];
        policy.allowed_ports = vec![0];
        assert!(policy.validate().is_err());
        policy.allowed_ports = vec![443];
        policy.maximum_pair_bytes = policy.maximum_direction_bytes - 1;
        assert!(policy.validate().is_err());
    }

    #[derive(Default)]
    struct RecordingBrowserPairingIssuer(Mutex<Option<BrowserAgentPairingGrant>>);

    impl BrowserAgentPairingGrantIssuer for RecordingBrowserPairingIssuer {
        fn issue(&self, grant: &BrowserAgentPairingGrant) -> Result<String, RelayError> {
            *self.0.lock().unwrap() = Some(grant.clone());
            Ok("signed-browser-pair-grant".into())
        }
    }

    #[test]
    fn browser_pairing_authority_uses_registered_peer_identity_and_agent_endpoint() {
        let scope = scope();
        let identities = DirectPeerIdentityRegistry::default();
        identities
            .register(scope.clone(), identity("agent-1", 'a'))
            .unwrap();
        identities
            .register(scope.clone(), identity("relay-1", 'b'))
            .unwrap();
        identities
            .register_endpoint(
                scope.clone(),
                "agent-1",
                DirectPeerEndpoint {
                    host: "agent.example.test".into(),
                    port: 4433,
                },
            )
            .unwrap();
        let signer = Arc::new(RecordingBrowserPairingIssuer::default());
        let authority = BrowserAgentPairingGrantAuthority::new(
            "gateway",
            "relay-browser-pair",
            60_000,
            vec![
                BrowserPairStreamClass::Control,
                BrowserPairStreamClass::EgressTcp,
            ],
            browser_pairing_grant().egress,
            identities,
            signer.clone(),
        )
        .unwrap();
        let assignment = authority
            .issue(
                scope,
                "user-1",
                "device-1",
                "agent-1",
                "relay-1",
                "pairing-1",
                10,
                4,
            )
            .unwrap();
        assert_eq!(assignment.encoded_grant, "signed-browser-pair-grant");
        assert_eq!(assignment.agent_endpoint.host, "agent.example.test");
        assert_eq!(assignment.expires_at_ms, 60_010);
        let issued = signer.0.lock().unwrap().clone().unwrap();
        assert_eq!(issued.dial_role, DirectDialRole::RelayDialsAgent);
        assert_eq!(issued.agent.peer_id, "agent-1");
        assert_eq!(issued.relay.peer_id, "relay-1");
        assert_eq!(issued.owner_id, "user-1");
    }

    fn grant() -> DirectSessionGrant {
        DirectSessionGrant {
            version: DirectSessionGrant::VERSION,
            grant_id: "grant-1".into(),
            assignment_id: "assignment-1".into(),
            issuer: "gateway".into(),
            audience: "relay-direct".into(),
            scope: scope(),
            agent: identity("agent-1", 'a'),
            relay: identity("relay-1", 'b'),
            dial_role: DirectDialRole::AgentDialsRelay,
            transport: PeerTransportKind::DirectQuic,
            operation: DirectOperation::Tcp,
            egress_label: "approved-egress".into(),
            target: "example.test:443".into(),
            source_application_id: Some("com.productos.browser".into()),
            maximum_flows: 1,
            maximum_direction_bytes: 1024,
            issued_at_ms: 10,
            not_before_ms: 10,
            expires_at_ms: 20,
            nonce: "nonce-1".into(),
            revocation_generation: 4,
        }
    }

    fn validation<'a>(scope: &'a RelayScope) -> DirectGrantValidation<'a> {
        DirectGrantValidation {
            issuer: "gateway",
            audience: "relay-direct",
            scope,
            transport: PeerTransportKind::DirectQuic,
            now_ms: 15,
            not_before_clock_skew_ms: 0,
            revocation_generation: 4,
        }
    }

    #[test]
    fn grant_is_bound_to_the_expected_peer_and_scope() {
        let grant = grant();
        let expected = validation(&grant.scope);
        assert!(grant
            .validate_peer(&expected, DirectPeerRole::IngressAgent, &grant.agent)
            .is_ok());
        assert!(grant
            .validate_peer(&expected, DirectPeerRole::RelayParticipant, &grant.agent)
            .is_err());
    }

    #[test]
    fn expired_or_wrong_transport_grant_is_rejected() {
        let mut grant = grant();
        let expected = validation(&grant.scope);
        grant.expires_at_ms = 15;
        assert!(grant.validate(&expected).is_err());
        grant.expires_at_ms = 20;
        let wrong_transport = DirectGrantValidation {
            transport: PeerTransportKind::GatewayWssLegacy,
            ..expected
        };
        assert!(grant.validate(&wrong_transport).is_err());
    }

    #[test]
    fn changed_scope_issuer_audience_or_revocation_generation_is_rejected() {
        let grant = grant();
        let wrong_scope = RelayScope::new("other-tenant", Some("run".into()));
        assert!(grant.validate(&validation(&wrong_scope)).is_err());
        let expected = validation(&grant.scope);
        assert!(grant
            .validate(&DirectGrantValidation {
                issuer: "other-gateway",
                ..expected.clone()
            })
            .is_err());
        assert!(grant
            .validate(&DirectGrantValidation {
                audience: "other-audience",
                ..expected.clone()
            })
            .is_err());
        assert!(grant
            .validate(&DirectGrantValidation {
                revocation_generation: 5,
                ..expected
            })
            .is_err());
    }

    #[test]
    fn binding_registry_returns_only_scoped_authorized_clients() {
        let registry = IngressAgentBindingRegistry::default();
        registry
            .install(IngressAgentBindings {
                scope: scope(),
                agent_id: "agent-1".into(),
                revision: 1,
                dial_role: DirectDialRole::AgentDialsRelay,
                clients: vec![
                    AgentRelayClientBinding {
                        client_id: "device-low".into(),
                        egress_labels: vec!["approved-egress".into()],
                        capabilities: vec!["native_tcp".into()],
                        priority: 10,
                        enabled: true,
                    },
                    AgentRelayClientBinding {
                        client_id: "device-high".into(),
                        egress_labels: vec!["approved-egress".into()],
                        capabilities: vec!["native_tcp".into(), "native_udp".into()],
                        priority: 20,
                        enabled: true,
                    },
                ],
            })
            .unwrap();
        let required = vec!["native_tcp".into()];
        let (_, clients) = registry
            .eligible(&scope(), "agent-1", "approved-egress", &required)
            .unwrap();
        assert_eq!(
            clients
                .iter()
                .map(|client| client.client_id.as_str())
                .collect::<Vec<_>>(),
            vec!["device-high", "device-low"]
        );
        assert!(registry
            .eligible(&scope(), "agent-2", "approved-egress", &required)
            .is_err());
    }

    #[test]
    fn binding_replacement_is_atomic_and_revokes_omitted_agents() {
        let registry = IngressAgentBindingRegistry::default();
        let agent_one = IngressAgentBindings {
            scope: scope(),
            agent_id: "agent-one".into(),
            revision: 1,
            dial_role: DirectDialRole::AgentDialsRelay,
            clients: vec![AgentRelayClientBinding {
                client_id: "relay-one".into(),
                egress_labels: vec!["approved-egress".into()],
                capabilities: vec!["native_tcp".into()],
                priority: 1,
                enabled: true,
            }],
        };
        let mut agent_two = agent_one.clone();
        agent_two.agent_id = "agent-two".into();
        agent_two.clients[0].client_id = "relay-two".into();
        registry
            .replace_all(vec![agent_one.clone(), agent_two])
            .unwrap();
        let required = vec!["native_tcp".into()];
        assert!(registry
            .eligible(&scope(), "agent-two", "approved-egress", &required)
            .is_ok());

        let mut replacement = agent_one.clone();
        replacement.revision = 2;
        registry.replace_all(vec![replacement]).unwrap();
        assert!(registry
            .eligible(&scope(), "agent-one", "approved-egress", &required)
            .is_ok());
        assert!(registry
            .eligible(&scope(), "agent-two", "approved-egress", &required)
            .is_err());

        let mut stale_change = agent_one;
        stale_change.clients[0].client_id = "different-relay".into();
        assert!(registry.replace_all(vec![stale_change]).is_err());
        assert!(registry
            .eligible(&scope(), "agent-one", "approved-egress", &required)
            .is_ok());
    }

    #[derive(Default)]
    struct RecordingGrantIssuer(Mutex<Option<DirectSessionGrant>>);

    impl DirectSessionGrantIssuer for RecordingGrantIssuer {
        fn issue(&self, grant: &DirectSessionGrant) -> Result<String, RelayError> {
            *self.0.lock().expect("recording grant issuer mutex") = Some(grant.clone());
            Ok(format!("signed:{}", grant.grant_id))
        }
    }

    #[test]
    fn authority_mints_only_for_a_bound_selected_device() {
        let bindings = Arc::new(IngressAgentBindingRegistry::default());
        bindings
            .install(IngressAgentBindings {
                scope: scope(),
                agent_id: "agent-1".into(),
                revision: 7,
                dial_role: DirectDialRole::AgentDialsRelay,
                clients: vec![AgentRelayClientBinding {
                    client_id: "device-1".into(),
                    egress_labels: vec!["approved-egress".into()],
                    capabilities: vec!["native_tcp".into()],
                    priority: 1,
                    enabled: true,
                }],
            })
            .unwrap();
        let identities = DirectPeerIdentityRegistry::default();
        identities
            .register(scope(), identity("agent-1", 'a'))
            .unwrap();
        identities
            .register(scope(), identity("device-1", 'b'))
            .unwrap();
        identities
            .register_endpoint(
                scope(),
                "device-1",
                DirectPeerEndpoint {
                    host: "relay.example.test".into(),
                    port: 4433,
                },
            )
            .unwrap();
        let issuer = Arc::new(RecordingGrantIssuer::default());
        let authority = DirectSessionGrantAuthority::new(
            "gateway",
            "relay-direct",
            30_000,
            2,
            1024,
            bindings,
            identities,
            issuer.clone(),
        )
        .unwrap()
        .with_turn_relay_realm(
            DirectPeerEndpoint {
                host: "turn.example.test".into(),
                port: 3478,
            },
            vec![0x5a; 32],
            "deployment.turn.realm",
        )
        .unwrap();
        let request = DispatchRequest {
            dispatch_id: "dispatch-1".into(),
            scope: scope(),
            operation: RelayOperation::RawTcp,
            method: "CONNECT".into(),
            path: "target.test:443".into(),
            egress_label: "approved-egress".into(),
            source_application_id: None,
            required_capabilities: Vec::new(),
            affinity_client_id: None,
            avoid_network_group: None,
            at_least_once: false,
            origin: None,
        };
        let assignment = DispatchAssignment {
            dispatch_id: "dispatch-1".into(),
            scope: scope(),
            client_id: "device-1".into(),
            attempt: 0,
            relay_token: "legacy-token".into(),
            at_least_once: false,
        };
        let direct = authority
            .issue("agent-1", &request, assignment, 100)
            .unwrap();
        assert_eq!(direct.encoded_grant, "signed:direct-grant-1");
        assert_eq!(direct.assignment.dispatch_id, "dispatch-1");
        assert_eq!(
            issuer
                .0
                .lock()
                .expect("recording grant issuer mutex")
                .as_ref()
                .expect("issued grant")
                .assignment_id,
            "dispatch-1"
        );
        assert_eq!(direct.relay.peer_id, "device-1");
        assert_eq!(direct.relay_endpoint.host, "relay.example.test");
        assert!(direct
            .candidates
            .iter()
            .any(|candidate| candidate.kind == DirectCandidateKind::TurnRelay));
        let turn = direct.turn_credentials.expect("TURN credentials");
        assert!(turn.username.contains("dispatch-1"));
        assert!(turn.username.contains("device-1"));
        assert_eq!(turn.realm, "deployment.turn.realm");
    }

    #[test]
    fn mobile_ingress_agent_dials_the_registered_relay_endpoint() {
        let bindings = Arc::new(IngressAgentBindingRegistry::default());
        bindings
            .install(IngressAgentBindings {
                scope: scope(),
                agent_id: "android-agent-1".into(),
                revision: 1,
                dial_role: DirectDialRole::AgentDialsRelay,
                clients: vec![AgentRelayClientBinding {
                    client_id: "ios-relay-1".into(),
                    egress_labels: vec!["approved-egress".into()],
                    capabilities: vec!["native_tcp".into()],
                    priority: 1,
                    enabled: true,
                }],
            })
            .unwrap();
        let identities = DirectPeerIdentityRegistry::default();
        identities
            .register(scope(), identity("android-agent-1", 'a'))
            .unwrap();
        identities
            .register(scope(), identity("ios-relay-1", 'b'))
            .unwrap();
        identities
            .register_endpoint(
                scope(),
                "ios-relay-1",
                DirectPeerEndpoint {
                    host: "relay.example.test".into(),
                    port: 4433,
                },
            )
            .unwrap();
        let authority = DirectSessionGrantAuthority::new(
            "gateway",
            "relay-direct",
            30_000,
            1,
            1024,
            bindings,
            identities,
            Arc::new(RecordingGrantIssuer::default()),
        )
        .unwrap();
        let request = DispatchRequest {
            dispatch_id: "android-to-ios".into(),
            scope: scope(),
            operation: RelayOperation::RawTcp,
            method: "CONNECT".into(),
            path: "target.test:443".into(),
            egress_label: "approved-egress".into(),
            source_application_id: Some("com.productos.relayagent".into()),
            required_capabilities: Vec::new(),
            affinity_client_id: Some("ios-relay-1".into()),
            avoid_network_group: None,
            at_least_once: false,
            origin: None,
        };
        let direct = authority
            .issue(
                "android-agent-1",
                &request,
                DispatchAssignment {
                    dispatch_id: "android-to-ios".into(),
                    scope: scope(),
                    client_id: "ios-relay-1".into(),
                    attempt: 0,
                    relay_token: "legacy-token".into(),
                    at_least_once: false,
                },
                100,
            )
            .unwrap();
        assert_eq!(direct.dial_role, DirectDialRole::AgentDialsRelay);
        assert_eq!(direct.relay_endpoint.host, "relay.example.test");
        assert_eq!(direct.candidates[0].endpoint, direct.relay_endpoint);
    }

    #[test]
    fn direct_endpoint_rejects_local_and_unspecified_addresses() {
        for host in ["127.0.0.1", "::", "localhost"] {
            assert!(DirectPeerEndpoint {
                host: host.into(),
                port: 4433,
            }
            .validate()
            .is_err());
        }
        assert!(DirectPeerEndpoint {
            host: "agent.example.test".into(),
            port: 4433,
        }
        .validate()
        .is_ok());
    }

    #[test]
    fn candidate_sets_are_bounded_assignment_scoped_and_unique() {
        let candidate = |foundation: &str| DirectPathCandidate {
            foundation: foundation.into(),
            kind: DirectCandidateKind::ServerReflexive,
            endpoint: DirectPeerEndpoint {
                host: "198.51.100.8".into(),
                port: 4433,
            },
            priority: 100,
        };
        let set = DirectCandidateSet {
            assignment_id: "assignment-1".into(),
            generation: 1,
            expires_at_ms: 2_000,
            candidates: vec![candidate("srflx-a")],
        };
        assert!(set.validate("assignment-1", 2_000).is_ok());
        assert!(set.validate("other", 2_000).is_err());
        let duplicate = DirectCandidateSet {
            candidates: vec![candidate("same"), candidate("same")],
            ..set
        };
        assert!(duplicate.validate("assignment-1", 2_000).is_err());
    }

    #[test]
    fn turn_credentials_are_short_lived_and_assignment_bound() {
        let first = TurnRestCredentials::issue(
            b"shared-secret",
            "assignment-1",
            "device-1",
            "turn.realm",
            200,
            100,
        )
        .expect("issue TURN credentials");
        let repeat = TurnRestCredentials::issue(
            b"shared-secret",
            "assignment-1",
            "device-1",
            "turn.realm",
            200,
            100,
        )
        .expect("repeat deterministic credential");
        let other = TurnRestCredentials::issue(
            b"shared-secret",
            "assignment-2",
            "device-1",
            "turn.realm",
            200,
            100,
        )
        .expect("different assignment credential");
        assert_eq!(first, repeat);
        assert_ne!(first.password, other.password);
        assert!(first.validate(199).is_ok());
        assert!(first.validate(200).is_err());
    }

    #[test]
    fn only_direct_preferred_mode_permits_a_separate_turn_fallback() {
        assert!(!DirectTunnelMode::StrictDirect.permits_turn_fallback());
        let mode = DirectTunnelMode::PreferDirectTurnFallback;
        assert!(mode.permits_turn_fallback());
        assert_eq!(
            serde_json::to_string(&mode).unwrap(),
            "\"prefer_direct_turn_fallback\""
        );
    }

    #[test]
    fn post_open_peer_loss_is_not_a_gateway_fallback_category() {
        assert!(
            serde_json::from_str::<DirectConnectivityFailure>("\"peer_connection_lost\"").is_err()
        );
        assert_eq!(
            serde_json::from_str::<DirectConnectivityFailure>("\"peer_unreachable\"").unwrap(),
            DirectConnectivityFailure::PeerUnreachable
        );
    }
}
