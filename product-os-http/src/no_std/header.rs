//! HTTP header types and well-known header name constants (stub for `no_std`).

use alloc::string::String;
use alloc::vec::Vec;
use core::fmt;

/// A header name (stub for `no_std`).
///
/// Internally stores either a static string reference (for well-known constants)
/// or an owned `String`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct HeaderName(HeaderNameInner);

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum HeaderNameInner {
    Static(&'static str),
    Owned(String),
}

impl HeaderName {
    /// Create a header name from a static string.
    pub const fn from_static(s: &'static str) -> Self {
        HeaderName(HeaderNameInner::Static(s))
    }

    /// Create a header name from bytes.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, crate::Infallible> {
        match core::str::from_utf8(bytes) {
            Ok(s) => Ok(HeaderName(HeaderNameInner::Owned(String::from(s)))),
            Err(_) => Ok(HeaderName(HeaderNameInner::Owned(String::new()))),
        }
    }

    /// Returns the header name as a string slice.
    pub fn as_str(&self) -> &str {
        match &self.0 {
            HeaderNameInner::Static(s) => s,
            HeaderNameInner::Owned(s) => s.as_str(),
        }
    }
}

impl PartialOrd for HeaderName {
    fn partial_cmp(&self, other: &Self) -> Option<core::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for HeaderName {
    fn cmp(&self, other: &Self) -> core::cmp::Ordering {
        self.as_str().cmp(other.as_str())
    }
}

impl core::str::FromStr for HeaderName {
    type Err = crate::Infallible;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Ok(HeaderName(HeaderNameInner::Owned(String::from(s))))
    }
}

impl TryFrom<String> for HeaderName {
    type Error = crate::Infallible;
    fn try_from(s: String) -> Result<Self, Self::Error> {
        Ok(HeaderName(HeaderNameInner::Owned(s)))
    }
}

impl From<&'static str> for HeaderName {
    fn from(s: &'static str) -> Self {
        HeaderName(HeaderNameInner::Owned(String::from(s)))
    }
}

impl fmt::Display for HeaderName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl PartialEq<str> for HeaderName {
    fn eq(&self, other: &str) -> bool {
        self.as_str().eq_ignore_ascii_case(other)
    }
}

impl PartialEq<HeaderName> for str {
    fn eq(&self, other: &HeaderName) -> bool {
        self.eq_ignore_ascii_case(other.as_str())
    }
}

/// A header value (stub for `no_std`).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct HeaderValue(String);

impl HeaderValue {
    /// Create a header value from a static string.
    pub fn from_static(s: &'static str) -> Self {
        HeaderValue(String::from(s))
    }

    /// Create a header value from bytes.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, crate::Infallible> {
        match core::str::from_utf8(bytes) {
            Ok(s) => Ok(HeaderValue(String::from(s))),
            Err(_) => Ok(HeaderValue(String::new())),
        }
    }

    /// Returns the value as a byte slice.
    pub fn as_bytes(&self) -> &[u8] {
        self.0.as_bytes()
    }

    /// Attempt to convert to a `str`.
    pub fn to_str(&self) -> Result<&str, crate::Infallible> {
        Ok(&self.0)
    }
}

impl core::str::FromStr for HeaderValue {
    type Err = crate::Infallible;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Ok(HeaderValue(String::from(s)))
    }
}

impl TryFrom<String> for HeaderValue {
    type Error = crate::Infallible;
    fn try_from(s: String) -> Result<Self, Self::Error> {
        Ok(HeaderValue(s))
    }
}

impl From<&'static str> for HeaderValue {
    fn from(s: &'static str) -> Self {
        HeaderValue(String::from(s))
    }
}

impl fmt::Display for HeaderValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// A multi-map of header names to values (stub for `no_std`).
///
/// This implementation uses a `Vec` of `(HeaderName, HeaderValue)` pairs
/// to allow multiple values for the same header name.
#[derive(Debug, Clone, Default)]
pub struct HeaderMap {
    entries: Vec<(HeaderName, HeaderValue)>,
}

impl HeaderMap {
    /// Create an empty header map.
    pub fn new() -> Self {
        HeaderMap {
            entries: Vec::new(),
        }
    }

    /// Insert a header. If the name already exists, replaces the first occurrence.
    pub fn insert(&mut self, name: HeaderName, value: HeaderValue) -> Option<HeaderValue> {
        for entry in &mut self.entries {
            if entry.0 == name {
                let old = core::mem::replace(&mut entry.1, value);
                return Some(old);
            }
        }
        self.entries.push((name, value));
        None
    }

    /// Append a header value (allows multiple values per name).
    pub fn append(&mut self, name: HeaderName, value: HeaderValue) {
        self.entries.push((name, value));
    }

    /// Get a reference to the first value for a header name.
    pub fn get(&self, name: &HeaderName) -> Option<&HeaderValue> {
        self.entries.iter().find(|(n, _)| n == name).map(|(_, v)| v)
    }

    /// Returns an iterator over all values for a given header name.
    pub fn get_all<'a>(
        &'a self,
        name: &'a HeaderName,
    ) -> impl Iterator<Item = &'a HeaderValue> + 'a {
        self.entries
            .iter()
            .filter(move |(n, _)| n == name)
            .map(|(_, v)| v)
    }

    /// Returns true if the map contains the given header name.
    pub fn contains_key(&self, name: &HeaderName) -> bool {
        self.entries.iter().any(|(n, _)| n == name)
    }

    /// Returns the number of entries (including duplicates).
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Returns true if there are no entries.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Returns an iterator over (name, value) pairs.
    pub fn iter(&self) -> impl Iterator<Item = (&HeaderName, &HeaderValue)> {
        self.entries.iter().map(|(n, v)| (n, v))
    }
}

// Well-known header name constants
/// `authorization`
pub const AUTHORIZATION: HeaderName = HeaderName::from_static("authorization");
/// `host`
pub const HOST: HeaderName = HeaderName::from_static("host");
/// `location`
pub const LOCATION: HeaderName = HeaderName::from_static("location");
/// `cookie`
pub const COOKIE: HeaderName = HeaderName::from_static("cookie");
/// `set-cookie`
pub const SET_COOKIE: HeaderName = HeaderName::from_static("set-cookie");
/// `content-encoding`
pub const CONTENT_ENCODING: HeaderName = HeaderName::from_static("content-encoding");
/// `accept-encoding`
pub const ACCEPT_ENCODING: HeaderName = HeaderName::from_static("accept-encoding");
/// `upgrade`
pub const UPGRADE: HeaderName = HeaderName::from_static("upgrade");
