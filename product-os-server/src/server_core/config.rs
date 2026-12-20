extern crate std as real_std;
#[allow(unused_imports)]
use self::real_std::{
    borrow::ToOwned,
    boxed::Box,
    format,
    string::{String, ToString},
    vec,
    vec::Vec,
};
use serde::{Deserialize, Serialize};
/// TLS policy. The default retains the existing quantum policy.
#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum TlsMode {
    /// Hybrid key exchange and quantum certificate signatures.
    #[default]
    Quantum,
    /// Classical key exchange and certificate signatures.
    Classical,
}

/// HTTP/3 listener settings and shared limits for server-managed TCP listeners.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Http3Config {
    /// Enable the coordinated QUIC listener.
    pub enabled: bool,
    /// UDP bind IP, or the HTTPS listener's IP when absent.
    pub bind_ip: Option<real_std::net::IpAddr>,
    /// UDP bind port, or the HTTPS listener's port when absent.
    pub bind_port: Option<u16>,
    /// Externally advertised UDP port, or the actual bound port when absent.
    pub advertised_port: Option<u16>,
    /// Alt-Svc cache lifetime in seconds.
    pub alt_svc_max_age: u32,
    /// Maximum simultaneous connections per listener.
    pub max_connections: usize,
    /// Maximum simultaneous HTTP/2 or HTTP/3 streams per connection.
    pub max_streams: u32,
    /// Maximum simultaneous requests across the coordinated listeners.
    pub max_requests: usize,
    /// Maximum decoded request header size in bytes.
    pub max_header_bytes: usize,
    /// Optional maximum request payload bytes, including streamed data.
    pub max_request_body_bytes: Option<u64>,
    /// Optional maximum time to stream a response body, in seconds.
    pub max_response_body_secs: Option<u64>,
    /// QUIC receive window per stream in bytes.
    pub quic_stream_window_bytes: u64,
    /// Aggregate QUIC receive window per connection in bytes.
    pub quic_connection_window_bytes: u64,
    /// Aggregate QUIC send window per connection in bytes.
    pub quic_send_window_bytes: u64,
    /// Maximum time for a TLS handshake in seconds.
    pub handshake_timeout_secs: u64,
    /// Maximum time to receive request headers in seconds.
    pub header_timeout_secs: u64,
    /// Idle connection timeout in seconds.
    pub idle_timeout_secs: u64,
    /// Grace period for draining connections in seconds.
    pub shutdown_grace_secs: u64,
}

impl Default for Http3Config {
    fn default() -> Self {
        Self {
            enabled: false,
            bind_ip: None,
            bind_port: None,
            advertised_port: None,
            alt_svc_max_age: 86_400,
            max_connections: 4_096,
            max_streams: 256,
            max_requests: 8_192,
            max_header_bytes: 65_536,
            max_request_body_bytes: None,
            max_response_body_secs: None,
            quic_stream_window_bytes: 1_048_576,
            quic_connection_window_bytes: 8_388_608,
            quic_send_window_bytes: 8_388_608,
            handshake_timeout_secs: 15,
            header_timeout_secs: 30,
            idle_timeout_secs: 120,
            shutdown_grace_secs: 30,
        }
    }
}

impl Http3Config {
    /// Check limits before binding listeners.
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.advertised_port == Some(0) {
            return Err("HTTP/3 advertised port must be nonzero");
        }
        if self.max_request_body_bytes == Some(0)
            || self
                .max_response_body_secs
                .is_some_and(|seconds| seconds == 0 || seconds > u32::MAX as u64)
        {
            return Err("optional HTTP body limits must be nonzero and timeouts must be in range");
        }
        if self.max_connections == 0
            || self.max_streams == 0
            || self.max_requests == 0
            || self.max_header_bytes == 0
            || self.quic_stream_window_bytes == 0
            || self.quic_connection_window_bytes == 0
            || self.quic_send_window_bytes == 0
            || self.handshake_timeout_secs == 0
            || self.header_timeout_secs == 0
            || self.idle_timeout_secs == 0
            || self.shutdown_grace_secs == 0
        {
            return Err("HTTP/3 limits and timeouts must be nonzero");
        }
        if self.max_streams > (1 << 30)
            || self.max_header_bytes > u32::MAX as usize
            || self.idle_timeout_secs > (1 << 50) / 1000
        {
            return Err("HTTP/3 transport limit is out of range");
        }
        if self.quic_stream_window_bytes >= (1 << 62)
            || self.quic_connection_window_bytes >= (1 << 62)
            || self.quic_send_window_bytes >= (1 << 62)
            || self.quic_stream_window_bytes > self.quic_connection_window_bytes
        {
            return Err("QUIC flow-control window is out of range");
        }
        if self.max_connections > (usize::MAX >> 3) || self.max_requests > (usize::MAX >> 3) {
            return Err("HTTP concurrency limit is out of range");
        }
        if self.header_timeout_secs > u32::MAX as u64
            || self.handshake_timeout_secs > u32::MAX as u64
            || self.shutdown_grace_secs > u32::MAX as u64
            || self.idle_timeout_secs > u32::MAX as u64
        {
            return Err("HTTP timeout is out of range");
        }
        Ok(())
    }
}
