//! Configuration error types

use alloc::string::String;
use alloc::vec::Vec;
use core::fmt;

/// Error type for configuration operations
#[derive(Debug, Clone)]
pub enum ConfigError {
    /// Error reading a configuration file
    FileReadError(String),
    /// Error parsing configuration data
    ParseError(String),
    /// A required configuration section is missing
    MissingSectionError(String),
    /// Configuration validation failed
    ValidationError(Vec<String>),
}

impl fmt::Display for ConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::FileReadError(msg) => write!(f, "Config file read error: {msg}"),
            Self::ParseError(msg) => write!(f, "Config parse error: {msg}"),
            Self::MissingSectionError(key) => write!(f, "Missing config section: {key}"),
            Self::ValidationError(errors) => {
                write!(f, "Config validation errors: ")?;
                for (i, err) in errors.iter().enumerate() {
                    if i > 0 {
                        write!(f, "; ")?;
                    }
                    write!(f, "{err}")?;
                }
                Ok(())
            }
        }
    }
}

#[cfg(feature = "std")]
extern crate std;

#[cfg(feature = "std")]
impl std::error::Error for ConfigError {}
