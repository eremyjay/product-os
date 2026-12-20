//! Deployment-neutral TURN and STUN primitives for Product OS Relay.
//!
//! This module has no gateway policy and no tunnel payload handling.  It owns
//! service endpoint validation, TURN REST credentials, and STUN binding
//! discovery so gateways and peer transports share one protocol contract.

use base64::{engine::general_purpose::STANDARD, Engine};
use hmac::{Hmac, Mac};
use sha1::Sha1;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::time::Duration;
use thiserror::Error;
use tokio::net::UdpSocket;

/// Errors returned by TURN/STUN protocol helpers.
#[derive(Debug, Error)]
pub enum TurnStunError {
    /// Supplied configuration or a protocol response was invalid.
    #[error("{0}")]
    Invalid(&'static str),
    /// UDP communication with the configured service failed.
    #[error("{0}")]
    Unavailable(String),
}

/// A deployment endpoint address, represented without DNS resolution.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TurnServiceEndpoint {
    /// Hostname or IP address advertised to a peer.
    pub host: String,
    /// UDP port advertised to a peer.
    pub port: u16,
}

impl TurnServiceEndpoint {
    /// Validates a deployment-supplied endpoint without doing network I/O.
    pub fn validate(&self) -> Result<(), TurnStunError> {
        if self.host.trim().is_empty()
            || self.host.len() > 255
            || self.host.contains(char::is_whitespace)
            || self.port == 0
        {
            return Err(TurnStunError::Invalid("TURN endpoint is invalid"));
        }
        Ok(())
    }
}

/// Public UDP endpoints for one TURN deployment.
///
/// `device` is externally reachable by relay clients; `agent` permits a
/// split-horizon endpoint for containerized agents.  Both endpoints must lead
/// to the same allocation realm and shared-secret authority.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TurnServiceEndpoints {
    /// TURN endpoint delivered to device relay clients.
    pub device: TurnServiceEndpoint,
    /// TURN endpoint delivered to agents.
    pub agent: TurnServiceEndpoint,
}

/// An independently configurable TURN/STUN relay extension.
///
/// It is deliberately unaware of gateway sessions, relay policy, QUIC, and
/// peer identities. The relay integration supplies assignment and peer values
/// only when it requests an offer.
#[derive(Clone)]
pub struct TurnStunExtension {
    endpoints: TurnServiceEndpoints,
    shared_secret: Vec<u8>,
    realm: String,
    stun: Option<StunServiceEndpoint>,
}

/// TURN data returned for one authorized relay assignment.
#[derive(Clone, Eq, PartialEq)]
pub struct TurnPathOffer {
    /// Agent-facing TURN endpoint.
    pub agent: TurnServiceEndpoint,
    /// Device-facing TURN endpoint.
    pub device: TurnServiceEndpoint,
    /// Assignment-bound TURN REST credential.
    pub credentials: TurnRestCredentials,
    /// Optional STUN service that peers may use to discover host candidates.
    pub stun: Option<StunServiceEndpoint>,
}

impl TurnStunExtension {
    /// Creates a configured extension without opening any sockets.
    pub fn new(
        endpoints: TurnServiceEndpoints,
        shared_secret: Vec<u8>,
        realm: impl Into<String>,
    ) -> Result<Self, TurnStunError> {
        endpoints.validate()?;
        let realm = realm.into();
        if shared_secret.len() < 32 || realm.is_empty() || realm.len() > 255 {
            return Err(TurnStunError::Invalid(
                "TURN shared secret or realm is invalid",
            ));
        }
        Ok(Self {
            endpoints,
            shared_secret,
            realm,
            stun: None,
        })
    }

    /// Adds an optional STUN discovery service to offers.
    pub fn with_stun_service(mut self, stun: StunServiceEndpoint) -> Result<Self, TurnStunError> {
        stun.validate()?;
        self.stun = Some(stun);
        Ok(self)
    }

    /// Produces only the transport material for one already-authorized assignment.
    pub fn offer(
        &self,
        assignment_id: &str,
        peer_id: &str,
        expires_at_seconds: u64,
        now_seconds: u64,
    ) -> Result<TurnPathOffer, TurnStunError> {
        Ok(TurnPathOffer {
            agent: self.endpoints.agent.clone(),
            device: self.endpoints.device.clone(),
            credentials: TurnRestCredentials::issue(
                &self.shared_secret,
                assignment_id,
                peer_id,
                &self.realm,
                expires_at_seconds,
                now_seconds,
            )?,
            stun: self.stun.clone(),
        })
    }
}

impl TurnServiceEndpoints {
    /// Validates that neither endpoint is the unusable UDP port zero.
    pub fn validate(&self) -> Result<(), TurnStunError> {
        self.device.validate()?;
        self.agent.validate()?;
        Ok(())
    }
}

