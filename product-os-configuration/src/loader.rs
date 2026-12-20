//! Configuration file loading utilities
//!
//! Provides generic functions for loading configuration from JSON files.
//! Requires the `config_file` feature (which implies `std`).

extern crate std;

use crate::error::ConfigError;
use alloc::format;
use alloc::string::ToString;

/// Load a configuration value from a JSON file.
///
/// Reads the entire file and deserializes it into the target type.
///
/// # Arguments
///
/// * `path` - Path to the JSON configuration file
///
/// # Errors
///
/// Returns `ConfigError::FileReadError` if the file cannot be read,
/// or `ConfigError::ParseError` if the JSON cannot be deserialized.
///
/// # Examples
///
/// ```no_run
/// # #[cfg(feature = "config_file")]
/// # {
/// use product_os_configuration::loader::load_from_file;
/// use serde::Deserialize;
///
/// #[derive(Deserialize)]
/// struct MyConfig { port: u16 }
///
/// let config: MyConfig = load_from_file("config.json").unwrap();
/// # }
/// ```
#[cfg(feature = "config_file")]
pub fn load_from_file<T: serde::de::DeserializeOwned>(path: &str) -> Result<T, ConfigError> {
    let contents = std::fs::read_to_string(path)
        .map_err(|e| ConfigError::FileReadError(format!("{path}: {e}")))?;

    serde_json::from_str(&contents).map_err(|e| ConfigError::ParseError(format!("{path}: {e}")))
}

/// Load a configuration value from a specific section (top-level key) of a JSON file.
///
/// Reads the file, parses the top-level JSON object, extracts the value at
/// the given key, and deserializes it into the target type.
///
/// # Arguments
///
/// * `path` - Path to the JSON configuration file
/// * `key` - The top-level key to extract (e.g., "browser", "store")
///
/// # Errors
///
/// Returns `ConfigError::FileReadError` if the file cannot be read,
/// `ConfigError::ParseError` if the JSON is invalid,
/// or `ConfigError::MissingSectionError` if the key does not exist.
///
/// # Examples
///
/// ```no_run
/// # #[cfg(feature = "config_file")]
/// # {
/// use product_os_configuration::loader::load_section_from_file;
/// use serde::Deserialize;
///
/// #[derive(Deserialize)]
/// struct BrowserConfig { headless: bool }
///
/// let config: BrowserConfig = load_section_from_file("config.json", "browser").unwrap();
/// # }
/// ```
#[cfg(feature = "config_file")]
pub fn load_section_from_file<T: serde::de::DeserializeOwned>(
    path: &str,
    key: &str,
) -> Result<T, ConfigError> {
    let contents = std::fs::read_to_string(path)
        .map_err(|e| ConfigError::FileReadError(format!("{path}: {e}")))?;

    let root: serde_json::Value = serde_json::from_str(&contents)
        .map_err(|e| ConfigError::ParseError(format!("{path}: {e}")))?;

    let section = root
        .get(key)
        .ok_or_else(|| ConfigError::MissingSectionError(key.to_string()))?;

    serde_json::from_value(section.clone())
        .map_err(|e| ConfigError::ParseError(format!("{path}[{key}]: {e}")))
}
