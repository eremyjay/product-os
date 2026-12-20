//! # Product OS Utilities
//!
//! File, networking, data conversion, JSON, and YAML utilities.
//!
//! ## Features
//!
//! Feature flags select the utilities and dependencies available to `std` and `no_std` builds.
//!
//! ### Core Features (`no_std` compatible)
//!
//! - **`default`** - Minimal `no_std` support with alloc
//! - **`text`** - Text manipulation utilities (indentation, formatting)
//! - **`json`** - JSON utilities for finding properties, type checking, and conversions
//!
//! ### Standard Library Features (require std)
//!
//! - **`files`** - File system operations (listing files, path handling)
//! - **`networking_std`** - Network utilities (socket addresses, DNS lookup)
//! - **`networking_advanced`** - Advanced networking (interface enumeration with pnet)
//! - **`logging_std`** - Logging setup and configuration with tracing
//! - **`data`** - Data types and conversions
//! - **`yaml`** - YAML parsing, generation, and conversion utilities
//! - **`xml`** - XML parsing and validation
//! - **`content`** - Content type detection and MIME sniffing
//!
//! ### Combined Features
//!
//! - **`all`** - Enables all features (requires std)
//!
//! ## Quick Start
//!
//! Add to your `Cargo.toml`:
//!
//! ```toml
//! [dependencies]
//! product-os-utilities = { version = "0.0.29", features = ["json", "yaml"] }
//! ```
//!
//! ## Examples
//!
//! ### JSON Property Finding
//!
//! ```rust
//! # #[cfg(feature = "json")]
//! # {
//! use product_os_utilities::ProductOSUtilities;
//! use serde_json::json;
//!
//! let data = json!({
//!     "user": {
//!         "name": "Alice",
//!         "age": 30
//!     }
//! });
//!
//! let name = ProductOSUtilities::find_json_property(&data, "user.name", &json!(null));
//! assert_eq!(name, json!("Alice"));
//! # }
//! ```
//!
//! ### YAML to JSON Conversion
//!
//! ```rust
//! # #[cfg(all(feature = "yaml", feature = "json"))]
//! # {
//! use product_os_utilities::ProductOSUtilities;
//!
//! let yaml_str = "name: test\nvalue: 42";
//! let yaml = ProductOSUtilities::string_to_yaml(yaml_str).unwrap();
//! let json = ProductOSUtilities::yaml_value_to_json_value(&yaml).unwrap();
//! # }
//! ```
//!
//! ### File Operations
//!
//! ```rust,no_run
//! # #[cfg(feature = "files")]
//! # {
//! use product_os_utilities::ProductOSUtilities;
//!
//! let files = ProductOSUtilities::get_file_list("src").unwrap();
//! for file in files {
//!     println!("Found: {}", file);
//! }
//! # }
//! ```
//!
//! ### Network Socket Configuration
//!
//! ```rust
//! # #[cfg(feature = "networking_std")]
//! # {
//! use product_os_utilities::ProductOSUtilities;
//!
//! let addr = ProductOSUtilities::get_socket_address("127.0.0.1", 8080, false);
//! println!("Server will bind to: {}", addr);
//! # }
//! ```
//!
//! ## Data Types
//!
//! The `data` feature provides a rich type system for working with various data formats:
//!
//! ```rust
//! # #[cfg(feature = "data")]
//! # {
//! use product_os_utilities::data::{Data, DataFormat};
//! use chrono::Utc;
//!
//! let text = Data::Text("Hello".to_string());
//! let number = Data::Number(42.5);
//! let date = Data::Date(Utc::now());
//! # }
//! ```
//!
//! ## Feature Combinations
//!
//! | Feature Combination | Use Case | Requires Std |
//! |-------------------|----------|--------------|
//! | `default` | Minimal utilities | No |
//! | `json` | JSON processing | No |
//! | `json + yaml` | Data format conversion | Yes |
//! | `files + logging_std` | File operations with logging | Yes |
//! | `networking_std` | Basic networking | Yes |
//! | `all` | All functionality | Yes |
//!
//! ## `no_std` Support
//!
//! This crate supports `no_std` environments with `alloc`. Features that require `std`:
//!
//! - `files` - Requires file system access
//! - `networking_std`, `networking_advanced` - Requires network stack
//! - `logging_std` - Requires std for subscriber setup
//! - `data`, `yaml`, `xml`, `content` - Require std dependencies
//!
//! For `no_std` usage:
//!
//! ```toml
//! [dependencies]
//! product-os-utilities = { version = "0.0.27", default-features = false, features = ["json", "text"] }
//! ```
//!
//! ## Error Handling
//!
//! Most functions return `Result<T, ProductOSError>` for proper error handling:
//!
//! ```rust
//! use product_os_utilities::{ProductOSUtilities, ProductOSError};
//!
//! # #[cfg(feature = "yaml")]
//! # {
//! fn parse_config() -> Result<(), ProductOSError> {
//!     let yaml = ProductOSUtilities::string_to_yaml("key: value")?;
//!     Ok(())
//! }
//! # }
//! ```
//!
//! ## Performance Considerations
//!
//! - JSON property finding uses recursive traversal - suitable for moderate nesting depths
//! - File listing uses walkdir with configurable depth (currently max depth 5)
//! - YAML/JSON conversions allocate new structures
//!
//! ## Safety and Security
//!
//! - All public APIs are safe Rust
//! - No unsafe code in this crate
//! - Input validation on file paths and network addresses
//! - Uses well-audited dependencies (serde, `serde_json`, etc.)
//!
//! ## Dependencies
//!
//! Key dependencies (feature-gated):
//!
//! - `serde`, `serde_json` - JSON serialization
//! - `serde_yaml` - YAML support
//! - `regex`, `chrono` - Data validation
//! - `walkdir` - File system traversal
//! - `dns-lookup`, `pnet` - Networking
//! - `product-os-security` - Cryptographic utilities
//!

