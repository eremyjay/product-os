//! TLS 1.3 client policy construction for Product OS consumers.

/// Explicit key-exchange and authentication policies.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClientTlsPolicy {
    /// Hybrid key exchange with ML-DSA-65 authentication and chain verification.
    #[cfg(feature = "quantum_tls")]
    Quantum,
    /// Hybrid key exchange with public CA authentication.
    #[cfg(feature = "quantum_tls")]
    PublicCa,
    /// Classical key exchange and authentication.
    #[cfg(feature = "classical_tls")]
    Classical,
    /// Hybrid key exchange with P-256 handshake authentication.
    #[cfg(feature = "quantum_tls_mailbox_acme")]
    MailboxPublicAcme,
}

/// Build a TLS 1.3 client configuration with the selected provider and roots.
/// This does not install a process-wide rustls provider.
pub fn client_config(
    policy: ClientTlsPolicy,
    roots: rustls::RootCertStore,
) -> Result<rustls::ClientConfig, rustls::Error> {
    let provider = match policy {
        #[cfg(feature = "quantum_tls")]
        ClientTlsPolicy::Quantum => crate::quantum_tls_provider(),
        #[cfg(feature = "quantum_tls")]
        ClientTlsPolicy::PublicCa => crate::quantum_tls_public_ca_provider(),
        #[cfg(feature = "classical_tls")]
        ClientTlsPolicy::Classical => crate::classical_tls::classical_tls_provider(),
        #[cfg(feature = "quantum_tls_mailbox_acme")]
        ClientTlsPolicy::MailboxPublicAcme => crate::quantum_tls::mailbox_public_acme_tls_provider(),
    };
    rustls::ClientConfig::builder_with_provider(std::sync::Arc::new(provider))
        .with_protocol_versions(&[&rustls::version::TLS13])
        .map(|builder| builder.with_root_certificates(roots).with_no_client_auth())
}
