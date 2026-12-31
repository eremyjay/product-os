#![forbid(unsafe_code)]
#![deny(missing_docs)]
// The test module precedes the transport implementations it exercises.
#![allow(clippy::items_after_test_module)]

//! Direct QUIC transport for Product OS Relay agent-to-relay tunnels.
//!
//! This crate transports no authorization decision of its own. Callers supply
//! a QUIC endpoint whose TLS configuration authenticates the peer, then this
//! crate verifies the gateway-signed, peer-bound direct-session grant before
//! accepting a tunnel or flow. The gateway is therefore a control-plane
//! authority, not a byte/datagram hop.

use base64::{engine::general_purpose::STANDARD, Engine};
use bytes::Bytes;
use product_os_relay::direct::{
    BrowserAgentPairingGrant, BrowserAgentPairingGrantIssuer, BrowserAgentPairingGrantVerifier,
    BrowserControlMessageKind, BrowserPairStreamClass, BrowserPairingGrantValidation,
    DirectDialRole, DirectGrantValidation, DirectOperation, DirectPeerIdentity, DirectPeerRole,
    DirectSessionGrant, DirectSessionGrantIssuer, DirectSessionGrantVerifier,
};
use product_os_relay::{RelayError, RelayErrorCode};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::io::{self, IoSliceMut};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::pin::Pin;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll};
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpStream, UdpSocket};
use tokio::sync::{mpsc, oneshot};
use turn_client_proto::api::{
    Transmit as TurnTransmit, TurnClientApi, TurnConfig, TurnEvent, TurnRecvRet,
};
use turn_client_proto::types::{Instant as TurnInstant, TransportType, TurnCredentials};
use turn_client_proto::udp::TurnClientUdp;

/// Interval for QUIC transport probes on a live direct tunnel.
///
/// This is deliberately shorter than common mobile NAT UDP mappings while
/// remaining independent of application traffic.  It applies equally to a
/// host/srflx path and to a TURN-relayed path, so an otherwise idle tunnel
/// remains usable while the gateway control WebSocket reconnects.
pub const DIRECT_QUIC_KEEP_ALIVE_INTERVAL: Duration = Duration::from_secs(10);

/// Maximum negotiated idle interval for a direct QUIC connection.
///
/// The peer's value is also negotiated, and is therefore allowed to be more
/// conservative.  Transport probes normally prevent this timeout from being
/// reached; it remains bounded so a genuinely dead peer is eventually
/// released rather than retained forever.
pub const DIRECT_QUIC_MAX_IDLE_TIMEOUT: Duration = Duration::from_secs(60);

/// Returns the transport policy used by every direct QUIC endpoint.
///
/// Explicit transport keep-alives protect NAT bindings even when there are no
/// open application streams. They complement, rather than replace, the
/// authenticated peer heartbeats used for operational liveness reporting.
pub fn direct_quic_transport_config() -> Arc<quinn::TransportConfig> {
    let mut transport = quinn::TransportConfig::default();
    transport.keep_alive_interval(Some(DIRECT_QUIC_KEEP_ALIVE_INTERVAL));
    transport.max_idle_timeout(Some(
        DIRECT_QUIC_MAX_IDLE_TIMEOUT
            .try_into()
            .expect("the fixed direct QUIC idle timeout is representable by Quinn"),
    ));
    Arc::new(transport)
}

/// Opaque platform-backed TLS signing operation. Implementations use Android
/// Keystore or iOS Keychain/Secure Enclave and must never export private key bytes.
pub trait OpaqueTlsSigner: std::fmt::Debug + Send + Sync {
    /// Returns the TLS schemes the platform key can sign.
    fn supported_schemes(&self) -> Vec<rustls::SignatureScheme>;
    /// Signs the TLS handshake message with the requested scheme.
    fn sign(&self, scheme: rustls::SignatureScheme, message: &[u8]) -> Result<Vec<u8>, RelayError>;
}

/// Creates a Rustls signing key backed by an opaque platform signer.
pub fn opaque_tls_signing_key(
    signer: Arc<dyn OpaqueTlsSigner>,
) -> Arc<dyn rustls::sign::SigningKey> {
    Arc::new(PlatformSigningKey { signer })
}

/// Creates a QUIC client endpoint using a certificate chain and an opaque
/// platform-backed private key.
///
/// `agent_trust_anchors_der` contains only the deployment-approved agent CA
/// certificates. The platform key is invoked through [`OpaqueTlsSigner`] and
/// is never represented as exportable Rust key material.
pub fn relay_client_endpoint(
    bind_address: SocketAddr,
    certificate_chain_der: Vec<Vec<u8>>,
    agent_trust_anchors_der: Vec<Vec<u8>>,
    signer: Arc<dyn OpaqueTlsSigner>,
) -> Result<quinn::Endpoint, RelayError> {
    let endpoint = quinn::Endpoint::client(bind_address).map_err(|_| {
        RelayError::new(
            RelayErrorCode::ClientUnavailable,
            "could not bind direct QUIC client endpoint",
        )
    })?;
    configure_relay_client_endpoint(
        endpoint,
        certificate_chain_der,
        agent_trust_anchors_der,
        signer,
    )
}

/// Creates a QUIC client endpoint for an ingress agent which dials a selected
/// relay listener.
///
/// Unlike [`relay_client_endpoint`], this accepts conventional certificate
/// and private-key material owned by a desktop or container agent. Mobile
/// hosts should continue to use the opaque-key API above. `relay_trust_anchors`
/// are the CA certificates that issue relay listener certificates.
pub fn agent_client_endpoint(
    bind_address: SocketAddr,
    certificate_chain: Vec<rustls_pki_types::CertificateDer<'static>>,
    private_key: rustls_pki_types::PrivateKeyDer<'static>,
    relay_trust_anchors: Vec<rustls_pki_types::CertificateDer<'static>>,
) -> Result<quinn::Endpoint, RelayError> {
    let endpoint = quinn::Endpoint::client(bind_address).map_err(|_| {
        RelayError::new(
            RelayErrorCode::ClientUnavailable,
            "could not bind direct agent QUIC client endpoint",
        )
    })?;
    configure_agent_client_endpoint(
        endpoint,
        certificate_chain,
        private_key,
        relay_trust_anchors,
    )
}

/// Creates an ingress-agent QUIC client endpoint over an allocated TURN
/// socket. The caller retains the allocation for the endpoint lifetime.
pub fn agent_client_endpoint_with_socket(
    socket: Arc<dyn quinn::AsyncUdpSocket>,
    certificate_chain: Vec<rustls_pki_types::CertificateDer<'static>>,
    private_key: rustls_pki_types::PrivateKeyDer<'static>,
    relay_trust_anchors: Vec<rustls_pki_types::CertificateDer<'static>>,
) -> Result<quinn::Endpoint, RelayError> {
    let endpoint = quinn::Endpoint::new_with_abstract_socket(
        quinn::EndpointConfig::default(),
        None,
        socket,
        Arc::new(quinn::TokioRuntime),
    )
    .map_err(|_| {
        RelayError::new(
            RelayErrorCode::ClientUnavailable,
            "could not create TURN-backed direct agent QUIC endpoint",
        )
    })?;
    configure_agent_client_endpoint(
        endpoint,
        certificate_chain,
        private_key,
        relay_trust_anchors,
    )
}

fn configure_agent_client_endpoint(
    mut endpoint: quinn::Endpoint,
    certificate_chain: Vec<rustls_pki_types::CertificateDer<'static>>,
    private_key: rustls_pki_types::PrivateKeyDer<'static>,
    relay_trust_anchors: Vec<rustls_pki_types::CertificateDer<'static>>,
) -> Result<quinn::Endpoint, RelayError> {
    if certificate_chain.is_empty() || relay_trust_anchors.is_empty() {
        return Err(RelayError::new(
            RelayErrorCode::InvalidToken,
            "direct agent identity or relay trust anchors are missing",
        ));
    }
    let mut roots = rustls::RootCertStore::empty();
    for certificate in relay_trust_anchors {
        roots.add(certificate).map_err(|_| {
            RelayError::new(
                RelayErrorCode::InvalidToken,
                "direct relay trust anchor is invalid",
            )
        })?;
    }
    let tls = rustls::ClientConfig::builder_with_provider(
        product_os_security::quantum_tls_provider().into(),
    )
    .with_protocol_versions(&[&rustls::version::TLS13])
    .map_err(|_| {
        RelayError::new(
            RelayErrorCode::InvalidToken,
            "quantum TLS 1.3 is unavailable",
        )
    })?
    .with_root_certificates(roots)
    .with_client_auth_cert(certificate_chain, private_key)
    .map_err(|_| {
        RelayError::new(
            RelayErrorCode::InvalidToken,
            "direct agent TLS certificate/key do not match",
        )
    })?;
    let quic_tls = quinn::crypto::rustls::QuicClientConfig::try_from(tls).map_err(|_| {
        RelayError::new(
            RelayErrorCode::InvalidToken,
            "direct agent QUIC TLS configuration is invalid",
        )
    })?;
    let mut client = quinn::ClientConfig::new(Arc::new(quic_tls));
    client.transport_config(direct_quic_transport_config());
    endpoint.set_default_client_config(client);
    Ok(endpoint)
}

/// Creates a QUIC server endpoint for a mobile ingress agent.
///
/// This is the counterpart to [`relay_client_endpoint`] for the
/// agent-dials-relay role. The Android/iOS host retains its private key in
/// platform secure hardware; this function receives only its certificate
/// chain and an opaque TLS signer. `peer_trust_anchors_der` must contain the
/// deployment-authorized relay CA certificates used to authenticate
/// the connecting mobile relay.
pub fn ingress_agent_server_endpoint(
    bind_address: SocketAddr,
    certificate_chain_der: Vec<Vec<u8>>,
    peer_trust_anchors_der: Vec<Vec<u8>>,
    signer: Arc<dyn OpaqueTlsSigner>,
) -> Result<quinn::Endpoint, RelayError> {
    let server =
        ingress_agent_server_config(certificate_chain_der, peer_trust_anchors_der, signer)?;
    quinn::Endpoint::server(server, bind_address).map_err(|error| {
        RelayError::new(
            RelayErrorCode::ClientUnavailable,
            format!("could not bind direct agent QUIC listener: {error}"),
        )
    })
}

/// Creates a QUIC server endpoint over a pre-allocated TURN relay socket.
/// The caller must retain the TURN allocation for as long as this endpoint is
/// accepting connections or owns an authenticated browser-pair session.
pub fn ingress_agent_server_endpoint_with_socket(
    socket: Arc<dyn quinn::AsyncUdpSocket>,
    certificate_chain_der: Vec<Vec<u8>>,
    peer_trust_anchors_der: Vec<Vec<u8>>,
    signer: Arc<dyn OpaqueTlsSigner>,
) -> Result<quinn::Endpoint, RelayError> {
    let server =
        ingress_agent_server_config(certificate_chain_der, peer_trust_anchors_der, signer)?;
    let runtime: Arc<dyn quinn::Runtime> = Arc::new(quinn::TokioRuntime);
    quinn::Endpoint::new_with_abstract_socket(
        quinn::EndpointConfig::default(),
        Some(server),
        socket,
        runtime,
    )
    .map_err(|_| {
        RelayError::new(
            RelayErrorCode::ClientUnavailable,
            "could not create TURN-backed direct QUIC listener",
        )
    })
}

fn ingress_agent_server_config(
    certificate_chain_der: Vec<Vec<u8>>,
    peer_trust_anchors_der: Vec<Vec<u8>>,
    signer: Arc<dyn OpaqueTlsSigner>,
) -> Result<quinn::ServerConfig, RelayError> {
    if certificate_chain_der.is_empty() || peer_trust_anchors_der.is_empty() {
        return Err(RelayError::new(
            RelayErrorCode::InvalidToken,
            "direct agent identity or relay trust anchors are missing",
        ));
    }
    let certificates = certificate_chain_der
        .into_iter()
        .map(rustls_pki_types::CertificateDer::from)
        .collect();
    let mut roots = rustls::RootCertStore::empty();
    for certificate in peer_trust_anchors_der {
        roots
            .add(rustls_pki_types::CertificateDer::from(certificate))
            .map_err(|_| {
                RelayError::new(
                    RelayErrorCode::InvalidToken,
                    "direct relay trust anchor is invalid",
                )
            })?;
    }
    let verifier = rustls::server::WebPkiClientVerifier::builder(Arc::new(roots))
        .build()
        .map_err(|_| {
            RelayError::new(
                RelayErrorCode::InvalidToken,
                "direct relay client verifier is invalid",
            )
        })?;
    let certified_key =
        rustls::sign::CertifiedKey::new(certificates, opaque_tls_signing_key(signer));
    let tls = rustls::ServerConfig::builder_with_provider(
        product_os_security::quantum_tls_provider().into(),
    )
    .with_protocol_versions(&[&rustls::version::TLS13])
    .map_err(|_| {
        RelayError::new(
            RelayErrorCode::InvalidToken,
            "quantum TLS 1.3 is unavailable",
        )
    })?
    .with_client_cert_verifier(verifier)
    .with_cert_resolver(Arc::new(rustls::sign::SingleCertAndKey::from(
        certified_key,
    )));
    let quic_tls = quinn::crypto::rustls::QuicServerConfig::try_from(tls).map_err(|_| {
        RelayError::new(
            RelayErrorCode::InvalidToken,
            "direct agent QUIC TLS configuration is invalid",
        )
    })?;
    let mut server = quinn::ServerConfig::with_crypto(Arc::new(quic_tls));
    server.transport = direct_quic_transport_config();
    Ok(server)
}

/// Creates a QUIC client endpoint over a pre-allocated TURN relay socket.
///
/// The caller retains the allocation returned by
/// [`allocate_turn_quic_socket`] for the endpoint lifetime.
pub fn relay_client_endpoint_with_socket(
    socket: Arc<dyn quinn::AsyncUdpSocket>,
    certificate_chain_der: Vec<Vec<u8>>,
    agent_trust_anchors_der: Vec<Vec<u8>>,
    signer: Arc<dyn OpaqueTlsSigner>,
) -> Result<quinn::Endpoint, RelayError> {
    let runtime: Arc<dyn quinn::Runtime> = Arc::new(quinn::TokioRuntime);
    let endpoint = quinn::Endpoint::new_with_abstract_socket(
        quinn::EndpointConfig::default(),
        None,
        socket,
        runtime,
    )
    .map_err(|_| {
        RelayError::new(
            RelayErrorCode::ClientUnavailable,
            "could not create TURN-backed direct QUIC endpoint",
        )
    })?;
    configure_relay_client_endpoint(
        endpoint,
        certificate_chain_der,
        agent_trust_anchors_der,
        signer,
    )
}

fn configure_relay_client_endpoint(
    mut endpoint: quinn::Endpoint,
    certificate_chain_der: Vec<Vec<u8>>,
    agent_trust_anchors_der: Vec<Vec<u8>>,
    signer: Arc<dyn OpaqueTlsSigner>,
) -> Result<quinn::Endpoint, RelayError> {
    if certificate_chain_der.is_empty() || agent_trust_anchors_der.is_empty() {
        return Err(RelayError::new(
            RelayErrorCode::InvalidToken,
            "direct relay identity or agent trust anchors are missing",
        ));
    }
    let certificates = certificate_chain_der
        .into_iter()
        .map(rustls_pki_types::CertificateDer::from)
        .collect();
    let mut roots = rustls::RootCertStore::empty();
    for certificate in agent_trust_anchors_der {
        roots
            .add(rustls_pki_types::CertificateDer::from(certificate))
            .map_err(|_| {
                RelayError::new(
                    RelayErrorCode::InvalidToken,
                    "direct agent trust anchor is invalid",
                )
            })?;
    }
    let certified_key =
        rustls::sign::CertifiedKey::new(certificates, opaque_tls_signing_key(signer));
    let tls = rustls::ClientConfig::builder_with_provider(
        product_os_security::quantum_tls_provider().into(),
    )
    .with_protocol_versions(&[&rustls::version::TLS13])
    .map_err(|_| {
        RelayError::new(
            RelayErrorCode::InvalidToken,
            "quantum TLS 1.3 is unavailable",
        )
    })?
    .with_root_certificates(roots)
    .with_client_cert_resolver(Arc::new(rustls::sign::SingleCertAndKey::from(
        certified_key,
    )));
    let quic_tls = quinn::crypto::rustls::QuicClientConfig::try_from(tls).map_err(|_| {
        RelayError::new(
            RelayErrorCode::InvalidToken,
            "direct QUIC TLS configuration is invalid",
        )
    })?;
    let mut client = quinn::ClientConfig::new(Arc::new(quic_tls));
    client.transport_config(direct_quic_transport_config());
    endpoint.set_default_client_config(client);
    Ok(endpoint)
}

/// Short-lived credentials and address for a UDP TURN allocation.
///
/// The credentials are issued by the relay gateway for one direct assignment.
/// TURN only forwards encrypted QUIC packets; it never terminates the direct
/// tunnel's mTLS identity or sees its relay payload.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TurnRelayConfiguration {
    /// Public UDP endpoint of the deployment-operated TURN service.
    pub server: SocketAddr,
    /// Assignment-bound TURN REST username.
    pub username: String,
    /// HMAC-derived TURN REST password.
    pub password: String,
    /// TURN realm configured by the deployment.
    pub realm: String,
}

impl TurnRelayConfiguration {
    /// Rejects malformed or empty relay credentials before attempting a network allocation.
    pub fn validate(&self) -> Result<(), RelayError> {
        if self.server.port() == 0
            || self.username.is_empty()
            || self.password.is_empty()
            || self.realm.is_empty()
            || self.username.len() > 512
            || self.password.len() > 1024
            || self.realm.len() > 255
        {
            return Err(RelayError::new(
                RelayErrorCode::InvalidToken,
                "TURN relay configuration is invalid",
            ));
        }
        Ok(())
    }
}

/// Keeps a TURN allocation and its QUIC-facing socket alive.
///
/// An allocation must be retained for at least as long as the [`quinn::Endpoint`]
/// constructed from [`Self::socket`]. Dropping it stops the forwarding driver.
pub struct TurnQuicAllocation {
    socket: Arc<dyn quinn::AsyncUdpSocket>,
    relay_address: SocketAddr,
    control: mpsc::Sender<TurnControlCommand>,
    _driver: tokio::task::JoinHandle<()>,
}

impl std::fmt::Debug for TurnQuicAllocation {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("TurnQuicAllocation")
            .finish_non_exhaustive()
    }
}

impl TurnQuicAllocation {
    /// Returns the QUIC-compatible socket backed by the allocation.
    pub fn socket(&self) -> Arc<dyn quinn::AsyncUdpSocket> {
        self.socket.clone()
    }

    /// Returns the public TURN relay address to advertise to the remote peer.
    pub fn relay_address(&self) -> SocketAddr {
        self.relay_address
    }

    /// Installs the directional TURN permission required to receive encrypted
    /// QUIC packets from a peer allocation before its first handshake flight.
    ///
    /// The caller supplies an already gateway-authorized relay endpoint. TURN
    /// permissions are IP-scoped by RFC 8656; the direct mTLS grant remains the
    /// authentication and authorization boundary for the peer itself.
    pub async fn authorize_peer(&self, peer: SocketAddr) -> Result<(), RelayError> {
        let (acknowledgement_sender, acknowledgement_receiver) = oneshot::channel();
        self.control
            .send(TurnControlCommand::AuthorizePeer {
                peer,
                acknowledgement: acknowledgement_sender,
            })
            .await
            .map_err(|_| {
                RelayError::new(
                    RelayErrorCode::ClientUnavailable,
                    "TURN allocation driver is unavailable",
                )
            })?;
        tokio::time::timeout(Duration::from_secs(5), acknowledgement_receiver)
            .await
            .map_err(|_| {
                RelayError::new(
                    RelayErrorCode::ClientUnavailable,
                    "TURN peer permission timed out",
                )
            })?
            .map_err(|_| {
                RelayError::new(
                    RelayErrorCode::ClientUnavailable,
                    "TURN allocation driver stopped before peer permission completed",
                )
            })?
    }
}

impl Drop for TurnQuicAllocation {
    fn drop(&mut self) {
        self._driver.abort();
    }
}

/// Allocates a UDP TURN relay and adapts it to Quinn's socket abstraction.
///
/// The returned socket preserves datagram boundaries. Quinn's endpoint may use
/// it exactly as it would a kernel UDP socket, while TURN creates permissions
/// and channels to the supplied peer addresses on demand.
pub async fn allocate_turn_quic_socket(
    configuration: TurnRelayConfiguration,
) -> Result<TurnQuicAllocation, RelayError> {
    configuration.validate()?;
    let bind_address = match configuration.server.ip() {
        IpAddr::V4(_) => SocketAddr::new(IpAddr::V4(Ipv4Addr::UNSPECIFIED), 0),
        IpAddr::V6(_) => SocketAddr::new(IpAddr::V6(Ipv6Addr::UNSPECIFIED), 0),
    };
    let base_socket = UdpSocket::bind(bind_address).await.map_err(|_| {
        RelayError::new(
            RelayErrorCode::ClientUnavailable,
            "could not bind UDP socket for TURN allocation",
        )
    })?;
    let (inbound_sender, inbound_receiver) = mpsc::channel::<TurnInboundDatagram>(256);
    let (outbound_sender, outbound_receiver) = mpsc::channel::<TurnOutboundDatagram>(256);
    let (control_sender, control_receiver) = mpsc::channel::<TurnControlCommand>(32);
    let (allocation_sender, allocation_receiver) = oneshot::channel();
    let driver = tokio::spawn(run_turn_udp_client(
        base_socket,
        configuration.server,
        configuration.username,
        configuration.password,
        inbound_sender,
        outbound_receiver,
        control_receiver,
        allocation_sender,
    ));
    let relay_address =
        match tokio::time::timeout(Duration::from_secs(10), allocation_receiver).await {
            Ok(Ok(address)) => address,
            Ok(Err(_)) => {
                driver.abort();
                return Err(RelayError::new(
                    RelayErrorCode::ClientUnavailable,
                    "TURN allocation worker stopped",
                ));
            }
            Err(_) => {
                driver.abort();
                return Err(RelayError::new(
                    RelayErrorCode::ClientUnavailable,
                    "TURN allocation timed out",
                ));
            }
        };
    let socket: Arc<dyn quinn::AsyncUdpSocket> = Arc::new(TurnQuicSocket {
        local_address: relay_address,
        inbound: Mutex::new(inbound_receiver),
        outbound: outbound_sender,
    });
    Ok(TurnQuicAllocation {
        socket,
        relay_address,
        control: control_sender,
        _driver: driver,
    })
}