#![no_std]
#![warn(clippy::all)]
#![warn(clippy::pedantic)]
#![allow(clippy::missing_errors_doc)]
#![allow(clippy::missing_panics_doc)]
#![allow(clippy::module_name_repetitions)]
#![allow(clippy::too_many_lines)]
#![allow(clippy::must_use_candidate)]

extern crate no_std_compat as std;

use std::prelude::v1::*;

pub mod data;

#[cfg(any(feature = "networking_std", feature = "data"))]
pub mod events;

use std::fmt::Formatter;

#[cfg(feature = "data")]
use crate::data::DataFormat;

#[cfg(any(feature = "networking", feature = "networking_std"))]
use product_os_net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};

#[cfg(feature = "networking_std")]
use dns_lookup::lookup_host;

#[cfg(feature = "files")]
use product_os_security::RandomGeneratorTemplate;

#[cfg(feature = "content")]
use content_inspector::{inspect, ContentType};
#[cfg(feature = "content")]
use mime_sniffer::MimeTypeSniffer;

#[cfg(feature = "files")]
use std::sync::Arc;

#[cfg(feature = "files")]
use std::sync::Mutex;

#[cfg(feature = "json")]
use chrono::NaiveDateTime;
#[cfg(feature = "json")]
use regex::Regex;

#[cfg(any(
    feature = "json",
    feature = "yaml",
    feature = "networking",
    feature = "networking_std"
))]
use std::str::FromStr;

use serde::{Deserialize, Serialize};

#[cfg(feature = "json")]
use std::sync::LazyLock;

#[cfg(feature = "json")]
static RE_NUMBER: LazyLock<Regex> =
    LazyLock::new(|| Regex::new("^[-+]?[0-9]+([.][0-9]+)?$").unwrap());
#[cfg(feature = "json")]
static RE_INTEGER: LazyLock<Regex> = LazyLock::new(|| Regex::new("^[-+]?[0-9]+$").unwrap());
#[cfg(feature = "json")]
static RE_FLOAT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new("^[-+]?[0-9]+([.][0-9]+)$").unwrap());
#[cfg(feature = "json")]
static RE_BOOLEAN: LazyLock<Regex> =
    LazyLock::new(|| Regex::new("^(?i)(none|some|null|true|false|0|1)$").unwrap());
#[cfg(feature = "json")]
static RE_BASE64: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new("^(?:[A-Za-z0-9+/]{4})*(?:[A-Za-z0-9+/]{2}==|[A-Za-z0-9+/]{3}=|[A-Za-z0-9+/]{4})$")
        .unwrap()
});
#[cfg(feature = "json")]
static RE_MIME_TYPE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new("\\w+/[-.\\w]+(?:\\+[-.\\w]+)?").unwrap());

/// Error type for product-os-utilities operations.
///
/// Common error type for Product OS crates that do not define their own public error type.
/// Serializable for logging and RPC. Represents errors that can occur during utility
/// operations such as file access, parsing, network operations, etc.
///
/// # Examples
///
/// ```rust
/// use product_os_utilities::ProductOSError;
///
/// let error = ProductOSError::GenericError("Operation failed".to_string());
/// println!("Error: {}", error);
/// ```
#[non_exhaustive]
#[derive(Debug, PartialEq, Eq, Clone, Deserialize, Serialize)]
pub enum ProductOSError {
    /// A generic error with a descriptive message
    GenericError(String),
    /// I/O or file/network failure
    Io(String),
    /// Operation timed out
    Timeout(String),
    /// Parsing or validation failed
    Parse(String),
    /// Requested resource not found
    NotFound(String),
}

impl ProductOSError {
    /// Converts the error to a String.
    ///
    /// # Deprecated
    ///
    /// Use the `Display` trait implementation instead via `format!("{}", error)` or `error.to_string()`.
    ///
    /// # Examples
    ///
    /// ```rust
    /// use product_os_utilities::ProductOSError;
    ///
    /// let error = ProductOSError::GenericError("test".to_string());
    /// let msg = error.to_string();
    /// ```
    #[deprecated(
        since = "0.0.23",
        note = "Use Display trait via format!(\"{}\", error) or error.to_string() from Display"
    )]
    #[allow(clippy::inherent_to_string_shadow_display)]
    pub fn to_string(&self) -> String {
        match self {
            ProductOSError::GenericError(e)
            | ProductOSError::Io(e)
            | ProductOSError::Timeout(e)
            | ProductOSError::Parse(e)
            | ProductOSError::NotFound(e) => e.to_owned(),
        }
    }
}

impl std::fmt::Display for ProductOSError {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        match self {
            ProductOSError::GenericError(s)
            | ProductOSError::Io(s)
            | ProductOSError::Timeout(s)
            | ProductOSError::Parse(s)
            | ProductOSError::NotFound(s) => write!(f, "{s}"),
        }
    }
}

#[cfg(feature = "std")]
impl std::error::Error for ProductOSError {}

