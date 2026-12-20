//! Tenant-isolated live-client registry and metadata-only audit log.

use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

use crate::error::{RelayError, RelayErrorCode};
use crate::protocol::{Capabilities, ClientKind};

/// Tenant and optional test-run boundary used for all registry operations.
#[derive(Clone, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct RelayScope {
    /// Owning tenant identifier.
    pub tenant_id: String,
    /// Optional isolated test-run identifier.
    pub test_run_id: Option<String>,
}

impl RelayScope {
    /// Creates a tenant/test-run boundary.
    pub fn new(tenant_id: impl Into<String>, test_run_id: Option<String>) -> Self {
        Self {
            tenant_id: tenant_id.into(),
            test_run_id,
        }
    }
}

/// A client's active consent state.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ConsentStatus {
    /// The local user has granted relay consent.
    Granted,
    /// The local user withdrew consent.
    Withdrawn,
}

/// A non-sensitive network description suitable for client selection and status APIs.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct EgressMetadata {
    /// Coarse ISO country code, if available.
    pub country: Option<String>,
    /// Coarse region, if available.
    pub region: Option<String>,
    /// Autonomous-system number, if available.
    pub asn: Option<u32>,
    /// Operator-defined network group, if available.
    pub network_group: Option<String>,
}

/// Enriches a source address without allowing the source address into registry records.
pub trait EgressEnricher: Send + Sync {
    /// Returns coarse selection metadata for a source address.
    fn enrich(&self, source_ip: std::net::IpAddr) -> EgressMetadata;
}

/// Input supplied after a verified enrollment handshake.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ClientEnrollment {
    /// Enrollment scope.
    pub scope: RelayScope,
    /// Stable enrolled client identifier.
    pub client_id: String,
    /// Declared client kind.
    pub client_kind: ClientKind,
    /// Signed enrollment capabilities.
    pub capabilities: Capabilities,
    /// Local consent state.
    pub consent: ConsentStatus,
    /// Maximum concurrent work accepted by this client.
    pub capacity: u32,
    /// Coarse enriched egress metadata only.
    pub egress: EgressMetadata,
}

/// Public status of an eligible or draining client. It never includes a raw source IP.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ClientStatus {
    /// Stable client identifier.
    pub client_id: String,
    /// Client kind.
    pub client_kind: ClientKind,
    /// Approved capabilities.
    pub capabilities: Capabilities,
    /// Local consent state.
    pub consent: ConsentStatus,
    /// Configured concurrent-work capacity.
    pub capacity: u32,
    /// Current in-flight work count.
    pub in_flight: u32,
    /// Whether a web/mobile client is hidden and draining.
    pub draining: bool,
    /// Last heartbeat in Unix milliseconds.
    pub last_heartbeat_ms: u64,
    /// Coarse egress selection metadata.
    pub egress: EgressMetadata,
}

/// Availability of a registered participant.  Only [`AvailabilityState::Online`]
/// may receive new work; the other states deliberately do not imply a live data
/// or control-plane transport.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AvailabilityState {
    /// The participant has an authenticated active control transport.
    Online,
    /// Connected, but intentionally not selected for fresh work.
    Idle,
    /// Disconnected while a valid availability lease remains.
    Sleeping,
    /// A wake request was accepted and the gateway is awaiting re-enrollment.
    Waking,
    /// There is no usable control transport or availability lease.
    Unavailable,
}

/// Opaque operator-managed wake metadata for a disconnected participant.
///
/// `wake_handle` is intentionally an opaque identifier: a gateway integration
/// resolves it to APNs, FCM, a workload scheduler, or another wake mechanism.
/// It must not be an address or a credential.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct AvailabilityLease {
    /// Opaque integration-specific wake handle.
    pub wake_handle: String,
    /// Unix time in milliseconds after which the participant is unavailable.
    pub expires_at_ms: u64,
}

