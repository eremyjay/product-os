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
use product_os_security::certificates::{
    CertificateDer, Certificates, CertificatesFormat, PrivateKeyDer, PrivatePkcs8KeyDer,
};
use real_std::sync;
use rustls::pki_types::pem::PemObject;
use rustls::ServerConfig;
#[cfg(test)]
pub fn create_rustls_config(
    certs: Option<Certificates>,
) -> Result<sync::Arc<ServerConfig>, Box<dyn real_std::error::Error + Send + Sync>> {
    create_rustls_config_with_alpn(certs, vec![b"h2".to_vec(), b"http/1.1".to_vec()])
}

/// Creates a Rustls configuration with an explicit ALPN protocol list.
#[cfg(test)]
pub fn create_rustls_config_with_alpn(
    certs: Option<Certificates>,
    alpn_protocols: Vec<Vec<u8>>,
) -> Result<sync::Arc<ServerConfig>, Box<dyn real_std::error::Error + Send + Sync>> {
    create_rustls_config_with_mode(
        certs,
        alpn_protocols,
        crate::server_core::config::TlsMode::Quantum,
    )
}

/// Build a TLS configuration using the explicitly selected security policy.
pub fn create_rustls_config_with_mode(
    certs: Option<Certificates>,
    alpn_protocols: Vec<Vec<u8>>,
    mode: crate::server_core::config::TlsMode,
) -> Result<sync::Arc<ServerConfig>, Box<dyn real_std::error::Error + Send + Sync>> {
    let cert_data = certs.unwrap_or_else(|| {
        Certificates::new_self_signed(
            vec![],
            Some(vec![String::from("localhost"), String::from("127.0.0.1")]),
            None,
            None,
            None,
            None,
        )
    });

    let private_key = load_private_key(&cert_data)?;
    let certificates = load_certificates(&cert_data)?;

    let provider = sync::Arc::new(match mode {
        crate::server_core::config::TlsMode::Quantum => product_os_security::quantum_tls_provider(),
        crate::server_core::config::TlsMode::Classical => {
            product_os_security::classical_tls::classical_tls_provider()
        }
    });
    let mut config = ServerConfig::builder_with_provider(provider)
        .with_protocol_versions(&[&rustls::version::TLS13])
        .map_err(|e| -> Box<dyn real_std::error::Error + Send + Sync> { Box::new(e) })?
        .with_no_client_auth()
        .with_single_cert(certificates, private_key)
        .map_err(|e| -> Box<dyn real_std::error::Error + Send + Sync> { Box::new(e) })?;

    config.alpn_protocols = alpn_protocols;
    // Keep replayable TLS early data disabled for TCP and the cloned QUIC config.
    config.max_early_data_size = 0;

    Ok(sync::Arc::new(config))
}

pub fn load_private_key(
    cert_data: &Certificates,
) -> Result<PrivateKeyDer<'static>, Box<dyn real_std::error::Error + Send + Sync>> {
    match cert_data.format {
        CertificatesFormat::Pem => PrivateKeyDer::from_pem_slice(&cert_data.private)
            .map_err(|e| -> Box<dyn real_std::error::Error + Send + Sync> { Box::new(e) }),
        CertificatesFormat::Pkcs8 | CertificatesFormat::Der | CertificatesFormat::Raw => Ok(
            PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(cert_data.private.clone())),
        ),
    }
}

pub fn load_certificates(
    cert_data: &Certificates,
) -> Result<Vec<CertificateDer<'static>>, Box<dyn real_std::error::Error + Send + Sync>> {
    match cert_data.format {
        CertificatesFormat::Pem => cert_data
            .certificates
            .iter()
            .flat_map(|cert| CertificateDer::pem_slice_iter(cert))
            .map(|certificate| {
                certificate
                    .map(CertificateDer::into_owned)
                    .map_err(|e| -> Box<dyn real_std::error::Error + Send + Sync> { Box::new(e) })
            })
            .collect(),
        CertificatesFormat::Pkcs8 | CertificatesFormat::Der | CertificatesFormat::Raw => {
            Ok(cert_data
                .certificates
                .iter()
                .cloned()
                .map(CertificateDer::from)
                .collect())
        }
    }
}