/// Main utility struct providing static methods for various operations.
///
/// All methods are static and accessed via `ProductOSUtilities::method_name()`.
/// The struct serves as a namespace for organizing related utility functions.
///
/// # Feature-Gated Methods
///
/// Different methods are available depending on which features are enabled:
///
/// - `files` feature: File system operations
/// - `networking_std` feature: Network configuration
/// - `json` feature: JSON utilities
/// - `yaml` feature: YAML utilities
/// - `text` feature: Text formatting
///
/// # Examples
///
/// ```rust
/// # #[cfg(feature = "text")]
/// # {
/// use product_os_utilities::ProductOSUtilities;
///
/// let indent = ProductOSUtilities::text_indent(2);
/// assert_eq!(indent.len(), 8);
/// # }
/// ```
pub struct ProductOSUtilities {}

impl ProductOSUtilities {
    /// Gets the current working directory as a String.
    ///
    /// # Panics
    ///
    /// Panics if the current directory cannot be determined or if the path
    /// contains invalid UTF-8 characters.
    ///
    /// # Examples
    ///
    /// ```rust,no_run
    /// # #[cfg(feature = "files")]
    /// # {
    /// use product_os_utilities::ProductOSUtilities;
    ///
    /// let cwd = ProductOSUtilities::get_current_working_dir();
    /// println!("Working directory: {}", cwd);
    /// # }
    /// ```
    #[cfg(feature = "files")]
    pub fn get_current_working_dir() -> String {
        std::env::current_dir()
            .expect("Problem getting current working directory")
            .into_os_string()
            .into_string()
            .unwrap()
    }

    /// Constructs a base path from a given file path, handling relative and absolute paths.
    ///
    /// If the path is relative (doesn't start with "/"), it's prefixed with the current
    /// working directory. Ensures the path has appropriate directory separators.
    ///
    /// # Arguments
    ///
    /// * `files_path` - The file path to process (relative or absolute)
    ///
    /// # Returns
    ///
    /// A String containing the fully qualified base path
    ///
    /// # Examples
    ///
    /// ```rust,no_run
    /// # #[cfg(feature = "files")]
    /// # {
    /// use product_os_utilities::ProductOSUtilities;
    ///
    /// let base = ProductOSUtilities::get_base_path("src");
    /// // Returns something like "/home/user/project/src/"
    /// # }
    /// ```
    #[cfg(feature = "files")]
    pub fn get_base_path(files_path: &str) -> String {
        let mut files_base_path = String::new();

        if !files_path.starts_with('/') {
            files_base_path.push_str(ProductOSUtilities::get_current_working_dir().as_str());
        }

        if !files_base_path.is_empty()
            && !files_base_path.ends_with('/')
            && !files_path.starts_with('/')
        {
            files_base_path.push('/');
        }

        files_base_path.push_str(files_path);

        if !files_base_path.ends_with('/') {
            files_base_path.push('/');
        }

        files_base_path
    }

    #[cfg(feature = "files")]
    pub fn get_file_list(files_path: &str) -> Result<Vec<String>, ProductOSError> {
        let files_base_path = ProductOSUtilities::get_base_path(files_path);

        let entries = walkdir::WalkDir::new(files_base_path.as_str())
            .min_depth(1)
            .max_depth(5)
            .follow_links(true)
            .into_iter()
            .filter_entry(ProductOSUtilities::is_not_hidden);
        //.filter_map(|v| v.ok());
        //.for_each(|entry| );

        let mut files_list = Vec::new();

        for entry in entries {
            match entry {
                Ok(entry) => {
                    let path = entry.path();
                    match path.to_str() {
                        None => {}
                        Some(s) => {
                            if entry.metadata().unwrap().is_file() {
                                // let filename = s.split('/').collect::<Vec<&str>>().last().unwrap().to_owned();

                                let mut files_path = files_path.to_owned();
                                files_path.push_str(
                                    s.to_string().replace(files_base_path.as_str(), "").as_str(),
                                );

                                let mut files_data_path = String::from(files_base_path.as_str());
                                files_data_path.push_str(
                                    s.to_string().replace(files_base_path.as_str(), "").as_str(),
                                );

                                files_list.push(files_data_path);
                            }
                        }
                    }
                }
                Err(e) => {
                    return Err(ProductOSError::GenericError(format!(
                        "Failed to read files folder entry: {e:?}"
                    )))
                }
            }
        }

        Ok(files_list)
    }

    #[cfg(feature = "files")]
    fn is_not_hidden(entry: &walkdir::DirEntry) -> bool {
        entry
            .file_name()
            .to_str()
            .is_some_and(|s| !s.starts_with('.'))
    }

    #[cfg(feature = "files")]
    pub fn get_select_file(
        random_generator: &Arc<Mutex<product_os_security::RandomGenerator>>,
        files_path: &str,
    ) -> Result<String, ProductOSError> {
        let mut generator = random_generator.lock().map_err(|e| {
            ProductOSError::GenericError(format!("Failed to acquire mutex lock: {e}"))
        })?;

        match ProductOSUtilities::get_file_list(files_path) {
            Ok(files_list) => {
                let random_value = generator.get_random_usize(0, files_list.len());
                let value: String = files_list.get(random_value).unwrap().clone();
                Ok(value)
            }
            Err(e) => Err(e),
        }
    }

    #[cfg(feature = "logging_std")]
    pub fn define_logging(level: tracing::Level) -> tracing_subscriber::FmtSubscriber {
        // a builder for `FmtSubscriber`.
        tracing_subscriber::FmtSubscriber::builder()
            // filter spans/events with level TRACE or higher.
            .with_max_level(level)
            // build but do not install the subscriber.
            .finish()
    }