#[allow(clippy::too_many_arguments)]
async fn run_turn_udp_client(
    socket: UdpSocket,
    server: SocketAddr,
    username: String,
    password: String,
    inbound_sender: mpsc::Sender<TurnInboundDatagram>,
    mut outbound_receiver: mpsc::Receiver<TurnOutboundDatagram>,
    mut control_receiver: mpsc::Receiver<TurnControlCommand>,
    allocation_sender: oneshot::Sender<SocketAddr>,
) {
    let local_address = match socket.local_addr() {
        Ok(address) => address,
        Err(_) => return,
    };
    let mut client = TurnClientUdp::allocate(
        local_address,
        server,
        TurnConfig::new(TurnCredentials::new(&username, &password)),
    );
    let started = Instant::now();
    let mut allocation_sender = Some(allocation_sender);
    let mut pending = HashMap::<IpAddr, Vec<TurnOutboundDatagram>>::new();
    let mut permission_waiters =
        HashMap::<IpAddr, Vec<oneshot::Sender<Result<(), RelayError>>>>::new();
    let mut buffer = vec![0_u8; u16::MAX as usize];
    let mut timer = tokio::time::interval(Duration::from_millis(20));
    loop {
        flush_turn_transmits(&mut client, &socket, turn_now(started)).await;
        while let Some(event) = client.poll_event() {
            if turn_debug_enabled() {
                eprintln!("[direct-turn] event: {event:?}");
            }
            match event {
                TurnEvent::AllocationCreated(TransportType::Udp, address) => {
                    if let Some(sender) = allocation_sender.take() {
                        let _ = sender.send(address);
                    }
                }
                TurnEvent::PermissionCreated(TransportType::Udp, peer_ip) => {
                    for datagram in pending.remove(&peer_ip).unwrap_or_default() {
                        send_turn_datagram(&mut client, &socket, datagram, started).await;
                    }
                    for acknowledgement in permission_waiters.remove(&peer_ip).unwrap_or_default() {
                        let _ = acknowledgement.send(Ok(()));
                    }
                }
                TurnEvent::PermissionCreateFailed(_, peer_ip) => {
                    pending.remove(&peer_ip);
                    for acknowledgement in permission_waiters.remove(&peer_ip).unwrap_or_default() {
                        let _ = acknowledgement.send(Err(RelayError::new(
                            RelayErrorCode::ClientUnavailable,
                            "TURN server rejected peer permission",
                        )));
                    }
                }
                _ => {}
            }
        }
        tokio::select! {
            _ = timer.tick() => { let _ = client.poll(turn_now(started)); }
            received = socket.recv_from(&mut buffer) => match received {
                Ok((length, source)) => {
                    let received = TurnTransmit::new(buffer[..length].to_vec(), TransportType::Udp, source, local_address);
                    if let TurnRecvRet::PeerData(peer) = client.recv(received, turn_now(started)) {
                        if turn_debug_enabled() { eprintln!("[direct-turn] received {} bytes from {}", peer.data().len(), peer.peer); }
                        if inbound_sender.send(TurnInboundDatagram { bytes: peer.data().to_vec(), source: peer.peer }).await.is_err() { return; }
                    }
                }
                Err(_) => return,
            },
            outbound = outbound_receiver.recv() => match outbound {
                Some(datagram) if client.have_permission(TransportType::Udp, datagram.destination.ip()) => {
                    send_turn_datagram(&mut client, &socket, datagram, started).await;
                }
                Some(datagram) => {
                    let peer_ip = datagram.destination.ip();
                    pending.entry(peer_ip).or_default().push(datagram);
                    if let Err(error) = client.create_permission(
                        TransportType::Udp,
                        peer_ip,
                        turn_now(started),
                    ) {
                        eprintln!("[direct-turn] permission request for {peer_ip} failed: {error}");
                    }
                }
                None => return,
            },
            control = control_receiver.recv() => match control {
                Some(TurnControlCommand::AuthorizePeer { peer, acknowledgement }) if client.have_permission(TransportType::Udp, peer.ip()) => {
                    let _ = acknowledgement.send(Ok(()));
                }
                Some(TurnControlCommand::AuthorizePeer { peer, acknowledgement }) => {
                    let peer_ip = peer.ip();
                    permission_waiters.entry(peer_ip).or_default().push(acknowledgement);
                    if let Err(error) = client.create_permission(TransportType::Udp, peer_ip, turn_now(started)) {
                        if !matches!(error, turn_client_proto::udp::CreatePermissionError::AlreadyExists) {
                            if let Some(waiters) = permission_waiters.remove(&peer_ip) {
                                for acknowledgement in waiters {
                                    let _ = acknowledgement.send(Err(RelayError::new(
                                        RelayErrorCode::ClientUnavailable,
                                        "could not start TURN peer permission",
                                    )));
                                }
                            }
                        }
                    }
                }
                None => return,
            },
        }
    }
}

async fn send_turn_datagram(
    client: &mut TurnClientUdp,
    socket: &UdpSocket,
    datagram: TurnOutboundDatagram,
    started: Instant,
) {
    if turn_debug_enabled() {
        eprintln!(
            "[direct-turn] sending {} bytes to {}",
            datagram.bytes.len(),
            datagram.destination
        );
    }
    if let Ok(Some(transmit)) = client.send_to(
        TransportType::Udp,
        datagram.destination,
        datagram.bytes,
        turn_now(started),
    ) {
        let transmit = transmit.build();
        let _ = socket.send_to(&transmit.data, transmit.to).await;
    }
}

async fn flush_turn_transmits(client: &mut TurnClientUdp, socket: &UdpSocket, now: TurnInstant) {
    while let Some(transmit) = client.poll_transmit(now) {
        let _ = socket.send_to(transmit.data.as_ref(), transmit.to).await;
    }
}

fn turn_now(started: Instant) -> TurnInstant {
    TurnInstant::from_nanos(started.elapsed().as_nanos().min(i64::MAX as u128) as i64)
}

/// Enables bounded local diagnostics for TURN allocation data flow.
fn turn_debug_enabled() -> bool {
    std::env::var("RELAY_DIRECT_TURN_DEBUG")
        .is_ok_and(|value| value == "1" || value.eq_ignore_ascii_case("true"))
}

#[derive(Debug)]
struct TurnInboundDatagram {
    bytes: Vec<u8>,
    source: SocketAddr,
}

#[derive(Debug)]
struct TurnOutboundDatagram {
    bytes: Vec<u8>,
    destination: SocketAddr,
}

#[derive(Debug)]
enum TurnControlCommand {
    AuthorizePeer {
        peer: SocketAddr,
        acknowledgement: oneshot::Sender<Result<(), RelayError>>,
    },
}

#[derive(Debug)]
struct TurnQuicSocket {
    local_address: SocketAddr,
    inbound: Mutex<mpsc::Receiver<TurnInboundDatagram>>,
    outbound: mpsc::Sender<TurnOutboundDatagram>,
}

impl quinn::AsyncUdpSocket for TurnQuicSocket {
    fn create_io_poller(self: Arc<Self>) -> Pin<Box<dyn quinn::UdpPoller>> {
        Box::pin(TurnWritablePoller)
    }

    fn try_send(&self, transmit: &quinn::udp::Transmit<'_>) -> io::Result<()> {
        let segments = transmit
            .segment_size
            .unwrap_or(transmit.contents.len())
            .max(1);
        let count = transmit.contents.chunks(segments).len();
        // Quinn retries a complete `Transmit` after `WouldBlock`; never enqueue
        // only a prefix or that retry would duplicate QUIC packets.
        if self.outbound.capacity() < count {
            return Err(io::Error::from(io::ErrorKind::WouldBlock));
        }
        for segment in transmit.contents.chunks(segments) {
            self.outbound
                .try_send(TurnOutboundDatagram {
                    bytes: segment.to_vec(),
                    destination: transmit.destination,
                })
                .map_err(|error| match error {
                    mpsc::error::TrySendError::Full(_) => {
                        io::Error::from(io::ErrorKind::WouldBlock)
                    }
                    mpsc::error::TrySendError::Closed(_) => {
                        io::Error::from(io::ErrorKind::BrokenPipe)
                    }
                })?;
        }
        Ok(())
    }

    fn poll_recv(
        &self,
        context: &mut Context<'_>,
        buffers: &mut [IoSliceMut<'_>],
        metadata: &mut [quinn::udp::RecvMeta],
    ) -> Poll<io::Result<usize>> {
        if buffers.is_empty() || metadata.is_empty() {
            return Poll::Ready(Ok(0));
        }
        let mut inbound = self
            .inbound
            .lock()
            .map_err(|_| io::Error::other("TURN inbound queue unavailable"))?;
        match Pin::new(&mut *inbound).poll_recv(context) {
            Poll::Pending => Poll::Pending,
            Poll::Ready(Some(datagram)) => {
                if buffers[0].len() < datagram.bytes.len() {
                    return Poll::Ready(Err(io::Error::new(
                        io::ErrorKind::InvalidInput,
                        "QUIC receive buffer is smaller than TURN datagram",
                    )));
                }
                buffers[0][..datagram.bytes.len()].copy_from_slice(&datagram.bytes);
                metadata[0] = quinn::udp::RecvMeta {
                    addr: datagram.source,
                    len: datagram.bytes.len(),
                    stride: datagram.bytes.len(),
                    ecn: None,
                    dst_ip: None,
                };
                Poll::Ready(Ok(1))
            }
            Poll::Ready(None) => {
                Poll::Ready(Err(io::Error::from(io::ErrorKind::ConnectionAborted)))
            }
        }
    }

    fn local_addr(&self) -> io::Result<SocketAddr> {
        Ok(self.local_address)
    }

    fn may_fragment(&self) -> bool {
        true
    }
}

#[derive(Debug)]
struct TurnWritablePoller;

impl quinn::UdpPoller for TurnWritablePoller {
    fn poll_writable(self: Pin<&mut Self>, _context: &mut Context<'_>) -> Poll<io::Result<()>> {
        Poll::Ready(Ok(()))
    }
}

#[derive(Debug)]
struct PlatformSigningKey {
    signer: Arc<dyn OpaqueTlsSigner>,
}

impl rustls::sign::SigningKey for PlatformSigningKey {
    fn choose_scheme(
        &self,
        offered: &[rustls::SignatureScheme],
    ) -> Option<Box<dyn rustls::sign::Signer>> {
        self.signer
            .supported_schemes()
            .into_iter()
            .find(|scheme| {
                *scheme == rustls::SignatureScheme::ML_DSA_65 && offered.contains(scheme)
            })
            .map(|scheme| {
                Box::new(PlatformSigner {
                    signer: self.signer.clone(),
                    scheme,
                }) as Box<dyn rustls::sign::Signer>
            })
    }
    fn algorithm(&self) -> rustls::SignatureAlgorithm {
        // rustls currently exposes ML-DSA as SignatureScheme but has no
        // corresponding SignatureAlgorithm discriminator.
        rustls::SignatureAlgorithm::Unknown(0)
    }
}

#[derive(Debug)]
struct PlatformSigner {
    signer: Arc<dyn OpaqueTlsSigner>,
    scheme: rustls::SignatureScheme,
}

impl rustls::sign::Signer for PlatformSigner {
    fn sign(&self, message: &[u8]) -> Result<Vec<u8>, rustls::Error> {
        self.signer
            .sign(self.scheme, message)
            .map_err(|_| rustls::Error::General("platform TLS signing failed".into()))
    }
    fn scheme(&self) -> rustls::SignatureScheme {
        self.scheme
    }
}

fn peer_spki_fingerprint(connection: &quinn::Connection) -> Result<String, RelayError> {
    let identity = connection.peer_identity().ok_or_else(|| {
        RelayError::new(
            RelayErrorCode::Unauthorized,
            "direct peer did not present a certificate",
        )
    })?;
    let certificates = identity
        .downcast_ref::<Vec<rustls_pki_types::CertificateDer<'static>>>()
        .ok_or_else(|| {
            RelayError::new(
                RelayErrorCode::Unauthorized,
                "direct peer certificate identity is unavailable",
            )
        })?;
    let certificate = certificates.first().ok_or_else(|| {
        RelayError::new(
            RelayErrorCode::Unauthorized,
            "direct peer certificate chain is empty",
        )
    })?;
    spki_fingerprint(certificate.as_ref())
}

fn spki_fingerprint(certificate: &[u8]) -> Result<String, RelayError> {
    let (_, parsed) = x509_parser::parse_x509_certificate(certificate).map_err(|_| {
        RelayError::new(
            RelayErrorCode::Unauthorized,
            "direct peer certificate is invalid",
        )
    })?;
    let digest = Sha256::digest(parsed.tbs_certificate.subject_pki.raw);
    Ok(digest.iter().map(|byte| format!("{byte:02x}")).collect())
}

#[cfg(test)]
mod tests {
    use super::{
        accept_browser_agent_pair, accept_peer, allocate_turn_quic_socket,
        bridge_browser_agent_tcp, bridge_browser_egress_tcp_with_progress,
        claim_monotonic_udp_received_sequence, claim_next_udp_sent_sequence,
        connect_browser_agent_pair, connect_peer, is_public_unicast, normalize_browser_host,
        opaque_tls_signing_key, spki_fingerprint, BrowserAgentPairingGrantVerifier,
        BrowserControlMessage, DirectGrantValidation, DirectOperation, DirectPeerIdentity,
        DirectSessionGrant, DirectSessionGrantVerifier, OpaqueTlsSigner, TurnRelayConfiguration,
    };
    use product_os_relay::direct::{
        BrowserAgentPairingGrant, BrowserEgressPolicy, BrowserPairStreamClass,
        BrowserPairingGrantValidation, DirectDialRole, DirectPeerRole, PeerTransportKind,
    };
    use product_os_relay::registry::RelayScope;
    use product_os_relay::{RelayError, RelayErrorCode};
    use rcgen::{
        BasicConstraints, CertificateParams, ExtendedKeyUsagePurpose, IsCa, Issuer, KeyPair,
        KeyUsagePurpose,
    };
    use rustls::SignatureScheme;
    use std::collections::HashMap;
    use std::future::poll_fn;
    use std::io::IoSliceMut;
    use std::net::SocketAddr;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::{Arc, Mutex};
    use std::time::{SystemTime, UNIX_EPOCH};

    #[derive(Debug)]
    struct TestOpaqueSigner;

    #[derive(Clone)]
    struct StaticGrantVerifier(DirectSessionGrant);

    impl DirectSessionGrantVerifier for StaticGrantVerifier {
        fn verify(&self, encoded_grant: &str) -> Result<DirectSessionGrant, RelayError> {
            (encoded_grant == "test-grant")
                .then(|| self.0.clone())
                .ok_or_else(|| RelayError::new(RelayErrorCode::InvalidToken, "test grant rejected"))
        }
    }

    #[derive(Clone)]
    struct StaticBrowserPairingGrantVerifier(BrowserAgentPairingGrant);

    impl BrowserAgentPairingGrantVerifier for StaticBrowserPairingGrantVerifier {
        fn verify(&self, encoded_grant: &str) -> Result<BrowserAgentPairingGrant, RelayError> {
            (encoded_grant == "browser-pair-grant")
                .then(|| self.0.clone())
                .ok_or_else(|| RelayError::new(RelayErrorCode::InvalidToken, "test grant rejected"))
        }
    }

    impl OpaqueTlsSigner for TestOpaqueSigner {
        fn supported_schemes(&self) -> Vec<SignatureScheme> {
            vec![SignatureScheme::ML_DSA_65]
        }
        fn sign(&self, scheme: SignatureScheme, message: &[u8]) -> Result<Vec<u8>, RelayError> {
            (scheme == SignatureScheme::ML_DSA_65)
                .then(|| message.to_vec())
                .ok_or_else(|| {
                    RelayError::new(RelayErrorCode::CapabilityDenied, "unsupported test scheme")
                })
        }
    }

    #[test]
    fn malformed_peer_certificate_cannot_produce_an_identity_fingerprint() {
        let error =
            spki_fingerprint(b"not a DER certificate").expect_err("malformed DER must fail");
        assert_eq!(error.code, RelayErrorCode::Unauthorized);
    }

    #[test]
    fn browser_egress_rejects_private_reserved_and_literal_destinations() {
        for blocked in [
            "127.0.0.1".parse().unwrap(),
            "10.0.0.1".parse().unwrap(),
            "100.64.0.1".parse().unwrap(),
            "169.254.169.254".parse().unwrap(),
            "192.0.2.1".parse().unwrap(),
            "198.18.0.1".parse().unwrap(),
            "::1".parse().unwrap(),
            "fe80::1".parse().unwrap(),
            "fc00::1".parse().unwrap(),
            "2001:db8::1".parse().unwrap(),
        ] {
            assert!(!is_public_unicast(blocked), "{blocked} must be blocked");
        }
        for allowed in [
            "8.8.8.8".parse().unwrap(),
            "2606:4700:4700::1111".parse().unwrap(),
        ] {
            assert!(is_public_unicast(allowed), "{allowed} should be routable");
        }
        assert_eq!(
            normalize_browser_host("ChatGPT.COM.").unwrap(),
            "chatgpt.com"
        );
        assert!(normalize_browser_host("127.0.0.1").is_err());
        assert!(normalize_browser_host("*.example.com").is_err());
    }