/// A STUN server used only to discover a peer's server-reflexive UDP mapping.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct StunServiceEndpoint {
    /// UDP address of the STUN server.
    pub server: SocketAddr,
}

impl StunServiceEndpoint {
    /// Rejects an unusable UDP endpoint.
    pub fn validate(&self) -> Result<(), TurnStunError> {
        if self.server.port() == 0 {
            return Err(TurnStunError::Invalid(
                "STUN endpoint port must be non-zero",
            ));
        }
        Ok(())
    }
}

/// Short-lived coturn REST credentials scoped by the gateway to one assignment.
#[derive(Clone, Eq, PartialEq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TurnRestCredentials {
    /// coturn REST username: expiry plus assignment and peer bindings.
    pub username: String,
    /// Base64 HMAC-SHA1 password accepted by coturn's shared-secret mode.
    pub password: String,
    /// coturn realm selected by the deployment.
    pub realm: String,
    /// Credential expiry in Unix seconds.
    pub expires_at_seconds: u64,
}

impl TurnRestCredentials {
    /// Mints credentials for exactly one assignment/peer pair.
    pub fn issue(
        shared_secret: &[u8],
        assignment_id: &str,
        peer_id: &str,
        realm: &str,
        expires_at_seconds: u64,
        now_seconds: u64,
    ) -> Result<Self, TurnStunError> {
        if shared_secret.is_empty()
            || assignment_id.is_empty()
            || peer_id.is_empty()
            || realm.is_empty()
            || realm.len() > 255
            || expires_at_seconds <= now_seconds
        {
            return Err(TurnStunError::Invalid("TURN credential inputs are invalid"));
        }
        let username = format!("{expires_at_seconds}:{assignment_id}:{peer_id}");
        let mut mac = Hmac::<Sha1>::new_from_slice(shared_secret).map_err(|_| {
            TurnStunError::Unavailable("TURN credential signer is unavailable".into())
        })?;
        mac.update(username.as_bytes());
        Ok(Self {
            username,
            password: STANDARD.encode(mac.finalize().into_bytes()),
            realm: realm.into(),
            expires_at_seconds,
        })
    }

    /// Verifies bounded credential metadata before it is sent to a peer.
    pub fn validate(&self, now_seconds: u64) -> Result<(), TurnStunError> {
        if self.username.is_empty()
            || self.username.len() > 255
            || self.password.is_empty()
            || self.password.len() > 128
            || self.realm.is_empty()
            || self.realm.len() > 255
            || self.expires_at_seconds <= now_seconds
        {
            return Err(TurnStunError::Invalid(
                "TURN credentials are invalid or expired",
            ));
        }
        Ok(())
    }
}

impl std::fmt::Debug for TurnRestCredentials {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("TurnRestCredentials")
            .field("username", &self.username)
            .field("password", &"[redacted]")
            .field("realm", &self.realm)
            .field("expires_at_seconds", &self.expires_at_seconds)
            .finish()
    }
}

impl std::fmt::Debug for TurnStunExtension {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("TurnStunExtension")
            .field("endpoints", &self.endpoints)
            .field("shared_secret", &"[redacted]")
            .field("realm", &self.realm)
            .field("stun", &self.stun)
            .finish()
    }
}

impl std::fmt::Debug for TurnPathOffer {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("TurnPathOffer")
            .field("agent", &self.agent)
            .field("device", &self.device)
            .field("credentials", &self.credentials)
            .field("stun", &self.stun)
            .finish()
    }
}

/// Discovers the socket's public mapping via an RFC 5389 STUN binding request.
pub async fn discover_stun_mapping(
    service: &StunServiceEndpoint,
    timeout: Duration,
) -> Result<SocketAddr, TurnStunError> {
    service.validate()?;
    let bind = match service.server.ip() {
        IpAddr::V4(_) => SocketAddr::new(IpAddr::V4(Ipv4Addr::UNSPECIFIED), 0),
        IpAddr::V6(_) => SocketAddr::new(IpAddr::V6(Ipv6Addr::UNSPECIFIED), 0),
    };
    let socket = UdpSocket::bind(bind).await.map_err(|error| {
        TurnStunError::Unavailable(format!("could not bind STUN UDP socket: {error}"))
    })?;
    let transaction = *b"product-os!!";
    let mut request = Vec::with_capacity(20);
    request.extend_from_slice(&0x0001_u16.to_be_bytes());
    request.extend_from_slice(&0_u16.to_be_bytes());
    request.extend_from_slice(&0x2112_A442_u32.to_be_bytes());
    request.extend_from_slice(&transaction);
    socket
        .send_to(&request, service.server)
        .await
        .map_err(|error| {
            TurnStunError::Unavailable(format!("could not send STUN binding request: {error}"))
        })?;
    let mut response = [0_u8; 1024];
    let (length, _) = tokio::time::timeout(timeout, socket.recv_from(&mut response))
        .await
        .map_err(|_| TurnStunError::Unavailable("STUN binding request timed out".into()))?
        .map_err(|error| {
            TurnStunError::Unavailable(format!("could not receive STUN binding response: {error}"))
        })?;
    parse_stun_binding_response(&response[..length], &transaction)
}

