//! # Product OS Configuration
//!
//! A helper crate that provides traits, utilities, and conventions for structuring
//! configuration across the Product OS suite of crates.
//!
//! ## What This Crate Provides
//!
//! - **`ProductOSConfig` trait**: A standard interface that all Product OS configuration
//!   types should implement, supporting file loading, unified config files, and validation.
//! - **File loading utilities**: Generic JSON config file loading via `loader` module.
//! - **Serde conventions**: The `product_os_config!` macro enforces consistent serialization.
//! - **Shared types**: Cross-cutting types like `LogLevel` and `ConfigError`.
//! - **Validation framework**: A `ConfigError` type for structured validation errors.
//!
//! ## Features
//!
//! - `std` - Enable standard library support
//! - `config_file` - Enable loading configuration from JSON files (requires `std`)
//! - `full` - Enable all features
//!
//! ## `no_std` Support
//!
//! This crate supports `no_std` environments with `alloc`. By default, no features
//! are enabled for minimal dependencies.
//!
//! ## Examples
//!
//! ### Defining a configuration type
//!
//! ```
//! use product_os_configuration::{product_os_config, ProductOSConfig, ConfigError};
//!
//! product_os_config! {
//!     pub struct MyServiceConfig {
//!         pub port: u16,
//!         pub host: String,
//!     }
//! }
//!
//! impl Default for MyServiceConfig {
//!     fn default() -> Self {
//!         Self {
//!             port: 8080,
//!             host: String::from("localhost"),
//!         }
//!     }
//! }
//!
//! impl ProductOSConfig for MyServiceConfig {
//!     const SECTION_KEY: &'static str = "myService";
//!
//!     fn validate(&self) -> Result<(), ConfigError> {
//!         if self.port == 0 {
//!             return Err(ConfigError::ValidationError(vec!["port must be non-zero".into()]));
//!         }
//!         Ok(())
//!     }
//! }
//! ```

#![no_std]
#![warn(missing_docs)]
#![warn(clippy::all)]
#![warn(clippy::pedantic)]
#![allow(clippy::module_name_repetitions)]

extern crate alloc;

pub mod error;
pub mod logging;

#[cfg(feature = "config_file")]
pub mod loader;

#[cfg(not(feature = "config_file"))]
/// Configuration file loading utilities (requires `config_file` feature).
pub mod loader {}

// Re-export commonly used types
pub use error::ConfigError;
pub use logging::{LogLevel, Logging};

use serde::{Deserialize, Serialize};

/// Macro to apply standard Product OS serde configuration to a struct or enum.
///
/// This macro adds the following derives and attributes:
/// - `Clone`, `Debug`, `Serialize`, `Deserialize`
/// - `#[serde(rename_all = "camelCase")]`
///
/// # Examples
///
/// ```
/// use product_os_configuration::product_os_config;
///
/// product_os_config! {
///     pub struct MyConfig {
///         pub some_field: String,
///         pub another_field: u32,
///     }
/// }
/// ```
///
/// The above expands to:
///
/// ```
/// #[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
/// #[serde(rename_all = "camelCase")]
/// pub struct MyConfig {
///     pub some_field: String,
///     pub another_field: u32,
/// }
/// ```
#[macro_export]
macro_rules! product_os_config {
    ($item:item) => {
        #[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
        #[serde(rename_all = "camelCase")]
        $item
    };
}

/// Trait that all Product OS configuration types should implement.
///
/// This trait provides a standard interface for configuration types, including
/// loading from files, loading from a section of a unified config file,
/// and validation.
///
/// Default implementations are provided for `from_file` and `from_unified_file`
/// (behind the `config_file` feature). Implementors only need to set `SECTION_KEY`
/// and optionally override `validate`.
///
/// # Examples
///
/// ```
/// use product_os_configuration::{ProductOSConfig, ConfigError};
/// use serde::{Serialize, Deserialize};
///
/// #[derive(Clone, Debug, Default, Serialize, Deserialize)]
/// #[serde(rename_all = "camelCase")]
/// pub struct StoreConfig {
///     pub host: String,
///     pub port: u16,
/// }
///
/// impl ProductOSConfig for StoreConfig {
///     const SECTION_KEY: &'static str = "store";
///
///     fn validate(&self) -> Result<(), ConfigError> {
///         let mut errors = Vec::new();
///         if self.host.is_empty() {
///             errors.push("host must not be empty".into());
///         }
///         if errors.is_empty() { Ok(()) }
///         else { Err(ConfigError::ValidationError(errors)) }
///     }
/// }
/// ```
pub trait ProductOSConfig:
    Serialize + for<'de> Deserialize<'de> + Clone + core::fmt::Debug + Default
{
    /// The key name used when this config appears as a section
    /// in a unified config file (e.g., "browser", "store", "network").
    const SECTION_KEY: &'static str;

    /// Load configuration from a standalone JSON file at the given path.
    ///
    /// The default implementation reads the entire file and deserializes it.
    /// Requires the `config_file` feature.
    ///
    /// # Errors
    ///
    /// Returns `ConfigError` if the file cannot be read or parsed.
    #[cfg(feature = "config_file")]
    fn from_file(path: &str) -> Result<Self, ConfigError> {
        loader::load_from_file(path)
    }

    /// Load configuration from a section of a unified JSON config file.
    ///
    /// The default implementation reads the file, finds the key matching
    /// `SECTION_KEY`, and deserializes that section.
    /// Requires the `config_file` feature.
    ///
    /// # Errors
    ///
    /// Returns `ConfigError` if the file cannot be read, the section is missing,
    /// or the section cannot be parsed.
    #[cfg(feature = "config_file")]
    fn from_unified_file(path: &str) -> Result<Self, ConfigError> {
        loader::load_section_from_file(path, Self::SECTION_KEY)
    }

    /// Validate the configuration, returning errors if invalid.
    ///
    /// The default implementation returns `Ok(())` (no validation).
    /// Override this to add custom validation logic.
    ///
    /// # Errors
    ///
    /// Returns `ConfigError::ValidationError` with a list of error messages
    /// if validation fails.
    fn validate(&self) -> Result<(), ConfigError> {
        Ok(())
    }
}