    #[tokio::test]
    async fn persistent_browser_pair_authenticates_and_carries_typed_control() {
        let _ = product_os_security::install_quantum_tls_provider();
        let ca_key = KeyPair::generate_for(&rcgen::PKCS_ML_DSA_65).expect("CA key");
        let mut ca_params = CertificateParams::new(Vec::<String>::new()).expect("CA params");
        ca_params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
        ca_params.key_usages = vec![
            KeyUsagePurpose::KeyCertSign,
            KeyUsagePurpose::DigitalSignature,
        ];
        let ca = ca_params.self_signed(&ca_key).expect("CA certificate");
        let issuer = Issuer::from_params(&ca_params, &ca_key);
        let ca_certificate = rustls_pki_types::CertificateDer::from(ca.der().to_vec());
        let agent_key = KeyPair::generate_for(&rcgen::PKCS_ML_DSA_65).expect("agent key");
        let mut agent_params =
            CertificateParams::new(vec!["agent.test".into()]).expect("agent params");
        agent_params.extended_key_usages = vec![
            ExtendedKeyUsagePurpose::ServerAuth,
            ExtendedKeyUsagePurpose::ClientAuth,
        ];
        let agent = agent_params
            .signed_by(&agent_key, &issuer)
            .expect("agent certificate");
        let relay_key = KeyPair::generate_for(&rcgen::PKCS_ML_DSA_65).expect("relay key");
        let mut relay_params =
            CertificateParams::new(vec!["relay.test".into()]).expect("relay params");
        relay_params.extended_key_usages = vec![
            ExtendedKeyUsagePurpose::ServerAuth,
            ExtendedKeyUsagePurpose::ClientAuth,
        ];
        let relay = relay_params
            .signed_by(&relay_key, &issuer)
            .expect("relay certificate");
        let agent_certificate = rustls_pki_types::CertificateDer::from(agent.der().to_vec());
        let relay_certificate = rustls_pki_types::CertificateDer::from(relay.der().to_vec());
        let agent_identity = DirectPeerIdentity {
            peer_id: "agent-1".into(),
            public_key_fingerprint: spki_fingerprint(agent_certificate.as_ref())
                .expect("agent SPKI"),
        };
        let relay_identity = DirectPeerIdentity {
            peer_id: "relay-1".into(),
            public_key_fingerprint: spki_fingerprint(relay_certificate.as_ref())
                .expect("relay SPKI"),
        };
        let scope = RelayScope::new("tenant-1", Some("browser-test".into()));
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock")
            .as_millis() as u64;
        let grant = BrowserAgentPairingGrant {
            version: BrowserAgentPairingGrant::VERSION,
            grant_id: "grant-1".into(),
            pairing_id: "pair-1".into(),
            issuer: "gateway-1".into(),
            audience: "relay-browser-pair".into(),
            scope: scope.clone(),
            owner_id: "owner-1".into(),
            device_id: "device-1".into(),
            agent: agent_identity.clone(),
            relay: relay_identity.clone(),
            dial_role: DirectDialRole::RelayDialsAgent,
            allowed_streams: vec![
                BrowserPairStreamClass::Control,
                BrowserPairStreamClass::EgressTcp,
                BrowserPairStreamClass::EgressUdp,
            ],
            egress: BrowserEgressPolicy {
                allowed_hosts: vec!["example.com".into()],
                allow_any_public_host: false,
                allowed_ports: vec![443],
                maximum_flows: 2,
                maximum_direction_bytes: 1024 * 1024,
                maximum_pair_bytes: 4 * 1024 * 1024,
            },
            issued_at_ms: now,
            not_before_ms: now.saturating_sub(1),
            expires_at_ms: now + 60_000,
            nonce: "nonce-1".into(),
            revocation_generation: 1,
        };
        let verifier: Arc<dyn BrowserAgentPairingGrantVerifier> =
            Arc::new(StaticBrowserPairingGrantVerifier(grant));
        let mut client_roots = rustls::RootCertStore::empty();
        client_roots.add(ca_certificate.clone()).expect("root");
        let client_tls = rustls::ClientConfig::builder_with_provider(
            product_os_security::quantum_tls_provider().into(),
        )
        .with_protocol_versions(&[&rustls::version::TLS13])
        .expect("quantum TLS 1.3")
        .with_root_certificates(client_roots)
        .with_client_auth_cert(
            vec![relay_certificate.clone()],
            rustls_pki_types::PrivateKeyDer::Pkcs8(rustls_pki_types::PrivatePkcs8KeyDer::from(
                relay_key.serialize_der(),
            )),
        )
        .expect("agent client TLS");
        let mut server_roots = rustls::RootCertStore::empty();
        server_roots.add(ca_certificate.clone()).expect("root");
        let client_verifier = rustls::server::WebPkiClientVerifier::builder(Arc::new(server_roots))
            .build()
            .expect("client verifier");
        let server_tls = rustls::ServerConfig::builder_with_provider(
            product_os_security::quantum_tls_provider().into(),
        )
        .with_protocol_versions(&[&rustls::version::TLS13])
        .expect("quantum TLS 1.3")
        .with_client_cert_verifier(client_verifier)
        .with_single_cert(
            vec![agent_certificate],
            rustls_pki_types::PrivateKeyDer::Pkcs8(rustls_pki_types::PrivatePkcs8KeyDer::from(
                agent_key.serialize_der(),
            )),
        )
        .expect("relay server TLS");
        let server = quinn::ServerConfig::with_crypto(Arc::new(
            quinn::crypto::rustls::QuicServerConfig::try_from(server_tls).expect("server QUIC"),
        ));
        let server_endpoint = quinn::Endpoint::server(server, "127.0.0.1:0".parse().expect("bind"))
            .expect("endpoint");
        let mut client_endpoint =
            quinn::Endpoint::client("127.0.0.1:0".parse().expect("bind")).expect("endpoint");
        let client_quic =
            quinn::crypto::rustls::QuicClientConfig::try_from(client_tls).expect("client QUIC");
        client_endpoint.set_default_client_config(quinn::ClientConfig::new(Arc::new(client_quic)));
        let accept = async {
            let incoming = server_endpoint.accept().await.expect("incoming");
            accept_browser_agent_pair(
                incoming,
                verifier.clone(),
                BrowserPairingGrantValidation {
                    issuer: "gateway-1",
                    audience: "relay-browser-pair",
                    scope: &scope,
                    now_ms: now,
                    not_before_clock_skew_ms: 1,
                    revocation_generation: 1,
                },
                DirectPeerRole::IngressAgent,
                agent_identity,
            )
            .await
        };
        let relay_validation = BrowserPairingGrantValidation {
            issuer: "gateway-1",
            audience: "relay-browser-pair",
            scope: &scope,
            now_ms: now,
            not_before_clock_skew_ms: 1,
            revocation_generation: 1,
        };
        let connect = connect_browser_agent_pair(
            &client_endpoint,
            server_endpoint.local_addr().expect("server address"),
            "agent.test",
            "browser-pair-grant",
            verifier.as_ref(),
            &relay_validation,
            DirectPeerRole::RelayParticipant,
            &relay_identity,
        );
        let (agent_pair, relay_pair) =
            tokio::time::timeout(std::time::Duration::from_secs(5), async {
                tokio::join!(accept, connect)
            })
            .await
            .expect("pair handshake timeout");
        let agent_pair = agent_pair.expect("agent accepted pair");
        let relay_pair = relay_pair.expect("relay connected pair");
        let mut relay_control = relay_pair
            .open_control_stream("control-1")
            .await
            .expect("open control");
        let (stream_id, mut agent_control) = agent_pair
            .accept_control_stream()
            .await
            .expect("accept control");
        assert_eq!(stream_id, "control-1");
        relay_control
            .send_control_message(&BrowserControlMessage {
                kind: product_os_relay::direct::BrowserControlMessageKind::Command,
                sequence: 0,
                request_id: "request-1".into(),
                instance_id: "instance-1".into(),
                page_generation: 1,
                payload: br#"{"type":"observe"}"#.to_vec(),
            })
            .await
            .expect("send command");
        let received = agent_control
            .receive_control_message()
            .await
            .expect("receive command");
        assert_eq!(received.payload, br#"{"type":"observe"}"#);
        assert_eq!(received.sequence, 0);
        agent_control
            .send_control_message(&BrowserControlMessage {
                kind: product_os_relay::direct::BrowserControlMessageKind::Observation,
                sequence: 0,
                request_id: "request-1".into(),
                instance_id: "instance-1".into(),
                page_generation: 1,
                payload: br#"{"title":"Example"}"#.to_vec(),
            })
            .await
            .expect("send observation");
        let received = relay_control
            .receive_control_message()
            .await
            .expect("receive observation");
        assert_eq!(
            received.kind,
            product_os_relay::direct::BrowserControlMessageKind::Observation
        );
        assert_eq!(received.payload, br#"{"title":"Example"}"#);
        assert_eq!(received.sequence, 0);

        // A negotiated media stream has its own ordering and leaves control usable.
        let relay_media = relay_pair
            .open_control_stream("browser-media-test")
            .await
            .expect("open media");
        let (media_id, agent_media) = agent_pair
            .accept_control_stream()
            .await
            .expect("accept media");
        assert_eq!(media_id, "browser-media-test");
        let (_, mut relay_media) = relay_media.into_control_parts().expect("split phone media");
        let (mut agent_media, _) = agent_media.into_control_parts().expect("split agent media");
        agent_media
            .send_control_message(&BrowserControlMessage {
                kind: product_os_relay::direct::BrowserControlMessageKind::Frame,
                sequence: 0,
                request_id: "video-1".into(),
                instance_id: "instance-1".into(),
                page_generation: 1,
                payload: b"encoded-video".to_vec(),
            })
            .await
            .expect("send media");
        agent_control
            .send_control_message(&BrowserControlMessage {
                kind: product_os_relay::direct::BrowserControlMessageKind::Observation,
                sequence: 1,
                request_id: "request-2".into(),
                instance_id: "instance-1".into(),
                page_generation: 1,
                payload: b"control-still-works".to_vec(),
            })
            .await
            .expect("send independent control");
        let control = relay_control
            .receive_control_message()
            .await
            .expect("control");
        let frame = relay_media.receive_control_message().await.expect("media");
        assert_eq!(control.sequence, 1);
        assert_eq!(frame.sequence, 0);
        assert_eq!(frame.payload, b"encoded-video");

        // Optional loopback throughput and control-latency measurement. This
        // exercises the transport only, without browser capture or pacing.
        if std::env::var_os("PRODUCT_OS_BENCH_BROWSER_PAIR").is_some() {
            const FRAMES: u64 = 128;
            const FRAME_BYTES: usize = 64 * 1024;
            let started = std::time::Instant::now();
            let send_media = async {
                for sequence in 1..=FRAMES {
                    agent_media
                        .send_control_message(&BrowserControlMessage {
                            kind: product_os_relay::direct::BrowserControlMessageKind::Frame,
                            sequence,
                            request_id: "video-bench".into(),
                            instance_id: "instance-1".into(),
                            page_generation: 1,
                            payload: vec![0x5a; FRAME_BYTES],
                        })
                        .await
                        .expect("send benchmark frame");
                }
            };
            let receive_media = async {
                for _ in 0..FRAMES {
                    let frame = relay_media
                        .receive_control_message()
                        .await
                        .expect("receive benchmark frame");
                    assert_eq!(frame.payload.len(), FRAME_BYTES);
                }
            };
            let control_latency =
                async {
                    let mut samples = Vec::new();
                    for sequence in 2..22 {
                        let sent = std::time::Instant::now();
                        agent_control.send_control_message(&BrowserControlMessage {
                        kind: product_os_relay::direct::BrowserControlMessageKind::Observation,
                        sequence,
                        request_id: "control-bench".into(),
                        instance_id: "instance-1".into(),
                        page_generation: 1,
                        payload: b"ping".to_vec(),
                    }).await.expect("send benchmark control");
                        relay_control
                            .receive_control_message()
                            .await
                            .expect("receive benchmark control");
                        samples.push(sent.elapsed().as_micros());
                        tokio::task::yield_now().await;
                    }
                    samples.sort_unstable();
                    samples
                };
            let (_, _, samples) = tokio::join!(send_media, receive_media, control_latency);
            let elapsed = started.elapsed().as_secs_f64();
            eprintln!(
                "browser pair loopback: {:.2} MiB/s, control p50={} us p95={} us",
                (FRAMES as f64 * FRAME_BYTES as f64 / (1024.0 * 1024.0)) / elapsed,
                samples[9],
                samples[18]
            );
        }

        // Browser-side TCP uses an authenticated QUIC stream and a loopback
        // socket. The paired relay side alone owns the target connection.
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let target_listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("target listener");
        let target_address = target_listener.local_addr().expect("target address");
        let target_task = tokio::spawn(async move {
            let (mut target, _) = target_listener.accept().await.expect("target accept");
            let mut request = Vec::new();
            target.read_to_end(&mut request).await.expect("target read");
            target
                .write_all(b"phone-routed-response")
                .await
                .expect("target response");
            target.shutdown().await.expect("target shutdown");
            request
        });
        let proxy_listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("proxy listener");
        let proxy_address = proxy_listener.local_addr().expect("proxy address");
        let proxy_accept =
            tokio::spawn(async move { proxy_listener.accept().await.expect("proxy accept").0 });
        let mut proxy_client = tokio::net::TcpStream::connect(proxy_address)
            .await
            .expect("proxy client");
        let proxy_socket = proxy_accept.await.expect("proxy socket task");
        let (agent_open, relay_accept) =
            tokio::time::timeout(std::time::Duration::from_secs(5), async {
                tokio::join!(
                    agent_pair.open_egress_tcp("tcp-flow-1", "example.com", 443),
                    relay_pair.accept_stream(BrowserPairStreamClass::EgressTcp),
                )
            })
            .await
            .expect("TCP stream setup timeout");
        let agent_stream = agent_open.expect("open agent egress");
        let (_, mut relay_stream) = relay_accept.expect("accept relay egress");
        let mut relay_socket = tokio::net::TcpStream::connect(target_address)
            .await
            .expect("relay target socket");
        let byte_progress = Arc::new(Mutex::new(Vec::new()));
        let progress_updates = byte_progress.clone();
        let relay_bridge = tokio::spawn(async move {
            bridge_browser_egress_tcp_with_progress(
                &mut relay_stream,
                &mut relay_socket,
                1024 * 1024,
                move |agent_to_target, target_to_agent| {
                    progress_updates
                        .lock()
                        .expect("egress byte progress lock")
                        .push((agent_to_target, target_to_agent));
                },
            )
            .await
        });
        let agent_bridge = tokio::spawn(async move {
            bridge_browser_agent_tcp(agent_stream, proxy_socket, 1024 * 1024).await
        });
        proxy_client
            .write_all(b"phone-routed-request")
            .await
            .expect("proxy write");
        proxy_client.shutdown().await.expect("proxy half-close");
        let mut response = Vec::new();
        proxy_client
            .take(64)
            .read_to_end(&mut response)
            .await
            .expect("proxy response");
        assert_eq!(response, b"phone-routed-response");
        assert_eq!(
            target_task.await.expect("target task"),
            b"phone-routed-request"
        );
        assert_eq!(
            relay_bridge
                .await
                .expect("relay bridge task")
                .expect("relay bridge"),
            (
                b"phone-routed-request".len() as u64,
                b"phone-routed-response".len() as u64
            )
        );
        assert_eq!(
            byte_progress
                .lock()
                .expect("egress byte progress lock")
                .last(),
            Some(&(
                b"phone-routed-request".len() as u64,
                b"phone-routed-response".len() as u64
            ))
        );
        assert!(agent_bridge.await.expect("agent bridge task").is_ok());

        let (udp_open, udp_accept) =
            tokio::time::timeout(std::time::Duration::from_secs(5), async {
                tokio::join!(
                    relay_pair.open_egress_udp("udp-flow-1", "example.com", 443),
                    agent_pair.accept_stream(BrowserPairStreamClass::EgressUdp),
                )
            })
            .await
            .expect("UDP association setup timeout");
        let mut relay_udp = udp_open.expect("relay opened UDP association");
        let (udp_id, mut agent_udp) = udp_accept.expect("agent accepted UDP association");
        assert_eq!(udp_id, "udp-flow-1");
        relay_udp
            .send_udp_datagram(b"dns-query")
            .await
            .expect("send UDP frame");
        assert_eq!(
            agent_udp
                .receive_udp_datagram()
                .await
                .expect("receive UDP frame")
                .as_deref(),
            Some(b"dns-query".as_slice())
        );
        agent_udp
            .send_udp_datagram(b"dns-reply")
            .await
            .expect("reply UDP frame");
        assert_eq!(
            relay_udp
                .receive_udp_datagram()
                .await
                .expect("receive UDP reply")
                .as_deref(),
            Some(b"dns-reply".as_slice())
        );
        relay_pair.close();
    }

    #[test]
    fn outbound_udp_sequences_are_exactly_monotonic_per_association() {
        let sequences = Mutex::new(HashMap::new());
        claim_next_udp_sent_sequence(&sequences, "dns-a", 0).expect("first datagram");
        claim_next_udp_sent_sequence(&sequences, "dns-a", 1).expect("next datagram");
        let error = claim_next_udp_sent_sequence(&sequences, "dns-a", 3)
            .expect_err("sequence gap must be rejected locally");
        assert_eq!(error.code, RelayErrorCode::InvalidMessage);
        claim_next_udp_sent_sequence(&sequences, "dns-b", 0)
            .expect("independent association starts at zero");
    }

    #[test]
    fn browser_pair_aggregate_egress_budget_is_shared_and_bounded() {
        let bytes = AtomicU64::new(0);
        super::reserve_pair_egress_bytes(&bytes, 10, 6).expect("first flow within budget");
        super::reserve_pair_egress_bytes(&bytes, 10, 4).expect("second flow reaches budget");
        let error =
            super::reserve_pair_egress_bytes(&bytes, 10, 1).expect_err("pair budget exceeded");
        assert_eq!(error.code, RelayErrorCode::SizeLimitExceeded);
        assert_eq!(bytes.load(Ordering::Acquire), 10);
    }

    #[test]
    fn inbound_udp_sequences_reject_replay_but_tolerate_loss() {
        let sequences = Mutex::new(HashMap::new());
        claim_monotonic_udp_received_sequence(&sequences, "dns-a", 4)
            .expect("first observed datagram");
        claim_monotonic_udp_received_sequence(&sequences, "dns-a", 7)
            .expect("datagram loss must not break UDP");
        let error = claim_monotonic_udp_received_sequence(&sequences, "dns-a", 4)
            .expect_err("replayed datagram must be rejected");
        assert_eq!(error.code, RelayErrorCode::InvalidMessage);
    }

    #[test]
    fn opaque_signer_selects_only_a_mutually_supported_tls_scheme() {
        let key = opaque_tls_signing_key(Arc::new(TestOpaqueSigner));
        assert!(key.choose_scheme(&[]).is_none());
        let signer = key
            .choose_scheme(&[SignatureScheme::ML_DSA_65])
            .expect("platform scheme must be selected");
        assert_eq!(signer.scheme(), SignatureScheme::ML_DSA_65);
        assert_eq!(
            signer.sign(b"handshake").expect("opaque signature"),
            b"handshake"
        );
    }

    #[tokio::test]
    async fn mutually_authenticated_quic_carries_peer_bound_tcp_and_udp_flows() {
        let _ = product_os_security::install_quantum_tls_provider();
        for operation in [DirectOperation::Tcp, DirectOperation::Udp] {
            let dial_role = product_os_relay::direct::DirectDialRole::AgentDialsRelay;
            let ca_key = KeyPair::generate_for(&rcgen::PKCS_ML_DSA_65).expect("CA key");
            let mut ca_params = CertificateParams::new(Vec::<String>::new()).expect("CA params");
            ca_params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
            ca_params.key_usages = vec![
                KeyUsagePurpose::KeyCertSign,
                KeyUsagePurpose::DigitalSignature,
            ];
            let ca = ca_params.self_signed(&ca_key).expect("CA certificate");
            let issuer = Issuer::from_params(&ca_params, &ca_key);
            let ca_certificate = rustls_pki_types::CertificateDer::from(ca.der().to_vec());
            let agent_key = KeyPair::generate_for(&rcgen::PKCS_ML_DSA_65).expect("agent key");
            let mut agent_params =
                CertificateParams::new(vec!["agent.test".into()]).expect("agent params");
            agent_params.extended_key_usages = vec![
                ExtendedKeyUsagePurpose::ServerAuth,
                ExtendedKeyUsagePurpose::ClientAuth,
            ];
            let agent = agent_params
                .signed_by(&agent_key, &issuer)
                .expect("agent certificate");
            let device_key = KeyPair::generate_for(&rcgen::PKCS_ML_DSA_65).expect("device key");
            let mut device_params =
                CertificateParams::new(vec!["device.test".into()]).expect("device params");
            device_params.extended_key_usages = vec![
                ExtendedKeyUsagePurpose::ServerAuth,
                ExtendedKeyUsagePurpose::ClientAuth,
            ];
            let device = device_params
                .signed_by(&device_key, &issuer)
                .expect("device certificate");
            let agent_certificate = rustls_pki_types::CertificateDer::from(agent.der().to_vec());
            let device_certificate = rustls_pki_types::CertificateDer::from(device.der().to_vec());
            let agent_identity = DirectPeerIdentity {
                peer_id: "agent-1".into(),
                public_key_fingerprint: spki_fingerprint(agent_certificate.as_ref())
                    .expect("agent SPKI"),
            };
            let device_identity = DirectPeerIdentity {
                peer_id: "device-1".into(),
                public_key_fingerprint: spki_fingerprint(device_certificate.as_ref())
                    .expect("device SPKI"),
            };
            let now = AtomicU64::new(1_000);
            let scope = RelayScope::new("tenant-1", Some("run-1".into()));
            let grant = DirectSessionGrant {
                version: DirectSessionGrant::VERSION,
                grant_id: "grant-1".into(),
                assignment_id: "assignment-1".into(),
                issuer: "gateway-1".into(),
                audience: "relay-direct".into(),
                scope: scope.clone(),
                agent: agent_identity.clone(),
                relay: device_identity.clone(),
                dial_role,
                transport: PeerTransportKind::DirectQuic,
                operation,
                egress_label: "egress-1".into(),
                target: "target.test:443".into(),
                source_application_id: None,
                maximum_flows: 1,
                maximum_direction_bytes: 1_048_576,
                issued_at_ms: now.load(Ordering::Relaxed),
                not_before_ms: now.load(Ordering::Relaxed),
                expires_at_ms: now.load(Ordering::Relaxed) + 60_000,
                nonce: "nonce-1".into(),
                revocation_generation: 3,
            };
            let verifier: Arc<dyn DirectSessionGrantVerifier> =
                Arc::new(StaticGrantVerifier(grant.clone()));
            let mut client_roots = rustls::RootCertStore::empty();
            client_roots
                .add(ca_certificate.clone())
                .expect("gateway peer CA");
            let (
                server_certificate,
                server_key,
                client_certificate,
                client_key,
                server_identity,
                client_identity,
                server_name,
                server_role,
                client_role,
            ) = (
                device_certificate,
                device_key,
                agent_certificate,
                agent_key,
                device_identity.clone(),
                agent_identity.clone(),
                "device.test",
                DirectPeerRole::RelayParticipant,
                DirectPeerRole::IngressAgent,
            );
            let client_tls = rustls::ClientConfig::builder_with_provider(
                product_os_security::quantum_tls_provider().into(),
            )
            .with_protocol_versions(&[&rustls::version::TLS13])
            .expect("quantum TLS 1.3")
            .with_root_certificates(client_roots)
            .with_client_auth_cert(
                vec![client_certificate],
                rustls_pki_types::PrivateKeyDer::Pkcs8(rustls_pki_types::PrivatePkcs8KeyDer::from(
                    client_key.serialize_der(),
                )),
            )
            .expect("device client config");
            let mut server_roots = rustls::RootCertStore::empty();
            server_roots.add(ca_certificate).expect("gateway peer CA");
            let client_verifier =
                rustls::server::WebPkiClientVerifier::builder(Arc::new(server_roots))
                    .build()
                    .expect("client verifier");
            let server_tls = rustls::ServerConfig::builder_with_provider(
                product_os_security::quantum_tls_provider().into(),
            )
            .with_protocol_versions(&[&rustls::version::TLS13])
            .expect("quantum TLS 1.3")
            .with_client_cert_verifier(client_verifier)
            .with_single_cert(
                vec![server_certificate],
                rustls_pki_types::PrivateKeyDer::Pkcs8(rustls_pki_types::PrivatePkcs8KeyDer::from(
                    server_key.serialize_der(),
                )),
            )
            .expect("agent server config");
            let server = quinn::ServerConfig::with_crypto(Arc::new(
                quinn::crypto::rustls::QuicServerConfig::try_from(server_tls)
                    .expect("server QUIC config"),
            ));
            let server_endpoint =
                quinn::Endpoint::server(server, "127.0.0.1:0".parse().expect("peer bind"))
                    .expect("peer endpoint");
            let mut client_endpoint =
                quinn::Endpoint::client("127.0.0.1:0".parse().expect("peer bind"))
                    .expect("peer endpoint");
            let client_quic = quinn::crypto::rustls::QuicClientConfig::try_from(client_tls)
                .expect("client QUIC config");
            client_endpoint
                .set_default_client_config(quinn::ClientConfig::new(Arc::new(client_quic)));
            let validation = DirectGrantValidation {
                issuer: "gateway-1",
                audience: "relay-direct",
                scope: &scope,
                transport: PeerTransportKind::DirectQuic,
                now_ms: now.load(Ordering::Relaxed),
                not_before_clock_skew_ms: 0,
                revocation_generation: 3,
            };
            let accept = async {
                let incoming = server_endpoint
                    .accept()
                    .await
                    .expect("incoming direct peer");
                accept_peer(
                    incoming,
                    verifier.clone(),
                    validation.clone(),
                    server_role,
                    server_identity,
                )
                .await
            };
            let connect = connect_peer(
                &client_endpoint,
                server_endpoint.local_addr().expect("peer address"),
                server_name,
                "test-grant",
                verifier.as_ref(),
                &validation,
                client_role,
                &client_identity,
            );
            let (agent_tunnel, device_tunnel) =
                tokio::time::timeout(std::time::Duration::from_secs(5), async {
                    tokio::join!(accept, connect)
                })
                .await
                .expect("mutual TLS direct handshake timeout");
            let agent_tunnel = agent_tunnel.expect("agent direct tunnel");
            let device_tunnel = device_tunnel.expect("device direct tunnel");
            // Direct grants are checked at mutually authenticated admission.
            // Advancing the validation clock after that handshake proves an
            // established tunnel remains usable past the short setup window;
            // it must not be treated as a periodic application-flow lease.
            now.store(grant.expires_at_ms.saturating_add(1), Ordering::Relaxed);
            match operation {
                DirectOperation::Tcp => {
                    let (flow, accepted) =
                        tokio::time::timeout(std::time::Duration::from_secs(5), async {
                            tokio::join!(
                                agent_tunnel.open_tcp("flow-1"),
                                device_tunnel.accept_tcp()
                            )
                        })
                        .await
                        .expect("direct TCP flow negotiation timeout");
                    let mut flow = flow.expect("open direct TCP flow");
                    let (_id, mut accepted) = accepted.expect("accept direct TCP flow");
                    // Exercise a transfer larger than the bridge buffer, then
                    // retain the opposite direction after the agent half-closes.
                    // Running each side concurrently also makes QUIC flow
                    // control/backpressure part of the proof rather than
                    // relying on a single buffered write.
                    let payload = vec![0x5a; 192 * 1024];
                    let (agent, device) =
                        tokio::time::timeout(std::time::Duration::from_secs(5), async {
                            tokio::join!(
                                async {
                                    flow.write(&payload).await.expect("write direct flow");
                                    flow.shutdown_write().expect("agent half-close");
                                    let reply = flow.read(64).await.expect("read after half-close");
                                    assert_eq!(reply, b"target-reply");
                                },
                                async {
                                    let mut received = Vec::new();
                                    loop {
                                        let chunk = accepted
                                            .read(16 * 1024)
                                            .await
                                            .expect("read direct flow");
                                        if chunk.is_empty() {
                                            break;
                                        }
                                        received.extend_from_slice(&chunk);
                                    }
                                    assert_eq!(received, payload);
                                    accepted
                                        .write(b"target-reply")
                                        .await
                                        .expect("reply after peer half-close");
                                    accepted.shutdown_write().expect("device half-close");
                                }
                            )
                        })
                        .await
                        .expect("direct TCP transfer timeout");
                    let _ = (agent, device);
                }
                DirectOperation::Udp => {
                    // A QUIC Initial is at least 1200 bytes. Verify the relay
                    // envelope fragments and reassembles that realistic HTTP/3
                    // payload instead of only exercising a one-frame UDP send.
                    let payload = vec![0x5a; 1_400];
                    agent_tunnel
                        .send_udp("association-1", 0, &payload)
                        .expect("send direct UDP");
                    let datagram = tokio::time::timeout(
                        std::time::Duration::from_secs(5),
                        device_tunnel.receive_udp(),
                    )
                    .await
                    .expect("receive direct UDP timeout")
                    .expect("receive direct UDP");
                    assert_eq!(datagram.association_id, "association-1");
                    assert_eq!(datagram.sequence, 0);
                    assert_eq!(datagram.payload, payload);
                }
                DirectOperation::Http | DirectOperation::WebSocket => {
                    unreachable!("test operations are raw transports")
                }
            }
        }
    }

    /// Requires a routable coturn endpoint, rather than Docker Desktop's
    /// container-only relay address. This isolates TURN allocation and relayed
    /// UDP before the Android/iOS full-stack test.
    #[tokio::test]
    #[ignore = "set PRODUCT_OS_TURN_TEST_ENDPOINT to a routable coturn host:port"]
    async fn turn_allocations_exchange_datagrams() {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("system clock")
            .as_secs();
        let shared_secret = std::env::var("PRODUCT_OS_TURN_TEST_SHARED_SECRET")
            .expect("PRODUCT_OS_TURN_TEST_SHARED_SECRET must be set");
        let credentials = product_os_relay::TurnRestCredentials::issue(
            shared_secret.as_bytes(),
            "turn-test-assignment",
            "turn-test-device",
            "product-os-relay",
            now + 60,
            now,
        )
        .expect("TURN REST credentials");
        let turn_server = std::env::var("PRODUCT_OS_TURN_TEST_ENDPOINT")
            .expect("PRODUCT_OS_TURN_TEST_ENDPOINT must be set")
            .parse::<SocketAddr>()
            .expect("routable TURN address");
        let configuration = || TurnRelayConfiguration {
            server: turn_server,
            username: credentials.username.clone(),
            password: credentials.password.clone(),
            realm: "product-os-relay".into(),
        };
        let sender = allocate_turn_quic_socket(configuration())
            .await
            .expect("sender TURN allocation");
        let receiver = allocate_turn_quic_socket(configuration())
            .await
            .expect("receiver TURN allocation");
        let packet = b"product-os-relay-turn-datagram";
        // TURN permissions are directional. The control plane exchanges only
        // gateway-authorized relay candidates; each peer primes permission
        // before the initiating QUIC Initial can arrive.
        receiver
            .authorize_peer(sender.relay_address())
            .await
            .expect("receiver TURN permission");
        sender
            .authorize_peer(receiver.relay_address())
            .await
            .expect("sender TURN permission");
        let socket = receiver.socket();
        // QUIC retries an unacknowledged Initial, so model real transport
        // behavior rather than treating one UDP send as a reliable contract.
        for _attempt in 0..10 {
            sender
                .socket()
                .try_send(&quinn::udp::Transmit {
                    destination: receiver.relay_address(),
                    ecn: None,
                    contents: packet,
                    segment_size: None,
                    src_ip: None,
                })
                .expect("queue TURN datagram");
            let mut storage = [0_u8; 256];
            let mut buffers = [IoSliceMut::new(&mut storage)];
            let mut metadata = [quinn::udp::RecvMeta {
                addr: "0.0.0.0:0".parse().expect("empty address"),
                len: 0,
                stride: 0,
                ecn: None,
                dst_ip: None,
            }];
            match tokio::time::timeout(
                std::time::Duration::from_secs(1),
                poll_fn(|context| -> std::task::Poll<std::io::Result<usize>> {
                    socket.poll_recv(context, &mut buffers, &mut metadata)
                }),
            )
            .await
            {
                Ok(Ok(count)) => {
                    assert_eq!(count, 1);
                    assert_eq!(&storage[..metadata[0].len], packet);
                    assert_eq!(metadata[0].addr, sender.relay_address());
                    return;
                }
                Ok(Err(error)) => panic!("TURN receive result: {error}"),
                Err(_) => {}
            }
        }
        panic!("TURN receive timeout after QUIC-style retransmissions");
    }
}

fn validate_peer_certificate(
    connection: &quinn::Connection,
    identity: &DirectPeerIdentity,
) -> Result<(), RelayError> {
    if peer_spki_fingerprint(connection)? != identity.public_key_fingerprint.to_ascii_lowercase() {
        return Err(RelayError::new(
            RelayErrorCode::Unauthorized,
            "direct peer certificate key is not bound to the session grant",
        ));
    }
    Ok(())
}

/// Maximum encoded control-frame size.
pub const MAX_CONTROL_FRAME_BYTES: usize = 16 * 1024;
/// Maximum typed browser-control payload on one direct session stream.
pub const MAX_BROWSER_CONTROL_PAYLOAD_BYTES: usize = 8 * 1024 * 1024;
const MAX_BROWSER_UDP_DATAGRAM_BYTES: usize = 65_507;
/// Maximum encoded UDP datagram frame size.
pub const MAX_DATAGRAM_FRAME_BYTES: usize = 96 * 1024;
/// Payload bytes placed in each direct QUIC DATAGRAM fragment.
///
/// The JSON/base64 envelope makes a full Internet UDP datagram larger than a
/// QUIC path MTU. Keeping this comfortably below QUIC's guaranteed practical
/// DATAGRAM capacity leaves room for the authenticated association metadata.
const DIRECT_UDP_FRAGMENT_PAYLOAD_BYTES: usize = 512;
const MAX_DIRECT_UDP_FRAGMENTS: usize = 256;

/// ML-DSA-65 issuer for direct-session grants.
pub struct MlDsa65DirectGrantIssuer {
    key_id: String,
    private_key_pkcs8: Vec<u8>,
}

impl MlDsa65DirectGrantIssuer {
    /// Creates an issuer from an ML-DSA-65 PKCS#8 private key.
    pub fn from_pkcs8(
        key_id: impl Into<String>,
        private_key_pkcs8: &[u8],
    ) -> Result<Self, RelayError> {
        let key_id = key_id.into();
        if key_id.trim().is_empty() {
            return Err(RelayError::new(
                RelayErrorCode::InvalidMessage,
                "direct grant signing key identifier is required",
            ));
        }
        product_os_security::get_public_key(private_key_pkcs8).map_err(|_| {
            RelayError::new(
                RelayErrorCode::InvalidToken,
                "direct grant ML-DSA-65 signing key is invalid",
            )
        })?;
        Ok(Self {
            key_id,
            private_key_pkcs8: private_key_pkcs8.to_vec(),
        })
    }
}

impl DirectSessionGrantIssuer for MlDsa65DirectGrantIssuer {
    fn issue(&self, grant: &DirectSessionGrant) -> Result<String, RelayError> {
        product_os_security::quantum_jwt::sign_with_expiration(
            grant,
            (grant.expires_at_ms / 1_000) as i64,
            Some(&self.key_id),
            &self.private_key_pkcs8,
        )
        .map_err(|_| {
            RelayError::new(
                RelayErrorCode::InvalidToken,
                "could not sign direct session grant",
            )
        })
    }
}

/// ML-DSA-65 verifier for a pinned direct-grant signing key.
pub struct MlDsa65DirectGrantVerifier {
    key_id: String,
    public_key: Vec<u8>,
}

impl MlDsa65DirectGrantVerifier {
    /// Creates a verifier from an ML-DSA-65 raw public key.
    pub fn from_public_key(
        key_id: impl Into<String>,
        public_key: &[u8],
    ) -> Result<Self, RelayError> {
        let key_id = key_id.into();
        if key_id.trim().is_empty() {
            return Err(RelayError::new(
                RelayErrorCode::InvalidMessage,
                "direct grant verification key identifier is required",
            ));
        }
        if public_key.len() != 1952 {
            return Err(RelayError::new(
                RelayErrorCode::InvalidToken,
                "direct grant ML-DSA-65 verification key is invalid",
            ));
        }
        Ok(Self {
            key_id,
            public_key: public_key.to_vec(),
        })
    }
}

impl DirectSessionGrantVerifier for MlDsa65DirectGrantVerifier {
    fn verify(&self, encoded_grant: &str) -> Result<DirectSessionGrant, RelayError> {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|_| RelayError::new(RelayErrorCode::InvalidToken, "clock is invalid"))?
            .as_secs() as i64;
        product_os_security::quantum_jwt::verify(
            encoded_grant,
            &self.public_key,
            Some(&self.key_id),
            now,
        )
        .map_err(|_| {
            RelayError::new(
                RelayErrorCode::InvalidToken,
                "direct session grant signature is invalid",
            )
        })
    }
}

/// ML-DSA-65 issuer for persistent browser-agent pairing grants.
pub struct MlDsa65BrowserPairingGrantIssuer {
    key_id: String,
    private_key_pkcs8: Vec<u8>,
}

impl MlDsa65BrowserPairingGrantIssuer {
    /// Creates an issuer from an ML-DSA-65 PKCS#8 private key.
    pub fn from_pkcs8(
        key_id: impl Into<String>,
        private_key_pkcs8: &[u8],
    ) -> Result<Self, RelayError> {
        let key_id = key_id.into();
        if key_id.trim().is_empty() {
            return Err(RelayError::new(
                RelayErrorCode::InvalidMessage,
                "browser pairing signing key identifier is required",
            ));
        }
        product_os_security::get_public_key(private_key_pkcs8).map_err(|_| {
            RelayError::new(
                RelayErrorCode::InvalidToken,
                "browser pairing ML-DSA-65 signing key is invalid",
            )
        })?;
        Ok(Self {
            key_id,
            private_key_pkcs8: private_key_pkcs8.to_vec(),
        })
    }
}

impl BrowserAgentPairingGrantIssuer for MlDsa65BrowserPairingGrantIssuer {
    fn issue(&self, grant: &BrowserAgentPairingGrant) -> Result<String, RelayError> {
        product_os_security::quantum_jwt::sign_with_expiration(
            grant,
            (grant.expires_at_ms / 1_000) as i64,
            Some(&self.key_id),
            &self.private_key_pkcs8,
        )
        .map_err(|_| {
            RelayError::new(
                RelayErrorCode::InvalidToken,
                "could not sign browser pairing grant",
            )
        })
    }
}

/// ML-DSA-65 verifier for persistent browser-agent pairing grants.
pub struct MlDsa65BrowserPairingGrantVerifier {
    key_id: String,
    public_key: Vec<u8>,
}

impl MlDsa65BrowserPairingGrantVerifier {
    /// Creates a verifier from an ML-DSA-65 raw public key.
    pub fn from_public_key(
        key_id: impl Into<String>,
        public_key: &[u8],
    ) -> Result<Self, RelayError> {
        let key_id = key_id.into();
        if key_id.trim().is_empty() {
            return Err(RelayError::new(
                RelayErrorCode::InvalidMessage,
                "browser pairing verification key identifier is required",
            ));
        }
        if public_key.len() != 1952 {
            return Err(RelayError::new(
                RelayErrorCode::InvalidToken,
                "browser pairing ML-DSA-65 verification key is invalid",
            ));
        }
        Ok(Self {
            key_id,
            public_key: public_key.to_vec(),
        })
    }
}

impl BrowserAgentPairingGrantVerifier for MlDsa65BrowserPairingGrantVerifier {
    fn verify(&self, encoded_grant: &str) -> Result<BrowserAgentPairingGrant, RelayError> {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|_| RelayError::new(RelayErrorCode::InvalidToken, "clock is invalid"))?
            .as_secs() as i64;
        product_os_security::quantum_jwt::verify(
            encoded_grant,
            &self.public_key,
            Some(&self.key_id),
            now,
        )
        .map_err(|_| {
            RelayError::new(
                RelayErrorCode::InvalidToken,
                "browser pairing grant signature is invalid",
            )
        })
    }
}

/// A verified direct QUIC connection.
#[derive(Clone)]
pub struct DirectQuicTunnel {
    connection: quinn::Connection,
    // A client endpoint owns Quinn's UDP driver.  Retain its clone with the
    // authenticated tunnel so a mobile worker cannot accidentally tear down a
    // live QUIC connection merely by dropping an outer setup-local endpoint.
    // Agent-side accepted connections are driven by the listener endpoint and
    // therefore leave this empty.
    _client_endpoint: Option<quinn::Endpoint>,
    grant: DirectSessionGrant,
    active_tcp_flows: Arc<AtomicU32>,
    udp_sent_bytes: Arc<Mutex<HashMap<String, u64>>>,
    udp_received_bytes: Arc<Mutex<HashMap<String, u64>>>,
    // QUIC DATAGRAM is deliberately unreliable, but a peer must not be able
    // to replay an older authenticated datagram into an association. Outbound
    // callers receive an exact monotonic contract; inbound frames may skip
    // values when the network drops a datagram, but never move backwards.
    udp_next_sent_sequence: Arc<Mutex<HashMap<String, u64>>>,
    udp_last_received_sequence: Arc<Mutex<HashMap<String, u64>>>,
    udp_reassembly: Arc<Mutex<HashMap<String, DatagramReassembly>>>,
}

/// Authenticated persistent browser-agent QUIC pairing.
///
/// This session accepts only a `BrowserAgentPairingGrant`; a target-bound
/// `DirectSessionGrant` can never be widened into this capability.
#[derive(Clone)]
pub struct BrowserAgentPairQuicSession {
    connection: quinn::Connection,
    _client_endpoint: Option<quinn::Endpoint>,
    grant: BrowserAgentPairingGrant,
    active_egress_flows: Arc<AtomicU32>,
    pair_egress_bytes: Arc<AtomicU64>,
}

impl BrowserAgentPairQuicSession {
    /// Returns the verified pairing grant for this direct session.
    pub fn grant(&self) -> &BrowserAgentPairingGrant {
        &self.grant
    }

