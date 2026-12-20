//! VPN configuration

use product_os_configuration::ProductOSConfig;
use serde::{Deserialize, Serialize};

/// Network protocol types
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum NetworkProtocol {
    /// TCP protocol
    #[default]
    TCP,
    /// UDP protocol
    UDP,
    /// Any protocol (randomly selects TCP or UDP at construction time)
    ANY,
}

/// VPN provider types
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum VPNProvider {
    /// NordVPN provider
    #[default]
    NordVPN,
}

/// VPN protocol types
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum VPNProtocol {
    /// OpenVPN protocol
    #[default]
    OpenVPN,
}

/// VPN configuration
#[derive(Clone, Debug, Deserialize, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct VPN {
    /// Deprecated: This field is not used by the library.
    /// It was intended for relative path resolution but was never implemented.
    /// It will be removed in a future version.
    #[deprecated(since = "0.0.4", note = "This field is not used by the library and will be removed in a future version")]
    pub base_relative: bool,
    /// Path to VPN configuration file
    pub config_path: String,
    /// Path to VPN credentials file
    pub credentials_path: String,
    /// VPN protocol
    pub protocol: VPNProtocol,
    /// VPN provider
    pub provider: VPNProvider,
    /// Bind to specific host/interface
    pub bind_host: Option<String>,
    /// VPN account identifier
    pub identifier: String,
    /// VPN account key/token (sensitive)
    pub key: String,
    /// URL to download VPN server configuration archive
    pub config_server_archive: Option<String>,
    /// URL to VPN server list page
    pub config_server_page: Option<String>,
    /// Network protocol to use
    pub network_protocol: NetworkProtocol,
}

impl ProductOSConfig for VPN {
    const SECTION_KEY: &'static str = "vpn";
}