    #[cfg(feature = "logging_std")]
    pub fn set_global_logger(definition: tracing_subscriber::FmtSubscriber) {
        match tracing::subscriber::set_global_default(definition) {
            Ok(()) => {}
            Err(e) => {
                tracing::warn!("Error setting default subscriber: {e}")
            }
        }
    }

    #[cfg(feature = "networking_advanced")]
    pub fn get_all_current_host_ip_addresses() -> Vec<core::net::IpAddr> {
        Self::get_all_current_host_ip_addresses_with_log_trace(&product_os_log_trace::LogTrace::noop())
    }

    /// Enumerates interface addresses while logging counts only through the host hook.
    #[cfg(feature = "networking_advanced")]
    pub fn get_all_current_host_ip_addresses_with_log_trace(log_trace: &product_os_log_trace::LogTrace) -> Vec<core::net::IpAddr> {
        let interfaces = pnet::datalink::interfaces();
        let interface_count = interfaces.len();
        let ip_list: Vec<_> = interfaces.into_iter().flat_map(|iface| iface.ips.into_iter().map(|ip| ip.network())).collect();
        events::emit_interface_enumeration(log_trace, interface_count, ip_list.len());
        ip_list
    }

    #[cfg(feature = "networking_std")]
    pub fn get_socket_address(host: &str, port: u16, default_all_interfaces: bool) -> SocketAddr {
        Self::get_socket_address_with_log_trace(
            host,
            port,
            default_all_interfaces,
            &product_os_log_trace::LogTrace::noop(),
        )
    }

    /// Creates a socket address and reports safe fallback reasons through the consumer hook.
    #[cfg(feature = "networking_std")]
    pub fn get_socket_address_with_log_trace(
        host: &str,
        port: u16,
        default_all_interfaces: bool,
        log_trace: &product_os_log_trace::LogTrace,
    ) -> SocketAddr {
        Self::resolve_socket_address(host, port, default_all_interfaces, log_trace, lookup_host)
    }

    #[cfg(feature = "networking_std")]
    fn resolve_socket_address(
        host: &str,
        port: u16,
        default_all_interfaces: bool,
        log_trace: &product_os_log_trace::LogTrace,
        resolve: impl FnOnce(&str) -> std::io::Result<Vec<IpAddr>>,
    ) -> SocketAddr {
        // IP literals do not require DNS and must not inherit resolver failures.
        if let Ok(address) = IpAddr::from_str(host) {
            return SocketAddr::from((address, port));
        }
        let (fallback, scope) = if default_all_interfaces {
            (Ipv4Addr::UNSPECIFIED, "all_interfaces")
        } else {
            (Ipv4Addr::LOCALHOST, "loopback")
        };
        let reason = match resolve(host) {
            Ok(addresses) => match addresses.first() {
                Some(address) => return SocketAddr::from((*address, port)),
                None => "no_resolved_address",
            },
            Err(error) => events::resolver_reason(&error),
        };
        events::emit_socket_address_fallback_with_scope(log_trace, "configured_host", reason, scope);
        SocketAddr::from((fallback, port))
    }

    #[cfg(feature = "networking_std")]
    pub fn get_all_interfaces_socket_address(host: &str, port: u16) -> SocketAddr {
        Self::get_all_interfaces_socket_address_with_log_trace(
            host,
            port,
            &product_os_log_trace::LogTrace::noop(),
        )
    }

    /// Creates an all-interfaces address and reports invalid configuration safely.
    #[cfg(feature = "networking_std")]
    pub fn get_all_interfaces_socket_address_with_log_trace(
        host: &str,
        port: u16,
        log_trace: &product_os_log_trace::LogTrace,
    ) -> SocketAddr {
        let socket_port = port;

        let default_address = SocketAddr::from((Ipv4Addr::UNSPECIFIED, socket_port));

        match Ipv4Addr::from_str(host) {
            Ok(address) => SocketAddr::from((IpAddr::V4(address), socket_port)),
            Err(_) => {
                if let Ok(address) = Ipv6Addr::from_str(host) {
                    SocketAddr::from((IpAddr::V6(address), socket_port))
                } else {
                    events::emit_socket_address_fallback(
                        log_trace,
                        "all_interfaces",
                        "invalid_address",
                    );
                    default_address
                }
            }
        }
    }

    #[cfg(feature = "networking_std")]
    pub fn get_local_socket_address(host: &str, port: u16) -> SocketAddr {
        Self::get_local_socket_address_with_log_trace(
            host,
            port,
            &product_os_log_trace::LogTrace::noop(),
        )
    }

    /// Creates a local address and reports invalid configuration safely.
    #[cfg(feature = "networking_std")]
    pub fn get_local_socket_address_with_log_trace(
        host: &str,
        port: u16,
        log_trace: &product_os_log_trace::LogTrace,
    ) -> SocketAddr {
        let socket_port = port;

        let default_address = SocketAddr::from((Ipv4Addr::LOCALHOST, socket_port));

        match Ipv4Addr::from_str(host) {
            Ok(address) => SocketAddr::from((IpAddr::V4(address), socket_port)),
            Err(_) => {
                if let Ok(address) = Ipv6Addr::from_str(host) {
                    SocketAddr::from((IpAddr::V6(address), socket_port))
                } else {
                    events::emit_socket_address_fallback(
                        log_trace,
                        "local_host",
                        "invalid_address",
                    );
                    default_address
                }
            }
        }
    }

    // JSON Utilities