/// One private desired-state availability update.
///
/// The type contains only a stable participant identity, a scoped opaque wake
/// handle, and a desired idle flag. It never represents a live transport and
/// therefore cannot make a disconnected participant selectable.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ManagedAvailabilityUpdate {
    /// Tenant/test-run boundary.
    pub scope: RelayScope,
    /// Stable enrolled participant identity.
    pub client_id: String,
    /// Optional replacement lease.
    pub lease: Option<AvailabilityLease>,
    /// Optional idle state to apply when the participant is currently live.
    pub idle: Option<bool>,
}

/// Safe operational view of a live or leased participant.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AvailabilityStatus {
    /// Enrolled participant identity.
    pub client_id: String,
    /// Current availability state.
    pub state: AvailabilityState,
    /// Lease expiry, if one was registered.
    pub lease_expires_at_ms: Option<u64>,
}

/// Persistable metadata used solely for remote revocation; it contains no browser session.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct EnrollmentMetadata {
    /// Enrollment scope.
    pub scope: RelayScope,
    /// Stable client identifier.
    pub client_id: String,
    /// Client kind.
    pub client_kind: ClientKind,
    /// Approved capabilities.
    pub capabilities: Capabilities,
    /// Most recent enrollment time in Unix milliseconds.
    pub enrolled_at_ms: u64,
}

/// Metadata-only operational audit event.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AuditEvent {
    /// Event time in Unix milliseconds.
    pub occurred_at_ms: u64,
    /// Scope in which the event happened.
    pub scope: RelayScope,
    /// Related client identifier.
    pub client_id: String,
    /// Stable event name such as `enrolled` or `revoked`.
    pub event: String,
}

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
struct ClientKey {
    scope: RelayScope,
    client_id: String,
}

#[derive(Clone, Debug)]
struct LiveClient {
    status: ClientStatus,
    /// Each authenticated WSS transport is tracked independently. The relay
    /// agent keeps separate TCP and UDP sessions, so either may close without
    /// taking the other offline.
    connections: HashSet<u64>,
}

#[derive(Clone, Default)]
struct RegistryState {
    live: HashMap<ClientKey, LiveClient>,
    availability_leases: HashMap<ClientKey, AvailabilityLease>,
    sleeping: HashMap<ClientKey, AvailabilityState>,
    idle: HashSet<ClientKey>,
    enrollment_metadata: HashMap<ClientKey, EnrollmentMetadata>,
    revoked: HashSet<ClientKey>,
    audit: Vec<AuditEvent>,
}

/// Thread-safe, in-memory live registry. Durable metadata storage is an adapter concern.
#[derive(Clone, Default)]
pub struct LiveClientRegistry {
    state: Arc<Mutex<RegistryState>>,
}

impl LiveClientRegistry {
    /// Validates and applies a complete private availability update set as one
    /// registry-state transition.
    ///
    /// This protects a reload from partially applying an earlier participant
    /// when a later lease is malformed or revoked. Existing live transports
    /// and direct flows are intentionally untouched.
    pub fn apply_managed_availability_updates(
        &self,
        updates: &[ManagedAvailabilityUpdate],
        now_ms: u64,
    ) -> Result<(), RelayError> {
        let mut names = HashSet::new();
        for update in updates {
            if update.client_id.is_empty()
                || !names.insert((update.scope.clone(), update.client_id.clone()))
            {
                return Err(RelayError::new(
                    RelayErrorCode::InvalidMessage,
                    "managed availability entries need unique client identifiers",
                ));
            }
            if let Some(lease) = &update.lease {
                if lease.wake_handle.is_empty() || lease.expires_at_ms <= now_ms {
                    return Err(RelayError::new(
                        RelayErrorCode::InvalidMessage,
                        "availability lease must have a wake handle and future expiry",
                    ));
                }
            }
        }
        let mut state = self.state.lock().map_err(|_| {
            RelayError::new(RelayErrorCode::InvalidMessage, "registry lock poisoned")
        })?;
        let mut next = state.clone();
        for update in updates {
            let key = ClientKey {
                scope: update.scope.clone(),
                client_id: update.client_id.clone(),
            };
            if next.revoked.contains(&key) {
                return Err(RelayError::new(
                    RelayErrorCode::ClientRevoked,
                    "cannot configure availability for a revoked client",
                ));
            }
            if let Some(lease) = &update.lease {
                next.availability_leases.insert(key.clone(), lease.clone());
                Self::audit(
                    &mut next,
                    now_ms,
                    &update.scope,
                    &update.client_id,
                    "availability_lease_registered",
                );
            }
            if let Some(idle) = update.idle {
                if next.live.contains_key(&key) {
                    if idle {
                        next.idle.insert(key);
                    } else {
                        next.idle.remove(&key);
                    }
                    Self::audit(
                        &mut next,
                        now_ms,
                        &update.scope,
                        &update.client_id,
                        if idle {
                            "availability_idle"
                        } else {
                            "availability_online"
                        },
                    );
                }
            }
        }
        *state = next;
        Ok(())
    }

