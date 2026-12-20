//! Shared TLS configuration for HTTP and WebSocket connections.

use crate::{events, ConfigurationError, ProductOSRequestError, ProductOSRequester};

pub(crate) fn build_proxy_tls_config(
    requester: &ProductOSRequester,
    destination: &rustls::ClientConfig,
) -> Result<rustls::ClientConfig, ProductOSRequestError> {
    if requester
        .proxy
        .as_ref()
        .is_some_and(|proxy| proxy.protocol == crate::Protocol::HTTPS)
    {
        if let Some(profile) = requester.proxy_tls_profile {
            let mut proxy_requester = requester.clone();
            proxy_requester.set_tls_profile(profile);
            return build_tls_config(&proxy_requester);
        }
    }
    Ok(destination.clone())
}

pub(crate) fn build_tls_config(
    requester: &ProductOSRequester,
) -> Result<rustls::ClientConfig, ProductOSRequestError> {
    let mut roots = rustls::RootCertStore::empty();
    #[cfg(feature = "webpki_roots")]
    let use_native_roots = !requester.webpki_roots_only && !requester.custom_roots_only;
    #[cfg(not(feature = "webpki_roots"))]
    let use_native_roots = true;
    #[cfg(feature = "webpki_roots")]
    if requester.webpki_roots_only {
        roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    }
    if use_native_roots {
        let native_certs = rustls_native_certs::load_native_certs();
        for _ in &native_certs.errors {
            events::emit_configuration_warning(
                &requester.log_trace,
                "hyper",
                "native_certificates",
                "certificate_load_failed",
            );
        }
        for cert in native_certs.certs {
            if roots.add(cert).is_err() {
                events::emit_configuration_warning(
                    &requester.log_trace,
                    "hyper",
                    "native_certificates",
                    "certificate_add_failed",
                );
            }
        }
    }
    for cert_der in &requester.certificates {
        if roots
            .add(rustls::pki_types::CertificateDer::from(cert_der.clone()))
            .is_err()
        {
            events::emit_configuration_failed(
                &requester.log_trace,
                "hyper",
                "custom_certificate",
                "certificate_add_failed",
            );
            return Err(ProductOSRequestError::Configuration(
                ConfigurationError::InvalidCertificate,
            ));
        }
    }
    if roots.is_empty() {
        return Err(ProductOSRequestError::Configuration(
            ConfigurationError::NoTrustedRoots,
        ));
    }
    use product_os_security::tls_policy::{client_config, ClientTlsPolicy};
    let policy = match requester.tls_profile {
        crate::TlsProfile::Quantum => ClientTlsPolicy::Quantum,
        crate::TlsProfile::PublicCa => ClientTlsPolicy::PublicCa,
        #[cfg(feature = "classical_tls")]
        crate::TlsProfile::Classical => ClientTlsPolicy::Classical,
        #[cfg(feature = "mailbox_public_acme_tls")]
        crate::TlsProfile::MailboxPublicAcme => ClientTlsPolicy::MailboxPublicAcme,
    };
    client_config(policy, roots)
        .map_err(|_| ProductOSRequestError::Configuration(ConfigurationError::TlsProvider))
}