    /// Finds a property in a JSON value using dot notation for nested paths.
    ///
    /// Supports navigating through nested objects and arrays using:
    /// - Dot notation for objects: `"user.name"`
    /// - Numeric indices for arrays: `"items.0"`
    /// - Combined: `"users.0.profile.email"`
    ///
    /// # Arguments
    ///
    /// * `object` - The JSON value to search
    /// * `property` - Dot-separated path to the property
    /// * `default_value` - Value to return if property not found
    ///
    /// # Returns
    ///
    /// The found JSON value, or `default_value` if not found
    ///
    /// # Examples
    ///
    /// ```rust
    /// # #[cfg(feature = "json")]
    /// # {
    /// use product_os_utilities::ProductOSUtilities;
    /// use serde_json::json;
    ///
    /// let data = json!({"user": {"name": "Alice", "age": 30}});
    ///
    /// let name = ProductOSUtilities::find_json_property(&data, "user.name", &json!(null));
    /// assert_eq!(name, json!("Alice"));
    ///
    /// let missing = ProductOSUtilities::find_json_property(&data, "user.email", &json!("none"));
    /// assert_eq!(missing, json!("none"));
    /// # }
    /// ```
    #[cfg(feature = "json")]
    pub fn find_json_property(
        object: &serde_json::Value,
        property: &str,
        default_value: &serde_json::Value,
    ) -> serde_json::Value {
        let property_parts = property.split('.').collect::<Vec<&str>>();
        let property_parts_length = property_parts.len();

        ProductOSUtilities::find_json_property_internal(
            object,
            &property_parts,
            default_value,
            0,
            property_parts_length,
        )
    }

    #[cfg(feature = "json")]
    fn find_json_property_internal(
        object: &serde_json::Value,
        property_parts: &[&str],
        default_value: &serde_json::Value,
        depth: usize,
        property_parts_length: usize,
    ) -> serde_json::Value {
        match object {
            serde_json::Value::Array(array) => {
                match usize::from_str(property_parts.get(depth).unwrap()) {
                    Ok(prop) => match array.get(prop) {
                        None => default_value.to_owned(),
                        Some(value) => {
                            if depth == property_parts_length - 1 {
                                value.to_owned()
                            } else {
                                ProductOSUtilities::find_json_property_internal(
                                    value,
                                    property_parts,
                                    default_value,
                                    depth + 1,
                                    property_parts_length,
                                )
                            }
                        }
                    },
                    Err(_) => default_value.to_owned(),
                }
            }
            serde_json::Value::Object(o) => {
                match o.get_key_value(&(*property_parts.get(depth).unwrap()).to_string()) {
                    None => default_value.to_owned(),
                    Some((_, value)) => {
                        if depth == property_parts_length - 1 {
                            value.to_owned()
                        } else {
                            ProductOSUtilities::find_json_property_internal(
                                value,
                                property_parts,
                                default_value,
                                depth + 1,
                                property_parts_length,
                            )
                        }
                    }
                }
            }
            _ => default_value.to_owned(),
        }
    }

    #[cfg(feature = "json")]
    pub fn is_number_json(object: &serde_json::Value) -> bool {
        match object {
            serde_json::Value::Number(_) => true,
            serde_json::Value::String(s) => RE_NUMBER.is_match(s.as_str()),
            _ => false,
        }
    }

    #[cfg(feature = "json")]
    pub fn is_integer_json(object: &serde_json::Value) -> bool {
        match object {
            serde_json::Value::Number(n) => n.is_i64() || n.is_u64(),
            serde_json::Value::String(s) => RE_INTEGER.is_match(s.as_str()),
            _ => false,
        }
    }

    #[cfg(feature = "json")]
    pub fn is_float_json(object: &serde_json::Value) -> bool {
        match object {
            serde_json::Value::Number(n) => n.is_f64(),
            serde_json::Value::String(s) => RE_FLOAT.is_match(s.as_str()),
            _ => false,
        }
    }

    #[cfg(feature = "json")]
    pub fn is_boolean_json(object: &serde_json::Value) -> bool {
        match object {
            serde_json::Value::Bool(_) => true,
            serde_json::Value::Number(n) => {
                if n.is_i64() {
                    matches!(n.as_i64().unwrap(), 0 | 1)
                } else if n.is_u64() {
                    matches!(n.as_u64().unwrap(), 0 | 1)
                } else {
                    false
                }
            }
            serde_json::Value::String(s) => RE_BOOLEAN.is_match(s.as_str()),
            _ => false,
        }
    }

    #[cfg(feature = "json")]
    pub fn is_date_json(object: &serde_json::Value) -> bool {
        match object {
            serde_json::Value::String(s) => NaiveDateTime::from_str(s.as_str()).is_ok(),
            _ => false,
        }
    }

    #[cfg(feature = "json")]
    pub fn is_base64_json(object: &serde_json::Value) -> bool {
        match object {
            serde_json::Value::String(s) => RE_BASE64.is_match(s.as_str()),
            _ => false,
        }
    }

    #[cfg(feature = "json")]
    pub fn is_mime_type_json(object: &serde_json::Value) -> bool {
        match object {
            serde_json::Value::String(s) => RE_MIME_TYPE.is_match(s.as_str()),
            _ => false,
        }
    }

    #[cfg(all(feature = "json", feature = "content"))]
    pub fn is_valid_mime_type_json(object: &serde_json::Value) -> Option<String> {
        match object {
            serde_json::Value::String(s) => s
                .as_str()
                .sniff_mime_type()
                .map(std::string::ToString::to_string),
            _ => None,
        }
    }

