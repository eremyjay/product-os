//! Negotiated destination TLS parameters, without certificate or secret material.

/// TLS parameters negotiated for a secure destination connection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TlsInfo {
    /// Negotiated TLS protocol version.
    pub version: rustls::ProtocolVersion,
    /// Negotiated key exchange group, when exposed by rustls.
    pub key_exchange_group: Option<rustls::NamedGroup>,
}

impl TlsInfo {
    pub(crate) fn from_stream<T>(stream: &hyper_rustls::MaybeHttpsStream<T>) -> Option<Self> {
        let hyper_rustls::MaybeHttpsStream::Https(stream) = stream else {
            return None;
        };
        let (_, connection) = stream.inner().get_ref();
        Some(Self {
            version: connection.protocol_version()?,
            key_exchange_group: connection
                .negotiated_key_exchange_group()
                .map(|group| group.name()),
        })
    }
}