    /// Registers or re-registers a verified client, replacing its previous live connection.
    pub fn enroll(
        &self,
        enrollment: ClientEnrollment,
        now_ms: u64,
    ) -> Result<ClientStatus, RelayError> {
        self.enroll_inner(enrollment, now_ms, None)
    }

    /// Adds one concrete WSS transport while preserving other healthy
    /// transports for the same client.
    pub fn enroll_connection(
        &self,
        enrollment: ClientEnrollment,
        now_ms: u64,
        connection_id: u64,
    ) -> Result<ClientStatus, RelayError> {
        self.enroll_inner(enrollment, now_ms, Some(connection_id))
    }

    fn enroll_inner(
        &self,
        enrollment: ClientEnrollment,
        now_ms: u64,
        connection_id: Option<u64>,
    ) -> Result<ClientStatus, RelayError> {
        #[cfg(feature = "distributed-tracing")]
        let span = {
            static DESCRIPTOR: product_os_log_trace::spans::SpanDescriptor =
                product_os_log_trace::spans::SpanDescriptor::new("product_os.relay.enroll", product_os_log_trace::spans::SpanKind::Internal, &[]);
            product_os_log_trace::opentelemetry::start_span(&DESCRIPTOR)
        };
        #[allow(unused_mut)]
        let mut operation = || {
            if enrollment.capacity == 0 || !enrollment.capabilities.valid_for(enrollment.client_kind) {
                return Err(RelayError::new(
                    RelayErrorCode::InvalidMessage,
                    "invalid client enrollment",
                ));
            }
            let key = ClientKey {
                scope: enrollment.scope.clone(),
                client_id: enrollment.client_id.clone(),
            };
            let mut state = self.state.lock().map_err(|_| {
                RelayError::new(RelayErrorCode::InvalidMessage, "registry lock poisoned")
            })?;
            if state.revoked.contains(&key) {
                return Err(RelayError::new(
                    RelayErrorCode::ClientRevoked,
                    "client has been revoked",
                ));
            }
            let status = ClientStatus {
                client_id: enrollment.client_id.clone(),
                client_kind: enrollment.client_kind,
                capabilities: enrollment.capabilities.clone(),
                consent: enrollment.consent,
                capacity: enrollment.capacity,
                in_flight: 0,
                draining: enrollment.client_kind == ClientKind::Web
                    && enrollment.consent == ConsentStatus::Withdrawn,
                last_heartbeat_ms: now_ms,
                egress: enrollment.egress,
            };
            state.enrollment_metadata.insert(
                key.clone(),
                EnrollmentMetadata {
                    scope: enrollment.scope,
                    client_id: enrollment.client_id,
                    client_kind: enrollment.client_kind,
                    capabilities: enrollment.capabilities,
                    enrolled_at_ms: now_ms,
                },
            );
            let scope = key.scope.clone();
            state.sleeping.remove(&key);
            state.idle.remove(&key);
            if let Some(connection_id) = connection_id {
                if let Some(live) = state.live.get_mut(&key) {
                    live.status = status.clone();
                    live.connections.insert(connection_id);
                } else {
                    state.live.insert(
                        key,
                        LiveClient {
                            status: status.clone(),
                            connections: HashSet::from([connection_id]),
                        },
                    );
                }
            } else {
                state.live.insert(
                    key,
                    LiveClient {
                        status: status.clone(),
                        connections: HashSet::from([0]),
                    },
                );
            }
            Self::audit(&mut state, now_ms, &scope, &status.client_id, "enrolled");
            Ok(status)
        };
        #[cfg(feature = "distributed-tracing")]
        let result = span.in_scope(operation);
        #[cfg(not(feature = "distributed-tracing"))]
        let result = operation();
        #[cfg(feature = "distributed-tracing")]
        span.end(if result.is_ok() { product_os_log_trace::spans::SpanOutcome::Completed } else { product_os_log_trace::spans::SpanOutcome::Failed });
        result
    }

