//! HMAC-SHA-256 single-packet authorization encoding and verification.

use crate::{config::Config, replay::ReplayStore, Error, Result};
use hmac::{Hmac, Mac};
use ipnet::IpNet;
use rand::{rngs::OsRng, RngCore};
use sha2::Sha256;
use std::{
    collections::HashMap,
    fs,
    net::{IpAddr, Ipv4Addr},
    path::Path,
    sync::Arc,
    time::Duration,
};

type HmacSha256 = Hmac<Sha256>;
const MAGIC: &[u8; 4] = b"POSK";
const VERSION: u8 = 1;
const ACK_MAGIC: &[u8; 4] = b"POSA";
const ACK_VERSION: u8 = 1;
const NONCE_LEN: usize = 16;
const ACK_LEN: usize = 4 + 1 + NONCE_LEN;
const HMAC_LEN: usize = 32;
const MIN_KEY_LEN: usize = 32;

/// Parsed single-packet authorization request.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct KnockPacket {
    /// Credential ID.
    pub credential_id: String,
    /// Requested service ID.
    pub service_id: String,
    /// Unix timestamp in seconds.
    pub issued_at: u64,
    /// Unique random nonce.
    pub nonce: [u8; NONCE_LEN],
    /// Address the client claims is its externally visible source address.
    pub source_ip: IpAddr,
}

impl KnockPacket {
    /// Create a fresh message for a client to send to the daemon.
    pub fn fresh(credential_id: String, service_id: String, source_ip: IpAddr, now: u64) -> Self {
        let mut nonce = [0_u8; NONCE_LEN];
        OsRng.fill_bytes(&mut nonce);
        Self {
            credential_id,
            service_id,
            issued_at: now,
            nonce,
            source_ip,
        }
    }

    /// Encode and authenticate this packet with a secret key.
    pub fn encode(&self, key: &[u8]) -> Result<Vec<u8>> {
        if key.len() < MIN_KEY_LEN {
            return Err(Error::InvalidSecret(format!(
                "HMAC key must contain at least {MIN_KEY_LEN} bytes"
            )));
        }

        let mut message = self.canonical_bytes()?;
        let mut mac = HmacSha256::new_from_slice(key)
            .map_err(|_| Error::InvalidSecret("invalid HMAC key".to_owned()))?;
        mac.update(&message);
        message.extend_from_slice(&mac.finalize().into_bytes());
        Ok(message)
    }

    /// Return the canonical bytes covered by HMAC-SHA-256.
    pub fn canonical_bytes(&self) -> Result<Vec<u8>> {
        validate_wire_id(&self.credential_id)?;
        validate_wire_id(&self.service_id)?;
        let mut message = Vec::with_capacity(128);
        message.extend_from_slice(MAGIC);
        message.push(VERSION);
        message.push(self.credential_id.len() as u8);
        message.push(self.service_id.len() as u8);
        message.extend_from_slice(&self.issued_at.to_be_bytes());
        message.extend_from_slice(&self.nonce);
        match self.source_ip {
            IpAddr::V4(address) => {
                message.push(4);
                message.extend_from_slice(&address.octets());
            }
            IpAddr::V6(address) => {
                message.push(6);
                message.extend_from_slice(&address.octets());
            }
        }
        message.extend_from_slice(self.credential_id.as_bytes());
        message.extend_from_slice(self.service_id.as_bytes());
        Ok(message)
    }