    /// Closes the persistent pair and every active control or egress stream.
    pub fn close(&self) {
        self.connection
            .close(0_u32.into(), b"browser-agent pairing closed");
    }

    /// Returns current QUIC path counters and RTT for adaptive media control.
    /// Counters cover all traffic on this authenticated connection.
    pub fn path_stats(&self) -> quinn::PathStats {
        self.connection.stats().path
    }

    /// Reports whether the authenticated QUIC pair has closed.
    pub fn is_closed(&self) -> bool {
        self.connection.close_reason().is_some()
    }

    /// Maintains bounded authenticated liveness probes until the pair closes.
    /// Grant expiry is checked during QUIC admission; it does not expire this
    /// already authenticated connection or its streams.
    pub async fn maintain_peer_heartbeats(
        &self,
        interval: Duration,
        observer: Arc<dyn Fn(DirectPeerHeartbeat) + Send + Sync>,
    ) -> Result<(), RelayError> {
        if interval.is_zero() {
            return Err(RelayError::new(
                RelayErrorCode::InvalidMessage,
                "browser pair heartbeat interval must be positive",
            ));
        }
        let mut ticker = tokio::time::interval(interval);
        ticker.tick().await;
        let mut next_sequence = 0_u64;
        let mut last_received = None;
        let mut pending = std::collections::HashSet::new();
        loop {
            tokio::select! {
                _ = ticker.tick() => {
                    let sequence = next_sequence;
                    next_sequence = next_sequence.saturating_add(1);
                    pending.insert(sequence);
                    self.send_pair_heartbeat(ControlFrame::BrowserPairHeartbeat {
                        pairing_id: self.grant.pairing_id.clone(), sequence,
                    }).await?;
                    observer(DirectPeerHeartbeat::Sent);
                }
                incoming = self.connection.accept_uni() => {
                    let mut receive = incoming.map_err(|_| RelayError::new(RelayErrorCode::StreamError, "browser pair heartbeat receive failed"))?;
                    match read_frame(&mut receive).await? {
                        ControlFrame::BrowserPairHeartbeat { pairing_id, sequence }
                            if pairing_id == self.grant.pairing_id
                                && last_received.is_none_or(|previous| sequence > previous) => {
                            last_received = Some(sequence);
                            self.send_pair_heartbeat(ControlFrame::BrowserPairHeartbeatAcknowledged {
                                pairing_id, sequence,
                            }).await?;
                        }
                        ControlFrame::BrowserPairHeartbeatAcknowledged { pairing_id, sequence }
                            if pairing_id == self.grant.pairing_id && pending.remove(&sequence) => {
                            observer(DirectPeerHeartbeat::Acknowledged);
                        }
                        _ => return Err(RelayError::new(RelayErrorCode::MalformedFrame, "browser pair heartbeat is invalid or replayed")),
                    }
                }
            }
        }
    }

    async fn send_pair_heartbeat(&self, frame: ControlFrame) -> Result<(), RelayError> {
        let mut send = self.connection.open_uni().await.map_err(|_| {
            RelayError::new(
                RelayErrorCode::StreamError,
                "browser pair heartbeat stream open failed",
            )
        })?;
        write_frame(&mut send, &frame).await?;
        send.finish().map_err(|_| {
            RelayError::new(
                RelayErrorCode::StreamError,
                "browser pair heartbeat stream close failed",
            )
        })
    }

    /// Opens one bounded typed control stream to the mobile relay.
    pub async fn open_control_stream(
        &self,
        stream_id: &str,
    ) -> Result<BrowserPairStream, RelayError> {
        self.open_stream(stream_id, BrowserPairStreamClass::Control, None, None)
            .await
    }

    /// Accepts one control stream initiated by the authenticated agent peer.
    pub async fn accept_control_stream(&self) -> Result<(String, BrowserPairStream), RelayError> {
        self.accept_stream(BrowserPairStreamClass::Control).await
    }

    /// Opens a TCP egress stream for one explicit policy-approved destination.
    ///
    /// This is agent-side stream setup only. The mobile relay independently
    /// checks the grant policy, resolves the hostname, blocks non-public IPs,
    /// pins the resolved address, and opens the target socket.
    pub async fn open_egress_tcp(
        &self,
        flow_id: &str,
        host: &str,
        port: u16,
    ) -> Result<BrowserPairStream, RelayError> {
        let host = normalize_browser_host(host)?;
        require_browser_destination(&self.grant, &host, port)?;
        self.reserve_egress_flow(BrowserPairStreamClass::EgressTcp)?;
        match self
            .open_stream(
                flow_id,
                BrowserPairStreamClass::EgressTcp,
                Some(host),
                Some(port),
            )
            .await
        {
            Ok(mut stream) => {
                stream.active_egress_flows =
                    Some(ActiveEgressFlowGuard(self.active_egress_flows.clone()));
                Ok(stream)
            }
            Err(error) => {
                self.active_egress_flows.fetch_sub(1, Ordering::AcqRel);
                Err(error)
            }
        }
    }

    /// Opens a UDP association for one explicit policy-approved destination.
    /// Datagrams are length-prefixed inside an authenticated QUIC stream.
    pub async fn open_egress_udp(
        &self,
        flow_id: &str,
        host: &str,
        port: u16,
    ) -> Result<BrowserPairStream, RelayError> {
        let host = normalize_browser_host(host)?;
        require_browser_destination(&self.grant, &host, port)?;
        self.reserve_egress_flow(BrowserPairStreamClass::EgressUdp)?;
        match self
            .open_stream(
                flow_id,
                BrowserPairStreamClass::EgressUdp,
                Some(host),
                Some(port),
            )
            .await
        {
            Ok(mut stream) => {
                stream.active_egress_flows =
                    Some(ActiveEgressFlowGuard(self.active_egress_flows.clone()));
                Ok(stream)
            }
            Err(error) => {
                self.active_egress_flows.fetch_sub(1, Ordering::AcqRel);
                Err(error)
            }
        }
    }

    /// Accepts one TCP egress request and opens its authorized socket on the phone.
    ///
    /// Destination DNS is resolved on the phone. Every answer must be globally
    /// routable and the selected socket connects to the resolved address
    /// directly, preventing private-address access and DNS-rebinding races.
    pub async fn accept_egress_tcp(
        &self,
    ) -> Result<(String, String, u16, BrowserPairStream, TcpStream), RelayError> {
        if !self.grant.allows_stream(BrowserPairStreamClass::EgressTcp) {
            return Err(RelayError::new(
                RelayErrorCode::CapabilityDenied,
                "browser pairing grant does not permit TCP egress",
            ));
        }
        self.reserve_egress_flow(BrowserPairStreamClass::EgressTcp)?;
        let result = async {
            let (mut send, mut receive) = self.connection.accept_bi().await.map_err(|_| {
                RelayError::new(
                    RelayErrorCode::StreamError,
                    "browser stream acceptance failed",
                )
            })?;
            let frame = read_frame(&mut receive).await?;
            let ControlFrame::OpenBrowserPairStream {
                pairing_id,
                stream_id,
                class,
                host,
                port,
            } = frame
            else {
                return Err(RelayError::new(
                    RelayErrorCode::MalformedFrame,
                    "peer opened an invalid browser stream",
                ));
            };
            if pairing_id != self.grant.pairing_id || class != BrowserPairStreamClass::EgressTcp {
                return Err(RelayError::new(
                    RelayErrorCode::Unauthorized,
                    "browser egress stream is not bound to this pairing",
                ));
            }
            valid_flow_id(&stream_id)?;
            let port = port.ok_or_else(|| {
                RelayError::new(RelayErrorCode::InvalidMessage, "egress port is missing")
            })?;
            let host = normalize_browser_host(&host.ok_or_else(|| {
                RelayError::new(RelayErrorCode::InvalidMessage, "egress hostname is missing")
            })?)?;
            require_browser_destination(&self.grant, &host, port)?;
            let mut addresses = tokio::net::lookup_host((host.as_str(), port))
                .await
                .map_err(|_| {
                    RelayError::new(
                        RelayErrorCode::ClientUnavailable,
                        "browser destination could not be resolved",
                    )
                })?
                .collect::<Vec<_>>();
            addresses.sort();
            addresses.dedup();
            if addresses.is_empty()
                || addresses
                    .iter()
                    .any(|address| !is_public_unicast(address.ip()))
            {
                return Err(RelayError::new(
                    RelayErrorCode::PolicyDenied,
                    "browser destination resolved to a prohibited address",
                ));
            }
            let mut target = None;
            for address in addresses {
                if let Ok(Ok(socket)) =
                    tokio::time::timeout(Duration::from_secs(10), TcpStream::connect(address)).await
                {
                    target = Some(socket);
                    break;
                }
            }
            let target = target.ok_or_else(|| {
                RelayError::new(
                    RelayErrorCode::ClientUnavailable,
                    "browser destination connection failed",
                )
            })?;
            write_frame(
                &mut send,
                &ControlFrame::BrowserPairStreamAccepted {
                    pairing_id: self.grant.pairing_id.clone(),
                    stream_id: stream_id.clone(),
                },
            )
            .await?;
            let stream = BrowserPairStream {
                send,
                receive,
                active_egress_flows: Some(ActiveEgressFlowGuard(self.active_egress_flows.clone())),
                pair_egress_bytes: self.pair_egress_bytes.clone(),
                maximum_pair_bytes: self.grant.egress.maximum_pair_bytes,
                class: BrowserPairStreamClass::EgressTcp,
                next_send_sequence: 0,
                next_receive_sequence: 0,
            };
            Ok((stream_id, host, port, stream, target))
        }
        .await;
        if result.is_err() {
            self.active_egress_flows.fetch_sub(1, Ordering::AcqRel);
        }
        result
    }

    /// Accepts a UDP association and connects its phone-side socket to one
    /// policy-approved, DNS-pinned public address.
    pub async fn accept_egress_udp(
        &self,
    ) -> Result<(String, String, u16, BrowserPairStream, UdpSocket), RelayError> {
        if !self.grant.allows_stream(BrowserPairStreamClass::EgressUdp) {
            return Err(RelayError::new(
                RelayErrorCode::CapabilityDenied,
                "browser pairing grant does not permit UDP egress",
            ));
        }
        self.reserve_egress_flow(BrowserPairStreamClass::EgressUdp)?;
        let result = async {
            let (mut send, mut receive) = self.connection.accept_bi().await.map_err(|_| {
                RelayError::new(
                    RelayErrorCode::StreamError,
                    "browser UDP stream acceptance failed",
                )
            })?;
            let ControlFrame::OpenBrowserPairStream {
                pairing_id,
                stream_id,
                class,
                host,
                port,
            } = read_frame(&mut receive).await?
            else {
                return Err(RelayError::new(
                    RelayErrorCode::MalformedFrame,
                    "peer opened an invalid browser UDP stream",
                ));
            };
            if pairing_id != self.grant.pairing_id || class != BrowserPairStreamClass::EgressUdp {
                return Err(RelayError::new(
                    RelayErrorCode::Unauthorized,
                    "browser UDP association is not bound to this pairing",
                ));
            }
            valid_flow_id(&stream_id)?;
            let port = port.ok_or_else(|| {
                RelayError::new(
                    RelayErrorCode::InvalidMessage,
                    "browser UDP port is missing",
                )
            })?;
            let host = normalize_browser_host(&host.ok_or_else(|| {
                RelayError::new(
                    RelayErrorCode::InvalidMessage,
                    "browser UDP hostname is missing",
                )
            })?)?;
            require_browser_destination(&self.grant, &host, port)?;
            let mut addresses = tokio::net::lookup_host((host.as_str(), port))
                .await
                .map_err(|_| {
                    RelayError::new(
                        RelayErrorCode::ClientUnavailable,
                        "browser UDP destination could not be resolved",
                    )
                })?
                .collect::<Vec<_>>();
            addresses.sort();
            addresses.dedup();
            if addresses.is_empty()
                || addresses
                    .iter()
                    .any(|address| !is_public_unicast(address.ip()))
            {
                return Err(RelayError::new(
                    RelayErrorCode::PolicyDenied,
                    "browser UDP destination resolved to a prohibited address",
                ));
            }
            let mut socket = None;
            for address in addresses {
                let bind: SocketAddr = match address.ip() {
                    IpAddr::V4(_) => "0.0.0.0:0".parse().expect("IPv4 wildcard socket"),
                    IpAddr::V6(_) => "[::]:0".parse().expect("IPv6 wildcard socket"),
                };
                if let Ok(candidate) = UdpSocket::bind(bind).await {
                    if candidate.connect(address).await.is_ok() {
                        socket = Some(candidate);
                        break;
                    }
                }
            }
            let socket = socket.ok_or_else(|| {
                RelayError::new(
                    RelayErrorCode::ClientUnavailable,
                    "browser UDP socket could not connect",
                )
            })?;
            write_frame(
                &mut send,
                &ControlFrame::BrowserPairStreamAccepted {
                    pairing_id: self.grant.pairing_id.clone(),
                    stream_id: stream_id.clone(),
                },
            )
            .await?;
            let stream = BrowserPairStream {
                send,
                receive,
                active_egress_flows: Some(ActiveEgressFlowGuard(self.active_egress_flows.clone())),
                pair_egress_bytes: self.pair_egress_bytes.clone(),
                maximum_pair_bytes: self.grant.egress.maximum_pair_bytes,
                class: BrowserPairStreamClass::EgressUdp,
                next_send_sequence: 0,
                next_receive_sequence: 0,
            };
            Ok((stream_id, host, port, stream, socket))
        }
        .await;
        if result.is_err() {
            self.active_egress_flows.fetch_sub(1, Ordering::AcqRel);
        }
        result
    }