    /// Registers or replaces an operator-authorized availability lease.  A
    /// lease never makes a disconnected client selectable; it merely permits a
    /// gateway to request that the client wake and reconnect.
    pub fn set_availability_lease(
        &self,
        scope: &RelayScope,
        client_id: &str,
        lease: AvailabilityLease,
        now_ms: u64,
    ) -> Result<(), RelayError> {
        if lease.wake_handle.is_empty() || lease.expires_at_ms <= now_ms {
            return Err(RelayError::new(
                RelayErrorCode::InvalidMessage,
                "availability lease must have a wake handle and future expiry",
            ));
        }
        let key = ClientKey {
            scope: scope.clone(),
            client_id: client_id.into(),
        };
        let mut state = self.state.lock().map_err(|_| {
            RelayError::new(RelayErrorCode::InvalidMessage, "registry lock poisoned")
        })?;
        if state.revoked.contains(&key) {
            return Err(RelayError::new(
                RelayErrorCode::ClientRevoked,
                "client has been revoked",
            ));
        }
        state.availability_leases.insert(key, lease);
        Self::audit(
            &mut state,
            now_ms,
            scope,
            client_id,
            "availability_lease_registered",
        );
        Ok(())
    }

    /// Moves a connected participant between `Online` and `Idle`. An idle
    /// participant retains its control transport but is omitted from every
    /// fresh-work selection; existing direct TCP/UDP flows are untouched.
    pub fn set_idle(
        &self,
        scope: &RelayScope,
        client_id: &str,
        idle: bool,
        now_ms: u64,
    ) -> Result<(), RelayError> {
        let key = ClientKey {
            scope: scope.clone(),
            client_id: client_id.into(),
        };
        let mut state = self.state.lock().map_err(|_| {
            RelayError::new(RelayErrorCode::InvalidMessage, "registry lock poisoned")
        })?;
        if !state.live.contains_key(&key) {
            return Err(RelayError::new(
                RelayErrorCode::ClientNotFound,
                "client is not online",
            ));
        }
        if idle {
            state.idle.insert(key);
        } else {
            state.idle.remove(&key);
        }
        Self::audit(
            &mut state,
            now_ms,
            scope,
            client_id,
            if idle {
                "availability_idle"
            } else {
                "availability_online"
            },
        );
        Ok(())
    }

    /// Returns an unexpired lease and moves a dormant client into `Waking`.
    /// Calling this method never re-adds the client to the live selection set.
    pub fn request_wake(
        &self,
        scope: &RelayScope,
        client_id: &str,
        now_ms: u64,
    ) -> Result<AvailabilityLease, RelayError> {
        let key = ClientKey {
            scope: scope.clone(),
            client_id: client_id.into(),
        };
        let mut state = self.state.lock().map_err(|_| {
            RelayError::new(RelayErrorCode::InvalidMessage, "registry lock poisoned")
        })?;
        if state.live.contains_key(&key) {
            return Err(RelayError::new(
                RelayErrorCode::InvalidMessage,
                "client is already online",
            ));
        }
        let lease = state
            .availability_leases
            .get(&key)
            .cloned()
            .ok_or_else(|| {
                RelayError::new(
                    RelayErrorCode::ClientUnavailable,
                    "client has no availability lease",
                )
            })?;
        if lease.expires_at_ms <= now_ms {
            state.availability_leases.remove(&key);
            state.sleeping.remove(&key);
            return Err(RelayError::new(
                RelayErrorCode::ClientUnavailable,
                "client availability lease has expired",
            ));
        }
        state.sleeping.insert(key, AvailabilityState::Waking);
        Self::audit(&mut state, now_ms, scope, client_id, "wake_requested");
        Ok(lease)
    }