    /// Parse a packet's canonical unsigned fields and trailing authenticator.
    pub fn decode(bytes: &[u8]) -> Result<(Self, &[u8], &[u8])> {
        const HEADER_LEN: usize = 4 + 1 + 1 + 1 + 8 + NONCE_LEN + 1;
        if bytes.len() < HEADER_LEN + 4 + HMAC_LEN || &bytes[..4] != MAGIC || bytes[4] != VERSION {
            return Err(Error::Authentication);
        }
        let credential_len = usize::from(bytes[5]);
        let service_len = usize::from(bytes[6]);
        if credential_len == 0 || service_len == 0 || credential_len > 48 || service_len > 48 {
            return Err(Error::Authentication);
        }
        let issued_at =
            u64::from_be_bytes(bytes[7..15].try_into().map_err(|_| Error::Authentication)?);
        let nonce: [u8; NONCE_LEN] = bytes[15..31]
            .try_into()
            .map_err(|_| Error::Authentication)?;
        let family = bytes[31];
        let address_len = match family {
            4 => 4,
            6 => 16,
            _ => return Err(Error::Authentication),
        };
        let address_end = HEADER_LEN + address_len;
        let fields_end = address_end + credential_len + service_len;
        let signature_len = bytes.len().saturating_sub(fields_end);
        if signature_len != HMAC_LEN {
            return Err(Error::Authentication);
        }
        let source_ip = match family {
            4 => IpAddr::from(
                <[u8; 4]>::try_from(&bytes[HEADER_LEN..address_end])
                    .map_err(|_| Error::Authentication)?,
            ),
            6 => IpAddr::from(
                <[u8; 16]>::try_from(&bytes[HEADER_LEN..address_end])
                    .map_err(|_| Error::Authentication)?,
            ),
            _ => return Err(Error::Authentication),
        };
        let credential_start = address_end;
        let service_start = credential_start + credential_len;
        let credential_id = std::str::from_utf8(&bytes[credential_start..service_start])
            .map_err(|_| Error::Authentication)?
            .to_owned();
        let service_id = std::str::from_utf8(&bytes[service_start..fields_end])
            .map_err(|_| Error::Authentication)?
            .to_owned();
        if !valid_wire_id(&credential_id) || !valid_wire_id(&service_id) {
            return Err(Error::Authentication);
        }
        let packet = Self {
            credential_id,
            service_id,
            issued_at,
            nonce,
            source_ip,
        };
        Ok((packet, &bytes[..fields_end], &bytes[fields_end..]))
    }
}

/// Daemon response confirming that a knock's firewall lease was installed.
///
/// The nonce correlates the response to one client request. The response is a
/// readiness signal, not an authorization credential; authorization still
/// comes exclusively from the authenticated knock packet.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct KnockAck {
    /// Nonce copied from the accepted authorization request.
    pub nonce: [u8; NONCE_LEN],
}

impl KnockAck {
    /// Encode a readiness response for transmission to the requesting client.
    pub fn encode(&self) -> [u8; ACK_LEN] {
        let mut bytes = [0_u8; ACK_LEN];
        bytes[..4].copy_from_slice(ACK_MAGIC);
        bytes[4] = ACK_VERSION;
        bytes[5..].copy_from_slice(&self.nonce);
        bytes
    }

    /// Decode and validate a daemon readiness response.
    pub fn decode(bytes: &[u8]) -> Result<Self> {
        if bytes.len() != ACK_LEN || &bytes[..4] != ACK_MAGIC || bytes[4] != ACK_VERSION {
            return Err(Error::Authentication);
        }
        let nonce = bytes[5..].try_into().map_err(|_| Error::Authentication)?;
        Ok(Self { nonce })
    }
}

/// A validated grant ready to become a firewall lease.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct VerifiedLease {
    /// Credential that authorized this lease.
    pub credential_id: String,
    /// Service opened by this lease.
    pub service_id: String,
    /// Source address authorized by the lease.
    pub source_ip: IpAddr,
    /// Lease duration.
    pub duration: Duration,
}

/// Verifies authorization packets and applies credential policy.
pub struct AuthVerifier {
    config: Arc<Config>,
    keys: HashMap<String, VerificationKey>,
    replay: Arc<ReplayStore>,
}

enum VerificationKey {
    Hmac(Vec<u8>),
}

impl AuthVerifier {
    /// Load credential keys and construct a verifier.
    pub fn load(config: Arc<Config>, replay: Arc<ReplayStore>) -> Result<Self> {
        let mut keys = HashMap::new();
        for credential in &config.credentials {
            if !credential.enabled {
                continue;
            }
            let key = match credential.method.as_str() {
                "hmac_spa_v1" => VerificationKey::Hmac(load_secret(
                    credential.secret_file.as_ref().ok_or_else(|| {
                        Error::InvalidConfig(format!(
                            "credential {} is missing secret_file",
                            credential.id
                        ))
                    })?,
                )?),
                _ => {
                    return Err(Error::InvalidConfig(format!(
                        "unsupported method {}",
                        credential.method
                    )))
                }
            };
            keys.insert(credential.id.clone(), key);
        }
        Ok(Self {
            config,
            keys,
            replay,
        })
    }

