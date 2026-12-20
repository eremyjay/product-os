//! Restricted rustls provider that permits X25519MLKEM768 hybrid key exchange
//! and ML-DSA-65 certificate signatures.

/// Build the repository's AWS-LC TLS provider with hybrid quantum key exchange and
/// only quantum certificate signatures.
#[cfg(feature = "quantum_tls")]
pub fn quantum_tls_provider() -> rustls::crypto::CryptoProvider {
    use rustls::crypto::WebPkiSupportedAlgorithms;
    use std::{boxed::Box, sync::OnceLock, vec, vec::Vec};

    static PROVIDER: OnceLock<rustls::crypto::CryptoProvider> = OnceLock::new();
    PROVIDER
        .get_or_init(|| {
            let mut provider = rustls::crypto::aws_lc_rs::default_provider();
            // QUIC requires TLS_AES_128_GCM_SHA256 for Initial packet protection.
            provider.cipher_suites.retain(|suite| {
                matches!(
                    suite.suite(),
                    rustls::CipherSuite::TLS13_AES_128_GCM_SHA256
                        | rustls::CipherSuite::TLS13_AES_256_GCM_SHA384
                        | rustls::CipherSuite::TLS13_CHACHA20_POLY1305_SHA256
                )
            });
            provider.kx_groups = vec![rustls::crypto::aws_lc_rs::kx_group::X25519MLKEM768];

            let mapping = provider
                .signature_verification_algorithms
                .mapping
                .iter()
                .copied()
                .filter(|(scheme, _)| *scheme == rustls::SignatureScheme::ML_DSA_65)
                .collect::<Vec<_>>();
            let all = mapping
                .iter()
                .flat_map(|(_, algorithms)| algorithms.iter().copied())
                .collect::<Vec<_>>();

            assert!(!mapping.is_empty() && !all.is_empty());
            provider.signature_verification_algorithms = WebPkiSupportedAlgorithms {
                all: Box::leak(all.into_boxed_slice()),
                mapping: Box::leak(mapping.into_boxed_slice()),
            };
            provider
        })
        .clone()
}

/// Hybrid key exchange with the signature algorithms used by public CA sites.
/// Certificate-chain verification retains the full AWS-LC algorithm set.
#[cfg(feature = "quantum_tls")]
pub fn quantum_tls_public_ca_provider() -> rustls::crypto::CryptoProvider {
    use rustls::crypto::WebPkiSupportedAlgorithms;
    use std::{boxed::Box, sync::OnceLock, vec, vec::Vec};

    static PROVIDER: OnceLock<rustls::crypto::CryptoProvider> = OnceLock::new();
    PROVIDER
        .get_or_init(|| {
            let mut provider = rustls::crypto::aws_lc_rs::default_provider();
            provider.kx_groups = vec![rustls::crypto::aws_lc_rs::kx_group::X25519MLKEM768];
            let mapping = provider
                .signature_verification_algorithms
                .mapping
                .iter()
                .copied()
                .filter(|(scheme, _)| {
                    matches!(
                        scheme,
                        rustls::SignatureScheme::ML_DSA_65
                            | rustls::SignatureScheme::ECDSA_NISTP256_SHA256
                            | rustls::SignatureScheme::ECDSA_NISTP384_SHA384
                            | rustls::SignatureScheme::RSA_PSS_SHA256
                            | rustls::SignatureScheme::RSA_PSS_SHA384
                            | rustls::SignatureScheme::RSA_PSS_SHA512
                    )
                })
                .collect::<Vec<_>>();
            assert!(!mapping.is_empty());
            provider.signature_verification_algorithms = WebPkiSupportedAlgorithms {
                all: provider.signature_verification_algorithms.all,
                mapping: Box::leak(mapping.into_boxed_slice()),
            };
            provider
        })
        .clone()
}

#[cfg(all(test, feature = "quantum_tls"))]
mod public_ca_tests {
    #[test]
    fn public_ca_keeps_hybrid_exchange_and_supports_public_signatures() {
        let provider = super::quantum_tls_public_ca_provider();
        assert_eq!(provider.kx_groups.len(), 1);
        assert_eq!(
            provider.kx_groups[0].name(),
            rustls::NamedGroup::X25519MLKEM768
        );
        let mapping = provider.signature_verification_algorithms.mapping;
        for scheme in [
            rustls::SignatureScheme::ML_DSA_65,
            rustls::SignatureScheme::ECDSA_NISTP256_SHA256,
            rustls::SignatureScheme::RSA_PSS_SHA256,
        ] {
            assert!(mapping.iter().any(|(supported, _)| *supported == scheme));
        }
    }
}

/// TLS provider for the explicitly enabled public-ACME mailbox integration.
/// Keeps hybrid key exchange and restricts handshake authentication to the
/// P-256 certificate requested by Certbot. AWS-LC's full verification set
/// remains available for public CA chains.
#[cfg(feature = "quantum_tls_mailbox_acme")]
pub fn mailbox_public_acme_tls_provider() -> rustls::crypto::CryptoProvider {
    use rustls::crypto::WebPkiSupportedAlgorithms;
    use std::{boxed::Box, sync::OnceLock, vec, vec::Vec};

    static PROVIDER: OnceLock<rustls::crypto::CryptoProvider> = OnceLock::new();
    PROVIDER
        .get_or_init(|| {
            let mut provider = rustls::crypto::aws_lc_rs::default_provider();
            provider.kx_groups = vec![rustls::crypto::aws_lc_rs::kx_group::X25519MLKEM768];
            let mapping = provider
                .signature_verification_algorithms
                .mapping
                .iter()
                .copied()
                .filter(|(scheme, _)| *scheme == rustls::SignatureScheme::ECDSA_NISTP256_SHA256)
                .collect::<Vec<_>>();
            assert!(!mapping.is_empty());
            provider.signature_verification_algorithms = WebPkiSupportedAlgorithms {
                all: provider.signature_verification_algorithms.all,
                mapping: Box::leak(mapping.into_boxed_slice()),
            };
            provider
        })
        .clone()
}

/// Install the repository's restricted TLS provider as rustls' process
/// default. The provider enables only the X25519MLKEM768 hybrid key exchange
/// and ML-DSA-65 certificate signatures.
#[cfg(feature = "quantum_tls")]
pub fn install_quantum_tls_provider() -> bool {
    use std::sync::OnceLock;

    static INSTALLED: OnceLock<bool> = OnceLock::new();
    *INSTALLED.get_or_init(|| quantum_tls_provider().install_default().is_ok())
}

#[cfg(all(test, feature = "quantum_tls_mailbox_acme"))]
mod mailbox_acme_tests {
    #[test]
    fn public_acme_keeps_hybrid_key_exchange_and_limits_handshake_signatures() {
        let provider = super::mailbox_public_acme_tls_provider();
        assert_eq!(provider.kx_groups.len(), 1);
        assert_eq!(
            provider.kx_groups[0].name(),
            rustls::NamedGroup::X25519MLKEM768
        );
        let mapping = provider.signature_verification_algorithms.mapping;
        assert_eq!(mapping.len(), 1);
        assert_eq!(mapping[0].0, rustls::SignatureScheme::ECDSA_NISTP256_SHA256);
    }
}