    /// Returns the availability state without exposing the wake handle.
    pub fn availability(
        &self,
        scope: &RelayScope,
        client_id: &str,
        now_ms: u64,
    ) -> AvailabilityStatus {
        let key = ClientKey {
            scope: scope.clone(),
            client_id: client_id.into(),
        };
        let mut state = self.state.lock().expect("registry lock poisoned");
        if state.live.contains_key(&key) {
            return AvailabilityStatus {
                client_id: client_id.into(),
                state: if state.idle.contains(&key) {
                    AvailabilityState::Idle
                } else {
                    AvailabilityState::Online
                },
                lease_expires_at_ms: state
                    .availability_leases
                    .get(&key)
                    .map(|lease| lease.expires_at_ms),
            };
        }
        let lease_expires_at_ms = state
            .availability_leases
            .get(&key)
            .map(|lease| lease.expires_at_ms);
        if lease_expires_at_ms.is_some_and(|expiry| expiry <= now_ms) {
            state.availability_leases.remove(&key);
            state.sleeping.remove(&key);
            return AvailabilityStatus {
                client_id: client_id.into(),
                state: AvailabilityState::Unavailable,
                lease_expires_at_ms: None,
            };
        }
        AvailabilityStatus {
            client_id: client_id.into(),
            state: state
                .sleeping
                .get(&key)
                .copied()
                .unwrap_or(AvailabilityState::Unavailable),
            lease_expires_at_ms,
        }
    }

    /// Records a heartbeat for a live client in the caller's exact scope.
    pub fn heartbeat(
        &self,
        scope: &RelayScope,
        client_id: &str,
        now_ms: u64,
    ) -> Result<(), RelayError> {
        self.with_live_mut(scope, client_id, |client| {
            client.status.last_heartbeat_ms = now_ms;
            Ok(())
        })
    }

    /// Sets client visibility. Hiding a web client drains it: existing work may finish but no new work is selected.
    pub fn set_visibility(
        &self,
        scope: &RelayScope,
        client_id: &str,
        visible: bool,
        now_ms: u64,
    ) -> Result<(), RelayError> {
        self.with_live_mut(scope, client_id, |client| {
            if client.status.client_kind == ClientKind::Web {
                client.status.draining = !visible;
            }
            client.status.last_heartbeat_ms = now_ms;
            Ok(())
        })
    }

    /// Applies explicit local stop, removing the client from live selection without deleting revocation metadata.
    pub fn local_stop(
        &self,
        scope: &RelayScope,
        client_id: &str,
        now_ms: u64,
    ) -> Result<(), RelayError> {
        self.remove_live(scope, client_id, now_ms, "local_stopped")
    }

    /// Applies connection cleanup, removing a client from live selection.
    pub fn disconnect(
        &self,
        scope: &RelayScope,
        client_id: &str,
        now_ms: u64,
    ) -> Result<(), RelayError> {
        self.remove_live(scope, client_id, now_ms, "disconnected")
    }

    /// Removes one WSS transport. Returns true only if it was the last live
    /// connection for the client.
    pub fn disconnect_connection(
        &self,
        scope: &RelayScope,
        client_id: &str,
        connection_id: u64,
        now_ms: u64,
    ) -> Result<bool, RelayError> {
        let key = ClientKey {
            scope: scope.clone(),
            client_id: client_id.into(),
        };
        let mut state = self.state.lock().map_err(|_| {
            RelayError::new(RelayErrorCode::InvalidMessage, "registry lock poisoned")
        })?;
        let Some(live) = state.live.get_mut(&key) else {
            return Ok(false);
        };
        live.connections.remove(&connection_id);
        if !live.connections.is_empty() {
            return Ok(false);
        }
        let removed = state.live.remove(&key);
        if removed.is_some() {
            Self::transition_to_sleeping_if_leased(&mut state, &key, now_ms);
        }
        Self::audit(&mut state, now_ms, scope, client_id, "disconnected");
        Ok(true)
    }

