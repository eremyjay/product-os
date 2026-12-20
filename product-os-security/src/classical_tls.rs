//! Classical TLS authentication and key exchange for explicitly selected clients.

/// Build an AWS-LC provider with classical key exchange and handshake signatures.
///
/// Certificate chains are verified using AWS-LC's supported algorithms.
pub fn classical_tls_provider() -> rustls::crypto::CryptoProvider {
    use rustls::crypto::WebPkiSupportedAlgorithms;
    use std::{boxed::Box, sync::OnceLock, vec::Vec};

    static PROVIDER: OnceLock<rustls::crypto::CryptoProvider> = OnceLock::new();
    PROVIDER
        .get_or_init(|| {
            let mut provider = rustls::crypto::aws_lc_rs::default_provider();
            provider.kx_groups.retain(|group| {
                matches!(
                    group.name(),
                    rustls::NamedGroup::X25519
                        | rustls::NamedGroup::secp256r1
                        | rustls::NamedGroup::secp384r1
                )
            });
            let mapping = provider
                .signature_verification_algorithms
                .mapping
                .iter()
                .copied()
                .filter(|(scheme, _)| {
                    matches!(
                        scheme,
                        rustls::SignatureScheme::ECDSA_NISTP256_SHA256
                            | rustls::SignatureScheme::ECDSA_NISTP384_SHA384
                            | rustls::SignatureScheme::RSA_PSS_SHA256
                            | rustls::SignatureScheme::RSA_PSS_SHA384
                            | rustls::SignatureScheme::RSA_PSS_SHA512
                    )
                })
                .collect::<Vec<_>>();
            assert!(!provider.kx_groups.is_empty() && !mapping.is_empty());
            provider.signature_verification_algorithms = WebPkiSupportedAlgorithms {
                all: provider.signature_verification_algorithms.all,
                mapping: Box::leak(mapping.into_boxed_slice()),
            };
            provider
        })
        .clone()
}

#[cfg(test)]
mod tests {
    #[test]
    fn classical_provider_excludes_hybrid_exchange_and_pq_handshakes() {
        let provider = super::classical_tls_provider();
        assert!(provider
            .kx_groups
            .iter()
            .any(|group| group.name() == rustls::NamedGroup::X25519));
        assert!(provider.kx_groups.iter().all(|group| matches!(
            group.name(),
            rustls::NamedGroup::X25519
                | rustls::NamedGroup::secp256r1
                | rustls::NamedGroup::secp384r1
        )));
        assert!(provider
            .signature_verification_algorithms
            .mapping
            .iter()
            .all(|(scheme, _)| *scheme != rustls::SignatureScheme::ML_DSA_65));
    }
}