    /// Accepts either permitted egress protocol from one shared QUIC accept
    /// queue. Mobile hosts must use this dispatcher so TCP, UDP, and control
    /// streams cannot race separate `accept_bi` loops. A rejected destination
    /// returns `Ok(None)` and leaves the authenticated pair available for other
    /// flows; frame, pairing, and connection errors remain fatal.
    pub async fn accept_next_egress(
        &self,
    ) -> Result<Option<BrowserAcceptedEgressFlow>, RelayError> {
        let (mut send, mut receive) = self.connection.accept_bi().await.map_err(|_| {
            RelayError::new(
                RelayErrorCode::StreamError,
                "browser egress stream acceptance failed",
            )
        })?;
        let ControlFrame::OpenBrowserPairStream {
            pairing_id,
            stream_id,
            class,
            host,
            port,
        } = read_frame(&mut receive).await?
        else {
            return Err(RelayError::new(
                RelayErrorCode::MalformedFrame,
                "peer opened an invalid egress stream",
            ));
        };
        if pairing_id != self.grant.pairing_id {
            return Err(RelayError::new(
                RelayErrorCode::Unauthorized,
                "browser egress stream belongs to another pairing",
            ));
        }
        if !matches!(
            class,
            BrowserPairStreamClass::EgressTcp | BrowserPairStreamClass::EgressUdp
        ) {
            return Err(RelayError::new(
                RelayErrorCode::CapabilityDenied,
                "browser stream is not an egress protocol",
            ));
        }
        if let Err(error) = self.reserve_egress_flow(class) {
            if error.code == RelayErrorCode::QuotaExceeded {
                return Ok(None);
            }
            return Err(error);
        }
        let result = async {
            valid_flow_id(&stream_id)?;
            let port = port.ok_or_else(|| {
                RelayError::new(
                    RelayErrorCode::InvalidMessage,
                    "browser egress port is missing",
                )
            })?;
            let host = normalize_browser_host(&host.ok_or_else(|| {
                RelayError::new(
                    RelayErrorCode::InvalidMessage,
                    "browser egress hostname is missing",
                )
            })?)?;
            require_browser_destination(&self.grant, &host, port)?;
            let mut addresses = tokio::net::lookup_host((host.as_str(), port))
                .await
                .map_err(|_| {
                    RelayError::new(
                        RelayErrorCode::ClientUnavailable,
                        "browser destination could not be resolved",
                    )
                })?
                .collect::<Vec<_>>();
            addresses.sort();
            addresses.dedup();
            if addresses.is_empty()
                || addresses.len() > 32
                || addresses
                    .iter()
                    .any(|address| !is_public_unicast(address.ip()))
            {
                return Err(RelayError::new(
                    RelayErrorCode::PolicyDenied,
                    "browser destination resolved to a prohibited address",
                ));
            }
            let target = match class {
                BrowserPairStreamClass::EgressTcp => {
                    let mut target = None;
                    for address in addresses {
                        if let Ok(Ok(socket)) = tokio::time::timeout(
                            Duration::from_secs(10),
                            TcpStream::connect(address),
                        )
                        .await
                        {
                            target = Some(socket);
                            break;
                        }
                    }
                    EitherBrowserEgressTarget::Tcp(target.ok_or_else(|| {
                        RelayError::new(
                            RelayErrorCode::ClientUnavailable,
                            "browser destination connection failed",
                        )
                    })?)
                }
                BrowserPairStreamClass::EgressUdp => {
                    let mut target = None;
                    for address in addresses {
                        let bind: SocketAddr = if address.is_ipv4() {
                            "0.0.0.0:0".parse().expect("IPv4 wildcard")
                        } else {
                            "[::]:0".parse().expect("IPv6 wildcard")
                        };
                        if let Ok(candidate) = UdpSocket::bind(bind).await {
                            if candidate.connect(address).await.is_ok() {
                                target = Some(candidate);
                                break;
                            }
                        }
                    }
                    EitherBrowserEgressTarget::Udp(target.ok_or_else(|| {
                        RelayError::new(
                            RelayErrorCode::ClientUnavailable,
                            "browser UDP socket could not connect",
                        )
                    })?)
                }
                _ => unreachable!("egress stream class was checked above"),
            };
            write_frame(
                &mut send,
                &ControlFrame::BrowserPairStreamAccepted {
                    pairing_id: self.grant.pairing_id.clone(),
                    stream_id: stream_id.clone(),
                },
            )
            .await?;
            let stream = BrowserPairStream {
                send,
                receive,
                active_egress_flows: Some(ActiveEgressFlowGuard(self.active_egress_flows.clone())),
                pair_egress_bytes: self.pair_egress_bytes.clone(),
                maximum_pair_bytes: self.grant.egress.maximum_pair_bytes,
                class,
                next_send_sequence: 0,
                next_receive_sequence: 0,
            };
            Ok(match target {
                EitherBrowserEgressTarget::Tcp(target) => BrowserAcceptedEgressFlow::Tcp {
                    flow_id: stream_id,
                    host,
                    port,
                    stream,
                    target,
                },
                EitherBrowserEgressTarget::Udp(target) => BrowserAcceptedEgressFlow::Udp {
                    flow_id: stream_id,
                    host,
                    port,
                    stream,
                    target,
                },
            })
        }
        .await;
        match result {
            Ok(flow) => Ok(Some(flow)),
            Err(error) => {
                self.active_egress_flows.fetch_sub(1, Ordering::AcqRel);
                if matches!(
                    error.code,
                    RelayErrorCode::ClientUnavailable
                        | RelayErrorCode::PolicyDenied
                        | RelayErrorCode::QuotaExceeded
                ) {
                    // DNS, destination-connect, policy, and per-pair capacity
                    // failures reject this one flow; they must not close the
                    // long-lived authenticated control connection.
                    Ok(None)
                } else {
                    Err(error)
                }
            }
        }
    }

    async fn open_stream(
        &self,
        stream_id: &str,
        class: BrowserPairStreamClass,
        host: Option<String>,
        port: Option<u16>,
    ) -> Result<BrowserPairStream, RelayError> {
        valid_flow_id(stream_id)?;
        if !self.grant.allows_stream(class) {
            return Err(RelayError::new(
                RelayErrorCode::CapabilityDenied,
                "browser pairing grant does not permit this stream class",
            ));
        }
        let (mut send, mut receive) = self.connection.open_bi().await.map_err(|_| {
            RelayError::new(
                RelayErrorCode::ClientUnavailable,
                "browser stream open failed",
            )
        })?;
        write_frame(
            &mut send,
            &ControlFrame::OpenBrowserPairStream {
                pairing_id: self.grant.pairing_id.clone(),
                stream_id: stream_id.into(),
                class,
                host,
                port,
            },
        )
        .await?;
        if class != BrowserPairStreamClass::Control {
            match read_frame(&mut receive).await? {
                ControlFrame::BrowserPairStreamAccepted {
                    pairing_id,
                    stream_id: accepted,
                } if pairing_id == self.grant.pairing_id && accepted == stream_id => {}
                _ => {
                    return Err(RelayError::new(
                        RelayErrorCode::Unauthorized,
                        "browser egress stream was not authorized by the mobile relay",
                    ));
                }
            }
        }
        Ok(BrowserPairStream {
            send,
            receive,
            active_egress_flows: None,
            pair_egress_bytes: self.pair_egress_bytes.clone(),
            maximum_pair_bytes: self.grant.egress.maximum_pair_bytes,
            class,
            next_send_sequence: 0,
            next_receive_sequence: 0,
        })
    }

    async fn accept_stream(
        &self,
        expected_class: BrowserPairStreamClass,
    ) -> Result<(String, BrowserPairStream), RelayError> {
        if !self.grant.allows_stream(expected_class) {
            return Err(RelayError::new(
                RelayErrorCode::CapabilityDenied,
                "browser pairing grant does not permit this stream class",
            ));
        }
        let (mut send, mut receive) = self.connection.accept_bi().await.map_err(|_| {
            RelayError::new(
                RelayErrorCode::StreamError,
                "browser stream acceptance failed",
            )
        })?;
        let ControlFrame::OpenBrowserPairStream {
            pairing_id,
            stream_id,
            class,
            host,
            port,
        } = read_frame(&mut receive).await?
        else {
            return Err(RelayError::new(
                RelayErrorCode::MalformedFrame,
                "peer opened an invalid browser stream",
            ));
        };
        if pairing_id != self.grant.pairing_id || class != expected_class {
            return Err(RelayError::new(
                RelayErrorCode::Unauthorized,
                "browser stream is not bound to this pairing or class",
            ));
        }
        valid_flow_id(&stream_id)?;
        if expected_class == BrowserPairStreamClass::Control && (host.is_some() || port.is_some()) {
            return Err(RelayError::new(
                RelayErrorCode::MalformedFrame,
                "browser control stream included egress authority",
            ));
        }
        // Control streams are opened without an application-level acceptance
        // frame by the mobile relay. Its first inbound frame is a typed browser
        // control message, so replying here would be parsed as that message and
        // tear down an otherwise authenticated session. Egress streams use an
        // acceptance frame because the relay must authorize the destination.
        if expected_class != BrowserPairStreamClass::Control {
            write_frame(
                &mut send,
                &ControlFrame::BrowserPairStreamAccepted {
                    pairing_id: self.grant.pairing_id.clone(),
                    stream_id: stream_id.clone(),
                },
            )
            .await?;
        }
        Ok((
            stream_id,
            BrowserPairStream {
                send,
                receive,
                active_egress_flows: None,
                pair_egress_bytes: self.pair_egress_bytes.clone(),
                maximum_pair_bytes: self.grant.egress.maximum_pair_bytes,
                class: expected_class,
                next_send_sequence: 0,
                next_receive_sequence: 0,
            },
        ))
    }

    fn reserve_egress_flow(&self, class: BrowserPairStreamClass) -> Result<(), RelayError> {
        if !self.grant.allows_stream(class) {
            return Err(RelayError::new(
                RelayErrorCode::CapabilityDenied,
                "browser pairing grant does not permit this egress protocol",
            ));
        }
        self.active_egress_flows
            .fetch_update(Ordering::AcqRel, Ordering::Acquire, |active| {
                (active < self.grant.egress.maximum_flows).then_some(active.saturating_add(1))
            })
            .map(|_| ())
            .map_err(|_| {
                RelayError::new(
                    RelayErrorCode::QuotaExceeded,
                    "browser egress flow limit reached",
                )
            })
    }
}

/// One authenticated logical stream inside a persistent browser pairing.
pub struct BrowserPairStream {
    send: quinn::SendStream,
    receive: quinn::RecvStream,
    active_egress_flows: Option<ActiveEgressFlowGuard>,
    pair_egress_bytes: Arc<AtomicU64>,
    maximum_pair_bytes: u64,
    class: BrowserPairStreamClass,
    next_send_sequence: u64,
    next_receive_sequence: u64,
}

struct ActiveEgressFlowGuard(Arc<AtomicU32>);

impl Drop for ActiveEgressFlowGuard {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}

/// Send half of a browser control stream, separated so its receive half can
/// stay in a persistent reader while callers wait for messages with timeouts.
pub struct BrowserPairControlSender {
    send: quinn::SendStream,
    next_send_sequence: u64,
}

/// Receive half of a browser control stream.
pub struct BrowserPairControlReceiver {
    receive: quinn::RecvStream,
    next_receive_sequence: u64,
}

/// One incoming browser egress stream authorized by the phone relay.
pub enum BrowserAcceptedEgressFlow {
    /// Phone-side TCP socket paired with a direct QUIC byte stream.
    Tcp {
        /// Opaque flow ID selected by the browser agent.
        flow_id: String,
        /// Exact policy-approved DNS host.
        host: String,
        /// Policy-approved destination port.
        port: u16,
        /// Authenticated QUIC flow stream.
        stream: BrowserPairStream,
        /// Phone-side socket pinned to a public DNS result.
        target: TcpStream,
    },
    /// Phone-side UDP socket paired with a framed direct QUIC association.
    Udp {
        /// Opaque flow ID selected by the browser agent.
        flow_id: String,
        /// Exact policy-approved DNS host.
        host: String,
        /// Policy-approved destination port.
        port: u16,
        /// Authenticated QUIC flow stream.
        stream: BrowserPairStream,
        /// Phone-side socket pinned to a public DNS result.
        target: UdpSocket,
    },
}

enum EitherBrowserEgressTarget {
    Tcp(TcpStream),
    Udp(UdpSocket),
}

/// One typed control event or command transported over a browser-pair stream.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct BrowserControlMessage {
    /// Message class, validated by the receiver.
    pub kind: BrowserControlMessageKind,
    /// Monotonic per-direction stream sequence beginning at zero.
    pub sequence: u64,
    /// Opaque request correlation ID; it contains no page or target data.
    pub request_id: String,
    /// Opaque agent-owned browser instance identifier.
    pub instance_id: String,
    /// Browser page generation to reject stale-coordinate input.
    pub page_generation: u64,
    /// Bounded binary payload such as typed JSON or an encoded frame.
    pub payload: Vec<u8>,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct BrowserControlHeader {
    kind: BrowserControlMessageKind,
    sequence: u64,
    request_id: String,
    instance_id: String,
    page_generation: u64,
    payload_len: u32,
}

impl BrowserPairStream {
    /// Splits a control stream into independent send and receive halves.
    ///
    /// This lets FFI callers keep the receive future alive while their
    /// synchronous API polls a message channel with a timeout. Cancelling a
    /// framed `read_exact` midway through a message can otherwise consume only
    /// part of the frame and desynchronize subsequent reads.
    pub fn into_control_parts(
        self,
    ) -> Result<(BrowserPairControlSender, BrowserPairControlReceiver), RelayError> {
        if self.class != BrowserPairStreamClass::Control {
            return Err(RelayError::new(
                RelayErrorCode::CapabilityDenied,
                "browser data stream cannot be split as a control stream",
            ));
        }
        Ok((
            BrowserPairControlSender {
                send: self.send,
                next_send_sequence: self.next_send_sequence,
            },
            BrowserPairControlReceiver {
                receive: self.receive,
                next_receive_sequence: self.next_receive_sequence,
            },
        ))
    }

    /// Sends one bounded, typed control message with a monotonic sequence.
    pub async fn send_control_message(
        &mut self,
        message: &BrowserControlMessage,
    ) -> Result<(), RelayError> {
        if self.class != BrowserPairStreamClass::Control
            || message.sequence != self.next_send_sequence
            || message.payload.len() > MAX_BROWSER_CONTROL_PAYLOAD_BYTES
        {
            return Err(RelayError::new(
                RelayErrorCode::InvalidMessage,
                "browser control message sequence, class, or size is invalid",
            ));
        }
        valid_flow_id(&message.request_id)?;
        valid_flow_id(&message.instance_id)?;
        let payload_len = u32::try_from(message.payload.len()).map_err(|_| {
            RelayError::new(
                RelayErrorCode::FrameTooLarge,
                "browser control payload is too large",
            )
        })?;
        let header = BrowserControlHeader {
            kind: message.kind,
            sequence: message.sequence,
            request_id: message.request_id.clone(),
            instance_id: message.instance_id.clone(),
            page_generation: message.page_generation,
            payload_len,
        };
        let encoded = encode(&header, MAX_CONTROL_FRAME_BYTES)?;
        let length = u32::try_from(encoded.len()).map_err(|_| {
            RelayError::new(
                RelayErrorCode::FrameTooLarge,
                "browser control header is too large",
            )
        })?;
        self.send
            .write_all(&length.to_be_bytes())
            .await
            .map_err(|_| {
                RelayError::new(
                    RelayErrorCode::StreamError,
                    "browser control header write failed",
                )
            })?;
        self.send.write_all(&encoded).await.map_err(|_| {
            RelayError::new(
                RelayErrorCode::StreamError,
                "browser control header write failed",
            )
        })?;
        self.send.write_all(&message.payload).await.map_err(|_| {
            RelayError::new(
                RelayErrorCode::StreamError,
                "browser control payload write failed",
            )
        })?;
        self.send.flush().await.map_err(|_| {
            RelayError::new(
                RelayErrorCode::StreamError,
                "browser control stream flush failed",
            )
        })?;
        self.next_send_sequence = self.next_send_sequence.saturating_add(1);
        Ok(())
    }

    /// Receives one bounded, typed control message and rejects sequence gaps or replay.
    pub async fn receive_control_message(&mut self) -> Result<BrowserControlMessage, RelayError> {
        if self.class != BrowserPairStreamClass::Control {
            return Err(RelayError::new(
                RelayErrorCode::CapabilityDenied,
                "browser data stream cannot receive control messages",
            ));
        }
        let mut length_bytes = [0_u8; 4];
        match self.receive.read(&mut length_bytes[..1]).await {
            Ok(None) | Ok(Some(0)) => {
                return Err(RelayError::new(
                    RelayErrorCode::StreamError,
                    "browser control stream closed",
                ));
            }
            Ok(Some(_)) => {}
            Err(_) => {
                return Err(RelayError::new(
                    RelayErrorCode::StreamError,
                    "browser control stream read failed",
                ));
            }
        }
        self.receive
            .read_exact(&mut length_bytes[1..])
            .await
            .map_err(|_| {
                RelayError::new(
                    RelayErrorCode::MalformedFrame,
                    "browser control header is truncated",
                )
            })?;
        let header_len = usize::try_from(u32::from_be_bytes(length_bytes)).map_err(|_| {
            RelayError::new(
                RelayErrorCode::FrameTooLarge,
                "browser control header is too large",
            )
        })?;
        if header_len == 0 || header_len > MAX_CONTROL_FRAME_BYTES {
            return Err(RelayError::new(
                RelayErrorCode::FrameTooLarge,
                "browser control header is too large",
            ));
        }
        let mut encoded = vec![0; header_len];
        self.receive.read_exact(&mut encoded).await.map_err(|_| {
            RelayError::new(
                RelayErrorCode::MalformedFrame,
                "browser control header is truncated",
            )
        })?;
        let header: BrowserControlHeader = decode(&encoded)?;
        let payload_len = usize::try_from(header.payload_len).map_err(|_| {
            RelayError::new(
                RelayErrorCode::FrameTooLarge,
                "browser control payload is too large",
            )
        })?;
        if header.sequence != self.next_receive_sequence
            || payload_len > MAX_BROWSER_CONTROL_PAYLOAD_BYTES
        {
            return Err(RelayError::new(
                RelayErrorCode::MalformedFrame,
                "browser control sequence or payload size is invalid",
            ));
        }
        valid_flow_id(&header.request_id)?;
        valid_flow_id(&header.instance_id)?;
        let mut payload = vec![0; payload_len];
        self.receive.read_exact(&mut payload).await.map_err(|_| {
            RelayError::new(
                RelayErrorCode::MalformedFrame,
                "browser control payload is truncated",
            )
        })?;
        self.next_receive_sequence = self.next_receive_sequence.saturating_add(1);
        Ok(BrowserControlMessage {
            kind: header.kind,
            sequence: header.sequence,
            request_id: header.request_id,
            instance_id: header.instance_id,
            page_generation: header.page_generation,
            payload,
        })
    }

    /// Sends one bounded UDP datagram on an authorized UDP association.
    pub async fn send_udp_datagram(&mut self, bytes: &[u8]) -> Result<(), RelayError> {
        if self.class != BrowserPairStreamClass::EgressUdp
            || bytes.is_empty()
            || bytes.len() > MAX_BROWSER_UDP_DATAGRAM_BYTES
        {
            return Err(RelayError::new(
                RelayErrorCode::InvalidMessage,
                "browser UDP datagram class or size is invalid",
            ));
        }
        let length = u32::try_from(bytes.len()).map_err(|_| {
            RelayError::new(
                RelayErrorCode::FrameTooLarge,
                "browser UDP datagram is too large",
            )
        })?;
        self.send
            .write_all(&length.to_be_bytes())
            .await
            .map_err(|_| {
                RelayError::new(
                    RelayErrorCode::StreamError,
                    "browser UDP frame write failed",
                )
            })?;
        self.send.write_all(bytes).await.map_err(|_| {
            RelayError::new(
                RelayErrorCode::StreamError,
                "browser UDP datagram write failed",
            )
        })?;
        self.send.flush().await.map_err(|_| {
            RelayError::new(
                RelayErrorCode::StreamError,
                "browser UDP stream flush failed",
            )
        })
    }

    /// Receives one bounded UDP datagram; `None` indicates association close.
    pub async fn receive_udp_datagram(&mut self) -> Result<Option<Vec<u8>>, RelayError> {
        if self.class != BrowserPairStreamClass::EgressUdp {
            return Err(RelayError::new(
                RelayErrorCode::CapabilityDenied,
                "UDP datagrams require a UDP association",
            ));
        }
        let mut length = [0_u8; 4];
        let mut offset = 0;
        while offset < length.len() {
            let read = self
                .receive
                .read(&mut length[offset..])
                .await
                .map_err(|_| {
                    RelayError::new(RelayErrorCode::StreamError, "browser UDP frame read failed")
                })?;
            let Some(read) = read else {
                if offset == 0 {
                    return Ok(None);
                }
                return Err(RelayError::new(
                    RelayErrorCode::MalformedFrame,
                    "browser UDP frame length is truncated",
                ));
            };
            if read == 0 {
                if offset == 0 {
                    return Ok(None);
                }
                return Err(RelayError::new(
                    RelayErrorCode::MalformedFrame,
                    "browser UDP frame length is truncated",
                ));
            }
            offset += read;
        }
        let length = usize::try_from(u32::from_be_bytes(length)).map_err(|_| {
            RelayError::new(
                RelayErrorCode::FrameTooLarge,
                "browser UDP datagram is too large",
            )
        })?;
        if length == 0 || length > MAX_BROWSER_UDP_DATAGRAM_BYTES {
            return Err(RelayError::new(
                RelayErrorCode::FrameTooLarge,
                "browser UDP datagram is outside size limits",
            ));
        }
        let mut bytes = vec![0; length];
        self.receive.read_exact(&mut bytes).await.map_err(|_| {
            RelayError::new(
                RelayErrorCode::MalformedFrame,
                "browser UDP datagram is truncated",
            )
        })?;
        Ok(Some(bytes))
    }

    /// Writes a byte slice to the peer stream.
    pub async fn write_all(&mut self, bytes: &[u8]) -> Result<(), RelayError> {
        if self.class != BrowserPairStreamClass::EgressTcp {
            return Err(RelayError::new(
                RelayErrorCode::CapabilityDenied,
                "raw bytes are not permitted on browser control streams",
            ));
        }
        self.send.write_all(bytes).await.map_err(|_| {
            RelayError::new(
                RelayErrorCode::StreamError,
                "browser pair stream write failed",
            )
        })
    }