    /// Expires clients whose heartbeat is older than the supplied TTL and returns their IDs.
    pub fn expire_heartbeats(
        &self,
        now_ms: u64,
        heartbeat_ttl_ms: u64,
    ) -> Vec<(RelayScope, String)> {
        let mut state = self.state.lock().expect("registry lock poisoned");
        let expired: Vec<_> = state
            .live
            .iter()
            .filter(|(_, client)| {
                now_ms.saturating_sub(client.status.last_heartbeat_ms) > heartbeat_ttl_ms
            })
            .map(|(key, _)| (key.scope.clone(), key.client_id.clone()))
            .collect();
        for (scope, client_id) in &expired {
            let key = ClientKey {
                scope: scope.clone(),
                client_id: client_id.clone(),
            };
            if state.live.remove(&key).is_some() {
                Self::transition_to_sleeping_if_leased(&mut state, &key, now_ms);
                Self::audit(&mut state, now_ms, scope, client_id, "heartbeat_expired");
            }
        }
        expired
    }

    /// Revokes a known client within the requested scope and immediately removes any live connection.
    pub fn revoke(
        &self,
        scope: &RelayScope,
        client_id: &str,
        now_ms: u64,
    ) -> Result<(), RelayError> {
        let key = ClientKey {
            scope: scope.clone(),
            client_id: client_id.into(),
        };
        let mut state = self.state.lock().map_err(|_| {
            RelayError::new(RelayErrorCode::InvalidMessage, "registry lock poisoned")
        })?;
        if !state.enrollment_metadata.contains_key(&key) {
            return Err(RelayError::new(
                RelayErrorCode::ClientNotFound,
                "client not found in tenant scope",
            ));
        }
        state.revoked.insert(key.clone());
        state.live.remove(&key);
        state.idle.remove(&key);
        state.availability_leases.remove(&key);
        state.sleeping.remove(&key);
        Self::audit(&mut state, now_ms, scope, client_id, "revoked");
        Ok(())
    }

    /// Lists only live client status records in an exact tenant/test-run scope.
    pub fn list(&self, scope: &RelayScope) -> Vec<ClientStatus> {
        let state = self.state.lock().expect("registry lock poisoned");
        state
            .live
            .iter()
            .filter(|(key, _)| &key.scope == scope && !state.idle.contains(key))
            .map(|(_, client)| client.status.clone())
            .collect()
    }

    /// Returns an eligible client with a requested capability, without exposing raw source IPs.
    pub fn select(&self, scope: &RelayScope, capability: Capability) -> Option<ClientStatus> {
        let state = self.state.lock().expect("registry lock poisoned");
        state
            .live
            .iter()
            .filter(|(key, client)| {
                &key.scope == scope
                    && !state.idle.contains(key)
                    && client.status.consent == ConsentStatus::Granted
                    && !client.status.draining
                    && client.status.in_flight < client.status.capacity
                    && capability.available(&client.status.capabilities)
            })
            .min_by_key(|(_, client)| client.status.in_flight)
            .map(|(_, client)| client.status.clone())
    }

    /// Increments in-flight work only if the scoped client remains eligible and has capacity.
    pub fn begin_work(&self, scope: &RelayScope, client_id: &str) -> Result<(), RelayError> {
        self.with_live_mut(scope, client_id, |client| {
            if client.status.consent != ConsentStatus::Granted || client.status.draining {
                return Err(RelayError::new(
                    RelayErrorCode::CapabilityDenied,
                    "client is not accepting new work",
                ));
            }
            if client.status.in_flight >= client.status.capacity {
                return Err(RelayError::new(
                    RelayErrorCode::ClientAtCapacity,
                    "client is at capacity",
                ));
            }
            client.status.in_flight += 1;
            Ok(())
        })
    }

