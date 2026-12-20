//! Protocol and proxy configuration types
//!
//! This module provides types for configuring proxy connections.

use alloc::string::String;

/// Proxy protocol specification
///
/// Defines the protocol to use for proxy connections.
#[cfg(any(feature = "request", feature = "request_std"))]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Protocol {
    /// SOCKS5 proxy with remote DNS resolution.
    SOCKS5,
    /// Plain HTTP proxy, forwarding HTTP and tunneling HTTPS destinations.
    HTTP,
    /// TLS-protected HTTP proxy, forwarding HTTP and tunneling HTTPS destinations.
    HTTPS,
}

/// Proxy configuration
///
/// Specifies the protocol and address for a proxy server.
#[cfg(any(feature = "request", feature = "request_std"))]
#[derive(Clone, PartialEq, Eq)]
pub struct Proxy {
    /// The protocol to use for the proxy connection
    pub protocol: Protocol,
    /// Proxy address such as `proxy.example.com:8080` or `http://user:pass@proxy.example.com:8080`.
    /// Percent-encode special characters in credentials.
    pub address: String,
}

#[cfg(any(feature = "request", feature = "request_std"))]
impl core::fmt::Debug for Proxy {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Proxy")
            .field("protocol", &self.protocol)
            .field("address", &"[redacted]")
            .finish()
    }
}

#[cfg(feature = "std_hyper")]
#[derive(Clone)]
pub(crate) struct ProxyEndpoint {
    pub protocol: Protocol,
    pub authority: String,
    pub credentials: Option<(String, String)>,
}

#[cfg(feature = "std_hyper")]
impl ProxyEndpoint {
    #[cfg(feature = "std_hyper")]
    pub fn http_authorization(&self) -> Result<Option<product_os_http::HeaderValue>, &'static str> {
        use alloc::format;
        use base64::Engine;
        if self.protocol == Protocol::SOCKS5 {
            return Ok(None);
        }
        self.credentials
            .as_ref()
            .map(|(user, password)| {
                let encoded =
                    base64::engine::general_purpose::STANDARD.encode(format!("{user}:{password}"));
                let mut value = product_os_http::HeaderValue::from_str(&format!("Basic {encoded}"))
                    .map_err(|_| "invalid proxy credentials")?;
                value.set_sensitive(true);
                Ok(value)
            })
            .transpose()
    }

    pub fn parse(proxy: &Proxy) -> Result<Self, &'static str> {
        use alloc::{format, string::ToString};
        let scheme = match proxy.protocol {
            Protocol::HTTP => "http",
            Protocol::HTTPS => "https",
            Protocol::SOCKS5 => "socks5h",
        };
        let address = if proxy.address.contains("://") {
            proxy.address.clone()
        } else {
            format!("{scheme}://{}", proxy.address)
        };
        let url = url::Url::parse(&address).map_err(|_| "invalid proxy address")?;
        let matching_scheme = url.scheme() == scheme
            || (proxy.protocol == Protocol::SOCKS5 && url.scheme() == "socks5");
        if !matching_scheme
            || url.host_str().is_none()
            || url.path() != "" && url.path() != "/"
            || url.query().is_some()
            || url.fragment().is_some()
        {
            return Err("invalid proxy address or scheme");
        }
        let port = url.port().unwrap_or(match proxy.protocol {
            Protocol::HTTPS => 443,
            Protocol::SOCKS5 => 1080,
            _ => 80,
        });
        if port == 0 {
            return Err("invalid proxy port");
        }
        let host = url.host_str().ok_or("missing proxy host")?;
        let authority = format!("{host}:{port}");
        let credentials = if !url.username().is_empty() || url.password().is_some() {
            let decode = |value: &str| {
                percent_encoding::percent_decode_str(value)
                    .decode_utf8()
                    .map(|s| s.to_string())
                    .map_err(|_| "invalid proxy credentials")
            };
            let user = decode(url.username())?;
            let password = decode(url.password().unwrap_or(""))?;
            if (proxy.protocol == Protocol::SOCKS5 && (user.len() > 255 || password.len() > 255))
                || (proxy.protocol != Protocol::SOCKS5 && user.contains(':'))
            {
                return Err("invalid proxy credentials");
            }
            Some((user, password))
        } else {
            None
        };
        Ok(Self {
            protocol: proxy.protocol.clone(),
            authority,
            credentials,
        })
    }
}