fn parse_stun_binding_response(
    response: &[u8],
    transaction: &[u8; 12],
) -> Result<SocketAddr, TurnStunError> {
    if response.len() < 20
        || response.get(0..2) != Some(&[0x01, 0x01])
        || response.get(4..8) != Some(&[0x21, 0x12, 0xa4, 0x42])
        || response.get(8..20) != Some(transaction.as_slice())
    {
        return Err(TurnStunError::Invalid("STUN binding response is invalid"));
    }
    let declared = u16::from_be_bytes([response[2], response[3]]) as usize;
    if declared + 20 != response.len() {
        return Err(TurnStunError::Invalid(
            "STUN binding response length is invalid",
        ));
    }
    let mut offset = 20;
    while offset + 4 <= response.len() {
        let kind = u16::from_be_bytes([response[offset], response[offset + 1]]);
        let size = u16::from_be_bytes([response[offset + 2], response[offset + 3]]) as usize;
        let end = offset + 4 + size;
        if end > response.len() {
            return Err(TurnStunError::Invalid("STUN attribute length is invalid"));
        }
        if kind == 0x0020 {
            return parse_xor_mapped(&response[offset + 4..end], transaction);
        }
        offset = end + ((4 - size % 4) % 4);
    }
    Err(TurnStunError::Invalid(
        "STUN response has no XOR-MAPPED-ADDRESS",
    ))
}

fn parse_xor_mapped(attribute: &[u8], transaction: &[u8; 12]) -> Result<SocketAddr, TurnStunError> {
    if attribute.len() < 4 || attribute[0] != 0 {
        return Err(TurnStunError::Invalid("STUN XOR-MAPPED-ADDRESS is invalid"));
    }
    let port = u16::from_be_bytes([attribute[2], attribute[3]]) ^ 0x2112;
    let cookie = 0x2112_A442_u32.to_be_bytes();
    match attribute[1] {
        0x01 if attribute.len() == 8 => Ok(SocketAddr::new(
            IpAddr::V4(Ipv4Addr::new(
                attribute[4] ^ cookie[0],
                attribute[5] ^ cookie[1],
                attribute[6] ^ cookie[2],
                attribute[7] ^ cookie[3],
            )),
            port,
        )),
        0x02 if attribute.len() == 20 => {
            let mut bytes = [0_u8; 16];
            for (index, byte) in bytes.iter_mut().enumerate() {
                *byte = attribute[4 + index]
                    ^ if index < 4 {
                        cookie[index]
                    } else {
                        transaction[index - 4]
                    };
            }
            Ok(SocketAddr::new(IpAddr::V6(Ipv6Addr::from(bytes)), port))
        }
        _ => Err(TurnStunError::Invalid(
            "STUN XOR-MAPPED-ADDRESS family is invalid",
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn issues_and_validates_rest_credentials() {
        let credential =
            TurnRestCredentials::issue(b"secret", "assignment", "peer", "realm", 10, 1)
                .expect("credential");
        assert!(credential.validate(9).is_ok());
        assert!(credential.validate(10).is_err());
    }
    #[test]
    fn extension_offers_split_horizon_endpoints_without_relay_policy() {
        let extension = TurnStunExtension::new(
            TurnServiceEndpoints {
                device: TurnServiceEndpoint {
                    host: "turn.public.test".into(),
                    port: 3478,
                },
                agent: TurnServiceEndpoint {
                    host: "turn.internal.test".into(),
                    port: 3478,
                },
            },
            vec![7; 32],
            "relay.test",
        )
        .expect("extension");
        let offer = extension
            .offer("assignment", "device", 100, 1)
            .expect("offer");
        assert_eq!(offer.device.host, "turn.public.test");
        assert_eq!(offer.agent.host, "turn.internal.test");
        assert!(offer.credentials.username.contains("assignment"));
    }
    #[test]
    fn parses_ipv4_xor_mapped_address() {
        let transaction = *b"product-os!!";
        let mut response = vec![0x01, 0x01, 0, 12, 0x21, 0x12, 0xa4, 0x42];
        response.extend_from_slice(&transaction);
        response.extend_from_slice(&[
            0,
            0x20,
            0,
            8,
            0,
            1,
            0x21,
            0x12,
            0x21 ^ 127,
            0x12,
            0xa4,
            0x42 ^ 1,
        ]);
        assert_eq!(
            parse_stun_binding_response(&response, &transaction).expect("mapping"),
            "127.0.0.1:0".parse().expect("address")
        );
    }
}
