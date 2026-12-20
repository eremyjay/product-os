//! # Product OS VPN
//!
//! VPN connection and configuration management for application traffic.
//!
//! ## Overview
//!
//! Integrate with [`product-os-proxy`](https://docs.rs/product-os-proxy) to tunnel proxy traffic.
//!
//! ## Supported Providers
//!
//! - **NordVPN**: OpenVPN protocol support with automatic configuration management
//!
//! ## Features
//!
//! - Automatic VPN connection management
//! - Configuration download and extraction
//! - Multiple network protocols (TCP/UDP)
//! - Thread-safe operations with Arc/Mutex
//! - Fully asynchronous operations
//!
//! ## Quick Start
//!
//! ```no_run
//! use product_os_vpn::{ProductOSVPN, VPNConfig};
//! use product_os_vpn::{VPNProvider, NetworkProtocol};
//!
//! #[tokio::main]
//! async fn main() {
//!     // Configure VPN settings
//!     #[allow(deprecated)]
//!     let config = VPNConfig {
//!         base_relative: false,
//!         config_path: "/path/to/vpn/configs".to_string(),
//!         credentials_path: "/path/to/credentials".to_string(),
//!         protocol: product_os_vpn::VPNProtocol::OpenVPN,
//!         provider: VPNProvider::NordVPN,
//!         bind_host: Some("127.0.0.1".to_string()),
//!         identifier: "username".to_string(),
//!         key: "password".to_string(),
//!         config_server_archive: Some("https://downloads.nordcdn.com/configs/archives/servers/ovpn.zip".to_string()),
//!         config_server_page: None,
//!         network_protocol: NetworkProtocol::TCP,
//!     };
//!
//!     // Initialize VPN instance
//!     let mut vpn = ProductOSVPN::new(config);
//!
//!     // Update configurations (download and extract)
//!     vpn.update_configuration(true, true).await.expect("Failed to update config");
//!
//!     // Connect to VPN
//!     let status = vpn.connect().await;
//!     println!("VPN Status: {:?}", status);
//!
//!     // Get connection details
//!     let address = vpn.get_address().await;
//!     println!("VPN Address: {}", address);
//!
//!     // Disconnect when done
//!     vpn.disconnect().await;
//! }
//! ```
//!
//! ## Security Considerations
//!
//! - Store credentials securely and avoid hardcoding them
//! - Use environment variables or secure vaults for sensitive data
//! - Ensure proper file permissions on configuration directories
//! - The library runs OpenVPN as root with user downgrade for security
//!
//! ## Error Handling
//!
//! Most operations return `Status` enum or `Result<(), ProductOSError>`:
//!
//! - `Status::CONNECTED`: VPN successfully connected
//! - `Status::DISCONNECTED`: VPN disconnected
//! - `Status::CONNECTING`: Connection in progress
//! - `Status::FAILED`: Connection failed
//! - `Status::ERROR(ProductOSError)`: Specific error occurred

use std::fs;
use std::net::SocketAddr;
use std::path::Path;

use std::sync::Arc;
use tokio::sync::Mutex;
use product_os_log_trace::LogTrace;

mod config;
pub mod events;
mod logging;
mod refresh;

#[allow(deprecated)]
pub use crate::config::{NetworkProtocol, VPN, VPNProvider, VPNProtocol};
#[allow(deprecated)]
pub use crate::config::VPN as VPNConfig;

use product_os_utilities::ProductOSError;
use product_os_security::RandomGeneratorTemplate;
pub use crate::protocols::Status;

use crate::protocols::openvpn::resolve_path;
use crate::providers::Provider;

mod protocols;
mod providers;


/// Main VPN management structure
///
/// `ProductOSVPN` provides a high-level interface for managing VPN connections.
/// It encapsulates provider-specific logic and provides a consistent API across
/// different VPN providers.
///
/// # Thread Safety
///
/// This struct is `Clone` and uses `Arc<Mutex<...>>` internally for thread-safe
/// access to the VPN provider.
///
/// # Example
///
/// ```no_run
/// use product_os_vpn::{ProductOSVPN, VPNConfig};
/// use product_os_vpn::{VPNProvider, NetworkProtocol};
///
/// #[allow(deprecated)]
/// let config = VPNConfig {
///     base_relative: false,
///     config_path: "/tmp/vpn".to_string(),
///     credentials_path: "/tmp/creds".to_string(),
///     protocol: product_os_vpn::VPNProtocol::OpenVPN,
///     provider: VPNProvider::NordVPN,
///     bind_host: None,
///     identifier: "user".to_string(),
///     key: "pass".to_string(),
///     config_server_archive: None,
///     config_server_page: None,
///     network_protocol: NetworkProtocol::TCP,
/// };
///
/// let mut vpn = ProductOSVPN::new(config);
/// ```
#[derive(Clone)]
pub struct ProductOSVPN {
    provider: Arc<Mutex<providers::nordvpn::NordVPN>>,
    #[allow(dead_code)]
    configs_path: String,
    #[allow(dead_code)]
    configs_source: ConfigurationSource,
    #[allow(dead_code)]
    network_protocol: NetworkProtocol,
}