    /// Reads the next bytes from the peer stream.
    pub async fn read(&mut self, bytes: &mut [u8]) -> Result<Option<usize>, RelayError> {
        if self.class != BrowserPairStreamClass::EgressTcp {
            return Err(RelayError::new(
                RelayErrorCode::CapabilityDenied,
                "raw bytes are not permitted on browser control streams",
            ));
        }
        self.receive.read(bytes).await.map_err(|_| {
            RelayError::new(
                RelayErrorCode::StreamError,
                "browser pair stream read failed",
            )
        })
    }

    /// Finishes the local send direction while preserving half-close semantics.
    pub fn finish(&mut self) -> Result<(), RelayError> {
        if self.class != BrowserPairStreamClass::EgressTcp {
            return Err(RelayError::new(
                RelayErrorCode::CapabilityDenied,
                "raw stream close is not permitted on browser control streams",
            ));
        }
        self.send.finish().map_err(|_| {
            RelayError::new(
                RelayErrorCode::StreamError,
                "browser pair stream close failed",
            )
        })
    }
}

impl BrowserPairControlSender {
    /// Sends a bounded, typed browser-control message with stream ordering.
    pub async fn send_control_message(
        &mut self,
        message: &BrowserControlMessage,
    ) -> Result<(), RelayError> {
        if message.sequence != self.next_send_sequence
            || message.payload.len() > MAX_BROWSER_CONTROL_PAYLOAD_BYTES
        {
            return Err(RelayError::new(
                RelayErrorCode::InvalidMessage,
                "browser control message sequence, class, or size is invalid",
            ));
        }
        valid_flow_id(&message.request_id)?;
        valid_flow_id(&message.instance_id)?;
        let payload_len = u32::try_from(message.payload.len()).map_err(|_| {
            RelayError::new(
                RelayErrorCode::FrameTooLarge,
                "browser control payload is too large",
            )
        })?;
        let header = BrowserControlHeader {
            kind: message.kind,
            sequence: message.sequence,
            request_id: message.request_id.clone(),
            instance_id: message.instance_id.clone(),
            page_generation: message.page_generation,
            payload_len,
        };
        let encoded = encode(&header, MAX_CONTROL_FRAME_BYTES)?;
        let length = u32::try_from(encoded.len()).map_err(|_| {
            RelayError::new(
                RelayErrorCode::FrameTooLarge,
                "browser control header is too large",
            )
        })?;
        self.send
            .write_all(&length.to_be_bytes())
            .await
            .map_err(|_| {
                RelayError::new(
                    RelayErrorCode::StreamError,
                    "browser control header write failed",
                )
            })?;
        self.send.write_all(&encoded).await.map_err(|_| {
            RelayError::new(
                RelayErrorCode::StreamError,
                "browser control header write failed",
            )
        })?;
        self.send.write_all(&message.payload).await.map_err(|_| {
            RelayError::new(
                RelayErrorCode::StreamError,
                "browser control payload write failed",
            )
        })?;
        self.send.flush().await.map_err(|_| {
            RelayError::new(
                RelayErrorCode::StreamError,
                "browser control stream flush failed",
            )
        })?;
        self.next_send_sequence = self.next_send_sequence.saturating_add(1);
        Ok(())
    }
}

impl BrowserPairControlReceiver {
    /// Receives one bounded, typed browser-control message and validates order.
    pub async fn receive_control_message(&mut self) -> Result<BrowserControlMessage, RelayError> {
        let mut length_bytes = [0_u8; 4];
        match self.receive.read(&mut length_bytes[..1]).await {
            Ok(None) | Ok(Some(0)) => {
                return Err(RelayError::new(
                    RelayErrorCode::StreamError,
                    "browser control stream closed",
                ));
            }
            Ok(Some(_)) => {}
            Err(_) => {
                return Err(RelayError::new(
                    RelayErrorCode::StreamError,
                    "browser control stream read failed",
                ));
            }
        }
        self.receive
            .read_exact(&mut length_bytes[1..])
            .await
            .map_err(|_| {
                RelayError::new(
                    RelayErrorCode::MalformedFrame,
                    "browser control header is truncated",
                )
            })?;
        let header_len = usize::try_from(u32::from_be_bytes(length_bytes)).map_err(|_| {
            RelayError::new(
                RelayErrorCode::FrameTooLarge,
                "browser control header is too large",
            )
        })?;
        if header_len == 0 || header_len > MAX_CONTROL_FRAME_BYTES {
            return Err(RelayError::new(
                RelayErrorCode::FrameTooLarge,
                "browser control header is too large",
            ));
        }
        let mut encoded = vec![0; header_len];
        self.receive.read_exact(&mut encoded).await.map_err(|_| {
            RelayError::new(
                RelayErrorCode::MalformedFrame,
                "browser control header is truncated",
            )
        })?;
        let header: BrowserControlHeader = decode(&encoded)?;
        let payload_len = usize::try_from(header.payload_len).map_err(|_| {
            RelayError::new(
                RelayErrorCode::FrameTooLarge,
                "browser control payload is too large",
            )
        })?;
        if header.sequence != self.next_receive_sequence
            || payload_len > MAX_BROWSER_CONTROL_PAYLOAD_BYTES
        {
            return Err(RelayError::new(
                RelayErrorCode::MalformedFrame,
                "browser control sequence or payload size is invalid",
            ));
        }
        valid_flow_id(&header.request_id)?;
        valid_flow_id(&header.instance_id)?;
        let mut payload = vec![0; payload_len];
        self.receive.read_exact(&mut payload).await.map_err(|_| {
            RelayError::new(
                RelayErrorCode::MalformedFrame,
                "browser control payload is truncated",
            )
        })?;
        self.next_receive_sequence = self.next_receive_sequence.saturating_add(1);
        Ok(BrowserControlMessage {
            kind: header.kind,
            sequence: header.sequence,
            request_id: header.request_id,
            instance_id: header.instance_id,
            page_generation: header.page_generation,
            payload,
        })
    }
}

/// Bridges one mobile-relay-authorized browser TCP stream to its phone-side target socket.
///
/// Each direction is capped by both the per-flow and per-pair grant limits.
pub async fn bridge_browser_egress_tcp(
    stream: &mut BrowserPairStream,
    target: &mut TcpStream,
    maximum_direction_bytes: u64,
) -> Result<(u64, u64), RelayError> {
    bridge_browser_egress_tcp_with_progress(stream, target, maximum_direction_bytes, |_, _| {})
        .await
}

/// Like [`bridge_browser_egress_tcp`], with cumulative live byte counts after each copied chunk.
/// The callback receives `(agent_to_target_bytes, target_to_agent_bytes)`.
pub async fn bridge_browser_egress_tcp_with_progress<F>(
    stream: &mut BrowserPairStream,
    target: &mut TcpStream,
    maximum_direction_bytes: u64,
    mut on_progress: F,
) -> Result<(u64, u64), RelayError>
where
    F: FnMut(u64, u64),
{
    const COPY_BUFFER_BYTES: usize = 64 * 1024;
    let mut pair_to_target_bytes = 0_u64;
    let mut target_to_pair_bytes = 0_u64;
    let mut pair_open = true;
    let mut target_open = true;
    let mut from_pair = vec![0_u8; COPY_BUFFER_BYTES];
    let mut from_target = vec![0_u8; COPY_BUFFER_BYTES];
    while pair_open || target_open {
        tokio::select! {
            read = stream.read(&mut from_pair[..remaining_copy_buffer(maximum_direction_bytes, pair_to_target_bytes, COPY_BUFFER_BYTES)]), if pair_open => {
                match read? {
                    None | Some(0) => {
                        target.shutdown().await.map_err(|_| RelayError::new(
                            RelayErrorCode::StreamError,
                            "browser target half-close failed",
                        ))?;
                        pair_open = false;
                    }
                    Some(bytes) => {
                        if pair_to_target_bytes.saturating_add(bytes as u64) > maximum_direction_bytes {
                            return Err(RelayError::new(
                                RelayErrorCode::SizeLimitExceeded,
                                "browser egress flow exceeded its byte limit",
                            ));
                        }
                        reserve_pair_egress_bytes(&stream.pair_egress_bytes, stream.maximum_pair_bytes, bytes)?;
                        target.write_all(&from_pair[..bytes]).await.map_err(|_| RelayError::new(
                            RelayErrorCode::StreamError,
                            "browser egress write failed",
                        ))?;
                        pair_to_target_bytes = pair_to_target_bytes.saturating_add(bytes as u64);
                        on_progress(pair_to_target_bytes, target_to_pair_bytes);
                    }
                }
            }
            read = target.read(&mut from_target[..remaining_copy_buffer(maximum_direction_bytes, target_to_pair_bytes, COPY_BUFFER_BYTES)]), if target_open => {
                let bytes = read.map_err(|_| RelayError::new(
                    RelayErrorCode::StreamError,
                    "browser target read failed",
                ))?;
                if bytes == 0 {
                    stream.finish()?;
                    target_open = false;
                } else {
                    if target_to_pair_bytes.saturating_add(bytes as u64) > maximum_direction_bytes {
                        return Err(RelayError::new(
                            RelayErrorCode::SizeLimitExceeded,
                            "browser egress flow exceeded its byte limit",
                        ));
                    }
                    reserve_pair_egress_bytes(&stream.pair_egress_bytes, stream.maximum_pair_bytes, bytes)?;
                    stream.write_all(&from_target[..bytes]).await?;
                    target_to_pair_bytes = target_to_pair_bytes.saturating_add(bytes as u64);
                    on_progress(pair_to_target_bytes, target_to_pair_bytes);
                }
            }
        }
    }
    Ok((pair_to_target_bytes, target_to_pair_bytes))
}

/// Bridges one agent-side browser egress stream to a loopback proxy socket.
///
/// The proxy accepts a local browser connection, obtains the destination
/// through its SOCKS request, and opens the authenticated stream with
/// [`BrowserAgentPairQuicSession::open_egress_tcp`]. The target connection is
/// still created and policy-checked by the mobile relay. This function never
/// opens a target socket on the agent host.
pub async fn bridge_browser_agent_tcp(
    mut stream: BrowserPairStream,
    socket: TcpStream,
    maximum_direction_bytes: u64,
) -> Result<(u64, u64), RelayError> {
    if stream.class != BrowserPairStreamClass::EgressTcp {
        return Err(RelayError::new(
            RelayErrorCode::CapabilityDenied,
            "browser agent bridge requires a TCP egress stream",
        ));
    }
    let (mut socket_read, mut socket_write) = tokio::io::split(socket);
    let mut socket_to_pair_bytes = 0_u64;
    let mut pair_to_socket_bytes = 0_u64;
    let mut socket_read_open = true;
    let mut pair_read_open = true;
    const COPY_BUFFER_BYTES: usize = 64 * 1024;
    let mut from_socket = vec![0_u8; COPY_BUFFER_BYTES];
    let mut from_pair = vec![0_u8; COPY_BUFFER_BYTES];

    while socket_read_open || pair_read_open {
        tokio::select! {
            read = stream.receive.read(&mut from_pair[..remaining_copy_buffer(maximum_direction_bytes, pair_to_socket_bytes, COPY_BUFFER_BYTES)]), if pair_read_open => {
                match read.map_err(|_| RelayError::new(RelayErrorCode::StreamError, "browser agent egress read failed"))? {
                    None | Some(0) => {
                        socket_write.shutdown().await.map_err(|_| RelayError::new(RelayErrorCode::StreamError, "browser agent target half-close failed"))?;
                        pair_read_open = false;
                    }
                    Some(bytes) => {
                        if pair_to_socket_bytes.saturating_add(bytes as u64) > maximum_direction_bytes {
                            return Err(RelayError::new(RelayErrorCode::SizeLimitExceeded, "browser agent egress direction exceeded its byte limit"));
                        }
                        reserve_pair_egress_bytes(&stream.pair_egress_bytes, stream.maximum_pair_bytes, bytes)?;
                        socket_write.write_all(&from_pair[..bytes]).await.map_err(|_| RelayError::new(RelayErrorCode::StreamError, "browser agent target write failed"))?;
                        pair_to_socket_bytes = pair_to_socket_bytes.saturating_add(bytes as u64);
                    }
                }
            }
            read = socket_read.read(&mut from_socket[..remaining_copy_buffer(maximum_direction_bytes, socket_to_pair_bytes, COPY_BUFFER_BYTES)]), if socket_read_open => {
                let bytes = read.map_err(|_| RelayError::new(RelayErrorCode::StreamError, "browser agent local socket read failed"))?;
                if bytes == 0 {
                    stream.send.finish().map_err(|_| RelayError::new(RelayErrorCode::StreamError, "browser agent egress half-close failed"))?;
                    socket_read_open = false;
                } else {
                    if socket_to_pair_bytes.saturating_add(bytes as u64) > maximum_direction_bytes {
                        return Err(RelayError::new(RelayErrorCode::SizeLimitExceeded, "browser agent egress direction exceeded its byte limit"));
                    }
                    reserve_pair_egress_bytes(&stream.pair_egress_bytes, stream.maximum_pair_bytes, bytes)?;
                    stream.send.write_all(&from_socket[..bytes]).await.map_err(|_| RelayError::new(RelayErrorCode::StreamError, "browser agent egress write failed"))?;
                    socket_to_pair_bytes = socket_to_pair_bytes.saturating_add(bytes as u64);
                }
            }
        }
    }
    Ok((socket_to_pair_bytes, pair_to_socket_bytes))
}

/// Bridges an authorized UDP association to a phone-side connected socket.
/// Per-direction and aggregate pairing byte budgets apply to each datagram.
pub async fn bridge_browser_egress_udp(
    stream: &mut BrowserPairStream,
    target: &UdpSocket,
    maximum_direction_bytes: u64,
) -> Result<(u64, u64), RelayError> {
    bridge_browser_egress_udp_with_progress(stream, target, maximum_direction_bytes, |_, _| {})
        .await
}

/// Like [`bridge_browser_egress_udp`], with cumulative live byte counts after each datagram.
/// The callback receives `(agent_to_target_bytes, target_to_agent_bytes)`.
pub async fn bridge_browser_egress_udp_with_progress<F>(
    stream: &mut BrowserPairStream,
    target: &UdpSocket,
    maximum_direction_bytes: u64,
    mut on_progress: F,
) -> Result<(u64, u64), RelayError>
where
    F: FnMut(u64, u64),
{
    if stream.class != BrowserPairStreamClass::EgressUdp {
        return Err(RelayError::new(
            RelayErrorCode::CapabilityDenied,
            "non-UDP stream cannot bridge UDP egress",
        ));
    }
    let mut pair_to_target_bytes = 0_u64;
    let mut target_to_pair_bytes = 0_u64;
    let mut target_buffer = vec![0; MAX_BROWSER_UDP_DATAGRAM_BYTES];
    loop {
        tokio::select! {
            received = stream.receive_udp_datagram() => match received? {
                Some(datagram) => {
                    let next = pair_to_target_bytes.saturating_add(datagram.len() as u64);
                    if next > maximum_direction_bytes { return Err(RelayError::new(RelayErrorCode::SizeLimitExceeded, "browser UDP flow exceeded its byte limit")); }
                    reserve_pair_egress_bytes(&stream.pair_egress_bytes, stream.maximum_pair_bytes, datagram.len())?;
                    target.send(&datagram).await.map_err(|_| RelayError::new(RelayErrorCode::StreamError, "browser UDP target send failed"))?;
                    pair_to_target_bytes = next;
                    on_progress(pair_to_target_bytes, target_to_pair_bytes);
                }
                None => return Ok((pair_to_target_bytes, target_to_pair_bytes)),
            },
            received = target.recv(&mut target_buffer) => {
                let length = received.map_err(|_| RelayError::new(RelayErrorCode::StreamError, "browser UDP target receive failed"))?;
                let next = target_to_pair_bytes.saturating_add(length as u64);
                if next > maximum_direction_bytes { return Err(RelayError::new(RelayErrorCode::SizeLimitExceeded, "browser UDP flow exceeded its byte limit")); }
                reserve_pair_egress_bytes(&stream.pair_egress_bytes, stream.maximum_pair_bytes, length)?;
                stream.send_udp_datagram(&target_buffer[..length]).await?;
                target_to_pair_bytes = next;
                on_progress(pair_to_target_bytes, target_to_pair_bytes);
            }
        }
    }
}

fn reserve_pair_egress_bytes(
    counter: &AtomicU64,
    limit: u64,
    bytes: usize,
) -> Result<(), RelayError> {
    let bytes = u64::try_from(bytes).map_err(|_| {
        RelayError::new(
            RelayErrorCode::SizeLimitExceeded,
            "browser egress byte count is invalid",
        )
    })?;
    counter
        .fetch_update(Ordering::AcqRel, Ordering::Acquire, |current| {
            current.checked_add(bytes).filter(|next| *next <= limit)
        })
        .map(|_| ())
        .map_err(|_| {
            RelayError::new(
                RelayErrorCode::SizeLimitExceeded,
                "browser pairing exceeded its aggregate egress byte limit",
            )
        })
}

fn remaining_copy_buffer(limit: u64, current: u64, buffer: usize) -> usize {
    usize::try_from(limit.saturating_sub(current))
        .unwrap_or(usize::MAX)
        .min(buffer)
        .max(1)
}

fn normalize_browser_host(host: &str) -> Result<String, RelayError> {
    let normalized = host.trim_end_matches('.').to_ascii_lowercase();
    if normalized.is_empty()
        || normalized.len() > 253
        || normalized.parse::<IpAddr>().is_ok()
        || normalized.split('.').any(|label| {
            label.is_empty()
                || label.len() > 63
                || label.starts_with('-')
                || label.ends_with('-')
                || !label
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
        })
    {
        return Err(RelayError::new(
            RelayErrorCode::PolicyDenied,
            "browser destination must be an explicit DNS hostname",
        ));
    }
    Ok(normalized)
}

fn require_browser_destination(
    grant: &BrowserAgentPairingGrant,
    host: &str,
    port: u16,
) -> Result<(), RelayError> {
    if port == 0 || !grant.egress.permits(host, port) {
        return Err(RelayError::new(
            RelayErrorCode::PolicyDenied,
            "browser destination is outside the pairing egress policy",
        ));
    }
    Ok(())
}

fn is_public_unicast(address: IpAddr) -> bool {
    match address {
        IpAddr::V4(address) => {
            let octets = address.octets();
            let number = u32::from(address);
            let in_range = |network: u32, mask: u32| number & mask == network & mask;
            !(address.is_private()
                || address.is_loopback()
                || address.is_link_local()
                || address.is_multicast()
                || address.is_broadcast()
                || address.is_unspecified()
                || octets[0] == 0
                || octets[0] >= 240
                || in_range(u32::from(Ipv4Addr::new(100, 64, 0, 0)), 0xffc0_0000)
                || in_range(u32::from(Ipv4Addr::new(192, 0, 0, 0)), 0xffff_ff00)
                || in_range(u32::from(Ipv4Addr::new(192, 0, 2, 0)), 0xffff_ff00)
                || in_range(u32::from(Ipv4Addr::new(198, 18, 0, 0)), 0xfffe_0000)
                || in_range(u32::from(Ipv4Addr::new(198, 51, 100, 0)), 0xffff_ff00)
                || in_range(u32::from(Ipv4Addr::new(203, 0, 113, 0)), 0xffff_ff00))
        }
        IpAddr::V6(address) => {
            let octets = address.octets();
            let global_unicast = octets[0] & 0xe0 == 0x20;
            !(address.is_loopback()
                || address.is_unspecified()
                || address.is_multicast()
                || address.is_unique_local()
                || address.is_unicast_link_local()
                || !global_unicast
                || (octets[0] == 0x20
                    && octets[1] == 0x01
                    && octets[2] == 0x0d
                    && octets[3] == 0xb8)
                || (octets[0] == 0x20 && octets[1] == 0x02))
        }
    }
}

/// A connection-liveness event for one authenticated direct QUIC peer.
///
/// These control frames contain no target, flow, or payload data. They use a
/// separate unidirectional QUIC stream, so an idle TCP or UDP relay flow cannot
/// starve peer liveness checks.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DirectPeerHeartbeat {
    /// This peer sent a liveness probe.
    Sent,
    /// This peer received an acknowledgement for one of its probes.
    Acknowledged,
}

impl DirectQuicTunnel {
    /// Returns the verified session grant for this tunnel.
    pub fn grant(&self) -> &DirectSessionGrant {
        &self.grant
    }

    /// Returns the remote QUIC socket address. This is connection metadata and
    /// must not be placed in broad audit/metric labels.
    pub fn remote_address(&self) -> SocketAddr {
        self.connection.remote_address()
    }

    /// Opens one direct TCP flow stream. The remote device must call
    /// [`Self::accept_tcp`] and validate the same grant before target access.
    pub async fn open_tcp(&self, flow_id: &str) -> Result<DirectQuicTcpFlow, RelayError> {
        self.reserve_tcp_flow()?;
        match self.open_flow(flow_id, DirectOperation::Tcp).await {
            Ok(flow) => Ok(DirectQuicTcpFlow {
                flow,
                active_tcp_flows: self.active_tcp_flows.clone(),
                sent_bytes: 0,
                received_bytes: 0,
                maximum_direction_bytes: self.grant.maximum_direction_bytes,
            }),
            Err(error) => {
                self.release_tcp_flow();
                Err(error)
            }
        }
    }

    /// Accepts one direct TCP flow stream from the peer.
    pub async fn accept_tcp(&self) -> Result<(String, DirectQuicTcpFlow), RelayError> {
        self.reserve_tcp_flow()?;
        match self.accept_flow(DirectOperation::Tcp).await {
            Ok((flow_id, flow)) => Ok((
                flow_id,
                DirectQuicTcpFlow {
                    flow,
                    active_tcp_flows: self.active_tcp_flows.clone(),
                    sent_bytes: 0,
                    received_bytes: 0,
                    maximum_direction_bytes: self.grant.maximum_direction_bytes,
                },
            )),
            Err(error) => {
                self.release_tcp_flow();
                Err(error)
            }
        }
    }

    /// Sends one ordered, association-bound UDP datagram through QUIC DATAGRAM.
    pub fn send_udp(
        &self,
        association_id: &str,
        sequence: u64,
        payload: &[u8],
    ) -> Result<(), RelayError> {
        self.require_operation(DirectOperation::Udp)?;
        if payload.len() > product_os_relay::protocol::MAX_UDP_DATAGRAM_BYTES {
            return Err(RelayError::new(
                RelayErrorCode::FrameTooLarge,
                "direct UDP datagram exceeds the relay maximum",
            ));
        }
        self.require_next_udp_sent_sequence(association_id, sequence)?;
        let fragment_count = payload
            .len()
            .max(1)
            .div_ceil(DIRECT_UDP_FRAGMENT_PAYLOAD_BYTES);
        if fragment_count > MAX_DIRECT_UDP_FRAGMENTS {
            return Err(RelayError::new(
                RelayErrorCode::FrameTooLarge,
                "direct UDP datagram requires too many QUIC fragments",
            ));
        }
        let maximum = self.connection.max_datagram_size().ok_or_else(|| {
            RelayError::new(
                RelayErrorCode::StreamError,
                "direct peer does not support QUIC DATAGRAM",
            )
        })?;
        for (fragment_index, chunk) in payload
            .chunks(DIRECT_UDP_FRAGMENT_PAYLOAD_BYTES)
            .chain((payload.is_empty()).then_some(&[][..]))
            .enumerate()
        {
            let frame = DatagramFrame {
                association_id: association_id.into(),
                sequence,
                fragment_index: u16::try_from(fragment_index).expect("bounded fragment index"),
                fragment_count: u16::try_from(fragment_count).expect("bounded fragment count"),
                payload_base64: STANDARD.encode(chunk),
            };
            let encoded = encode(&frame, MAX_DATAGRAM_FRAME_BYTES)?;
            if encoded.len() > maximum {
                return Err(RelayError::new(
                    RelayErrorCode::FrameTooLarge,
                    "direct QUIC DATAGRAM capacity is too small for relay framing",
                ));
            }
            self.connection
                .send_datagram(Bytes::from(encoded))
                .map_err(|error| {
                    RelayError::new(
                        RelayErrorCode::StreamError,
                        format!("direct UDP send failed: {error}"),
                    )
                })?;
        }
        self.record_udp_bytes(&self.udp_sent_bytes, association_id, payload.len())?;
        Ok(())
    }

