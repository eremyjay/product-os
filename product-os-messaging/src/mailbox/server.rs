use std::{
    fs::File,
    io::{self, BufReader},
    net::SocketAddr,
    sync::Arc,
};

use axum::Router;
use rustls::{
    pki_types::{pem::PemObject, CertificateDer, PrivateKeyDer},
    ServerConfig,
};
use tokio::net::TcpListener;
use tokio_rustls::TlsAcceptor;

fn mailbox_tls_provider() -> io::Result<Arc<rustls::crypto::CryptoProvider>> {
    let provider = Arc::new(product_os_security::quantum_tls_provider());
    match std::env::var("MAILBOX_TLS_MODE").as_deref() {
        Ok("strict") | Err(std::env::VarError::NotPresent) => Ok(provider),
        #[cfg(feature = "mailbox-public-acme")]
        Ok("public-acme") => Ok(Arc::new(
            product_os_security::quantum_tls::mailbox_public_acme_tls_provider(),
        )),
        _ => Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "unsupported mailbox TLS mode",
        )),
    }
}

fn load_tls_server_config(
    certificate_path: &std::path::Path,
    private_key_path: &std::path::Path,
) -> io::Result<ServerConfig> {
    let certificates =
        CertificateDer::pem_reader_iter(BufReader::new(File::open(certificate_path)?))
            .collect::<Result<Vec<_>, _>>()
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
    let private_key: PrivateKeyDer<'static> =
        PrivateKeyDer::from_pem_reader(BufReader::new(File::open(private_key_path)?))
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
    if certificates.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "mailbox TLS certificate is missing",
        ));
    }
    let provider = mailbox_tls_provider()?;
    let mut tls = ServerConfig::builder_with_provider(provider)
        .with_protocol_versions(&[&rustls::version::TLS13])
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "mailbox TLS policy is invalid"))?
        .with_no_client_auth()
        .with_single_cert(certificates, private_key)
        .map_err(|_| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                "mailbox TLS certificate is invalid",
            )
        })?;
    tls.alpn_protocols = vec![b"http/1.1".to_vec()];
    Ok(tls)
}

/// Validates that the configured certificate and key satisfy the restricted TLS profile.
pub fn validate_tls_identity(
    certificate_path: &std::path::Path,
    private_key_path: &std::path::Path,
) -> io::Result<()> {
    load_tls_server_config(certificate_path, private_key_path).map(|_| ())
}

/// Serves the API over TLS 1.3 with the configured mailbox TLS provider.
pub async fn run_https_server(
    address: SocketAddr,
    certificate_path: &std::path::Path,
    private_key_path: &std::path::Path,
    application: Router,
) -> io::Result<()> {
    let tls = load_tls_server_config(certificate_path, private_key_path)?;
    let acceptor = TlsAcceptor::from(Arc::new(tls));
    let listener = TcpListener::bind(address).await?;

    loop {
        let (stream, _) = listener.accept().await?;
        let acceptor = acceptor.clone();
        let application = application.clone();
        tokio::spawn(async move {
            let Ok(stream) = acceptor.accept(stream).await else {
                return;
            };
            let service = hyper_util::service::TowerToHyperService::new(application);
            let connection = hyper::server::conn::http1::Builder::new()
                .serve_connection(hyper_util::rt::TokioIo::new(stream), service);
            let _ = connection.await;
        });
    }
}

/// Serves only the content-free health route over loopback HTTP for local monitors.
pub async fn run_health_server(address: SocketAddr, application: Router) -> io::Result<()> {
    if !address.ip().is_loopback() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "mailbox health listener must bind to loopback",
        ));
    }
    let listener = TcpListener::bind(address).await?;
    loop {
        let (stream, _) = listener.accept().await?;
        let application = application.clone();
        tokio::spawn(async move {
            let service = hyper_util::service::TowerToHyperService::new(application);
            let connection = hyper::server::conn::http1::Builder::new()
                .serve_connection(hyper_util::rt::TokioIo::new(stream), service);
            let _ = connection.await;
        });
    }
}

#[cfg(all(test, feature = "mailbox-public-acme"))]
mod mailbox_acme_handshake_tests {
    use std::sync::Arc;