/// Configuration source information
///
/// Specifies where to download VPN configuration files from.
/// Can include both archive URLs and server list page URLs.
#[derive(Clone)]
pub struct ConfigurationSource {
    archive: Option<String>,
}


impl ProductOSVPN {
    /// Creates a new VPN instance with the given configuration
    ///
    /// Initializes the VPN provider, sets up configuration paths,
    /// and prepares the VPN for connection. It will create configuration directories
    /// if they don't exist.
    ///
    /// # Arguments
    ///
    /// * `config` - VPN configuration including provider, credentials, and paths
    ///
    /// # Returns
    ///
    /// A new `ProductOSVPN` instance ready for connection operations
    ///
    /// # Path Handling
    ///
    /// - Absolute paths (starting with '/') are used as-is
    /// - Relative paths are resolved relative to the current working directory
    /// - Configuration paths are automatically created if they don't exist
    /// - A trailing slash is automatically added to config paths if missing
    ///
    /// # Example
    ///
    /// ```no_run
    /// use product_os_vpn::{ProductOSVPN, VPNConfig};
    /// use product_os_vpn::{VPNProvider, NetworkProtocol};
    ///
    /// #[allow(deprecated)]
    /// let config = VPNConfig {
    ///     base_relative: false,
    ///     config_path: "./vpn_configs".to_string(),
    ///     credentials_path: "./vpn_creds".to_string(),
    ///     protocol: product_os_vpn::VPNProtocol::OpenVPN,
    ///     provider: VPNProvider::NordVPN,
    ///     bind_host: Some("127.0.0.1".to_string()),
    ///     identifier: "username".to_string(),
    ///     key: "password".to_string(),
    ///     config_server_archive: None,
    ///     config_server_page: None,
    ///     network_protocol: NetworkProtocol::TCP,
    /// };
    ///
    /// let vpn = ProductOSVPN::new(config);
    /// ```
    #[allow(deprecated)]
    pub fn new(config: crate::config::VPN) -> Self {
        Self::new_with_log_trace(config, LogTrace::noop())
    }

    /// Creates a VPN instance using a consumer-owned structured event hook.
    #[allow(deprecated)]
    pub fn new_with_log_trace(config: crate::config::VPN, log_trace: LogTrace) -> Self {
        let resolved_config_path = resolve_path(&config.config_path);
        let mut configs_path = resolved_config_path.to_string_lossy().to_string();

        if !configs_path.ends_with('/') {
            configs_path.push('/');
        }

        let creds_path = resolve_path(&config.credentials_path).to_string_lossy().to_string();

        let path_configs_path = Path::new(configs_path.as_str());
        if !path_configs_path.exists() || !path_configs_path.is_dir() {
            if let Err(e) = fs::create_dir_all(path_configs_path) {
                logging::io_failure(&log_trace, &events::CONFIGURATION_PATH_UNAVAILABLE, "directory_create", &e, None);
            }
        }

        // Resolve ANY once at construction time using a proper random source
        let network_protocol = match config.network_protocol {
            NetworkProtocol::ANY => {
                let mut generator = product_os_security::RandomGenerator::new(None::<product_os_security::RNG>);
                let val = generator.get_random_usize(0, 1);
                if val == 0 {
                    NetworkProtocol::TCP
                } else {
                    NetworkProtocol::UDP
                }
            },
            other => other
        };

        let configs_source = ConfigurationSource {
            archive: config.config_server_archive,
        };

        let provider = match config.provider {
            crate::config::VPNProvider::NordVPN => {
                configs_path.push_str("nordvpn/");
                Arc::new(Mutex::new(providers::nordvpn::NordVPN::new_with_log_trace(
                    configs_path.to_owned(),
                    creds_path,
                    config.bind_host,
                    configs_source.clone(),
                    network_protocol,
                    log_trace.clone(),
                )))
            }
        };

        Self {
            provider,
            configs_path,
            configs_source,
            network_protocol,
        }
    }

