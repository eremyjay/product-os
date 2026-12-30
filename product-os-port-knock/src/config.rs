//! Strict TOML configuration and validation.

use crate::{Error, Result};
use ipnet::IpNet;
use serde::Deserialize;
use std::{collections::HashSet, fs, net::SocketAddr, path::Path};

/// Host transport protected by a configured service.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Transport {
    /// Transmission Control Protocol.
    Tcp,
    /// User Datagram Protocol.
    Udp,
}

/// Top-level service configuration.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    /// Daemon and protocol limits.
    pub daemon: DaemonConfig,
    /// Services whose ports are guarded.
    pub services: Vec<ServiceConfig>,
    /// Independent authentication credentials.
    pub credentials: Vec<CredentialConfig>,
}

/// Daemon configuration.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DaemonConfig {
    /// UDP socket that receives single-packet authorization messages.
    pub control_bind: SocketAddr,
    /// Directory for durable replay and lease state.
    pub state_dir: std::path::PathBuf,
    /// Maximum accepted age for an authorization message, in seconds.
    #[serde(default = "default_message_age")]
    pub max_message_age_seconds: u64,
    /// Allowed future clock skew, in seconds.
    #[serde(default = "default_clock_skew")]
    pub max_clock_skew_seconds: u64,
    /// Maximum number of unexpired nonces retained.
    #[serde(default = "default_replay_capacity")]
    pub replay_capacity: usize,
    /// Default lease duration, in seconds.
    #[serde(default = "default_lease_seconds")]
    pub lease_default_seconds: u64,
    /// Maximum UDP authorization packet size.
    #[serde(default = "default_packet_size")]
    pub max_packet_bytes: usize,
    /// Maximum authorization packets accepted from one source per minute.
    #[serde(default = "default_source_rate")]
    pub source_rate_limit_per_minute: u32,
}

/// A service protected by temporary source-address permission.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ServiceConfig {
    /// Stable service ID used by credentials and authorization messages.
    pub id: String,
    /// Transport protocol.
    pub transport: Transport,
    /// Protected destination port.
    pub port: u16,
    /// Maximum lease duration for this service, in seconds.
    #[serde(default = "default_lease_seconds")]
    pub max_lease_seconds: u64,
}

/// A credential and the services it may open.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CredentialConfig {
    /// Stable credential ID carried in an authorization packet.
    pub id: String,
    /// Whether this credential can grant new leases.
    #[serde(default = "default_enabled")]
    pub enabled: bool,
    /// Authentication method name. Only `hmac_spa_v1` is accepted.
    pub method: String,
    /// File containing the credential's hexadecimal HMAC key.
    #[serde(default)]
    pub secret_file: Option<std::path::PathBuf>,
    /// Service IDs this credential can authorize.
    pub services: Vec<String>,
    /// Optional source-address restrictions.
    #[serde(default)]
    pub source_cidrs: Vec<IpNet>,
    /// Maximum lease duration, in seconds.
    #[serde(default = "default_lease_seconds")]
    pub max_lease_seconds: u64,
    /// Maximum authorization packets accepted for this credential and source
    /// per minute.
    #[serde(default = "default_credential_rate")]
    pub rate_limit_per_minute: u32,
}

impl Config {
    /// Read and validate a TOML configuration.
    pub fn from_file(path: impl AsRef<Path>) -> Result<Self> {
        let path = path.as_ref();
        let source = fs::read_to_string(path).map_err(|error| Error::io(path, error))?;
        let mut config: Self =
            toml::from_str(&source).map_err(|error| Error::InvalidConfig(error.to_string()))?;
        let base = path.parent().unwrap_or_else(|| Path::new("."));
        if config.daemon.state_dir.is_relative() {
            config.daemon.state_dir = base.join(&config.daemon.state_dir);
        }
        for credential in &mut config.credentials {
            if let Some(path) = &mut credential.secret_file {
                if path.is_relative() {
                    *path = base.join(&*path);
                }
            }
        }
        config.validate()?;
        Ok(config)
    }

