//! URI types (stub for `no_std`).

pub use super::Uri;

use alloc::string::String;
use core::fmt;

/// The authority component of a URI (stub for `no_std`).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Authority(String);

impl Authority {
    /// Returns the authority as a string slice.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl core::str::FromStr for Authority {
    type Err = crate::Infallible;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Ok(Authority(String::from(s)))
    }
}

impl fmt::Display for Authority {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// The scheme component of a URI (stub for `no_std`).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Scheme(&'static str);

impl Scheme {
    /// HTTP scheme.
    pub const HTTP: Scheme = Scheme("http");
    /// HTTPS scheme.
    pub const HTTPS: Scheme = Scheme("https");

    /// Returns the scheme as a string slice.
    pub fn as_str(&self) -> &str {
        self.0
    }
}

impl core::str::FromStr for Scheme {
    type Err = crate::Infallible;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "http" => Ok(Scheme::HTTP),
            "https" => Ok(Scheme::HTTPS),
            _ => Ok(Scheme("unknown")),
        }
    }
}

impl fmt::Display for Scheme {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.0)
    }
}
