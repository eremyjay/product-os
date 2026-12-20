//! VPN Protocol implementations
//!
//! This module defines the protocol abstraction layer and common types used across
//! different VPN protocol implementations.
//!
//! Currently supported protocols:
//! - OpenVPN

pub mod openvpn;
pub mod openvpn_legacy;

use serde::{Serialize, Deserialize};

use product_os_utilities::ProductOSError;


/// Connection status of a VPN
///
/// Represents the various states a VPN connection can be in.
#[derive(Debug, PartialEq, Eq, Clone, Deserialize, Serialize)]
pub enum Status {
    /// Connection is being established
    CONNECTING,
    /// Connection attempt failed
    FAILED,
    /// Successfully connected to VPN
    CONNECTED,
    /// An error occurred with details
    ERROR(ProductOSError),
    /// Not connected to VPN
    DISCONNECTED
}

/// Core protocol trait that all VPN protocols must implement
///
/// This trait defines the common interface for VPN protocol implementations,
/// allowing the library to support multiple VPN protocols through a unified API.
///
/// All connection-related methods are async to support non-blocking I/O.
#[allow(dead_code)]
pub trait Protocol: Send + Sync {
    fn connect(&mut self) -> impl std::future::Future<Output = Status> + Send;
    fn disconnect(&mut self) -> impl std::future::Future<Output = Status> + Send;
    fn get_status(&self) -> Status;

    fn get_configuration_path(&self) -> &str;
    fn get_credentials_path(&self) -> &str;
    fn get_host(&self) -> String;
    fn get_port(&self) -> u16;

    fn set_configuration_path(&mut self, config_path: &str);
    fn set_credentials_path(&mut self, creds_path: &str);
    fn set_host(&mut self, host: &str);
    fn set_port(&mut self, port: u16);
}