    #[cfg(all(feature = "json", feature = "content"))]
    pub fn is_binary_json(object: &serde_json::Value) -> bool {
        match object {
            serde_json::Value::String(s) => matches!(inspect(s.as_bytes()), ContentType::BINARY),
            _ => false,
        }
    }

    #[cfg(all(feature = "json", feature = "xml"))]
    pub fn is_xml_json(object: &serde_json::Value) -> bool {
        match object {
            serde_json::Value::String(s) => {
                let trimmed = s.trim();
                if !trimmed.starts_with('<') {
                    return false;
                }
                let parser = xml::reader::EventReader::from_str(trimmed);

                let mut has_element = false;
                for e in parser {
                    match e {
                        Ok(xml::reader::XmlEvent::StartElement { .. }) => {
                            has_element = true;
                        }
                        Err(e) => {
                            let _ = e; // intentionally ignored for validation
                            return false;
                        }
                        _ => {}
                    }
                }

                has_element
            }
            _ => false,
        }
    }

    #[cfg(feature = "json")]
    pub fn is_array_json(object: &serde_json::Value) -> bool {
        matches!(object, serde_json::Value::Array(_))
    }

    #[cfg(feature = "json")]
    pub fn is_string_json(object: &serde_json::Value) -> bool {
        matches!(object, serde_json::Value::String(_))
    }

    #[cfg(feature = "json")]
    pub fn is_option_json(object: &serde_json::Value) -> bool {
        matches!(
            object,
            serde_json::Value::String(_)
                | serde_json::Value::Number(_)
                | serde_json::Value::Bool(_)
        )
    }

    #[cfg(feature = "json")]
    pub fn is_object_json(object: &serde_json::Value) -> bool {
        matches!(object, serde_json::Value::Object(_))
    }

    #[cfg(feature = "json")]
    pub fn is_null_json(object: &serde_json::Value) -> bool {
        matches!(object, serde_json::Value::Null)
    }

    #[cfg(feature = "data")]
    pub fn data_type_json(object: &serde_json::Value) -> DataFormat {
        if ProductOSUtilities::is_number_json(object) {
            return DataFormat::Number;
        }

        if ProductOSUtilities::is_boolean_json(object) {
            return DataFormat::Boolean;
        }

        if ProductOSUtilities::is_date_json(object) {
            return DataFormat::Date;
        }

        #[cfg(all(feature = "json", feature = "xml"))]
        {
            if ProductOSUtilities::is_xml_json(object) {
                return DataFormat::XML;
            }
        }

        if ProductOSUtilities::is_object_json(object) {
            return DataFormat::JSON;
        }

        if ProductOSUtilities::is_array_json(object) {
            return DataFormat::List;
        }

        if ProductOSUtilities::is_base64_json(object) {
            return DataFormat::Base64;
        }

        #[cfg(all(feature = "json", feature = "content"))]
        {
            if ProductOSUtilities::is_binary_json(object) {
                return DataFormat::Binary;
            }
        }

        #[cfg(all(feature = "json", feature = "content"))]
        {
            match ProductOSUtilities::is_valid_mime_type_json(object) {
                None => {
                    if ProductOSUtilities::is_string_json(object) {
                        return DataFormat::Text;
                    } else if ProductOSUtilities::is_option_json(object) {
                        return DataFormat::Option(object.to_string());
                    }
                }
                Some(s) => return DataFormat::Mime(s),
            }
        }

        DataFormat::Unknown
    }

    /// Generates indentation string with the specified depth.
    ///
    /// Each indentation level consists of 4 spaces. This is useful for formatting
    /// output, generating code, or creating structured text.
    ///
    /// # Arguments
    ///
    /// * `size` - Number of indentation levels
    ///
    /// # Returns
    ///
    /// A String containing `size * 4` spaces
    ///
    /// # Examples
    ///
    /// ```rust
    /// # #[cfg(feature = "text")]
    /// # {
    /// use product_os_utilities::ProductOSUtilities;
    ///
    /// assert_eq!(ProductOSUtilities::text_indent(0), "");
    /// assert_eq!(ProductOSUtilities::text_indent(1), "    ");
    /// assert_eq!(ProductOSUtilities::text_indent(2), "        ");
    /// # }
    /// ```
    #[cfg(feature = "text")]
    pub fn text_indent(size: usize) -> String {
        const INDENT: &str = "    ";
        (0..size)
            .map(|_| INDENT)
            .fold(String::with_capacity(size * INDENT.len()), |r, s| r + s)
    }

    #[cfg(feature = "yaml")]
    pub fn yaml_to_string(
        yaml: &serde_yaml::Value,
        is_document: bool,
    ) -> Result<String, ProductOSError> {
        let depth = 0;

        let mut yaml_string = String::new();

        if is_document {
            yaml_string.push_str("---\n");
        }

        match ProductOSUtilities::yaml_to_string_internal(yaml, depth) {
            Ok(yaml_str) => yaml_string.push_str(yaml_str.as_str()),
            Err(e) => return Err(e),
        }

        Ok(yaml_string)
    }

    #[cfg(feature = "yaml")]
    pub fn string_to_yaml(yaml_string: &str) -> Result<serde_yaml::Value, ProductOSError> {
        match serde_yaml::from_str(yaml_string) {
            Ok(v) => Ok(v),
            Err(e) => Err(ProductOSError::GenericError(e.to_string())),
        }
    }