    /// Receives one association-bound UDP datagram from QUIC DATAGRAM.
    pub async fn receive_udp(&self) -> Result<DirectUdpDatagram, RelayError> {
        self.require_operation(DirectOperation::Udp)?;
        loop {
            let encoded = self.connection.read_datagram().await.map_err(|error| {
                RelayError::new(
                    RelayErrorCode::StreamError,
                    format!("direct UDP receive failed: {error}"),
                )
            })?;
            if encoded.len() > MAX_DATAGRAM_FRAME_BYTES {
                return Err(RelayError::new(
                    RelayErrorCode::FrameTooLarge,
                    "direct UDP frame exceeds the relay maximum",
                ));
            }
            let frame: DatagramFrame = decode(&encoded)?;
            valid_flow_id(&frame.association_id)?;
            let payload = STANDARD.decode(&frame.payload_base64).map_err(|_| {
                RelayError::new(
                    RelayErrorCode::MalformedFrame,
                    "direct UDP payload is invalid",
                )
            })?;
            if payload.len() > product_os_relay::protocol::MAX_UDP_DATAGRAM_BYTES {
                return Err(RelayError::new(
                    RelayErrorCode::FrameTooLarge,
                    "direct UDP datagram exceeds the relay maximum",
                ));
            }
            let Some(payload) = self.insert_udp_fragment(frame, payload)? else {
                continue;
            };
            self.record_udp_bytes(
                &self.udp_received_bytes,
                &payload.association_id,
                payload.payload.len(),
            )?;
            return Ok(DirectUdpDatagram {
                association_id: payload.association_id,
                sequence: payload.sequence,
                payload: payload.payload,
            });
        }
    }

    /// Closes the whole direct peer tunnel and its active streams.
    pub fn close(&self) {
        self.connection
            .close(0_u32.into(), b"relay direct tunnel closed");
    }

    /// Maintains application-level liveness probes for this authenticated
    /// connection until the connection closes. Both peers run this routine.
    /// The callback is deliberately aggregate-only and never receives peer or
    /// destination metadata.
    pub async fn maintain_peer_heartbeats(
        &self,
        interval: Duration,
        observer: Arc<dyn Fn(DirectPeerHeartbeat) + Send + Sync>,
    ) -> Result<(), RelayError> {
        if interval.is_zero() {
            return Err(RelayError::new(
                RelayErrorCode::InvalidMessage,
                "direct heartbeat interval must be positive",
            ));
        }
        let mut ticker = tokio::time::interval(interval);
        // Do not create an immediate probe: successful mutual TLS is already
        // a liveness proof and the first periodic probe should be meaningful.
        ticker.tick().await;
        let mut next_sequence = 0_u64;
        loop {
            tokio::select! {
                _ = ticker.tick() => {
                    let sequence = next_sequence;
                    next_sequence = next_sequence.saturating_add(1);
                    self.send_peer_heartbeat(ControlFrame::Heartbeat { sequence }).await?;
                    observer(DirectPeerHeartbeat::Sent);
                }
                incoming = self.connection.accept_uni() => {
                    let mut receive = incoming.map_err(|_| RelayError::new(
                        RelayErrorCode::StreamError,
                        "direct heartbeat receive failed",
                    ))?;
                    match read_frame(&mut receive).await? {
                        ControlFrame::Heartbeat { sequence } => {
                            self.send_peer_heartbeat(ControlFrame::HeartbeatAcknowledged { sequence }).await?;
                        }
                        ControlFrame::HeartbeatAcknowledged { .. } => observer(DirectPeerHeartbeat::Acknowledged),
                        _ => return Err(RelayError::new(
                            RelayErrorCode::MalformedFrame,
                            "direct heartbeat stream contained an invalid frame",
                        )),
                    }
                }
            }
        }
    }

    async fn send_peer_heartbeat(&self, frame: ControlFrame) -> Result<(), RelayError> {
        let mut send = self.connection.open_uni().await.map_err(|_| {
            RelayError::new(RelayErrorCode::StreamError, "direct heartbeat open failed")
        })?;
        write_frame(&mut send, &frame).await?;
        send.finish().map_err(|_| {
            RelayError::new(RelayErrorCode::StreamError, "direct heartbeat close failed")
        })
    }

    fn require_operation(&self, expected: DirectOperation) -> Result<(), RelayError> {
        if self.grant.operation != expected {
            return Err(RelayError::new(
                RelayErrorCode::CapabilityDenied,
                "direct session grant does not permit this flow operation",
            ));
        }
        Ok(())
    }

    fn record_udp_bytes(
        &self,
        counters: &Mutex<HashMap<String, u64>>,
        association_id: &str,
        bytes: usize,
    ) -> Result<(), RelayError> {
        let mut counters = counters.lock().map_err(|_| {
            RelayError::new(
                RelayErrorCode::ClientUnavailable,
                "direct UDP accounting state unavailable",
            )
        })?;
        let total = counters.entry(association_id.into()).or_default();
        *total = total.saturating_add(u64::try_from(bytes).unwrap_or(u64::MAX));
        if *total > self.grant.maximum_direction_bytes {
            return Err(RelayError::new(
                RelayErrorCode::SizeLimitExceeded,
                "direct UDP association exceeds directional byte limit",
            ));
        }
        Ok(())
    }

    fn require_next_udp_sent_sequence(
        &self,
        association_id: &str,
        sequence: u64,
    ) -> Result<(), RelayError> {
        claim_next_udp_sent_sequence(&self.udp_next_sent_sequence, association_id, sequence)
    }

    fn require_monotonic_udp_received_sequence(
        &self,
        association_id: &str,
        sequence: u64,
    ) -> Result<(), RelayError> {
        claim_monotonic_udp_received_sequence(
            &self.udp_last_received_sequence,
            association_id,
            sequence,
        )
    }

    fn insert_udp_fragment(
        &self,
        frame: DatagramFrame,
        payload: Vec<u8>,
    ) -> Result<Option<ReassembledDatagram>, RelayError> {
        let count = usize::from(frame.fragment_count);
        let index = usize::from(frame.fragment_index);
        if count == 0 || count > MAX_DIRECT_UDP_FRAGMENTS || index >= count {
            return Err(RelayError::new(
                RelayErrorCode::MalformedFrame,
                "direct UDP fragment metadata is invalid",
            ));
        }
        if count == 1 {
            self.require_monotonic_udp_received_sequence(&frame.association_id, frame.sequence)?;
            return Ok(Some(ReassembledDatagram {
                association_id: frame.association_id,
                sequence: frame.sequence,
                payload,
            }));
        }
        let mut pending = self.udp_reassembly.lock().map_err(|_| {
            RelayError::new(
                RelayErrorCode::ClientUnavailable,
                "direct UDP reassembly state unavailable",
            )
        })?;
        let replace = pending
            .get(&frame.association_id)
            .is_none_or(|entry| entry.sequence != frame.sequence);
        if replace {
            pending.insert(
                frame.association_id.clone(),
                DatagramReassembly::new(frame.sequence, count),
            );
        }
        let entry = pending
            .get_mut(&frame.association_id)
            .expect("fragment state inserted");
        if entry.fragments[index].is_none() {
            entry.received_bytes = entry.received_bytes.saturating_add(payload.len());
            if entry.received_bytes > product_os_relay::protocol::MAX_UDP_DATAGRAM_BYTES {
                pending.remove(&frame.association_id);
                return Err(RelayError::new(
                    RelayErrorCode::FrameTooLarge,
                    "reassembled direct UDP datagram exceeds relay maximum",
                ));
            }
            entry.fragments[index] = Some(payload);
            entry.received_count = entry.received_count.saturating_add(1);
        }
        if entry.received_count != count {
            return Ok(None);
        }
        let entry = pending
            .remove(&frame.association_id)
            .expect("completed fragment state exists");
        self.require_monotonic_udp_received_sequence(&frame.association_id, frame.sequence)?;
        let mut payload = Vec::with_capacity(entry.received_bytes);
        for fragment in entry.fragments {
            payload.extend(fragment.expect("completed fragment is present"));
        }
        Ok(Some(ReassembledDatagram {
            association_id: frame.association_id,
            sequence: frame.sequence,
            payload,
        }))
    }

    fn reserve_tcp_flow(&self) -> Result<(), RelayError> {
        self.active_tcp_flows
            .fetch_update(Ordering::AcqRel, Ordering::Acquire, |active| {
                (active < self.grant.maximum_flows).then_some(active.saturating_add(1))
            })
            .map(|_| ())
            .map_err(|_| {
                RelayError::new(
                    RelayErrorCode::QuotaExceeded,
                    "direct session grant flow limit reached",
                )
            })
    }

    fn release_tcp_flow(&self) {
        let _ = self
            .active_tcp_flows
            .fetch_update(Ordering::AcqRel, Ordering::Acquire, |active| {
                active.checked_sub(1)
            });
    }

    async fn open_flow(
        &self,
        flow_id: &str,
        operation: DirectOperation,
    ) -> Result<DirectQuicFlow, RelayError> {
        self.require_operation(operation)?;
        valid_flow_id(flow_id)?;
        let (mut send, receive) = self.connection.open_bi().await.map_err(|_| {
            RelayError::new(RelayErrorCode::ClientUnavailable, "direct flow open failed")
        })?;
        write_frame(
            &mut send,
            &ControlFrame::OpenFlow {
                flow_id: flow_id.into(),
                grant_id: self.grant.grant_id.clone(),
                operation,
            },
        )
        .await?;
        // The mutually authenticated QUIC connection and signed OpenFlow
        // frame are the admission protocol. Do not wait for a second control
        // acknowledgement on this same duplex byte stream: mobile peers can
        // legitimately wait for the first payload before scheduling a return
        // write, producing a circular wait. A relay that rejects the grant or
        // cannot open its bound target resets this one flow, so it remains
        // fail-closed without an acknowledgement round trip.
        Ok(DirectQuicFlow { send, receive })
    }

    async fn accept_flow(
        &self,
        expected_operation: DirectOperation,
    ) -> Result<(String, DirectQuicFlow), RelayError> {
        self.require_operation(expected_operation)?;
        let (mut send, mut receive) = self.connection.accept_bi().await.map_err(|_| {
            RelayError::new(
                RelayErrorCode::StreamError,
                "direct peer stream acceptance failed",
            )
        })?;
        let frame = read_frame(&mut receive).await?;
        let ControlFrame::OpenFlow {
            flow_id,
            grant_id,
            operation,
        } = frame
        else {
            return Err(RelayError::new(
                RelayErrorCode::MalformedFrame,
                "direct peer opened an invalid flow",
            ));
        };
        if grant_id != self.grant.grant_id || operation != expected_operation {
            write_frame(
                &mut send,
                &ControlFrame::Error {
                    code: "grant_mismatch".into(),
                },
            )
            .await?;
            return Err(RelayError::new(
                RelayErrorCode::Unauthorized,
                "direct flow is not bound to this grant",
            ));
        }
        valid_flow_id(&flow_id)?;
        Ok((flow_id, DirectQuicFlow { send, receive }))
    }
}

fn claim_next_udp_sent_sequence(
    sequences: &Mutex<HashMap<String, u64>>,
    association_id: &str,
    sequence: u64,
) -> Result<(), RelayError> {
    let mut sequences = sequences.lock().map_err(|_| {
        RelayError::new(
            RelayErrorCode::ClientUnavailable,
            "direct UDP sequencing state unavailable",
        )
    })?;
    let expected = sequences.entry(association_id.into()).or_insert(0);
    if sequence != *expected {
        return Err(RelayError::new(
            RelayErrorCode::InvalidMessage,
            "direct UDP datagram sequence is not monotonic",
        ));
    }
    *expected = expected.saturating_add(1);
    Ok(())
}

fn claim_monotonic_udp_received_sequence(
    sequences: &Mutex<HashMap<String, u64>>,
    association_id: &str,
    sequence: u64,
) -> Result<(), RelayError> {
    let mut sequences = sequences.lock().map_err(|_| {
        RelayError::new(
            RelayErrorCode::ClientUnavailable,
            "direct UDP sequencing state unavailable",
        )
    })?;
    if let Some(last) = sequences.get(association_id) {
        if sequence <= *last {
            return Err(RelayError::new(
                RelayErrorCode::InvalidMessage,
                "direct UDP datagram sequence was replayed or reordered",
            ));
        }
    }
    sequences.insert(association_id.into(), sequence);
    Ok(())
}

/// A direct full-duplex QUIC stream carrying one TCP flow.
pub struct DirectQuicTcpFlow {
    flow: DirectQuicFlow,
    active_tcp_flows: Arc<AtomicU32>,
    sent_bytes: u64,
    received_bytes: u64,
    maximum_direction_bytes: u64,
}

impl DirectQuicTcpFlow {
    /// Writes bytes in the local-to-peer direction.
    pub async fn write(&mut self, bytes: &[u8]) -> Result<(), RelayError> {
        self.sent_bytes = self
            .sent_bytes
            .saturating_add(u64::try_from(bytes.len()).unwrap_or(u64::MAX));
        if self.sent_bytes > self.maximum_direction_bytes {
            return Err(RelayError::new(
                RelayErrorCode::SizeLimitExceeded,
                "direct TCP flow exceeds directional byte limit",
            ));
        }
        self.flow.send.write_all(bytes).await.map_err(|error| {
            RelayError::new(
                RelayErrorCode::StreamError,
                format!("direct TCP write failed: {error}"),
            )
        })
    }

    /// Reads up to `maximum` bytes. An empty result is EOF after peer half-close.
    pub async fn read(&mut self, maximum: usize) -> Result<Vec<u8>, RelayError> {
        if maximum == 0 {
            return Ok(Vec::new());
        }
        let mut buffer = vec![0; maximum];
        let Some(chunk) = self
            .flow
            .receive
            .read_chunk(maximum, true)
            .await
            .map_err(|error| {
                RelayError::new(
                    RelayErrorCode::StreamError,
                    format!("direct TCP read failed: {error}"),
                )
            })?
        else {
            return Ok(Vec::new());
        };
        self.received_bytes = self
            .received_bytes
            .saturating_add(u64::try_from(chunk.bytes.len()).unwrap_or(u64::MAX));
        if self.received_bytes > self.maximum_direction_bytes {
            return Err(RelayError::new(
                RelayErrorCode::SizeLimitExceeded,
                "direct TCP flow exceeds directional byte limit",
            ));
        }
        buffer[..chunk.bytes.len()].copy_from_slice(&chunk.bytes);
        buffer.truncate(chunk.bytes.len());
        Ok(buffer)
    }

    /// Half-closes the local write direction while retaining peer reads.
    pub fn shutdown_write(&mut self) -> Result<(), RelayError> {
        self.flow.send.finish().map_err(|_| {
            RelayError::new(RelayErrorCode::StreamError, "direct TCP half-close failed")
        })
    }

    /// Cancels the TCP flow in both directions.
    pub fn close(&mut self) {
        let _ = self.flow.send.reset(0_u32.into());
        let _ = self.flow.receive.stop(0_u32.into());
    }
}

impl Drop for DirectQuicTcpFlow {
    fn drop(&mut self) {
        let _ = self
            .active_tcp_flows
            .fetch_update(Ordering::AcqRel, Ordering::Acquire, |active| {
                active.checked_sub(1)
            });
    }
}

/// Bridges one accepted local agent TCP stream into a newly opened direct QUIC
/// flow. The remote device can connect only to the target bound in the signed
/// grant; the gateway is not involved after the tunnel is established.
pub async fn bridge_agent_tcp(
    tunnel: &DirectQuicTunnel,
    flow_id: &str,
    local: TcpStream,
) -> Result<(), RelayError> {
    let direct = tunnel.open_tcp(flow_id).await?;
    bridge_tcp(local, direct, Arc::new(|_, _| {})).await
}

/// Direction of aggregate bytes observed while bridging a device TCP flow.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DirectTcpTrafficDirection {
    /// Bytes read from the device peer and written to the authorized target.
    DeviceToTarget,
    /// Bytes read from the authorized target and written to the device peer.
    TargetToDevice,
}

/// Accepts direct TCP flows at the relay participant and bridges each one to
/// the exact authority bound in the verified session grant.
///
/// The caller owns the enclosing tunnel lifetime. A target-connect failure
/// resets only that flow and does not create any fallback connection.
pub async fn serve_relay_tcp(tunnel: DirectQuicTunnel) -> Result<(), RelayError> {
    serve_relay_tcp_with_observer(tunnel, Arc::new(|_, _| {})).await
}

/// Like [`serve_relay_tcp`], while reporting aggregate byte movements to the
/// caller. The observer receives no target, payload, flow, or peer metadata.
pub async fn serve_relay_tcp_with_observer(
    tunnel: DirectQuicTunnel,
    observer: Arc<dyn Fn(DirectTcpTrafficDirection, u64) + Send + Sync>,
) -> Result<(), RelayError> {
    tunnel.require_operation(DirectOperation::Tcp)?;
    loop {
        let (_flow_id, mut direct) = tunnel.accept_tcp().await?;
        let target = tunnel.grant.target.clone();
        let observer = observer.clone();
        tokio::spawn(async move {
            let local = match TcpStream::connect(&target).await {
                Ok(local) => local,
                Err(_) => {
                    eprintln!("[direct-relay] relay target TCP connection failed");
                    direct.close();
                    return;
                }
            };
            if let Err(error) = bridge_tcp(local, direct, observer).await {
                eprintln!(
                    "[direct-relay] relay direct TCP flow failed: {}",
                    error.message
                );
                // A flow-level transport or target failure is deliberately
                // contained to this stream. The peer tunnel may multiplex
                // other independently authorized flows.
            }
        });
    }
}

async fn bridge_tcp(
    mut local: TcpStream,
    mut direct: DirectQuicTcpFlow,
    observer: Arc<dyn Fn(DirectTcpTrafficDirection, u64) + Send + Sync>,
) -> Result<(), RelayError> {
    const COPY_BUFFER_BYTES: usize = 64 * 1024;
    let mut local_open = true;
    let mut direct_open = true;
    let mut local_buffer = vec![0_u8; COPY_BUFFER_BYTES];

    while local_open || direct_open {
        tokio::select! {
            read = local.read(&mut local_buffer), if local_open => {
                let bytes = read.map_err(|_| {
                    RelayError::new(RelayErrorCode::StreamError, "local TCP read failed")
                })?;
                if bytes == 0 {
                    direct.shutdown_write()?;
                    local_open = false;
                } else {
                    direct.write(&local_buffer[..bytes]).await?;
                    observer(DirectTcpTrafficDirection::DeviceToTarget, bytes as u64);
                }
            }
            received = direct.read(COPY_BUFFER_BYTES), if direct_open => {
                let bytes = received?;
                if bytes.is_empty() {
                    local.shutdown().await.map_err(|_| {
                        RelayError::new(RelayErrorCode::StreamError, "local TCP half-close failed")
                    })?;
                    direct_open = false;
                } else {
                    local.write_all(&bytes).await.map_err(|_| {
                        RelayError::new(RelayErrorCode::StreamError, "local TCP write failed")
                    })?;
                    observer(DirectTcpTrafficDirection::TargetToDevice, bytes.len() as u64);
                }
            }
        }
    }
    Ok(())
}

/// Bridges one connected local UDP association through a direct tunnel.
///
/// This helper owns the tunnel's DATAGRAM receive loop, so callers must use
/// one instance per tunnel. A pooled agent should multiplex local associations
/// through a single owner rather than start competing readers.
pub async fn bridge_agent_udp_association(
    tunnel: DirectQuicTunnel,
    association_id: String,
    local: UdpSocket,
) -> Result<(), RelayError> {
    tunnel.require_operation(DirectOperation::Udp)?;
    valid_flow_id(&association_id)?;
    let mut next_sequence = 0_u64;
    let mut buffer = vec![0_u8; product_os_relay::protocol::MAX_UDP_DATAGRAM_BYTES];
    loop {
        tokio::select! {
            received = local.recv(&mut buffer) => {
                let count = received.map_err(|_| {
                    RelayError::new(RelayErrorCode::StreamError, "local UDP receive failed")
                })?;
                tunnel.send_udp(&association_id, next_sequence, &buffer[..count])?;
                next_sequence = next_sequence.saturating_add(1);
            }
            datagram = tunnel.receive_udp() => {
                let datagram = datagram?;
                if datagram.association_id == association_id {
                    local.send(&datagram.payload).await.map_err(|_| {
                        RelayError::new(RelayErrorCode::StreamError, "local UDP send failed")
                    })?;
                }
            }
        }
    }
}

/// Runs the relay-side UDP association multiplexer for one verified tunnel.
///
/// Each new association is connected only to the target authority in the
/// signed grant. The one tunnel-wide QUIC DATAGRAM reader routes packets to a
/// bounded per-association worker, so multiple relay target sockets never
/// race to consume the same peer datagram.
pub async fn serve_relay_udp(tunnel: DirectQuicTunnel) -> Result<(), RelayError> {
    serve_relay_udp_with_observer(tunnel, Arc::new(|_, _| {})).await
}

/// Runs the relay-side UDP association multiplexer while reporting aggregate
/// byte movement. The observer receives neither target metadata nor payload.
pub async fn serve_relay_udp_with_observer(
    tunnel: DirectQuicTunnel,
    observer: Arc<dyn Fn(DirectTcpTrafficDirection, u64) + Send + Sync>,
) -> Result<(), RelayError> {
    tunnel.require_operation(DirectOperation::Udp)?;
    let target = tunnel.grant.target.clone();
    let maximum_associations = usize::try_from(tunnel.grant.maximum_flows).unwrap_or(usize::MAX);
    // A healthy direct tunnel can outlive an individual UDP association by a
    // large margin.  Bound target sockets independently so a peer cannot
    // retain one socket/channel per historical DNS or QUIC destination until
    // grant expiry.  Target-initiated packets refresh the same activity clock.
    const UDP_ASSOCIATION_IDLE_TIMEOUT: Duration = Duration::from_secs(120);
    struct Association {
        sender: mpsc::Sender<Vec<u8>>,
        last_activity: Instant,
    }
    let mut associations = HashMap::<String, Association>::new();
    let (activity_sender, mut activity_receiver) = mpsc::unbounded_channel::<String>();
    let mut idle_reaper = tokio::time::interval(UDP_ASSOCIATION_IDLE_TIMEOUT);
    // The immediate first interval tick is harmless and makes the timer's
    // cadence independent of when the first association is opened.
    idle_reaper.tick().await;

    loop {
        tokio::select! {
            datagram = tunnel.receive_udp() => {
                let datagram = datagram?;
                let sender = if let Some(association) = associations.get_mut(&datagram.association_id) {
                    association.last_activity = Instant::now();
                    association.sender.clone()
                } else {
                    if associations.len() >= maximum_associations {
                        return Err(RelayError::new(
                            RelayErrorCode::QuotaExceeded,
                            "direct session grant association limit reached",
                        ));
                    }
                    let socket = UdpSocket::bind("0.0.0.0:0").await.map_err(|_| {
                        RelayError::new(
                            RelayErrorCode::ClientUnavailable,
                            "could not bind relay UDP target socket",
                        )
                    })?;
                    socket.connect(&target).await.map_err(|_| {
                        RelayError::new(
                            RelayErrorCode::ClientUnavailable,
                            "could not connect relay UDP target socket",
                        )
                    })?;
                    let (sender, mut receiver) = mpsc::channel::<Vec<u8>>(64);
                    let outbound = tunnel.clone();
                    let association_id = datagram.association_id.clone();
                    let worker_activity = activity_sender.clone();
                    let observer = observer.clone();
                    tokio::spawn(async move {
                        let mut next_sequence = 0_u64;
                        let mut buffer = vec![0_u8; product_os_relay::protocol::MAX_UDP_DATAGRAM_BYTES];
                        loop {
                            tokio::select! {
                                payload = receiver.recv() => match payload {
                                    Some(payload) => {
                                        if socket.send(&payload).await.is_err() {
                                            break;
                                        }
                                        observer(DirectTcpTrafficDirection::DeviceToTarget, payload.len() as u64);
                                        let _ = worker_activity.send(association_id.clone());
                                    }
                                    None => break,
                                },
                                received = socket.recv(&mut buffer) => match received {
                                    Ok(count) => {
                                        if outbound.send_udp(&association_id, next_sequence, &buffer[..count]).is_err() {
                                            break;
                                        }
                                        observer(DirectTcpTrafficDirection::TargetToDevice, count as u64);
                                        next_sequence = next_sequence.saturating_add(1);
                                        let _ = worker_activity.send(association_id.clone());
                                    }
                                    Err(_) => break,
                                },
                            }
                        }
                    });
                    associations.insert(
                        datagram.association_id.clone(),
                        Association { sender: sender.clone(), last_activity: Instant::now() },
                    );
                    sender
                };
                sender.send(datagram.payload).await.map_err(|_| {
                    RelayError::new(
                        RelayErrorCode::StreamError,
                        "direct UDP association worker stopped",
                    )
                })?;
            }
            Some(association_id) = activity_receiver.recv() => {
                if let Some(association) = associations.get_mut(&association_id) {
                    association.last_activity = Instant::now();
                }
            }
            _ = idle_reaper.tick() => {
                associations.retain(|_, association| {
                    association.last_activity.elapsed() < UDP_ASSOCIATION_IDLE_TIMEOUT
                });
            }
        }
    }
}

