//! Capability-aware dispatch routing and bounded credit-based stream state.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Arc, Mutex};

use crate::direct::IngressAgentBindingRegistry;
use crate::error::{RelayError, RelayErrorCode};
use crate::metrics::RelayMetrics;
use crate::policy::RelayPolicy;
use crate::protocol::{RawTcpOperation, StreamDirection};
use crate::registry::{ClientStatus, LiveClientRegistry, RelayScope};
use crate::token::{RelayTokenClaims, RelayTokenIssuer};

/// Work type requested from a relay client.
#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Deserialize, serde::Serialize)]
pub enum RelayOperation {
    /// Inspectable HTTP.
    Http,
    /// Inspectable WebSocket.
    WebSocket,
    /// Native raw TCP open/read/write/close.
    RawTcp,
    /// Native UDP datagrams.
    RawUdp,
}
/// Resolves the policy used to authorize a dispatch scope.
pub trait RoutePolicyProvider: Send + Sync {
    /// Returns the exact policy for a scope.
    fn policy(&self, scope: &RelayScope) -> Option<RelayPolicy>;
}

/// Validates the ordered lifecycle of a native raw-TCP dispatch.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum RawTcpState {
    /// No socket is open.
    #[default]
    Closed,
    /// Socket is open.
    Open,
    /// The proxy-to-target write direction is closed; target reads may still complete.
    WriteClosed,
}
impl RawTcpState {
    /// Applies one lifecycle operation.
    fn apply(&mut self, operation: RawTcpOperation) -> Result<(), RelayError> {
        match (*self, operation) {
            (Self::Closed, RawTcpOperation::Open) => {
                *self = Self::Open;
                Ok(())
            }
            (Self::Open, RawTcpOperation::Read | RawTcpOperation::Write) => Ok(()),
            (Self::Open, RawTcpOperation::HalfCloseWrite) => {
                *self = Self::WriteClosed;
                Ok(())
            }
            (Self::WriteClosed, RawTcpOperation::Read) => Ok(()),
            (Self::Open, RawTcpOperation::Close) => {
                *self = Self::Closed;
                Ok(())
            }
            (Self::WriteClosed, RawTcpOperation::Close) => {
                *self = Self::Closed;
                Ok(())
            }
            _ => Err(RelayError::new(
                RelayErrorCode::StreamError,
                "invalid raw TCP lifecycle operation",
            )),
        }
    }
}

/// Route request used for selection and token issuance.
#[derive(Clone, Debug, Eq, PartialEq, serde::Deserialize, serde::Serialize)]
pub struct DispatchRequest {
    /// Stable dispatch ID retained across the single allowed retry.
    pub dispatch_id: String,
    /// Tenant/test-run scope.
    pub scope: RelayScope,
    /// Operation type.
    pub operation: RelayOperation,
    /// HTTP method or `CONNECT` for TCP.
    pub method: String,
    /// Exact path or TCP authority.
    pub path: String,
    /// Required egress label.
    pub egress_label: String,
    /// Optional OS-asserted application identity for this ingress flow.
    pub source_application_id: Option<String>,
    /// Additional exact client capability names required by this route.
    pub required_capabilities: Vec<String>,
    /// Optional preferred client ID for WebSocket affinity.
    pub affinity_client_id: Option<String>,
    /// Network group to avoid when an alternative exists.
    pub avoid_network_group: Option<String>,
    /// Whether this method is explicitly safe to retry at-least-once.
    pub at_least_once: bool,
    /// Browser origin used for CORS-compatible web routing.
    pub origin: Option<String>,
}

/// Selected dispatch assignment.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DispatchAssignment {
    /// Dispatch ID.
    pub dispatch_id: String,
    /// Tenant/test-run scope bound to this assignment.
    pub scope: RelayScope,
    /// Selected client.
    pub client_id: String,
    /// Retry attempt.
    pub attempt: u32,
    /// Signed relay token.
    pub relay_token: String,
    /// Explicit retry semantics.
    pub at_least_once: bool,
}