    /// Initiates a VPN connection
    ///
    /// Attempts to establish a VPN connection using the configured provider and protocol.
    /// This operation may take several seconds depending on the VPN server response time.
    ///
    /// # Returns
    ///
    /// Returns the connection `Status`:
    /// - `Status::CONNECTED`: Successfully connected
    /// - `Status::FAILED`: Connection attempt failed
    /// - `Status::ERROR(ProductOSError)`: An error occurred during connection
    ///
    /// # Example
    ///
    /// ```no_run
    /// use product_os_vpn::{ProductOSVPN, VPNConfig, Status};
    /// use product_os_vpn::{VPNProvider, NetworkProtocol};
    ///
    /// # async fn example() {
    /// #[allow(deprecated)]
    /// let config = VPNConfig {
    ///     base_relative: false,
    ///     config_path: "/tmp/vpn".to_string(),
    ///     credentials_path: "/tmp/creds".to_string(),
    ///     protocol: product_os_vpn::VPNProtocol::OpenVPN,
    ///     provider: VPNProvider::NordVPN,
    ///     bind_host: None,
    ///     identifier: "user".to_string(),
    ///     key: "pass".to_string(),
    ///     config_server_archive: None,
    ///     config_server_page: None,
    ///     network_protocol: NetworkProtocol::TCP,
    /// };
    /// let mut vpn = ProductOSVPN::new(config);
    /// let status = vpn.connect().await;
    /// match status {
    ///     Status::CONNECTED => println!("Connected successfully!"),
    ///     Status::FAILED => println!("Connection failed"),
    ///     _ => println!("Unexpected status: {:?}", status),
    /// }
    /// # }
    /// ```
    pub async fn connect(&mut self) -> Status {
        #[cfg(feature = "distributed-tracing")]
        let span = {
            static DESCRIPTOR: product_os_log_trace::spans::SpanDescriptor =
                product_os_log_trace::spans::SpanDescriptor::new(
                    "product_os.vpn.connect", product_os_log_trace::spans::SpanKind::Internal, &[]);
            product_os_log_trace::opentelemetry::start_span(&DESCRIPTOR)
        };
        let operation = async {
            let mut provider = self.provider.lock().await;
            provider.connect().await
        };
        #[cfg(feature = "distributed-tracing")]
        let operation = span.instrument_with(operation, |status| {
            if matches!(status, Status::ERROR(_) | Status::FAILED) {
                product_os_log_trace::spans::SpanOutcome::Failed
            } else {
                product_os_log_trace::spans::SpanOutcome::Completed
            }
        });
        operation.await
    }

    /// Terminates the VPN connection
    ///
    /// Disconnects from the VPN server and cleans up the connection process.
    ///
    /// # Returns
    ///
    /// Returns the disconnection `Status`:
    /// - `Status::DISCONNECTED`: Successfully disconnected
    /// - `Status::ERROR(ProductOSError)`: An error occurred during disconnection
    pub async fn disconnect(&mut self) -> Status {
        #[cfg(feature = "distributed-tracing")]
        let span = {
            static DESCRIPTOR: product_os_log_trace::spans::SpanDescriptor =
                product_os_log_trace::spans::SpanDescriptor::new(
                    "product_os.vpn.disconnect", product_os_log_trace::spans::SpanKind::Internal, &[]);
            product_os_log_trace::opentelemetry::start_span(&DESCRIPTOR)
        };
        let operation = async {
            let mut provider = self.provider.lock().await;
            provider.disconnect().await
        };
        #[cfg(feature = "distributed-tracing")]
        let operation = span.instrument_with(operation, |status| {
            if matches!(status, Status::ERROR(_) | Status::FAILED) {
                product_os_log_trace::spans::SpanOutcome::Failed
            } else {
                product_os_log_trace::spans::SpanOutcome::Completed
            }
        });
        operation.await
    }

    /// Gets the current VPN connection status
    ///
    /// Returns the current state of the VPN connection without attempting
    /// to connect or disconnect.
    ///
    /// # Returns
    ///
    /// The current `Status` of the VPN connection
    pub async fn get_status(&self) -> Status {
        let provider = self.provider.lock().await;
        provider.get_status()
    }