    /// Decrements in-flight work after a terminal operation.
    pub fn finish_work(&self, scope: &RelayScope, client_id: &str) -> Result<(), RelayError> {
        self.with_live_mut(scope, client_id, |client| {
            client.status.in_flight = client.status.in_flight.saturating_sub(1);
            Ok(())
        })
    }

    /// Returns a copy of metadata-only operational events in an exact scope.
    pub fn audit_events(&self, scope: &RelayScope) -> Vec<AuditEvent> {
        let state = self.state.lock().expect("registry lock poisoned");
        state
            .audit
            .iter()
            .filter(|event| &event.scope == scope)
            .cloned()
            .collect()
    }

    fn with_live_mut<T>(
        &self,
        scope: &RelayScope,
        client_id: &str,
        action: impl FnOnce(&mut LiveClient) -> Result<T, RelayError>,
    ) -> Result<T, RelayError> {
        let key = ClientKey {
            scope: scope.clone(),
            client_id: client_id.into(),
        };
        let mut state = self.state.lock().map_err(|_| {
            RelayError::new(RelayErrorCode::InvalidMessage, "registry lock poisoned")
        })?;
        let client = state.live.get_mut(&key).ok_or_else(|| {
            RelayError::new(
                RelayErrorCode::ClientNotFound,
                "client not found in tenant scope",
            )
        })?;
        action(client)
    }
    fn remove_live(
        &self,
        scope: &RelayScope,
        client_id: &str,
        now_ms: u64,
        event: &str,
    ) -> Result<(), RelayError> {
        let key = ClientKey {
            scope: scope.clone(),
            client_id: client_id.into(),
        };
        let mut state = self.state.lock().map_err(|_| {
            RelayError::new(RelayErrorCode::InvalidMessage, "registry lock poisoned")
        })?;
        state.live.remove(&key).ok_or_else(|| {
            RelayError::new(
                RelayErrorCode::ClientNotFound,
                "client not found in tenant scope",
            )
        })?;
        // An explicit local stop is a user/operator decision, not a dormant
        // state.  It must not result in an unsolicited wake-up later.
        state.sleeping.remove(&key);
        state.idle.remove(&key);
        state.availability_leases.remove(&key);
        Self::audit(&mut state, now_ms, scope, client_id, event);
        Ok(())
    }
    fn transition_to_sleeping_if_leased(state: &mut RegistryState, key: &ClientKey, now_ms: u64) {
        if state
            .availability_leases
            .get(key)
            .is_some_and(|lease| lease.expires_at_ms > now_ms)
        {
            state
                .sleeping
                .insert(key.clone(), AvailabilityState::Sleeping);
        } else {
            state.availability_leases.remove(key);
            state.sleeping.remove(key);
        }
    }
    fn audit(
        state: &mut RegistryState,
        now_ms: u64,
        scope: &RelayScope,
        client_id: &str,
        event: &str,
    ) {
        state.audit.push(AuditEvent {
            occurred_at_ms: now_ms,
            scope: scope.clone(),
            client_id: client_id.into(),
            event: event.into(),
        });
    }
}

/// A capability requirement used by client selection.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Capability {
    /// Native HTTP.
    NativeHttp,
    /// Native WebSocket.
    NativeWebSocket,
    /// Native TCP.
    NativeTcp,
    /// Native UDP/datagrams.
    NativeUdp,
    /// Browser HTTP.
    WebHttp,
    /// Browser WebSocket.
    WebWebSocket,
}