    use rustls::pki_types::{pem::PemObject, CertificateDer, PrivateKeyDer};

    // These synthetic fixtures remain local and are excluded from registry packages.
    struct Fixtures {
        ca: Vec<u8>,
        cert: Vec<u8>,
        key: Vec<u8>,
    }

    fn fixtures() -> Option<Fixtures> {
        let directory = std::env::var_os("PRODUCT_OS_MAILBOX_TLS_FIXTURES")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| {
                std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/mailbox-tls")
            });
        if !directory.exists() {
            return None;
        }
        Some(Fixtures {
            ca: std::fs::read(directory.join("test-ca.pem")).expect("read test CA"),
            cert: std::fs::read(directory.join("test-leaf.pem")).expect("read test certificate"),
            key: std::fs::read(directory.join("test-leaf-key.pem")).expect("read test key"),
        })
    }

    fn handshake(host: &str, trust_test_ca: bool, fixtures: &Fixtures) -> Result<(), String> {
        let provider =
            Arc::new(product_os_security::quantum_tls::mailbox_public_acme_tls_provider());
        let cert = CertificateDer::pem_slice_iter(fixtures.cert.as_slice())
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?;
        let key =
            PrivateKeyDer::from_pem_slice(fixtures.key.as_slice()).map_err(|e| e.to_string())?;
        let server_config = rustls::ServerConfig::builder_with_provider(provider.clone())
            .with_protocol_versions(&[&rustls::version::TLS13])
            .map_err(|e| e.to_string())?
            .with_no_client_auth()
            .with_single_cert(cert, key)
            .map_err(|e| e.to_string())?;
        let mut roots = rustls::RootCertStore::empty();
        if trust_test_ca {
            let ca = CertificateDer::pem_slice_iter(fixtures.ca.as_slice())
                .next()
                .ok_or("missing test CA")?
                .map_err(|e| e.to_string())?;
            roots.add(ca).map_err(|e| e.to_string())?;
        }
        let client_config = rustls::ClientConfig::builder_with_provider(provider)
            .with_protocol_versions(&[&rustls::version::TLS13])
            .map_err(|e| e.to_string())?
            .with_root_certificates(roots)
            .with_no_client_auth();
        let name =
            rustls::pki_types::ServerName::try_from(host.to_owned()).map_err(|e| e.to_string())?;
        let mut client = rustls::ClientConnection::new(Arc::new(client_config), name)
            .map_err(|e| e.to_string())?;
        let mut server =
            rustls::ServerConnection::new(Arc::new(server_config)).map_err(|e| e.to_string())?;
        for _ in 0..20 {
            let mut data = Vec::new();
            client.write_tls(&mut data).map_err(|e| e.to_string())?;
            if !data.is_empty() {
                server
                    .read_tls(&mut Cursor::new(data))
                    .map_err(|e| e.to_string())?;
                server.process_new_packets().map_err(|e| e.to_string())?;
            }
            let mut data = Vec::new();
            server.write_tls(&mut data).map_err(|e| e.to_string())?;
            if !data.is_empty() {
                client
                    .read_tls(&mut Cursor::new(data))
                    .map_err(|e| e.to_string())?;
                client.process_new_packets().map_err(|e| e.to_string())?;
            }
            if !client.is_handshaking() && !server.is_handshaking() {
                if client.protocol_version() != Some(rustls::ProtocolVersion::TLSv1_3)
                    || client.negotiated_key_exchange_group().map(|g| g.name())
                        != Some(rustls::NamedGroup::X25519MLKEM768)
                {
                    return Err("unexpected TLS negotiation".to_owned());
                }
                return Ok(());
            }
        }
        Err("handshake did not complete".to_owned())
    }

    #[test]
    fn public_acme_verifies_chain_and_hostname() {
        let Some(fixtures) = fixtures() else {
            eprintln!("Local TLS fixtures are unavailable in this package");
            return;
        };
        assert!(handshake("messages.shindigplanner.com", true, &fixtures).is_ok());
        assert!(handshake("other.example.com", true, &fixtures).is_err());
        assert!(handshake("messages.shindigplanner.com", false, &fixtures).is_err());
    }
}