    /// Downloads and/or extracts VPN configuration files
    ///
    /// This async method updates the VPN configuration by downloading server configs
    /// from the provider and optionally extracting them.
    ///
    /// # Arguments
    ///
    /// * `download` - Whether to download the configuration archive
    /// * `extract` - Whether to extract the downloaded archive
    ///
    /// # Returns
    ///
    /// `Ok(())` on success, or `Err(ProductOSError)` if download or extraction fails
    pub async fn update_configuration(&mut self, download: bool, extract: bool) -> Result<(), ProductOSError> {
        let mut provider = self.provider.lock().await;
        provider.refresh_config(download, extract).await
    }

    /// Returns the host/IP address the VPN is bound to
    pub async fn get_host(&self) -> String {
        let provider = self.provider.lock().await;
        provider.get_host()
    }

    /// Returns the port the VPN is bound to
    pub async fn get_port(&self) -> u16 {
        let provider = self.provider.lock().await;
        provider.get_port()
    }

    /// Returns the socket address (host:port) of the VPN connection
    ///
    /// This combines the host and port into a `SocketAddr` for convenient use.
    pub async fn get_address(&self) -> SocketAddr {
        let provider = self.provider.lock().await;
        product_os_utilities::ProductOSUtilities::get_socket_address(
            provider.get_host().as_str(),
            provider.get_port(),
            true
        )
    }

    // --- Deprecated sync shims for backward compatibility ---

    /// Deprecated: Use `connect().await` instead.
    ///
    /// Synchronous wrapper that blocks the current thread.
    /// Only use this if you cannot use async code.
    #[deprecated(since = "0.0.4", note = "Use the async `connect().await` method instead")]
    pub fn connect_sync(&mut self) -> Status {
        match tokio::runtime::Handle::try_current() {
            Ok(handle) => tokio::task::block_in_place(|| handle.block_on(self.connect())),
            Err(_) => Status::ERROR(ProductOSError::GenericError(
                "connect_sync requires a tokio runtime".to_string()
            ))
        }
    }

    /// Deprecated: Use `disconnect().await` instead.
    ///
    /// Synchronous wrapper that blocks the current thread.
    /// Only use this if you cannot use async code.
    #[deprecated(since = "0.0.4", note = "Use the async `disconnect().await` method instead")]
    pub fn disconnect_sync(&mut self) -> Status {
        match tokio::runtime::Handle::try_current() {
            Ok(handle) => tokio::task::block_in_place(|| handle.block_on(self.disconnect())),
            Err(_) => Status::ERROR(ProductOSError::GenericError(
                "disconnect_sync requires a tokio runtime".to_string()
            ))
        }
    }

    /// Deprecated: Use `get_status().await` instead.
    ///
    /// Synchronous wrapper that blocks the current thread.
    /// Only use this if you cannot use async code.
    #[deprecated(since = "0.0.4", note = "Use the async `get_status().await` method instead")]
    pub fn get_status_sync(&self) -> Status {
        match tokio::runtime::Handle::try_current() {
            Ok(handle) => tokio::task::block_in_place(|| handle.block_on(self.get_status())),
            Err(_) => Status::ERROR(ProductOSError::GenericError(
                "get_status_sync requires a tokio runtime".to_string()
            ))
        }
    }

    /// Deprecated: Use `get_host().await` instead.
    #[deprecated(since = "0.0.4", note = "Use the async `get_host().await` method instead")]
    pub fn get_host_sync(&self) -> String {
        match tokio::runtime::Handle::try_current() {
            Ok(handle) => tokio::task::block_in_place(|| handle.block_on(self.get_host())),
            Err(_) => "0.0.0.0".to_string()
        }
    }

    /// Deprecated: Use `get_port().await` instead.
    #[deprecated(since = "0.0.4", note = "Use the async `get_port().await` method instead")]
    pub fn get_port_sync(&self) -> u16 {
        match tokio::runtime::Handle::try_current() {
            Ok(handle) => tokio::task::block_in_place(|| handle.block_on(self.get_port())),
            Err(_) => 0
        }
    }

    /// Deprecated: Use `get_address().await` instead.
    #[deprecated(since = "0.0.4", note = "Use the async `get_address().await` method instead")]
    pub fn get_address_sync(&self) -> SocketAddr {
        match tokio::runtime::Handle::try_current() {
            Ok(handle) => tokio::task::block_in_place(|| handle.block_on(self.get_address())),
            Err(_) => product_os_utilities::ProductOSUtilities::get_socket_address("0.0.0.0", 0, true)
        }
    }
}
