//! Product OS Relay outbound integration contracts.
//!
//! Enable the `relay` feature to configure a route as relay-required. Such routes use the
//! gateway request/byte-stream transports exclusively; callers must keep existing direct, VPN,
//! and Tor routes explicit rather than silently downgrading a relay route.

pub use product_os_relay::proxy::{
    AsyncByteStream, AsyncWebSocketStream, ByteStream, ByteStreamOutboundTransport,
    GatewayDataPlane, OutboundRequest, OutboundResponse, OutboundRoute, RelayClientTransport,
    RelayOutbound, RelayRouteConfig, RequestOutboundTransport, WebSocketOutboundTransport,
    WebSocketStream,
};
use product_os_relay::registry::RelayScope;
use product_os_relay::{RelayError, RelayErrorCode};
use std::sync::{Arc, Mutex};

use crate::NetworkProxyRelayRoute;

impl From<NetworkProxyRelayRoute> for RelayRouteConfig {
    fn from(config: NetworkProxyRelayRoute) -> Self {
        Self {
            scope: RelayScope::new(config.tenant_id, config.test_run_id),
            required_capabilities: config.required_capabilities,
            egress_labels: config.egress_labels,
            affinity_client_id: config.affinity_client_id,
        }
    }
}

/// Returns whether a route must never use the local proxy's direct/VPN/Tor egress.
#[must_use]
pub fn requires_gateway(route: &OutboundRoute) -> bool {
    matches!(route, OutboundRoute::RelayRequired(_))
}

/// Tokio adapter for a legacy synchronous relay byte stream.
///
/// Each operation is delegated to Tokio's blocking pool. It is intended as a migration bridge:
/// new gateway transports should implement [`AsyncByteStream`] directly to support independently
/// scheduled read and write halves.
#[derive(Clone)]
pub struct TokioByteStreamAdapter {
    inner: Arc<Mutex<Box<dyn ByteStream>>>,
}

impl TokioByteStreamAdapter {
    /// Wraps a gateway-provided synchronous relay stream.
    #[must_use]
    pub fn new(stream: Box<dyn ByteStream>) -> Self {
        Self {
            inner: Arc::new(Mutex::new(stream)),
        }
    }
}

impl AsyncByteStream for TokioByteStreamAdapter {
    fn write<'a>(&'a mut self, bytes: &'a [u8]) -> product_os_relay::proxy::RelayFuture<'a, ()> {
        let inner = Arc::clone(&self.inner);
        let bytes = bytes.to_vec();
        Box::pin(async move {
            tokio::task::spawn_blocking(move || {
                inner
                    .lock()
                    .map_err(|_| {
                        RelayError::new(RelayErrorCode::StreamError, "relay stream lock poisoned")
                    })?
                    .write(&bytes)
            })
            .await
            .map_err(|_| {
                RelayError::new(
                    RelayErrorCode::ClientUnavailable,
                    "relay blocking worker ended",
                )
            })?
        })
    }
    fn read<'a>(&'a mut self, maximum: usize) -> product_os_relay::proxy::RelayFuture<'a, Vec<u8>> {
        let inner = Arc::clone(&self.inner);
        Box::pin(async move {
            tokio::task::spawn_blocking(move || {
                inner
                    .lock()
                    .map_err(|_| {
                        RelayError::new(RelayErrorCode::StreamError, "relay stream lock poisoned")
                    })?
                    .read(maximum)
            })
            .await
            .map_err(|_| {
                RelayError::new(
                    RelayErrorCode::ClientUnavailable,
                    "relay blocking worker ended",
                )
            })?
        })
    }
    fn shutdown_write<'a>(&'a mut self) -> product_os_relay::proxy::RelayFuture<'a, ()> {
        let inner = Arc::clone(&self.inner);
        Box::pin(async move {
            tokio::task::spawn_blocking(move || {
                inner
                    .lock()
                    .map_err(|_| {
                        RelayError::new(RelayErrorCode::StreamError, "relay stream lock poisoned")
                    })?
                    .shutdown_write()
            })
            .await
            .map_err(|_| {
                RelayError::new(
                    RelayErrorCode::ClientUnavailable,
                    "relay blocking worker ended",
                )
            })?
        })
    }
    fn close<'a>(&'a mut self) -> product_os_relay::proxy::RelayFuture<'a, ()> {
        let inner = Arc::clone(&self.inner);
        Box::pin(async move {
            tokio::task::spawn_blocking(move || {
                inner
                    .lock()
                    .map_err(|_| {
                        RelayError::new(RelayErrorCode::StreamError, "relay stream lock poisoned")
                    })?
                    .close()
            })
            .await
            .map_err(|_| {
                RelayError::new(
                    RelayErrorCode::ClientUnavailable,
                    "relay blocking worker ended",
                )
            })?
        })
    }
}