    /// Verify one packet for an observed network source and current Unix time.
    pub fn verify(&self, bytes: &[u8], observed_source: IpAddr, now: u64) -> Result<VerifiedLease> {
        let observed_source = normalize_ip(observed_source);
        if bytes.len() > self.config.daemon.max_packet_bytes {
            return Err(Error::Authentication);
        }
        let (packet, signed_bytes, signature) = KnockPacket::decode(bytes)?;
        let credential = self
            .config
            .credential(&packet.credential_id)
            .ok_or(Error::Authentication)?;
        let key = self
            .keys
            .get(&packet.credential_id)
            .ok_or(Error::Authentication)?;
        match key {
            VerificationKey::Hmac(key) if signature.len() == HMAC_LEN => {
                let mut mac = HmacSha256::new_from_slice(key).map_err(|_| Error::Authentication)?;
                mac.update(signed_bytes);
                mac.verify_slice(signature)
                    .map_err(|_| Error::Authentication)?;
            }
            _ => return Err(Error::Authentication),
        }

        if normalize_ip(packet.source_ip) != observed_source
            || packet.issued_at > now.saturating_add(self.config.daemon.max_clock_skew_seconds)
            || now.saturating_sub(packet.issued_at) > self.config.daemon.max_message_age_seconds
            || !credential.enabled
            || !credential
                .services
                .iter()
                .any(|id| id == &packet.service_id)
            || !source_allowed(&credential.source_cidrs, observed_source)
        {
            return Err(Error::Authentication);
        }
        let service = self
            .config
            .service(&packet.service_id)
            .ok_or(Error::Authentication)?;

        let key = format!("{}:{}", packet.credential_id, hex::encode(packet.nonce));
        let retention = self
            .config
            .daemon
            .max_message_age_seconds
            .saturating_add(self.config.daemon.max_clock_skew_seconds);
        self.replay
            .consume(&key, now.saturating_add(retention), now)?;

        let duration = self
            .config
            .daemon
            .lease_default_seconds
            .min(service.max_lease_seconds)
            .min(credential.max_lease_seconds);
        Ok(VerifiedLease {
            credential_id: credential.id.clone(),
            service_id: service.id.clone(),
            source_ip: observed_source,
            duration: Duration::from_secs(duration),
        })
    }
}

/// Load owner-only hexadecimal secret or private-key material.
pub fn load_secret(path: impl AsRef<Path>) -> Result<Vec<u8>> {
    let path = path.as_ref();
    let metadata = fs::metadata(path).map_err(|error| Error::io(path, error))?;
    if !metadata.is_file() || metadata.len() > 4096 {
        return Err(Error::InvalidSecret(format!(
            "{} must be a regular file smaller than 4096 bytes",
            path.display()
        )));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if metadata.permissions().mode() & 0o077 != 0 {
            return Err(Error::InvalidSecret(format!(
                "{} must not be accessible by group or other users",
                path.display()
            )));
        }
    }
    let encoded = fs::read_to_string(path).map_err(|error| Error::io(path, error))?;
    let key = hex::decode(encoded.trim()).map_err(|_| {
        Error::InvalidSecret(format!(
            "{} must contain hexadecimal key data",
            path.display()
        ))
    })?;
    if key.len() < MIN_KEY_LEN {
        return Err(Error::InvalidSecret(format!(
            "{} must contain at least {MIN_KEY_LEN} key bytes",
            path.display()
        )));
    }
    Ok(key)
}

fn source_allowed(ranges: &[IpNet], address: IpAddr) -> bool {
    ranges.is_empty() || ranges.iter().any(|range| range.contains(&address))
}

fn normalize_ip(address: IpAddr) -> IpAddr {
    let IpAddr::V6(address) = address else {
        return address;
    };
    let octets = address.octets();
    if octets[..10] == [0; 10] && octets[10..12] == [0xff, 0xff] {
        IpAddr::V4(Ipv4Addr::new(
            octets[12], octets[13], octets[14], octets[15],
        ))
    } else {
        IpAddr::V6(address)
    }
}

fn validate_wire_id(value: &str) -> Result<()> {
    if valid_wire_id(value) {
        Ok(())
    } else {
        Err(Error::InvalidConfig("invalid SPA identifier".to_owned()))
    }
}

fn valid_wire_id(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 48
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
}
