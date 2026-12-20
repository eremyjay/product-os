//! Shared PostgreSQL connection policy for relational and vector stores.

use sqlx::postgres::{PgConnectOptions, PgSslMode};

use crate::ProductOSStoreError;

pub(crate) fn connect_options(
    connection_string: &str,
    allow_local_plaintext: bool,
    stage: &'static str,
) -> Result<PgConnectOptions, ProductOSStoreError> {
    let options = connection_string
        .parse::<PgConnectOptions>()
        .map_err(|error| ProductOSStoreError::from_sqlx_at(error, stage))?;
    let explicit_disable = connection_string.split_once('?').is_some_and(|(_, query)| {
        query
            .split('&')
            .any(|part| part.eq_ignore_ascii_case("sslmode=disable"))
    });
    let loopback = options
        .get_host()
        .parse::<std::net::IpAddr>()
        .is_ok_and(|address| address.is_loopback());
    if allow_local_plaintext
        && loopback
        && explicit_disable
        && matches!(options.get_ssl_mode(), PgSslMode::Disable)
        && options.get_socket().is_none()
    {
        return Ok(options);
    }
    if options.get_socket().is_some() {
        return Err(ProductOSStoreError::from_sqlx_at(
            sqlx::Error::Configuration("PostgreSQL TLS requires a TCP endpoint".into()),
            stage,
        ));
    }
    // SQLx defaults to Prefer, which permits unverified TLS and plaintext.
    // Require certificate-chain and hostname validation for TCP connections.
    Ok(options.ssl_mode(PgSslMode::VerifyFull))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vector_and_relational_connections_require_verified_tls_by_default() {
        for url in [
            "postgres://user@db.example.test/database?sslmode=disable",
            "postgres://user@127.0.0.1/database?sslmode=disable",
            "postgres://user@db.example.test/database?sslmode=prefer",
        ] {
            let options = connect_options(url, false, "pgvector_connect").unwrap();
            assert!(matches!(options.get_ssl_mode(), PgSslMode::VerifyFull));
        }
    }

    #[test]
    fn plaintext_requires_explicit_local_relational_opt_in() {
        let local = "postgres://user@127.0.0.1/database?sslmode=disable";
        let options = connect_options(local, true, "connect").unwrap();
        assert!(matches!(options.get_ssl_mode(), PgSslMode::Disable));
        let remote = "postgres://user@db.example.test/database?sslmode=disable";
        let options = connect_options(remote, true, "connect").unwrap();
        assert!(matches!(options.get_ssl_mode(), PgSslMode::VerifyFull));
    }
}