    #[cfg(feature = "yaml")]
    fn yaml_to_string_internal(
        yaml: &serde_yaml::Value,
        depth: usize,
    ) -> Result<String, ProductOSError> {
        let mut yaml_string = String::new();

        match yaml {
            serde_yaml::Value::Null => {}
            serde_yaml::Value::Bool(b) => yaml_string.push_str(format!("{b}").as_str()),
            serde_yaml::Value::Number(n) => match n.as_u64() {
                Some(u) => yaml_string.push_str(format!("{u}").as_str()),
                None => match n.as_f64() {
                    Some(f) => yaml_string.push_str(format!("{f}").as_str()),
                    None => match n.as_i64() {
                        Some(i) => yaml_string.push_str(format!("{i}").as_str()),
                        None => {
                            return Err(ProductOSError::GenericError(String::from(
                                "Could not convert YAML",
                            )))
                        }
                    },
                },
            },
            serde_yaml::Value::String(s) => yaml_string.push_str(s.clone().as_str()),
            serde_yaml::Value::Sequence(a) => {
                for element in a {
                    yaml_string
                        .push_str(format!("{}- ", ProductOSUtilities::text_indent(depth)).as_str());

                    match ProductOSUtilities::yaml_to_string_internal(element, depth + 1) {
                        Ok(value) => {
                            yaml_string.push_str(value.as_str());
                        }
                        Err(e) => return Err(e),
                    }

                    yaml_string.push('\n');
                }
            }
            serde_yaml::Value::Mapping(m) => {
                for (key, value) in m {
                    match ProductOSUtilities::yaml_to_string_internal(key, depth) {
                        Ok(key) => {
                            yaml_string.push_str(
                                format!("{}{}: ", ProductOSUtilities::text_indent(depth), key)
                                    .as_str(),
                            );
                        }
                        Err(e) => return Err(e),
                    }

                    match ProductOSUtilities::yaml_to_string_internal(value, depth + 1) {
                        Ok(value) => {
                            yaml_string.push_str(value.as_str());
                        }
                        Err(e) => return Err(e),
                    }

                    yaml_string.push('\n');
                }
            }
            serde_yaml::Value::Tagged(t) => {
                let value = ProductOSUtilities::yaml_to_string_internal(&t.value, depth + 1)?;

                yaml_string.push_str(format!("{}: {}\n", t.tag, value).as_str());
            }
        }

        Ok(yaml_string)
    }