/// Limits enforced by each stream.
#[derive(Clone, Debug, Eq, PartialEq, serde::Deserialize, serde::Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct StreamLimits {
    /// Queue capacity in chunks.
    pub max_queued_chunks: usize,
    /// Per-direction byte ceiling.
    pub max_direction_bytes: u64,
    /// Maximum buffered HTTP request body in bytes.
    pub max_http_request_body_bytes: u64,
    /// Maximum buffered HTTP response body in bytes.
    pub max_http_response_body_bytes: u64,
    /// Startup deadline.
    pub startup_timeout_ms: u64,
    /// Idle deadline.
    pub idle_timeout_ms: u64,
    /// Maximum dispatch reservations per client in one rolling minute.
    pub max_dispatches_per_minute: u32,
}
impl Default for StreamLimits {
    fn default() -> Self {
        Self {
            max_queued_chunks: 64,
            max_direction_bytes: crate::policy::HARD_MAX_DIRECTION_BYTES,
            max_http_request_body_bytes: 64 * 1024 * 1024,
            max_http_response_body_bytes: 64 * 1024 * 1024,
            startup_timeout_ms: 10_000,
            idle_timeout_ms: 30_000,
            max_dispatches_per_minute: 120,
        }
    }
}

#[derive(Default)]
struct DispatchState {
    assignment: Option<DispatchAssignment>,
    scope: Option<RelayScope>,
    tried: HashSet<String>,
    response_started: bool,
    cancelled: bool,
    created_at_ms: u64,
    streams: HashMap<StreamDirection, StreamState>,
    raw_tcp: RawTcpState,
    /// Set after the agent and selected relay have established their direct
    /// peer tunnel. Direct bytes do not pass through this router, so stream
    /// activity cannot be used as its liveness indicator.
    direct_tunnel_active: bool,
}
#[derive(Default)]
struct StreamState {
    credit: u64,
    next_sequence: u64,
    transferred: u64,
    queue: VecDeque<Vec<u8>>,
    last_activity_ms: u64,
}

