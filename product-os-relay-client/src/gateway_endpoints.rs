//! Validated gateway endpoint sets and deterministic failover ordering.

use product_os_relay::{RelayError, RelayErrorCode};
use url::Url;

/// One canonical, authenticated relay-control endpoint.
///
/// The endpoint may use a DNS name, an IPv4 literal, or a bracketed IPv6
/// literal. It is deliberately WSS-only: bootstrap/OAuth URLs are derived or
/// configured separately and must remain HTTPS.
#[derive(Clone, Debug, Eq, PartialEq, Hash)]
pub struct GatewayEndpoint {
    url: String,
}

impl GatewayEndpoint {
    /// Parses a canonical WSS relay endpoint.
    pub fn parse(value: impl Into<String>) -> Result<Self, RelayError> {
        let value = value.into();
        let parsed = Url::parse(&value).map_err(|_| invalid_endpoint())?;
        if parsed.scheme() != "wss"
            || parsed.host().is_none()
            || !parsed.username().is_empty()
            || parsed.password().is_some()
            || parsed.query().is_some()
            || parsed.fragment().is_some()
        {
            return Err(invalid_endpoint());
        }
        Ok(Self { url: value })
    }

    /// Returns the configured canonical WSS URL without credentials.
    pub fn as_str(&self) -> &str {
        &self.url
    }
}

/// An ordered collection of independent gateway control endpoints.
///
/// The selector rotates after every attempted session. This distributes a
/// long-lived participant's reconnect attempts across known authenticated
/// gateways while retaining bounded exponential backoff in the session loop.
/// Gateway endpoints are control-plane alternatives; they are not a list of
/// payload relay hops.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct GatewayEndpointSet {
    endpoints: Vec<GatewayEndpoint>,
    next_index: usize,
}

impl GatewayEndpointSet {
    /// Validates a non-empty endpoint list and removes exact duplicates while
    /// preserving the operator-supplied order.
    pub fn new(values: impl IntoIterator<Item = String>) -> Result<Self, RelayError> {
        let mut endpoints = Vec::new();
        for value in values {
            let endpoint = GatewayEndpoint::parse(value)?;
            if !endpoints.contains(&endpoint) {
                endpoints.push(endpoint);
            }
        }
        if endpoints.is_empty() {
            return Err(RelayError::new(
                RelayErrorCode::InvalidMessage,
                "at least one authenticated WSS gateway endpoint is required",
            ));
        }
        Ok(Self {
            endpoints,
            next_index: 0,
        })
    }

    /// Creates a one-endpoint set for backward-compatible hosts.
    pub fn single(value: impl Into<String>) -> Result<Self, RelayError> {
        Self::new([value.into()])
    }

    /// Returns all configured endpoints in stable operator order.
    pub fn endpoints(&self) -> &[GatewayEndpoint] {
        &self.endpoints
    }

    /// Returns the endpoint for the next session attempt and advances the
    /// round-robin cursor. A caller invokes this once per fresh WSS session.
    pub fn next(&mut self) -> GatewayEndpoint {
        let endpoint = self.endpoints[self.next_index].clone();
        self.next_index = (self.next_index + 1) % self.endpoints.len();
        endpoint
    }
}

fn invalid_endpoint() -> RelayError {
    RelayError::new(
        RelayErrorCode::InvalidMessage,
        "gateway endpoint must be a credential-free wss URL with a host",
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_dns_ipv4_and_ipv6_gateway_hosts() {
        let endpoints = GatewayEndpointSet::new([
            "wss://relay.example/v1/relay".to_owned(),
            "wss://192.0.2.10:443/v1/relay".to_owned(),
            "wss://[2001:db8::10]:443/v1/relay".to_owned(),
        ])
        .expect("valid endpoint set");
        assert_eq!(endpoints.endpoints().len(), 3);
    }

    #[test]
    fn rejects_insecure_or_credential_bearing_endpoint() {
        for value in [
            "ws://relay.example/v1/relay",
            "wss://user:secret@relay.example/v1/relay",
            "wss://relay.example/v1/relay?unsafe=1",
            "https://relay.example/v1/relay",
        ] {
            assert!(GatewayEndpoint::parse(value).is_err(), "{value}");
        }
    }

    #[test]
    fn rotates_and_deduplicates_endpoint_attempts() {
        let mut endpoints = GatewayEndpointSet::new([
            "wss://one.example/v1/relay".to_owned(),
            "wss://two.example/v1/relay".to_owned(),
            "wss://one.example/v1/relay".to_owned(),
        ])
        .expect("valid endpoint set");
        assert_eq!(endpoints.endpoints().len(), 2);
        assert_eq!(endpoints.next().as_str(), "wss://one.example/v1/relay");
        assert_eq!(endpoints.next().as_str(), "wss://two.example/v1/relay");
        assert_eq!(endpoints.next().as_str(), "wss://one.example/v1/relay");
    }
}