impl Capability {
    fn available(self, capabilities: &Capabilities) -> bool {
        match self {
            Self::NativeHttp => capabilities.native_http,
            Self::NativeWebSocket => capabilities.native_websocket,
            Self::NativeTcp => capabilities.native_tcp,
            Self::NativeUdp => capabilities.native_udp,
            Self::WebHttp => capabilities.web_http,
            Self::WebWebSocket => capabilities.web_websocket,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn enrollment(scope: RelayScope) -> ClientEnrollment {
        ClientEnrollment {
            scope,
            client_id: "agent-a".into(),
            client_kind: ClientKind::Native,
            capabilities: Capabilities {
                native_tcp: true,
                ..Capabilities::default()
            },
            consent: ConsentStatus::Granted,
            capacity: 1,
            egress: EgressMetadata {
                country: None,
                region: None,
                asn: None,
                network_group: None,
            },
        }
    }

    #[test]
    fn leased_disconnect_is_sleeping_not_selectable_until_reenrollment() {
        let registry = LiveClientRegistry::default();
        let scope = RelayScope::new("tenant-a", None);
        registry
            .enroll_connection(enrollment(scope.clone()), 100, 7)
            .unwrap();
        registry
            .set_availability_lease(
                &scope,
                "agent-a",
                AvailabilityLease {
                    wake_handle: "scheduler:agent-a".into(),
                    expires_at_ms: 1_000,
                },
                101,
            )
            .unwrap();
        assert!(registry
            .disconnect_connection(&scope, "agent-a", 7, 102)
            .unwrap());
        assert!(registry.select(&scope, Capability::NativeTcp).is_none());
        assert_eq!(
            registry.availability(&scope, "agent-a", 103).state,
            AvailabilityState::Sleeping
        );
        let lease = registry.request_wake(&scope, "agent-a", 104).unwrap();
        assert_eq!(lease.wake_handle, "scheduler:agent-a");
        assert_eq!(
            registry.availability(&scope, "agent-a", 104).state,
            AvailabilityState::Waking
        );
        registry
            .enroll_connection(enrollment(scope.clone()), 105, 8)
            .unwrap();
        assert_eq!(
            registry.availability(&scope, "agent-a", 106).state,
            AvailabilityState::Online
        );
        assert!(registry.select(&scope, Capability::NativeTcp).is_some());
    }

    #[test]
    fn idle_client_keeps_transport_but_declines_fresh_selection() {
        let registry = LiveClientRegistry::default();
        let scope = RelayScope::new("tenant-a", None);
        registry
            .enroll_connection(enrollment(scope.clone()), 100, 7)
            .unwrap();
        registry.set_idle(&scope, "agent-a", true, 101).unwrap();
        assert_eq!(
            registry.availability(&scope, "agent-a", 102).state,
            AvailabilityState::Idle
        );
        assert!(registry.select(&scope, Capability::NativeTcp).is_none());
        registry.set_idle(&scope, "agent-a", false, 103).unwrap();
        assert!(registry.select(&scope, Capability::NativeTcp).is_some());
    }

    #[test]
    fn managed_availability_updates_are_atomic_when_one_client_is_revoked() {
        let registry = LiveClientRegistry::default();
        let scope = RelayScope::new("tenant-a", None);
        registry
            .set_availability_lease(
                &scope,
                "agent-a",
                AvailabilityLease {
                    wake_handle: "scheduler:old".into(),
                    expires_at_ms: 1_000,
                },
                100,
            )
            .unwrap();
        let mut revoked = enrollment(scope.clone());
        revoked.client_id = "agent-b".into();
        registry.enroll(revoked, 101).unwrap();
        registry.revoke(&scope, "agent-b", 102).unwrap();
        let result = registry.apply_managed_availability_updates(
            &[
                ManagedAvailabilityUpdate {
                    scope: scope.clone(),
                    client_id: "agent-a".into(),
                    lease: Some(AvailabilityLease {
                        wake_handle: "scheduler:new".into(),
                        expires_at_ms: 2_000,
                    }),
                    idle: None,
                },
                ManagedAvailabilityUpdate {
                    scope: scope.clone(),
                    client_id: "agent-b".into(),
                    lease: Some(AvailabilityLease {
                        wake_handle: "scheduler:revoked".into(),
                        expires_at_ms: 2_000,
                    }),
                    idle: None,
                },
            ],
            103,
        );
        assert_eq!(result.unwrap_err().code, RelayErrorCode::ClientRevoked);
        let lease = registry.request_wake(&scope, "agent-a", 104).unwrap();
        assert_eq!(lease.wake_handle, "scheduler:old");
    }
}