/// Routing and stream coordinator; it never creates a direct upstream connection.
pub struct RelayRouter {
    registry: LiveClientRegistry,
    token_issuer: Arc<dyn RelayTokenIssuer>,
    issuer: String,
    audience: String,
    streams: Mutex<HashMap<String, DispatchState>>,
    rate: Mutex<HashMap<(RelayScope, String), (u64, u32)>>,
    policy: Option<Arc<dyn RoutePolicyProvider>>,
    agent_bindings: Option<Arc<IngressAgentBindingRegistry>>,
    metrics: Option<Arc<RelayMetrics>>,
    limits: StreamLimits,
}
impl RelayRouter {
    /// Creates a router backed exclusively by the live relay registry.
    pub fn new(
        registry: LiveClientRegistry,
        token_issuer: Arc<dyn RelayTokenIssuer>,
        issuer: impl Into<String>,
        audience: impl Into<String>,
        limits: StreamLimits,
    ) -> Self {
        Self {
            registry,
            token_issuer,
            issuer: issuer.into(),
            audience: audience.into(),
            streams: Mutex::new(HashMap::new()),
            rate: Mutex::new(HashMap::new()),
            policy: None,
            agent_bindings: None,
            metrics: None,
            limits,
        }
    }
    /// Returns the configured buffered HTTP request-body ceiling.
    #[must_use]
    pub fn max_http_request_body_bytes(&self) -> u64 {
        self.limits.max_http_request_body_bytes
    }
    /// Returns the configured buffered HTTP response-body ceiling.
    #[must_use]
    pub fn max_http_response_body_bytes(&self) -> u64 {
        self.limits.max_http_response_body_bytes
    }
    /// Attaches policy enforcement for egress labels and browser origins.
    pub fn with_policy_provider(mut self, policy: Arc<dyn RoutePolicyProvider>) -> Self {
        self.policy = Some(policy);
        self
    }
    /// Attaches the gateway-managed device binding registry for ingress agents.
    ///
    /// Once installed, [`Self::dispatch_for_agent`] rejects any device that is
    /// not explicitly bound to the authenticated agent and exact scope.
    pub fn with_agent_bindings(mut self, bindings: Arc<IngressAgentBindingRegistry>) -> Self {
        self.agent_bindings = Some(bindings);
        self
    }
    /// Attaches an operational metrics recorder.
    pub fn with_metrics(mut self, metrics: Arc<RelayMetrics>) -> Self {
        self.metrics = Some(metrics);
        self
    }
    /// Updates online and draining client gauges for a scope.
    pub fn refresh_client_metrics(&self, scope: &RelayScope) {
        if let Some(metrics) = &self.metrics {
            let clients = self.registry.list(scope);
            let draining = clients.iter().filter(|client| client.draining).count() as u64;
            metrics.set_clients(clients.len() as u64 - draining, draining);
        }
    }
    /// Selects, reserves, and signs the first route attempt.
    pub fn dispatch(
        &self,
        request: &DispatchRequest,
        now_ms: u64,
    ) -> Result<DispatchAssignment, RelayError> {
        let started_at_ms = now_ms;
        let result = self.assign(request, 0, now_ms, None);
        if let Some(metrics) = &self.metrics {
            match &result {
                Ok(_) => metrics.assignment(now_ms.saturating_sub(started_at_ms)),
                Err(error) => metrics.failure(error.code.clone()),
            }
        }
        result
    }
    /// Selects, reserves, and signs a route attempt for an authenticated ingress agent.
    ///
    /// A configured binding registry constrains selection to the agent's
    /// approved relay participants. Without one, this retains legacy behavior
    /// for deployments that have not yet enabled multi-client authorization.
    pub fn dispatch_for_agent(
        &self,
        agent_id: &str,
        request: &DispatchRequest,
        now_ms: u64,
    ) -> Result<DispatchAssignment, RelayError> {
        let started_at_ms = now_ms;
        let result = self.assign(request, 0, now_ms, Some(agent_id));
        if let Some(metrics) = &self.metrics {
            match &result {
                Ok(_) => metrics.assignment(now_ms.saturating_sub(started_at_ms)),
                Err(error) => metrics.failure(error.code.clone()),
            }
        }
        result
    }
    /// Grants receiver-issued bytes for one stream direction.
    pub fn grant_credit(
        &self,
        dispatch_id: &str,
        direction: StreamDirection,
        bytes: u64,
        now_ms: u64,
    ) -> Result<(), RelayError> {
        let mut all = self
            .streams
            .lock()
            .map_err(|_| RelayError::new(RelayErrorCode::StreamError, "stream lock poisoned"))?;
        let state = all
            .get_mut(dispatch_id)
            .ok_or_else(|| RelayError::new(RelayErrorCode::StreamError, "unknown dispatch"))?;
        let stream = state.streams.entry(direction).or_default();
        stream.credit = stream.credit.saturating_add(bytes);
        stream.last_activity_ms = now_ms;
        Ok(())
    }
    /// Accepts an ordered chunk only when sufficient credit and queue capacity exist.
    pub fn push_chunk(
        &self,
        dispatch_id: &str,
        direction: StreamDirection,
        sequence: u64,
        bytes: Vec<u8>,
        now_ms: u64,
    ) -> Result<(), RelayError> {
        let mut all = self
            .streams
            .lock()
            .map_err(|_| RelayError::new(RelayErrorCode::StreamError, "stream lock poisoned"))?;
        let state = all
            .get_mut(dispatch_id)
            .ok_or_else(|| RelayError::new(RelayErrorCode::StreamError, "unknown dispatch"))?;
        if now_ms.saturating_sub(state.created_at_ms) > self.limits.startup_timeout_ms
            && state.streams.is_empty()
        {
            return Err(RelayError::new(
                RelayErrorCode::Timeout,
                "stream startup timed out",
            ));
        }
        if state.cancelled {
            return Err(RelayError::new(
                RelayErrorCode::StreamError,
                "stream is cancelled",
            ));
        }
        let stream = state.streams.entry(direction).or_default();
        if stream.last_activity_ms != 0
            && now_ms.saturating_sub(stream.last_activity_ms) > self.limits.idle_timeout_ms
        {
            return Err(RelayError::new(
                RelayErrorCode::Timeout,
                "stream idle timed out",
            ));
        }
        if sequence != stream.next_sequence
            || bytes.len() as u64 > stream.credit
            || stream.queue.len() >= self.limits.max_queued_chunks
        {
            return Err(RelayError::new(
                RelayErrorCode::StreamError,
                "chunk order, credit, or queue limit violated",
            ));
        }
        stream.transferred = stream.transferred.saturating_add(bytes.len() as u64);
        if stream.transferred
            > self
                .limits
                .max_direction_bytes
                .min(crate::policy::HARD_MAX_DIRECTION_BYTES)
        {
            return Err(RelayError::new(
                RelayErrorCode::SizeLimitExceeded,
                "stream exceeds directional limit",
            ));
        }
        if let Some(metrics) = &self.metrics {
            metrics.transfer(
                match direction {
                    StreamDirection::Request => "request",
                    StreamDirection::Response => "response",
                },
                bytes.len() as u64,
            );
        }
        stream.credit -= bytes.len() as u64;
        stream.next_sequence += 1;
        stream.last_activity_ms = now_ms;
        if direction == StreamDirection::Response {
            state.response_started = true;
        }
        stream.queue.push_back(bytes);
        Ok(())
    }
    /// Removes the next buffered chunk for delivery.
    pub fn pop_chunk(
        &self,
        dispatch_id: &str,
        direction: StreamDirection,
    ) -> Result<Option<Vec<u8>>, RelayError> {
        let mut all = self
            .streams
            .lock()
            .map_err(|_| RelayError::new(RelayErrorCode::StreamError, "stream lock poisoned"))?;
        Ok(all
            .get_mut(dispatch_id)
            .and_then(|state| state.streams.get_mut(&direction))
            .and_then(|stream| stream.queue.pop_front()))
    }
    /// Marks response metadata or a successful WebSocket upgrade as forwarded.
    ///
    /// Once this is called, retry is no longer safe because the proxy has committed visible
    /// response state to its caller even if no body chunk has followed yet.
    pub fn mark_response_started(&self, dispatch_id: &str) -> Result<(), RelayError> {
        let mut all = self
            .streams
            .lock()
            .map_err(|_| RelayError::new(RelayErrorCode::StreamError, "stream lock poisoned"))?;
        let state = all
            .get_mut(dispatch_id)
            .ok_or_else(|| RelayError::new(RelayErrorCode::StreamError, "unknown dispatch"))?;
        state.response_started = true;
        Ok(())
    }
    /// Cancels and tears down a dispatch, releasing client capacity.
    pub fn cancel(&self, dispatch_id: &str) -> Result<(), RelayError> {
        let mut all = self
            .streams
            .lock()
            .map_err(|_| RelayError::new(RelayErrorCode::StreamError, "stream lock poisoned"))?;
        let state = all
            .get_mut(dispatch_id)
            .ok_or_else(|| RelayError::new(RelayErrorCode::StreamError, "unknown dispatch"))?;
        state.cancelled = true;
        if let (Some(a), Some(scope)) = (&state.assignment, &state.scope) {
            self.registry.finish_work(scope, &a.client_id).ok();
        }
        Ok(())
    }
    /// Completes a dispatch and releases its client capacity.
    pub fn complete(&self, dispatch_id: &str) -> Result<(), RelayError> {
        self.cancel(dispatch_id)
    }
    /// Marks a gateway-authorized direct tunnel as established.
    ///
    /// This suppresses the WSS-stream startup timeout only. The agent must
    /// later call [`Self::direct_tunnel_closed`] when its final flow closes,
    /// and gateway-session disconnect cleanup remains authoritative.
    pub fn direct_tunnel_opened(&self, dispatch_id: &str) -> Result<(), RelayError> {
        let mut all = self
            .streams
            .lock()
            .map_err(|_| RelayError::new(RelayErrorCode::StreamError, "stream lock poisoned"))?;
        let state = all
            .get_mut(dispatch_id)
            .ok_or_else(|| RelayError::new(RelayErrorCode::StreamError, "unknown dispatch"))?;
        if state.cancelled {
            return Err(RelayError::new(
                RelayErrorCode::StreamError,
                "cannot open a cancelled direct tunnel",
            ));
        }
        state.direct_tunnel_active = true;
        Ok(())
    }
    /// Closes a direct tunnel and releases its selected participant capacity.
    pub fn direct_tunnel_closed(&self, dispatch_id: &str) -> Result<(), RelayError> {
        self.cancel(dispatch_id)
    }
    /// Applies a native raw-TCP open/read/write/close transition for a dispatch.
    pub fn raw_tcp(&self, dispatch_id: &str, operation: RawTcpOperation) -> Result<(), RelayError> {
        let mut all = self
            .streams
            .lock()
            .map_err(|_| RelayError::new(RelayErrorCode::StreamError, "stream lock poisoned"))?;
        let state = all
            .get_mut(dispatch_id)
            .ok_or_else(|| RelayError::new(RelayErrorCode::StreamError, "unknown dispatch"))?;
        state.raw_tcp.apply(operation)
    }
    /// Cancels streams that exceeded their startup or idle deadline and returns their IDs.
    pub fn expire_timeouts(&self, now_ms: u64) -> Vec<String> {
        let ids: Vec<String> = self
            .streams
            .lock()
            .ok()
            .map(|all| {
                all.iter()
                    .filter(|(_, state)| {
                        !state.cancelled
                            && (((!state.direct_tunnel_active && state.streams.is_empty())
                                && now_ms.saturating_sub(state.created_at_ms)
                                    > self.limits.startup_timeout_ms)
                                || state.streams.values().any(|stream| {
                                    stream.last_activity_ms != 0
                                        && now_ms.saturating_sub(stream.last_activity_ms)
                                            > self.limits.idle_timeout_ms
                                }))
                    })
                    .map(|(id, _)| id.clone())
                    .collect()
            })
            .unwrap_or_default();
        for id in &ids {
            let _ = self.cancel(id);
        }
        ids
    }
    /// Retries once on a different client only before response bytes begin.
    pub fn retry(
        &self,
        request: &DispatchRequest,
        now_ms: u64,
    ) -> Result<DispatchAssignment, RelayError> {
        if let Some(metrics) = &self.metrics {
            metrics.retry();
        }
        let all = self
            .streams
            .lock()
            .map_err(|_| RelayError::new(RelayErrorCode::StreamError, "stream lock poisoned"))?;
        let state = all
            .get(&request.dispatch_id)
            .ok_or_else(|| RelayError::new(RelayErrorCode::StreamError, "unknown dispatch"))?;
        if state.response_started || state.assignment.as_ref().map_or(0, |a| a.attempt) >= 1 {
            return Err(RelayError::new(
                RelayErrorCode::StreamError,
                "retry is no longer permitted",
            ));
        }
        let previous = state.assignment.clone();
        let scope = state.scope.clone();
        drop(all);
        if let (Some(previous), Some(scope)) = (previous, scope) {
            let _ = self.registry.finish_work(&scope, &previous.client_id);
        }
        let result = self.assign(request, 1, now_ms, None);
        if let (Some(metrics), Err(error)) = (&self.metrics, &result) {
            metrics.failure(error.code.clone());
        }
        result
    }
    fn assign(
        &self,
        request: &DispatchRequest,
        attempt: u32,
        now_ms: u64,
        agent_id: Option<&str>,
    ) -> Result<DispatchAssignment, RelayError> {
        if let Some(provider) = &self.policy {
            let policy = provider.policy(&request.scope).ok_or_else(|| {
                RelayError::new(
                    RelayErrorCode::PolicyDenied,
                    "no relay policy exists for dispatch scope",
                )
            })?;
            let origin = request.origin.as_deref().unwrap_or("");
            if matches!(
                request.operation,
                RelayOperation::Http | RelayOperation::WebSocket
            ) {
                policy.permits(origin, &request.method, &request.egress_label)?;
            }
            if matches!(
                request.operation,
                RelayOperation::RawTcp | RelayOperation::RawUdp
            ) && !policy.egress_labels.contains(&request.egress_label)
            {
                return Err(RelayError::new(
                    RelayErrorCode::PolicyDenied,
                    "egress label is not allowed",
                ));
            }
            policy.permits_source_application(request.source_application_id.as_deref())?;
        }
        let tried = self
            .streams
            .lock()
            .ok()
            .and_then(|all| {
                all.get(&request.dispatch_id)
                    .map(|state| state.tried.clone())
            })
            .unwrap_or_default();
        let mut binding_capabilities = request.required_capabilities.clone();
        if let Some(operation_capability) = match request.operation {
            RelayOperation::RawTcp => Some("native_tcp"),
            RelayOperation::RawUdp => Some("native_udp"),
            RelayOperation::Http | RelayOperation::WebSocket => None,
        } {
            if !binding_capabilities
                .iter()
                .any(|capability| capability == operation_capability)
            {
                binding_capabilities.push(operation_capability.into());
            }
        }
        let allowed_clients = match (agent_id, &self.agent_bindings) {
            (Some(agent_id), Some(bindings)) => {
                let (_, bindings) = bindings.eligible(
                    &request.scope,
                    agent_id,
                    &request.egress_label,
                    &binding_capabilities,
                )?;
                if let Some(preferred) = &request.affinity_client_id {
                    if !bindings
                        .iter()
                        .any(|binding| binding.client_id == *preferred)
                    {
                        return Err(RelayError::new(
                            RelayErrorCode::Unauthorized,
                            "ingress agent is not authorized to require this relay client",
                        ));
                    }
                }
                Some(
                    bindings
                        .into_iter()
                        .map(|binding| (binding.client_id, binding.priority))
                        .collect::<HashMap<_, _>>(),
                )
            }
            _ => None,
        };
        // Keep only aggregate selection facts for a safe failure diagnostic. A caller needs to
        // know whether it should update the mobile client, wait for capacity, or relax a policy;
        // it must never learn other tenants' identities or network metadata.
        let live_clients = self.registry.list(&request.scope);
        let live_client_count = live_clients.len();
        let operation_client_count = live_clients
            .iter()
            .filter(|c| match request.operation {
                RelayOperation::RawTcp => c.capabilities.native_tcp,
                RelayOperation::RawUdp => c.capabilities.native_udp,
                RelayOperation::Http => c.capabilities.web_http || c.capabilities.native_http,
                RelayOperation::WebSocket => {
                    c.capabilities.web_websocket || c.capabilities.native_websocket
                }
            })
            .count();
        let required_capability_client_count = live_clients
            .iter()
            .filter(|c| {
                request
                    .required_capabilities
                    .iter()
                    .all(|capability| match capability.as_str() {
                        "web_http" => c.capabilities.web_http,
                        "native_http" => c.capabilities.native_http,
                        "web_websocket" => c.capabilities.web_websocket,
                        "native_websocket" => c.capabilities.native_websocket,
                        "native_tcp" => c.capabilities.native_tcp,
                        "native_udp" => c.capabilities.native_udp,
                        _ => false,
                    })
            })
            .count();
        let mut clients: Vec<ClientStatus> = live_clients
            .into_iter()
            .filter(|c| match request.operation {
                RelayOperation::RawTcp => c.capabilities.native_tcp,
                RelayOperation::RawUdp => c.capabilities.native_udp,
                RelayOperation::Http => c.capabilities.web_http || c.capabilities.native_http,
                RelayOperation::WebSocket => {
                    c.capabilities.web_websocket || c.capabilities.native_websocket
                }
            })
            .filter(|c| {
                request
                    .required_capabilities
                    .iter()
                    .all(|capability| match capability.as_str() {
                        "web_http" => c.capabilities.web_http,
                        "native_http" => c.capabilities.native_http,
                        "web_websocket" => c.capabilities.web_websocket,
                        "native_websocket" => c.capabilities.native_websocket,
                        "native_tcp" => c.capabilities.native_tcp,
                        "native_udp" => c.capabilities.native_udp,
                        _ => false,
                    })
            })
            .filter(|c| {
                allowed_clients
                    .as_ref()
                    .is_none_or(|allowed| allowed.contains_key(&c.client_id))
            })
            .filter(|c| !tried.contains(&c.client_id))
            .collect();
        clients.sort_by_key(|c| {
            (
                allowed_clients
                    .as_ref()
                    .and_then(|allowed| allowed.get(&c.client_id))
                    .map(|priority| std::cmp::Reverse(*priority)),
                c.in_flight,
                c.client_id.clone(),
            )
        });
        if let Some(id) = &request.affinity_client_id {
            clients.sort_by_key(|c| c.client_id != *id);
        }
        let chosen = clients
            .into_iter()
            .find(|c| {
                (request.avoid_network_group.as_ref() != c.egress.network_group.as_ref()
                    || request.avoid_network_group.is_none())
                    && self
                        .registry
                        .begin_work(&request.scope, &c.client_id)
                        .is_ok()
            })
            .ok_or_else(|| {
                let operation = match request.operation {
                    RelayOperation::RawTcp => "native TCP",
                    RelayOperation::RawUdp => "native UDP",
                    RelayOperation::Http => "HTTP",
                    RelayOperation::WebSocket => "WebSocket",
                };
                let reason = if live_client_count == 0 {
                    "no live clients are connected"
                } else if operation_client_count == 0 {
                    "no live client advertises the required capability"
                } else if required_capability_client_count == 0 {
                    "no live client satisfies the route's required capabilities"
                } else if request.affinity_client_id.is_some() {
                    "the requested mobile client is unavailable, draining, or at capacity"
                } else {
                    "all matching clients are draining, at capacity, or already tried"
                };
                RelayError::new(
                    RelayErrorCode::ClientUnavailable,
                    format!(
                        "no eligible relay client for {operation}: {reason} ({live_client_count} live, {operation_client_count} operation-capable, {required_capability_client_count} requirement-capable); direct fallback is disabled"
                    ),
                )
            })?;
        let mut rate = self
            .rate
            .lock()
            .map_err(|_| RelayError::new(RelayErrorCode::QuotaExceeded, "rate lock poisoned"))?;
        let entry = rate
            .entry((request.scope.clone(), chosen.client_id.clone()))
            .or_insert((now_ms, 0));
        if now_ms.saturating_sub(entry.0) >= 60_000 {
            *entry = (now_ms, 0);
        }
        if entry.1 >= self.limits.max_dispatches_per_minute {
            let _ = self.registry.finish_work(&request.scope, &chosen.client_id);
            return Err(RelayError::new(
                RelayErrorCode::QuotaExceeded,
                "client dispatch rate limit exceeded",
            ));
        }
        entry.1 += 1;
        drop(rate);
        let claims = RelayTokenClaims {
            iss: self.issuer.clone(),
            aud: crate::token::Audience::One(self.audience.clone()),
            exp: i64::try_from(now_ms / 1000 + 60).unwrap_or(i64::MAX),
            tenant_id: request.scope.tenant_id.clone(),
            test_run_id: request.scope.test_run_id.clone(),
            client_id: chosen.client_id.clone(),
            dispatch_id: request.dispatch_id.clone(),
            attempt,
            method: request.method.to_ascii_uppercase(),
            path: request.path.clone(),
        };
        let token = self.token_issuer.issue(&claims)?;
        let assignment = DispatchAssignment {
            dispatch_id: request.dispatch_id.clone(),
            scope: request.scope.clone(),
            client_id: chosen.client_id.clone(),
            attempt,
            relay_token: token,
            at_least_once: request.at_least_once,
        };
        let mut all = self
            .streams
            .lock()
            .map_err(|_| RelayError::new(RelayErrorCode::StreamError, "stream lock poisoned"))?;
        let state = all.entry(request.dispatch_id.clone()).or_default();
        state.tried.insert(chosen.client_id);
        state.assignment = Some(assignment.clone());
        state.scope = Some(request.scope.clone());
        state.created_at_ms = now_ms;
        Ok(assignment)
    }
}