    /// Converts a YAML value to JSON format.
    ///
    /// # Deprecated
    ///
    /// Use [`yaml_value_to_json_value`](Self::yaml_value_to_json_value) instead for clearer naming.
    #[deprecated(
        since = "0.0.27",
        note = "Use yaml_value_to_json_value instead for clearer naming"
    )]
    #[cfg(all(feature = "json", feature = "yaml"))]
    pub fn yaml_to_json(yaml: &serde_yaml::Value) -> Result<serde_json::Value, ProductOSError> {
        ProductOSUtilities::yaml_value_to_json_value(yaml)
    }

    /// Converts a JSON value to YAML format.
    ///
    /// # Deprecated
    ///
    /// Has known issues with complex nested structures and may cause stack overflow.
    /// Use [`json_value_to_yaml_value`](Self::json_value_to_yaml_value) instead for reliable conversions.
    ///
    /// # Arguments
    ///
    /// * `value` - The JSON value to convert
    /// * `depth` - Initial indentation depth (usually 0)
    ///
    /// # Errors
    ///
    /// Returns `ProductOSError` if conversion fails or if YAML parsing fails.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # #[cfg(all(feature = "json", feature = "yaml"))]
    /// # {
    /// use product_os_utilities::ProductOSUtilities;
    /// use serde_json::json;
    ///
    /// // Prefer json_value_to_yaml_value instead
    /// let json = json!({"key": "value"});
    /// let yaml = ProductOSUtilities::json_value_to_yaml_value(&json).unwrap();
    /// # }
    /// ```
    #[deprecated(
        since = "0.0.23",
        note = "Use json_value_to_yaml_value instead - this function has stack overflow issues"
    )]
    #[cfg(all(feature = "json", feature = "yaml"))]
    pub fn json_to_yaml(
        value: &serde_json::Value,
        _depth: usize,
    ) -> Result<serde_yaml::Value, ProductOSError> {
        // Fixed implementation: just delegate to the working function
        ProductOSUtilities::json_value_to_yaml_value(value)
    }

    #[cfg(all(feature = "yaml", feature = "json"))]
    pub fn yaml_value_to_json_value(
        value: &serde_yaml::Value,
    ) -> Result<serde_json::Value, ProductOSError> {
        match value {
            serde_yaml::Value::Null => Ok(serde_json::Value::Null),
            serde_yaml::Value::Bool(b) => Ok(serde_json::Value::Bool(b.to_owned())),
            serde_yaml::Value::Number(n) => match n.as_u64() {
                None => match n.as_i64() {
                    None => match n.as_f64() {
                        None => Err(ProductOSError::GenericError(String::from(
                            "Invalid value returned",
                        ))),
                        Some(f) => match serde_json::Number::from_f64(f.to_owned()) {
                            None => Err(ProductOSError::GenericError(String::from(
                                "Invalid float value returned",
                            ))),
                            Some(f) => Ok(serde_json::Value::Number(f)),
                        },
                    },
                    Some(i) => Ok(serde_json::Value::Number(serde_json::Number::from(
                        i.to_owned(),
                    ))),
                },
                Some(u) => Ok(serde_json::Value::Number(serde_json::Number::from(
                    u.to_owned(),
                ))),
            },
            serde_yaml::Value::String(s) => Ok(serde_json::Value::String(s.to_owned())),
            serde_yaml::Value::Sequence(a) => {
                let mut val_vec: Vec<serde_json::Value> = vec![];

                for e in a.as_slice() {
                    match ProductOSUtilities::yaml_value_to_json_value(e) {
                        Ok(v) => val_vec.push(v),
                        Err(e) => return Err(e),
                    }
                }

                Ok(serde_json::Value::Array(val_vec))
            }
            serde_yaml::Value::Mapping(m) => {
                let mut map = serde_json::Map::new();

                for (k, v) in m {
                    let key = match ProductOSUtilities::yaml_value_to_json_value(k) {
                        Ok(v) => match v {
                            serde_json::Value::String(k) => k,
                            _ => {
                                return Err(ProductOSError::GenericError(String::from(
                                    "Invalid value returned",
                                )))
                            }
                        },
                        Err(e) => return Err(e),
                    };

                    let value = ProductOSUtilities::yaml_value_to_json_value(v)?;

                    map.insert(key, value);
                }

                Ok(serde_json::Value::Object(map))
            }
            serde_yaml::Value::Tagged(t) => {
                let tag = t.tag.to_string();
                let value = ProductOSUtilities::yaml_value_to_json_value(&t.value)?;

                let mut map = serde_json::Map::new();
                map.insert(tag, value);

                Ok(serde_json::Value::Object(map))
            }
        }
    }

    #[cfg(all(feature = "yaml", feature = "json"))]
    pub fn json_value_to_yaml_value(
        value: &serde_json::Value,
    ) -> Result<serde_yaml::Value, ProductOSError> {
        match value {
            serde_json::Value::Null => Ok(serde_yaml::Value::Null),
            serde_json::Value::Bool(b) => Ok(serde_yaml::Value::Bool(b.to_owned())),
            serde_json::Value::Number(n) => match n.as_u64() {
                None => match n.as_i64() {
                    None => match n.as_f64() {
                        None => Err(ProductOSError::GenericError(String::from(
                            "Invalid value returned",
                        ))),
                        Some(f) => Ok(serde_yaml::Value::Number(serde_yaml::Number::from(
                            f.to_owned(),
                        ))),
                    },
                    Some(i) => Ok(serde_yaml::Value::Number(serde_yaml::Number::from(
                        i.to_owned(),
                    ))),
                },
                Some(u) => Ok(serde_yaml::Value::Number(serde_yaml::Number::from(
                    u.to_owned(),
                ))),
            },
            serde_json::Value::String(s) => Ok(serde_yaml::Value::String(s.to_owned())),
            serde_json::Value::Array(a) => {
                let mut val_vec: Vec<serde_yaml::Value> = vec![];

                for e in a.as_slice() {
                    match ProductOSUtilities::json_value_to_yaml_value(e) {
                        Ok(v) => val_vec.push(v),
                        Err(e) => return Err(e),
                    }
                }

                Ok(serde_yaml::Value::Sequence(val_vec))
            }
            serde_json::Value::Object(o) => {
                let mut map = serde_yaml::Mapping::new();

                for (k, v) in o {
                    let key = serde_yaml::Value::String(k.to_owned());

                    let value = ProductOSUtilities::json_value_to_yaml_value(v)?;

                    map.insert(key, value);
                }

                Ok(serde_yaml::Value::Mapping(map))
            }
        }
    }

    #[cfg(feature = "yaml")]
    pub fn find_yaml_property(
        yaml: &serde_yaml::Value,
        property: &str,
        default_value: &serde_yaml::Value,
    ) -> serde_yaml::Value {
        let property_parts = property.split('.').collect::<Vec<&str>>();
        let property_parts_length = property_parts.len();

        ProductOSUtilities::find_yaml_property_internal(
            yaml,
            &property_parts,
            default_value,
            0,
            property_parts_length,
        )
    }

    #[cfg(feature = "yaml")]
    fn find_yaml_property_internal(
        yaml: &serde_yaml::Value,
        property_parts: &[&str],
        default_value: &serde_yaml::Value,
        depth: usize,
        property_parts_length: usize,
    ) -> serde_yaml::Value {
        match yaml {
            serde_yaml::Value::Sequence(array) => {
                match usize::from_str(property_parts.get(depth).unwrap()) {
                    Ok(prop) => match array.get(prop) {
                        None => default_value.to_owned(),
                        Some(value) => {
                            if depth == property_parts_length - 1 {
                                value.to_owned()
                            } else {
                                ProductOSUtilities::find_yaml_property_internal(
                                    value,
                                    property_parts,
                                    default_value,
                                    depth + 1,
                                    property_parts_length,
                                )
                            }
                        }
                    },
                    Err(_) => default_value.to_owned(),
                }
            }
            serde_yaml::Value::Mapping(map) => {
                match map.get(serde_yaml::Value::String(
                    (*property_parts.get(depth).unwrap()).to_string(),
                )) {
                    None => default_value.to_owned(),
                    Some(value) => {
                        if depth == property_parts_length - 1 {
                            value.to_owned()
                        } else {
                            ProductOSUtilities::find_yaml_property_internal(
                                value,
                                property_parts,
                                default_value,
                                depth + 1,
                                property_parts_length,
                            )
                        }
                    }
                }
            }
            _ => default_value.to_owned(),
        }
    }
}

#[cfg(all(test, feature = "networking_std"))]
mod socket_tests;

#[cfg(all(test, feature = "data"))]
mod mapping_tests;