    /// Validate relationships and bounds across the configuration.
    pub fn validate(&self) -> Result<()> {
        if self.daemon.max_message_age_seconds == 0
            || self.daemon.max_message_age_seconds > 300
            || self.daemon.max_clock_skew_seconds > 120
            || self.daemon.lease_default_seconds == 0
            || self.daemon.lease_default_seconds > 86_400
            || !(64..=4096).contains(&self.daemon.max_packet_bytes)
            || self.daemon.replay_capacity == 0
            || self.daemon.control_bind.port() == 0
            || self.daemon.source_rate_limit_per_minute == 0
            || self.daemon.source_rate_limit_per_minute > 1200
        {
            return Err(Error::InvalidConfig(
                "daemon limits are outside supported bounds".to_owned(),
            ));
        }
        if self.services.is_empty() || self.credentials.is_empty() {
            return Err(Error::InvalidConfig(
                "at least one service and credential are required".to_owned(),
            ));
        }

        let mut service_ids = HashSet::new();
        let mut service_ports = HashSet::new();
        for service in &self.services {
            validate_identifier(&service.id)?;
            if !service_ids.insert(service.id.as_str()) {
                return Err(Error::InvalidConfig(format!(
                    "duplicate service ID: {}",
                    service.id
                )));
            }
            if service.port == 0
                || service.max_lease_seconds == 0
                || service.max_lease_seconds > 86_400
            {
                return Err(Error::InvalidConfig(format!(
                    "service {} has an invalid port or lease duration",
                    service.id
                )));
            }
            if !service_ports.insert((service.transport, service.port)) {
                return Err(Error::InvalidConfig(format!(
                    "multiple service IDs protect {} port {}",
                    transport_name(service.transport),
                    service.port
                )));
            }
            if service.transport == Transport::Udp
                && service.port == self.daemon.control_bind.port()
            {
                return Err(Error::InvalidConfig(format!(
                    "UDP control port {} cannot also be protected as service {}",
                    service.port, service.id
                )));
            }
        }

        let mut credential_ids = HashSet::new();
        for credential in &self.credentials {
            validate_identifier(&credential.id)?;
            if !credential_ids.insert(credential.id.as_str()) {
                return Err(Error::InvalidConfig(format!(
                    "duplicate credential ID: {}",
                    credential.id
                )));
            }
            match credential.method.as_str() {
                "hmac_spa_v1" if credential.secret_file.is_some() => {}
                "hmac_spa_v1" => {
                    return Err(Error::InvalidConfig(format!(
                        "credential {} must configure a secret_file",
                        credential.id
                    )));
                }
                _ => {
                    return Err(Error::InvalidConfig(format!(
                        "credential {} uses unsupported method {}",
                        credential.id, credential.method
                    )));
                }
            }
            if credential.services.is_empty()
                || credential.max_lease_seconds == 0
                || credential.max_lease_seconds > 86_400
                || credential.rate_limit_per_minute == 0
                || credential.rate_limit_per_minute > 600
            {
                return Err(Error::InvalidConfig(format!(
                    "credential {} needs services and a valid lease duration",
                    credential.id
                )));
            }
            for service_id in &credential.services {
                if !service_ids.contains(service_id.as_str()) {
                    return Err(Error::InvalidConfig(format!(
                        "credential {} references unknown service {}",
                        credential.id, service_id
                    )));
                }
            }
        }
        Ok(())
    }

    /// Find a service by stable ID.
    pub fn service(&self, id: &str) -> Option<&ServiceConfig> {
        self.services.iter().find(|service| service.id == id)
    }

    /// Find a credential by stable ID.
    pub fn credential(&self, id: &str) -> Option<&CredentialConfig> {
        self.credentials
            .iter()
            .find(|credential| credential.id == id)
    }
}

/// Validate an ID that is embedded in the SPA wire format and firewall names.
pub fn validate_identifier(value: &str) -> Result<()> {
    if value.is_empty()
        || value.len() > 48
        || !value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
    {
        return Err(Error::InvalidConfig(format!(
            "identifier must be 1-48 ASCII letters, digits, underscores, or hyphens: {value}"
        )));
    }
    Ok(())
}

/// Return the protocol keyword for firewall rendering.
pub fn transport_name(transport: Transport) -> &'static str {
    match transport {
        Transport::Tcp => "tcp",
        Transport::Udp => "udp",
    }
}

fn default_message_age() -> u64 {
    30
}

fn default_clock_skew() -> u64 {
    5
}

fn default_replay_capacity() -> usize {
    100_000
}

fn default_lease_seconds() -> u64 {
    300
}

fn default_packet_size() -> usize {
    1024
}

fn default_enabled() -> bool {
    true
}

fn default_source_rate() -> u32 {
    120
}

fn default_credential_rate() -> u32 {
    30
}