/// A received direct UDP datagram.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DirectUdpDatagram {
    /// Stable UDP association identifier.
    pub association_id: String,
    /// Monotonic sequence in the sender's direction.
    pub sequence: u64,
    /// Datagram bytes.
    pub payload: Vec<u8>,
}

/// Connects a selected relay participant to the approved ingress-agent
/// endpoint and completes the signed-grant handshake. TLS peer authentication
/// must already be configured on `endpoint`; this function validates the local
/// device's application-level grant binding.
/// Connects as either authorized direct peer and verifies the local role from
/// the signed grant. Mobile agents use `IngressAgent`; legacy mobile relays
/// use `DeviceParticipant`.
#[allow(clippy::too_many_arguments)]
pub async fn connect_peer(
    endpoint: &quinn::Endpoint,
    remote: SocketAddr,
    server_name: &str,
    encoded_grant: &str,
    verifier: &dyn DirectSessionGrantVerifier,
    validation: &DirectGrantValidation<'_>,
    local_role: DirectPeerRole,
    local_identity: &DirectPeerIdentity,
) -> Result<DirectQuicTunnel, RelayError> {
    #[cfg(feature = "distributed-tracing")]
    let span = {
        static DESCRIPTOR: product_os_log_trace::spans::SpanDescriptor =
            product_os_log_trace::spans::SpanDescriptor::new(
                "product_os.relay_direct_transport.connect_peer",
                product_os_log_trace::spans::SpanKind::Client,
                &[],
            );
        product_os_log_trace::opentelemetry::start_span(&DESCRIPTOR)
    };
    let operation = async {
        let grant = verifier.verify(encoded_grant)?;
        grant.validate_peer(validation, local_role, local_identity)?;
        if grant.dial_role != product_os_relay::direct::DirectDialRole::AgentDialsRelay
            || local_role != DirectPeerRole::IngressAgent
        {
            return Err(RelayError::new(
                RelayErrorCode::Unauthorized,
                "only an authorized ingress agent may initiate a direct relay tunnel",
            ));
        }
        let connection = endpoint
            .connect(remote, server_name)
            .map_err(|_| {
                RelayError::new(
                    RelayErrorCode::ClientUnavailable,
                    "direct peer connect failed",
                )
            })?
            .await
            .map_err(|error| {
                RelayError::new(
                    RelayErrorCode::ClientUnavailable,
                    format!("direct peer handshake failed: {error}"),
                )
            })?;
        let remote_identity = match local_role {
            DirectPeerRole::IngressAgent => &grant.relay,
            DirectPeerRole::RelayParticipant => &grant.agent,
        };
        validate_peer_certificate(&connection, remote_identity)?;
        let (mut send, mut receive) = connection.open_bi().await.map_err(|_| {
            RelayError::new(
                RelayErrorCode::ClientUnavailable,
                "direct authentication stream failed",
            )
        })?;
        write_frame(
            &mut send,
            &ControlFrame::Authenticate {
                encoded_grant: encoded_grant.into(),
            },
        )
        .await?;
        match read_frame(&mut receive).await? {
            ControlFrame::Authenticated { assignment_id }
                if assignment_id == grant.assignment_id =>
            {
                Ok(DirectQuicTunnel {
                    connection,
                    _client_endpoint: Some(endpoint.clone()),
                    grant,
                    active_tcp_flows: Arc::new(AtomicU32::new(0)),
                    udp_sent_bytes: Arc::new(Mutex::new(HashMap::new())),
                    udp_received_bytes: Arc::new(Mutex::new(HashMap::new())),
                    udp_next_sent_sequence: Arc::new(Mutex::new(HashMap::new())),
                    udp_last_received_sequence: Arc::new(Mutex::new(HashMap::new())),
                    udp_reassembly: Arc::new(Mutex::new(HashMap::new())),
                })
            }
            ControlFrame::Error { code } => Err(RelayError::new(
                RelayErrorCode::Unauthorized,
                format!("direct peer rejected the session grant: {code}"),
            )),
            _ => Err(RelayError::new(
                RelayErrorCode::MalformedFrame,
                "direct peer returned an invalid authentication acknowledgement",
            )),
        }
    };
    #[cfg(feature = "distributed-tracing")]
    let operation = span.instrument_result(operation);
    operation.await
}

/// The mobile relay dials the gateway-approved browser agent endpoint with a
/// distinct persistent browser-pair grant.
///
/// Only the selected relay may dial. Peer certificate identity and the
/// grant are both checked before this method returns a live session.
#[allow(clippy::too_many_arguments)]
pub async fn connect_browser_agent_pair(
    endpoint: &quinn::Endpoint,
    remote: SocketAddr,
    server_name: &str,
    encoded_grant: &str,
    verifier: &dyn BrowserAgentPairingGrantVerifier,
    validation: &BrowserPairingGrantValidation<'_>,
    local_role: DirectPeerRole,
    local_identity: &DirectPeerIdentity,
) -> Result<BrowserAgentPairQuicSession, RelayError> {
    #[cfg(feature = "distributed-tracing")]
    let span = {
        static DESCRIPTOR: product_os_log_trace::spans::SpanDescriptor =
            product_os_log_trace::spans::SpanDescriptor::new(
                "product_os.relay_direct_transport.connect_browser_agent_pair",
                product_os_log_trace::spans::SpanKind::Client,
                &[],
            );
        product_os_log_trace::opentelemetry::start_span(&DESCRIPTOR)
    };
    let operation = async {
        connect_browser_agent_pair_with_diagnostics(
            endpoint,
            remote,
            server_name,
            encoded_grant,
            verifier,
            validation,
            local_role,
            local_identity,
            |_| {},
        )
        .await
    };
    #[cfg(feature = "distributed-tracing")]
    let operation = span.instrument_result(operation);
    operation.await
}

/// Connects a mobile relay to its approved browser agent while reporting
/// fixed, non-sensitive progress phases to an optional diagnostics callback.
/// The callback receives no endpoint, identity, certificate, or grant data.
#[allow(clippy::too_many_arguments)]
pub async fn connect_browser_agent_pair_with_diagnostics(
    endpoint: &quinn::Endpoint,
    remote: SocketAddr,
    server_name: &str,
    encoded_grant: &str,
    verifier: &dyn BrowserAgentPairingGrantVerifier,
    validation: &BrowserPairingGrantValidation<'_>,
    local_role: DirectPeerRole,
    local_identity: &DirectPeerIdentity,
    mut report_phase: impl FnMut(&'static str),
) -> Result<BrowserAgentPairQuicSession, RelayError> {
    report_phase("grant_verification");
    let grant = verifier.verify(encoded_grant)?;
    report_phase("grant_validation");
    grant.validate_peer(validation, local_role, local_identity)?;
    if grant.dial_role != DirectDialRole::RelayDialsAgent
        || local_role != DirectPeerRole::RelayParticipant
    {
        return Err(RelayError::new(
            RelayErrorCode::Unauthorized,
            "only the authorized mobile relay may initiate a persistent pair",
        ));
    }
    report_phase("quic_dial_setup");
    let connecting = endpoint.connect(remote, server_name).map_err(|_| {
        RelayError::new(
            RelayErrorCode::ClientUnavailable,
            "browser pair connect failed",
        )
    })?;
    report_phase("quic_handshake");
    let connection = connecting.await.map_err(|_| {
        RelayError::new(
            RelayErrorCode::ClientUnavailable,
            "browser pair handshake failed",
        )
    })?;
    report_phase("peer_certificate_validation");
    validate_peer_certificate(&connection, &grant.agent)?;
    report_phase("control_stream_open");
    let (mut send, mut receive) = connection.open_bi().await.map_err(|_| {
        RelayError::new(
            RelayErrorCode::ClientUnavailable,
            "browser pair authentication stream failed",
        )
    })?;
    report_phase("authentication_frame_write");
    write_frame(
        &mut send,
        &ControlFrame::AuthenticateBrowserPair {
            encoded_grant: encoded_grant.into(),
        },
    )
    .await?;
    report_phase("authentication_ack_read");
    match read_frame(&mut receive).await? {
        ControlFrame::BrowserPairAuthenticated { pairing_id } if pairing_id == grant.pairing_id => {
            report_phase("session_ready");
            Ok(BrowserAgentPairQuicSession {
                connection,
                _client_endpoint: Some(endpoint.clone()),
                grant,
                active_egress_flows: Arc::new(AtomicU32::new(0)),
                pair_egress_bytes: Arc::new(AtomicU64::new(0)),
            })
        }
        ControlFrame::Error { .. } => Err(RelayError::new(
            RelayErrorCode::Unauthorized,
            "browser agent rejected the browser pairing grant",
        )),
        _ => Err(RelayError::new(
            RelayErrorCode::MalformedFrame,
            "mobile relay returned an invalid browser-pair acknowledgement",
        )),
    }
}

/// Accepts a relay-initiated persistent browser pair at the agent listener.
pub async fn accept_browser_agent_pair(
    incoming: quinn::Incoming,
    verifier: Arc<dyn BrowserAgentPairingGrantVerifier>,
    validation: BrowserPairingGrantValidation<'_>,
    local_role: DirectPeerRole,
    local_identity: DirectPeerIdentity,
) -> Result<BrowserAgentPairQuicSession, RelayError> {
    let connection = incoming.await.map_err(|_| {
        RelayError::new(
            RelayErrorCode::ClientUnavailable,
            "browser peer handshake failed",
        )
    })?;
    let (mut send, mut receive) = connection.accept_bi().await.map_err(|_| {
        RelayError::new(
            RelayErrorCode::MalformedFrame,
            "browser peer sent no pairing grant",
        )
    })?;
    let ControlFrame::AuthenticateBrowserPair { encoded_grant } = read_frame(&mut receive).await?
    else {
        return Err(RelayError::new(
            RelayErrorCode::MalformedFrame,
            "browser peer did not present a pairing grant",
        ));
    };
    let grant = match verifier.verify(&encoded_grant) {
        Ok(grant) => grant,
        Err(error) => {
            let _ = write_frame(
                &mut send,
                &ControlFrame::Error {
                    code: "grant_invalid".into(),
                },
            )
            .await;
            return Err(error);
        }
    };
    if let Err(error) = grant.validate_peer(&validation, local_role, &local_identity) {
        let _ = write_frame(
            &mut send,
            &ControlFrame::Error {
                code: "grant_binding_invalid".into(),
            },
        )
        .await;
        return Err(error);
    }
    if grant.dial_role != DirectDialRole::RelayDialsAgent
        || local_role != DirectPeerRole::IngressAgent
    {
        let _ = write_frame(
            &mut send,
            &ControlFrame::Error {
                code: "dial_role_invalid".into(),
            },
        )
        .await;
        return Err(RelayError::new(
            RelayErrorCode::Unauthorized,
            "browser agent accepts only relay-initiated browser pairs",
        ));
    }
    if let Err(error) = validate_peer_certificate(&connection, &grant.relay) {
        let _ = write_frame(
            &mut send,
            &ControlFrame::Error {
                code: "peer_identity_invalid".into(),
            },
        )
        .await;
        return Err(error);
    }
    write_frame(
        &mut send,
        &ControlFrame::BrowserPairAuthenticated {
            pairing_id: grant.pairing_id.clone(),
        },
    )
    .await?;
    Ok(BrowserAgentPairQuicSession {
        connection,
        _client_endpoint: None,
        grant,
        active_egress_flows: Arc::new(AtomicU32::new(0)),
        pair_egress_bytes: Arc::new(AtomicU64::new(0)),
    })
}

/// Connects as the selected relay participant.
pub async fn connect_device(
    endpoint: &quinn::Endpoint,
    remote: SocketAddr,
    server_name: &str,
    encoded_grant: &str,
    verifier: &dyn DirectSessionGrantVerifier,
    validation: &DirectGrantValidation<'_>,
    device_identity: &DirectPeerIdentity,
) -> Result<DirectQuicTunnel, RelayError> {
    connect_peer(
        endpoint,
        remote,
        server_name,
        encoded_grant,
        verifier,
        validation,
        DirectPeerRole::RelayParticipant,
        device_identity,
    )
    .await
}

/// Accepts as the selected relay participant and verifies the opposite grant
/// identity from mutual TLS before accepting the authenticated stream.
pub async fn accept_peer(
    incoming: quinn::Incoming,
    verifier: Arc<dyn DirectSessionGrantVerifier>,
    validation: DirectGrantValidation<'_>,
    local_role: DirectPeerRole,
    local_identity: DirectPeerIdentity,
) -> Result<DirectQuicTunnel, RelayError> {
    #[cfg(feature = "distributed-tracing")]
    let span = {
        static DESCRIPTOR: product_os_log_trace::spans::SpanDescriptor =
            product_os_log_trace::spans::SpanDescriptor::new(
                "product_os.relay_direct_transport.accept_peer",
                product_os_log_trace::spans::SpanKind::Server,
                &[],
            );
        product_os_log_trace::opentelemetry::start_span(&DESCRIPTOR)
    };
    let operation = async {
        let connection = incoming.await.map_err(|error| {
            RelayError::new(
                RelayErrorCode::ClientUnavailable,
                format!("direct peer handshake failed: {error}"),
            )
        })?;
        let (mut send, mut receive) = connection.accept_bi().await.map_err(|_| {
            RelayError::new(
                RelayErrorCode::MalformedFrame,
                "direct peer sent no authentication stream",
            )
        })?;
        let ControlFrame::Authenticate { encoded_grant } = read_frame(&mut receive).await? else {
            return Err(RelayError::new(
                RelayErrorCode::MalformedFrame,
                "direct peer did not authenticate",
            ));
        };
        let grant = match verifier.verify(&encoded_grant) {
            Ok(grant) => grant,
            Err(error) => {
                let _ = write_frame(
                    &mut send,
                    &ControlFrame::Error {
                        code: "grant_signature_invalid".into(),
                    },
                )
                .await;
                return Err(error);
            }
        };
        if let Err(error) = grant.validate_peer(&validation, local_role, &local_identity) {
            let _ = write_frame(
                &mut send,
                &ControlFrame::Error {
                    code: "grant_not_bound_to_listener".into(),
                },
            )
            .await;
            return Err(error);
        }
        if grant.dial_role != product_os_relay::direct::DirectDialRole::AgentDialsRelay
            || local_role != DirectPeerRole::RelayParticipant
        {
            let _ = write_frame(
                &mut send,
                &ControlFrame::Error {
                    code: "direct_dial_role_rejected".into(),
                },
            )
            .await;
            return Err(RelayError::new(
                RelayErrorCode::Unauthorized,
                "direct relay listeners accept only agent-initiated tunnels",
            ));
        }
        let remote_identity = match local_role {
            DirectPeerRole::IngressAgent => &grant.relay,
            DirectPeerRole::RelayParticipant => &grant.agent,
        };
        if let Err(error) = validate_peer_certificate(&connection, remote_identity) {
            let _ = write_frame(
                &mut send,
                &ControlFrame::Error {
                    code: "peer_certificate_not_bound".into(),
                },
            )
            .await;
            return Err(error);
        }
        write_frame(
            &mut send,
            &ControlFrame::Authenticated {
                assignment_id: grant.assignment_id.clone(),
            },
        )
        .await?;
        Ok(DirectQuicTunnel {
            connection,
            _client_endpoint: None,
            grant,
            active_tcp_flows: Arc::new(AtomicU32::new(0)),
            udp_sent_bytes: Arc::new(Mutex::new(HashMap::new())),
            udp_received_bytes: Arc::new(Mutex::new(HashMap::new())),
            udp_next_sent_sequence: Arc::new(Mutex::new(HashMap::new())),
            udp_last_received_sequence: Arc::new(Mutex::new(HashMap::new())),
            udp_reassembly: Arc::new(Mutex::new(HashMap::new())),
        })
    };
    #[cfg(feature = "distributed-tracing")]
    let operation = span.instrument_result(operation);
    operation.await
}

/// Accepts at an ingress-agent listener, preserving the existing
/// agent-dials-relay direct tunnel behavior.
pub async fn accept_agent(
    incoming: quinn::Incoming,
    verifier: Arc<dyn DirectSessionGrantVerifier>,
    validation: DirectGrantValidation<'_>,
    agent_identity: DirectPeerIdentity,
) -> Result<DirectQuicTunnel, RelayError> {
    accept_peer(
        incoming,
        verifier,
        validation,
        DirectPeerRole::IngressAgent,
        agent_identity,
    )
    .await
}

struct DirectQuicFlow {
    send: quinn::SendStream,
    receive: quinn::RecvStream,
}

#[derive(Deserialize, Serialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
enum ControlFrame {
    Authenticate {
        encoded_grant: String,
    },
    Authenticated {
        assignment_id: String,
    },
    AuthenticateBrowserPair {
        encoded_grant: String,
    },
    BrowserPairAuthenticated {
        pairing_id: String,
    },
    OpenBrowserPairStream {
        pairing_id: String,
        stream_id: String,
        class: BrowserPairStreamClass,
        host: Option<String>,
        port: Option<u16>,
    },
    BrowserPairStreamAccepted {
        pairing_id: String,
        stream_id: String,
    },
    BrowserPairHeartbeat {
        pairing_id: String,
        sequence: u64,
    },
    BrowserPairHeartbeatAcknowledged {
        pairing_id: String,
        sequence: u64,
    },
    OpenFlow {
        flow_id: String,
        grant_id: String,
        operation: DirectOperation,
    },
    FlowAccepted {
        flow_id: String,
    },
    Heartbeat {
        sequence: u64,
    },
    HeartbeatAcknowledged {
        sequence: u64,
    },
    Error {
        code: String,
    },
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct DatagramFrame {
    association_id: String,
    sequence: u64,
    fragment_index: u16,
    fragment_count: u16,
    payload_base64: String,
}

struct DatagramReassembly {
    sequence: u64,
    fragments: Vec<Option<Vec<u8>>>,
    received_count: usize,
    received_bytes: usize,
}

impl DatagramReassembly {
    fn new(sequence: u64, fragment_count: usize) -> Self {
        Self {
            sequence,
            fragments: vec![None; fragment_count],
            received_count: 0,
            received_bytes: 0,
        }
    }
}

struct ReassembledDatagram {
    association_id: String,
    sequence: u64,
    payload: Vec<u8>,
}

async fn write_frame(send: &mut quinn::SendStream, frame: &ControlFrame) -> Result<(), RelayError> {
    let encoded = encode(frame, MAX_CONTROL_FRAME_BYTES)?;
    let length = u32::try_from(encoded.len()).map_err(|_| {
        RelayError::new(
            RelayErrorCode::FrameTooLarge,
            "direct control frame is too large",
        )
    })?;
    send.write_all(&length.to_be_bytes()).await.map_err(|_| {
        RelayError::new(
            RelayErrorCode::StreamError,
            "direct control frame write failed",
        )
    })?;
    send.write_all(&encoded).await.map_err(|_| {
        RelayError::new(
            RelayErrorCode::StreamError,
            "direct control frame write failed",
        )
    })?;
    // Flow admission uses a long-lived bidirectional stream: after sending
    // FlowAccepted the relay waits for target payload, while the agent waits
    // for this acknowledgement before sending any. Do not rely on a later
    // payload write (or a stream finish) to flush the control frame; that can
    // deadlock on a real mobile QUIC scheduler even though loopback tests
    // happen to drain it eagerly.
    send.flush().await.map_err(|_| {
        RelayError::new(
            RelayErrorCode::StreamError,
            "direct control frame flush failed",
        )
    })
}

async fn read_frame(receive: &mut quinn::RecvStream) -> Result<ControlFrame, RelayError> {
    let mut length_bytes = [0_u8; 4];
    match receive.read(&mut length_bytes[..1]).await {
        Ok(Some(0)) | Ok(None) => {
            return Err(RelayError::new(
                RelayErrorCode::StreamError,
                "direct control stream closed",
            ));
        }
        Ok(Some(_)) => {}
        Err(_) => {
            return Err(RelayError::new(
                RelayErrorCode::StreamError,
                "direct control stream read failed",
            ));
        }
    }
    receive
        .read_exact(&mut length_bytes[1..])
        .await
        .map_err(|_| {
            RelayError::new(
                RelayErrorCode::MalformedFrame,
                "direct control frame length is truncated",
            )
        })?;
    let length = u32::from_be_bytes(length_bytes);
    let length = usize::try_from(length).map_err(|_| {
        RelayError::new(
            RelayErrorCode::FrameTooLarge,
            "direct control frame is too large",
        )
    })?;
    if length > MAX_CONTROL_FRAME_BYTES {
        return Err(RelayError::new(
            RelayErrorCode::FrameTooLarge,
            "direct control frame is too large",
        ));
    }
    let mut bytes = vec![0_u8; length];
    receive.read_exact(&mut bytes).await.map_err(|_| {
        RelayError::new(
            RelayErrorCode::MalformedFrame,
            "direct control frame is truncated",
        )
    })?;
    decode(&bytes)
}

fn encode<T: Serialize>(value: &T, maximum: usize) -> Result<Vec<u8>, RelayError> {
    let encoded = serde_json::to_vec(value).map_err(|_| {
        RelayError::new(
            RelayErrorCode::MalformedFrame,
            "direct frame cannot be encoded",
        )
    })?;
    if encoded.len() > maximum {
        return Err(RelayError::new(
            RelayErrorCode::FrameTooLarge,
            "direct frame is too large",
        ));
    }
    Ok(encoded)
}

fn decode<T: for<'a> Deserialize<'a>>(bytes: &[u8]) -> Result<T, RelayError> {
    serde_json::from_slice(bytes)
        .map_err(|_| RelayError::new(RelayErrorCode::MalformedFrame, "direct frame is invalid"))
}

fn valid_flow_id(value: &str) -> Result<(), RelayError> {
    if !value.is_empty()
        && value.len() <= 255
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b':'))
    {
        Ok(())
    } else {
        Err(RelayError::new(
            RelayErrorCode::InvalidMessage,
            "direct flow identifier is invalid",
        ))
    }
}
